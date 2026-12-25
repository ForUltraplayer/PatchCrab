//! @file safe_run.rs
//! @brief 기존 버전을 먼저 지우는 업데이트 · 설치 상태 재확인 · 이번 항목 뒤 멈춤 통합 시험(가짜 winget과 임시 폴더만 사용)
#![cfg(windows)]

use appkeep_core::detect::merge::merge_sources;
use appkeep_core::detect::registry::RegistryRawEntry;
use appkeep_core::model::{
    AppConfig, AppEntry, AppStatus, ElevationRequirement, InstallScope, InstallerFacts, InstallerKind, ScopeSupport, InventorySnapshot, ManagementChannel, SCHEMA_VERSION, SourceKind,
    UpdateRiskTier, UpgradeBehavior, WingetInfo,
};
use appkeep_core::state::{AppPaths, InventoryStore};
use appkeep_core::update::{
    BlockCode, HistoryOutcome, InstallState, NotRunReason, RunControl, ScopeChangeKind, StateBasis, UpdateExecuteOptions,
    UpdateItemResult, UpdatePlan, UpdateProgressEvent, UpdateRunSummary, UpdateRuntime,
    execute_update_plan_with_runtime, prepare_update_plan_with_client,
};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

const FAILED: i32 = 0x8A15_0006_u32 as i32;

/// 제거 목록을 `arp` 폴더의 파일로 대신한다. 파일 이름이 등록 이름이고 내용이 버전이다.
/// `user#`로 시작하면 현재 사용자용 등록이다.
struct Pc {
    dir: tempfile::TempDir,
    paths: AppPaths,
}

fn entry(file: &str, version: &str) -> RegistryRawEntry {
    let (root, name) = file.split_once('#').map_or(("Machine", file), |(_, name)| ("User", name));
    RegistryRawEntry {
        arp_id: format!(r"ARP\{root}\X64\{name}"),
        subkey: name.into(),
        display_name: name.into(),
        display_version: Some(version.into()),
        publisher: Some("Acme".into()),
        install_location: None,
        install_date: None,
        executable_path: None,
        display_icon: None,
        installer_kind: InstallerKind::Exe,
        github_repo: None,
        github_owner: None,
        zone_github: None,
        site_origin: None,
    }
}

impl Pc {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("arp")).unwrap();
        fs::write(dir.path().join("arp").join("Unrelated"), "9").unwrap();
        let paths = AppPaths::from_root(dir.path().join("data"));
        Self { dir, paths }
    }

    fn path(&self, relative: &str) -> PathBuf {
        self.dir.path().join(relative)
    }

    /// 설치 위치는 등록되지 않았고 실행 파일 자리에는 제거 프로그램이 등록된 프로그램
    fn install(&self, name: &str) -> AppEntry {
        let folder = self.path(name);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("Uninstall.exe"), b"x").unwrap();
        fs::write(self.path("arp").join(name), "1.0.0").unwrap();
        let mut raw = entry(name, "1.0.0");
        raw.executable_path = Some(folder.join("Uninstall.exe").to_string_lossy().into());
        let mut app = merge_sources(vec![raw], vec![], vec![], &HashMap::new(), &AppConfig::default()).remove(0);
        app.sources.push(SourceKind::Winget);
        app.management = ManagementChannel::Winget;
        app.status = AppStatus::Outdated;
        app.latest_version_raw = Some("2.0.0".into());
        app.winget = Some(WingetInfo {
            package_id: format!("Acme.{name}"),
            installed_version: Some("1.0.0".into()),
            available_version: Some("2.0.0".into()),
            source: Some("winget".into()),
            installed_scope: Some("Machine".into()),
            installer_category: Some("exe".into()),
            upgrade_behavior: Some(UpgradeBehavior::Install),
            found_by_id: Some(true),
            ..Default::default()
        });
        app
    }

    /// 설치 파일의 위치가 근거에 섞이지 않게 등록과 winget의 범위만 남긴다.
    fn install_in(&self, scope: &str, name: &str, facts: Option<InstallerFacts>) -> AppEntry {
        let file = if scope == "User" { format!("user#{name}") } else { name.to_string() };
        fs::write(self.path("arp").join(&file), "1.0.0").unwrap();
        let template = self.install(name);
        if scope == "User" {
            fs::remove_file(self.path("arp").join(name)).unwrap();
        }
        let mut app = merge_sources(vec![entry(&file, "1.0.0")], vec![], vec![], &HashMap::new(), &AppConfig::default()).remove(0);
        app.sources = template.sources;
        (app.management, app.status) = (template.management, template.status);
        app.latest_version_raw = template.latest_version_raw;
        app.winget = template.winget.map(|w| WingetInfo { installed_scope: Some(scope.into()), installer: facts, ..w });
        app
    }

    fn save(&self, apps: Vec<AppEntry>) {
        let snapshot: InventorySnapshot = serde_json::from_value(serde_json::json!({
            "schema_version": SCHEMA_VERSION, "scanned_at": "2026-12-26T00:00:00Z", "checked_at": null,
            "min_release_age_days": 3, "winget_error": null, "warnings": [], "apps": apps
        }))
        .unwrap();
        InventoryStore::new(self.paths.inventory_path()).save(&snapshot).unwrap();
    }

    fn winget(&self, upgrade: &str) -> PathBuf {
        let path = self.path("winget.cmd");
        let body = format!("@echo off\r\nif \"%1\"==\"list\" exit /b -1978335212\r\n{upgrade}\r\n");
        fs::write(&path, body).unwrap();
        path
    }

    fn runtime(&self, upgrade: &str) -> UpdateRuntime {
        let arp = self.path("arp");
        UpdateRuntime {
            winget_exe: Some(self.winget(upgrade).to_string_lossy().into()),
            mock_running_processes: Some(vec![]),
            mock_running_as_admin: Some(false),
            mock_other_account: Some(false),
            read_registry: Some(Arc::new(move || {
                fs::read_dir(&arp)
                    .unwrap()
                    .flatten()
                    .map(|f| entry(&f.file_name().to_string_lossy(), &fs::read_to_string(f.path()).unwrap_or_default()))
                    .collect()
            })),
            manifest_dir: Some(self.path("manifests-cache")),
            leftover_limit: Some(Duration::from_secs(20)),
            settle_grace: Some(Duration::from_millis(300)),
            ..Default::default()
        }
    }

    async fn plan(&self, apps: Vec<AppEntry>, runtime: &UpdateRuntime) -> UpdatePlan {
        let ids: Vec<_> = apps.iter().map(|a| a.id.clone()).collect();
        self.save(apps);
        prepare_update_plan_with_client(&self.paths, &ids, &HashMap::new(), None, Some(runtime)).await.unwrap()
    }

    async fn run(&self, plan: &UpdatePlan, options: &UpdateExecuteOptions, runtime: &UpdateRuntime) -> UpdateRunSummary {
        let control = RunControl::default();
        execute_update_plan_with_runtime(&self.paths, &plan.plan_id, options, control, runtime, None).await.unwrap()
    }

    async fn run_one(&self, app: AppEntry, runtime: &UpdateRuntime) -> UpdateItemResult {
        let plan = self.plan(vec![app], runtime).await;
        self.run(&plan, &UpdateExecuteOptions::default(), runtime).await.results.remove(0)
    }
}

/// 기존 버전을 지운 뒤 새 설치 파일이 종료 코드 2로 끝나고, 사용 중이던 파일 때문에 폴더는 남는다.
#[tokio::test]
async fn reports_an_app_removed_by_a_failed_update() {
    let pc = Pc::new();
    let app = pc.install("Snake3");
    let gone = format!(
        "del \"{}\" \"{}\"\r\necho Installer failed with exit code: 2\r\nexit /b {FAILED}",
        pc.path(r"arp\Snake3").display(),
        pc.path(r"Snake3\Uninstall.exe").display()
    );
    let runtime = pc.runtime(&gone);
    let plan = pc.plan(vec![app], &runtime).await;
    let summary = pc.run(&plan, &UpdateExecuteOptions::default(), &runtime).await;
    let result = &summary.results[0];
    assert_eq!((summary.failed, summary.removed), (1, 1), "{result:?}");
    assert_eq!((result.outcome, result.install_state), (HistoryOutcome::Failed, Some(InstallState::Removed)));
    assert_eq!(result.state_basis, Some(StateBasis::RegistryMissing));
    assert_eq!((result.exit_code, result.installer_exit_code.as_deref()), (Some(FAILED), Some("2")));
    assert_eq!(result.reinstall_command.as_deref(), Some("winget install --id Acme.Snake3 --exact --scope machine"));
    assert!(result.reason.contains("프로그램이 삭제되었습니다") && result.reason.contains("0x8A150006"), "{}", result.reason);
    // 남은 폴더에 사용자가 만든 파일이 있을 수 있으므로 위치를 알려 준다.
    assert!(result.next_action.as_deref().unwrap().contains("Snake3"), "{:?}", result.next_action);
    let history = fs::read_to_string(pc.paths.history_path()).unwrap();
    assert!(history.contains(r#""install_state": "removed""#) || history.contains(r#""install_state":"removed""#));
}

/// 제거 프로그램이 복사본을 실행하고 먼저 끝나면, 명령이 끝난 직후에는 아직 그대로 있는 것처럼 보인다.
#[tokio::test]
async fn waits_for_a_copied_uninstaller_before_judging() {
    let pc = Pc::new();
    let app = pc.install("Copied");
    let copy = pc.path("Un_A.cmd");
    let delete_after = |pings: u32| {
        let body = format!("@ping -n {pings} 127.0.0.1 >nul\r\n@del \"{}\"\r\n", pc.path(r"arp\Copied").display());
        fs::write(&copy, body).unwrap();
    };
    delete_after(4);
    let start = format!("start \"\" /b cmd /c \"{}\" >nul 2>&1\r\nexit /b {FAILED}", copy.display());
    let result = pc.run_one(app, &pc.runtime(&start)).await;
    assert_eq!(result.install_state, Some(InstallState::Removed), "{result:?}");

    // 기다리는 시간이 끝날 때까지 실행 중이면 어느 쪽으로도 정하지 않는다.
    let app = pc.install("Copied");
    delete_after(8);
    let runtime = UpdateRuntime { leftover_limit: Some(Duration::from_millis(500)), ..pc.runtime(&start) };
    let result = pc.run_one(app, &runtime).await;
    assert_eq!(result.outcome, HistoryOutcome::NeedsVerification, "{result:?}");
    assert_eq!(
        (result.install_state, result.state_basis),
        (Some(InstallState::Unknown), Some(StateBasis::StillRunning))
    );
}

#[tokio::test]
async fn keeps_the_judgement_apart_from_the_exit_code() {
    let pc = Pc::new();
    let fail = format!("exit /b {FAILED}");
    let kept = pc.run_one(pc.install("Kept"), &pc.runtime(&fail)).await;
    assert_eq!((kept.outcome, kept.install_state), (HistoryOutcome::Failed, Some(InstallState::Kept)));
    assert_eq!(kept.reinstall_command, None);

    // winget은 실패라고 했으나 새 버전이 설치되어 있다.
    let app = pc.install("Late");
    let installed = format!(">\"{}\" <nul set /p=2.0.0\r\nexit /b {FAILED}", pc.path(r"arp\Late").display());
    let late = pc.run_one(app, &pc.runtime(&installed)).await;
    assert_eq!((late.outcome, late.install_state), (HistoryOutcome::NeedsVerification, Some(InstallState::Changed)));

    // 업데이트하기 전부터 없던 프로그램은 업데이트가 지운 것이 아니다.
    let app = pc.install("Before");
    fs::remove_file(pc.path(r"arp\Before")).unwrap();
    let before = pc.run_one(app, &pc.runtime(&fail)).await;
    assert_eq!((before.outcome, before.install_state), (HistoryOutcome::Failed, Some(InstallState::Unknown)));
}

#[tokio::test]
async fn blocks_updates_that_remove_first_or_cannot_work() {
    let pc = Pc::new();
    let manifest = pc.path(r"manifests-cache\manifests\a\Acme\Remover\2.0.0");
    fs::create_dir_all(&manifest).unwrap();
    fs::write(
        manifest.join("a1b2"),
        "InstallerType: exe\nInstallers:\n- Architecture: x64\n  Scope: machine\n  UpgradeBehavior: uninstallPrevious\n",
    )
    .unwrap();
    let mut remover = pc.install("Remover");
    remover.winget.as_mut().unwrap().upgrade_behavior = None;
    let mut denied = pc.install("Denied");
    denied.winget.as_mut().unwrap().upgrade_behavior = Some(UpgradeBehavior::Deny);
    // 가짜 winget의 `list`는 0x8A150014(찾지 못함)를 돌려준다.
    let mut hidden = pc.install("Hidden");
    hidden.winget.as_mut().unwrap().found_by_id = None;

    let ran = pc.path("ran.txt");
    let runtime = pc.runtime(&format!("echo %*>>\"{}\"\r\nexit /b {FAILED}", ran.display()));
    let plan = pc.plan(vec![remover, denied, hidden], &runtime).await;
    let read = |name: &str| plan.items.iter().find(|i| i.app_name == name).unwrap();
    assert_eq!(read("Remover").upgrade_behavior, Some(UpgradeBehavior::UninstallPrevious));
    // 계획을 만들 때 처음 읽은 방식도 업데이트 영향에 반영한다.
    assert_eq!(read("Remover").update_risk.tier, UpdateRiskTier::WhenNeeded);
    assert_ne!(read("Denied").update_risk.tier, UpdateRiskTier::WhenNeeded);
    assert_eq!(read("Denied").block_code, Some(BlockCode::WingetUpgradeDenied));
    assert_eq!(read("Hidden").block_code, Some(BlockCode::WingetPackageNotFound));

    let blocks = |summary: &UpdateRunSummary| {
        let mut codes: Vec<_> = summary.results.iter().filter_map(|r| Some((r.app_name.clone(), r.block_code?))).collect();
        codes.sort_by(|a, b| a.0.cmp(&b.0));
        codes
    };
    let expected = [
        ("Denied".to_string(), BlockCode::WingetUpgradeDenied),
        ("Hidden".to_string(), BlockCode::WingetPackageNotFound),
        ("Remover".to_string(), BlockCode::UninstallsPrevious),
    ];
    let summary = pc.run(&plan, &UpdateExecuteOptions::default(), &runtime).await;
    assert_eq!(blocks(&summary), expected);
    assert!(!ran.exists());
    assert!(summary.results.iter().all(|r| r.install_state.is_none()));

    // 확인하면 먼저 지우는 업데이트만 실행한다. 막힌 두 항목은 다른 옵션을 모두 켜도 실행하지 않는다.
    let all = UpdateExecuteOptions {
        allow_unverified: true,
        allow_recent: true,
        allow_owner_change: true,
        allow_protected: true,
        allow_version_mismatch: true,
        allow_uninstall_previous: true,
        ..Default::default()
    };
    let summary = pc.run(&plan, &all, &runtime).await;
    assert_eq!(blocks(&summary), expected[..2]);
    let commands = fs::read_to_string(&ran).unwrap();
    assert_eq!(commands.lines().count(), 1, "{commands}");
    assert!(commands.contains("upgrade --id Acme.Remover") && commands.contains("--output-locale en-US"), "{commands}");
}

#[tokio::test]
async fn stops_after_the_current_item_and_keeps_the_rest_apart_from_failures() {
    let pc = Pc::new();
    let apps = vec![pc.install("First"), pc.install("Second"), pc.install("Third")];
    let runtime = pc.runtime(&format!("exit /b {FAILED}"));
    let plan = pc.plan(apps, &runtime).await;
    let run = async |set: fn(&RunControl), undo: bool| {
        let control = RunControl::default();
        let on_progress = |event: UpdateProgressEvent| {
            // 첫 항목이 실행되는 도중에 누른다.
            if event.stage == "apply" && event.item_index == 1 {
                set(&control);
                if undo {
                    control.stop_after_current.store(false, Ordering::Relaxed);
                }
            }
        };
        let options = UpdateExecuteOptions::default();
        execute_update_plan_with_runtime(&pc.paths, &plan.plan_id, &options, control.clone(), &runtime, Some(&on_progress))
            .await
            .unwrap()
    };
    let not_run = |summary: &UpdateRunSummary| {
        summary.not_run.iter().map(|i| (i.app_name.clone(), i.reason)).collect::<Vec<_>>()
    };

    let stopped = run(|c| c.stop_after_current.store(true, Ordering::Relaxed), false).await;
    assert_eq!((stopped.total, stopped.failed, stopped.results.len()), (3, 1, 1));
    assert_eq!(
        not_run(&stopped),
        [("Second".to_string(), NotRunReason::Stopped), ("Third".to_string(), NotRunReason::Stopped)]
    );
    // 실행하지 않은 항목은 기록에 남기지 않는다.
    let history = fs::read_to_string(pc.paths.history_path()).unwrap();
    assert!(history.contains("First") && !history.contains("Second"));

    let resumed = run(|c| c.stop_after_current.store(true, Ordering::Relaxed), true).await;
    assert_eq!((resumed.results.len(), resumed.not_run.len()), (3, 0));

    let cancelled = run(|c| c.cancel.store(true, Ordering::Relaxed), false).await;
    assert_eq!(cancelled.results.len(), 1);
    assert_eq!(not_run(&cancelled)[0].1, NotRunReason::Cancelled);
}

#[tokio::test]
async fn stops_only_when_the_failure_was_the_network_and_the_pc_is_offline() {
    let pc = Pc::new();
    // 0x8A150008: 설치 파일을 받지 못함
    for (code, lost, expected) in [(-1978335224, true, 1), (-1978335224, false, 3), (FAILED, true, 3)] {
        let apps = vec![pc.install("First"), pc.install("Second"), pc.install("Third")];
        let runtime = UpdateRuntime { mock_internet_lost: Some(lost), ..pc.runtime(&format!("exit /b {code}")) };
        let plan = pc.plan(apps, &runtime).await;
        let summary = pc.run(&plan, &UpdateExecuteOptions::default(), &runtime).await;
        assert_eq!(summary.results.len(), expected, "{code} {lost}");
        assert_eq!(summary.not_run.len(), 3 - expected);
        assert!(summary.not_run.iter().all(|i| i.reason == NotRunReason::NetworkLost));
    }
}

fn facts(scope_support: ScopeSupport) -> InstallerFacts {
    InstallerFacts { elevation: None, scope_support, packaged_service: false }
}

#[tokio::test]
async fn names_the_scope_only_when_both_are_installed_and_blocks_what_cannot_keep_it() {
    let pc = Pc::new();
    let ran = pc.path("ran.txt");
    let runtime = pc.runtime(&format!("echo %*>>\"{}\"\r\nexit /b {FAILED}", ran.display()));
    let commands = || fs::read_to_string(&ran).unwrap_or_default();

    let single = pc.install_in("User", "Single", Some(facts(ScopeSupport::Listed)));
    let only_machine = pc.install_in("User", "Moved", Some(facts(ScopeSupport::OtherOnly)));
    let plan = pc.plan(vec![single, only_machine], &runtime).await;
    assert_eq!(plan.items.iter().find(|i| i.app_name == "Moved").unwrap().block_code, Some(BlockCode::ScopeUnsupported));
    let summary = pc.run(&plan, &UpdateExecuteOptions::default(), &runtime).await;
    let moved = summary.results.iter().find(|r| r.app_name == "Moved").unwrap();
    assert_eq!(moved.block_code, Some(BlockCode::ScopeUnsupported));
    // winget이 스스로 범위를 유지하므로 하나만 있으면 지정하지 않는다.
    assert!(commands().contains("Acme.Single") && !commands().contains("--scope") && !commands().contains("Acme.Moved"));

    for (support, blocked) in [(ScopeSupport::Listed, None), (ScopeSupport::Unlisted, Some(BlockCode::ScopeAmbiguous))] {
        let _ = fs::remove_file(&ran);
        let machine = pc.install_in("Machine", "Twin", Some(facts(support)));
        let user = pc.install_in("User", "Twin", Some(facts(support)));
        fs::write(pc.path("arp").join("Twin"), "1.0.0").unwrap();
        assert_ne!(machine.id, user.id);
        let id = user.id.clone();
        pc.save(vec![machine, user]);
        let plan = prepare_update_plan_with_client(&pc.paths, &[id], &HashMap::new(), None, Some(&runtime)).await.unwrap();
        assert!(plan.items[0].both_scopes && plan.items[0].install_scope == InstallScope::User);
        assert_eq!(plan.items[0].block_code, blocked);
        let result = pc.run(&plan, &UpdateExecuteOptions::default(), &runtime).await.results.remove(0);
        assert_eq!(result.block_code, blocked, "{}", result.reason);
        assert_eq!(commands().contains("--scope user"), blocked.is_none(), "{}", commands());
    }
}

#[tokio::test]
async fn refuses_what_the_running_account_cannot_install_even_if_the_plan_was_made_elsewhere() {
    let pc = Pc::new();
    let ran = pc.path("ran.txt");
    let runtime = |admin: bool, other: bool| UpdateRuntime {
        mock_running_as_admin: Some(admin),
        mock_other_account: Some(other),
        ..pc.runtime(&format!("echo ran>>\"{}\"\r\nexit /b {FAILED}", ran.display()))
    };
    let prohibited = InstallerFacts { elevation: Some(ElevationRequirement::ElevationProhibited), ..facts(ScopeSupport::Listed) };
    let service = InstallerFacts { packaged_service: true, ..facts(ScopeSupport::Listed) };
    let cases = [
        ("Prohibited", "User", prohibited, (true, false), Some(BlockCode::AdminContextProhibited)),
        ("Prohibited", "User", prohibited, (false, false), None),
        ("Service", "User", service, (false, false), Some(BlockCode::AdminRequired)),
        ("Service", "User", service, (true, false), None),
        ("Mine", "User", facts(ScopeSupport::Listed), (true, true), Some(BlockCode::OtherAccount)),
        ("Shared", "Machine", facts(ScopeSupport::Listed), (true, true), None),
    ];
    for (name, scope, info, (admin, other), expected) in cases {
        let _ = fs::remove_file(&ran);
        let app = pc.install_in(scope, name, Some(info));
        let plan = pc.plan(vec![app.clone()], &runtime(admin, other)).await;
        assert_eq!(plan.items[0].block_code, expected, "{name} {admin} {other}");
        // 막히지 않는 창에서 만든 계획을 막히는 창에서 실행한다.
        let elsewhere = pc.plan(vec![app], &runtime(name != "Prohibited", false)).await;
        assert_eq!(elsewhere.items[0].block_code, None);
        let result = pc.run(&elsewhere, &UpdateExecuteOptions::default(), &runtime(admin, other)).await.results.remove(0);
        assert_eq!(result.block_code, expected, "{name}: {}", result.reason);
        assert_eq!(ran.exists(), expected.is_none(), "{name}");
    }
}

#[tokio::test]
async fn tells_a_declined_prompt_from_missing_rights() {
    let pc = Pc::new();
    let cases = [
        (0x8007_04C7_u32, "", HistoryOutcome::UserCancelled, BlockCode::ElevationDeclined),
        (0x8A15_0006, "1223", HistoryOutcome::UserCancelled, BlockCode::ElevationDeclined),
        (0x8A15_0006, "1925", HistoryOutcome::Failed, BlockCode::ElevationMissing),
        (0x8A15_0019, "", HistoryOutcome::Failed, BlockCode::ElevationMissing),
        (0x8A15_010C, "", HistoryOutcome::UserCancelled, BlockCode::UserCancelled),
    ];
    for (code, installer, outcome, block) in cases {
        let line = if installer.is_empty() { String::new() } else { format!("echo Installer failed with exit code: {installer}\r\n") };
        let runtime = pc.runtime(&format!("{line}exit /b {}", code as i32));
        let result = pc.run_one(pc.install("Asks"), &runtime).await;
        assert_eq!((result.outcome, result.block_code), (outcome, Some(block)), "{code:08X} {installer}");
    }
}

#[tokio::test]
async fn reports_a_second_copy_or_a_move_to_the_other_scope() {
    let pc = Pc::new();
    let (own, second) = (pc.path("arp").join("한글 도구"), pc.path("arp").join("user#한글 도구"));
    for (delete, kind) in [(false, ScopeChangeKind::Added), (true, ScopeChangeKind::Moved)] {
        let _ = fs::remove_file(&second);
        let app = pc.install_in("Machine", "한글 도구", Some(facts(ScopeSupport::Listed)));
        // 배치 파일의 문자 집합에 기대지 않도록 이름은 와일드카드로 옮긴다.
        let source = pc.path("새 등록").join("user#한글 도구");
        fs::create_dir_all(source.parent().unwrap()).unwrap();
        fs::write(&source, "2.0.0").unwrap();
        let del = if delete { "del /q \"%~dp0arp\\한글*\"\r\n" } else { "" };
        let runtime = pc.runtime(&format!("chcp 65001 >nul\r\n{del}copy /y \"%~dp0새 등록\\*\" \"%~dp0arp\" >nul\r\nexit /b 0"));
        let result = pc.run_one(app, &runtime).await;
        assert_eq!(own.exists(), !delete);
        let change = result.scope_change.expect("설치 범위의 변화");
        assert_eq!((change.kind, change.from, change.to), (kind, InstallScope::Machine, InstallScope::User));
    }
}
