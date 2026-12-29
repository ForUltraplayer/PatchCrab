//! @file safe_run.rs
//! @brief 기존 버전을 먼저 지우는 업데이트 · 설치 상태 재확인 · 이번 항목 뒤 멈춤 통합 시험(가짜 winget과 임시 폴더만 사용)
#![cfg(windows)]

mod common;

use patchcrab_core::model::{
    ElevationRequirement, InstallScope, InstallerFacts, InstallerFormat, ScopeSupport, UpdateRiskTier, UpgradeBehavior,
};
use patchcrab_core::update::{
    AppConsents, BlockCode, Consent, HistoryOutcome, InstallState, NotRunReason, PlanStore, RunLock, RunControl, ScopeChangeKind, StateBasis,
    UpdateExecuteOptions, UpdateProgressEvent, UpdateRunSummary, UpdateRuntime, VerificationKind, execute_update_plan_with_runtime,
    prepare_update_plan_with_client,
};
use patchcrab_core::message::MessageCode;
use patchcrab_core::detect::portable_entry::{EntryDetails, PortableRecord};
use patchcrab_core::state::InventoryStore;
use patchcrab_core::update::handoff::{self, Handoff};
use patchcrab_core::update::runner::LocaleChange;
use patchcrab_core::update::verify::compute_file_sha256;
use patchcrab_core::update::services::{ServiceControl, ServiceInfo, ServiceState};
use common::{FAILED, Pc};
use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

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
        "InstallerType: exe\nElevationRequirement: elevatesSelf\nInstallers:\n- Architecture: x64\n  Scope: machine\n  UpgradeBehavior: uninstallPrevious\n",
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

/// 관리자 권한 판정에 막히지 않도록 Windows Installer 형식으로 둔다.
fn facts(scope_support: ScopeSupport) -> InstallerFacts {
    InstallerFacts { elevation: None, format: Some(InstallerFormat::WindowsInstaller), listed_scope: None, scope_support, packaged_service: false, released: None }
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

/// 이전에 확인한 결과만 믿고 실행하지 않는다.
#[tokio::test]
async fn asks_winget_again_before_running_a_plan_made_from_an_earlier_result() {
    let pc = Pc::new();
    let ran = pc.path("ran.txt");
    let runtime = pc.runtime("");
    let list = |version: &str| {
        format!("echo Sample [Acme.Sample]\r\necho Version: 1.0.0\r\necho Available Upgrades:\r\necho   winget [{version}]\r\nexit /b 0")
    };
    let once = pc.path("once.txt");
    let cases = [
        ("그대로", list("2.0.0"), true, None),
        ("한 번 실패 뒤 성공", format!("if not exist \"{0}\" (type nul >\"{0}\"\r\nexit /b -1978335231)\r\n{1}", once.display(), list("2.0.0")), true, None),
        ("그사이 바뀜", list("3.0.0"), false, Some(BlockCode::PlanDrifted)),
        ("설치본 없음", "exit /b -1978335212".into(), false, Some(BlockCode::PlanDrifted)),
        ("계속 실패", "exit /b -1978335231".into(), false, None),
    ];
    for (name, list, runs, block) in cases {
        let _ = fs::remove_file(&ran);
        let mut app = pc.install("Sample");
        let winget = app.winget.as_mut().unwrap();
        (winget.lookup_failed, winget.checked_at) = (true, Some("2026-12-26T00:00:00Z".into()));
        let body = format!("@echo off\r\nif \"%1\"==\"upgrade\" goto upgrade\r\n{list}\r\n:upgrade\r\necho %*>>\"{}\"\r\nexit /b {FAILED}\r\n", ran.display());
        fs::write(pc.path("winget.cmd"), body).unwrap();
        let result = pc.run_one(app, &runtime).await;
        assert_eq!(ran.exists(), runs, "{name}: {}", result.reason);
        assert_eq!(result.block_code, block, "{name}: {}", result.reason);
        assert!(runs || result.outcome == HistoryOutcome::Failed, "{name}");
    }
}

/// winget의 정보에는 범위가 없고 제거 목록에만 있는 프로그램
#[tokio::test]
async fn uses_the_registered_scope_when_winget_does_not_know_it() {
    let pc = Pc::new();
    let ran = pc.path("ran.txt");
    let runtime = pc.runtime(&format!("echo %*>>\"{}\"\r\nexit /b {FAILED}", ran.display()));
    let cases = [
        ("OnlyUser", "- Architecture: x64\n  Scope: user\n", Some(BlockCode::ScopeUnsupported), None),
        // 범위를 넘기지 않으면 winget의 기본 설정이 현재 사용자용을 먼저 고른다.
        ("Both", "- Architecture: x64\n  Scope: user\n- Architecture: x64\n  Scope: machine\n", None, Some("--scope machine")),
        ("Plain", "- Architecture: x64\n", None, None),
    ];
    for (name, installers, blocked, argument) in cases {
        let _ = fs::remove_file(&ran);
        let folder = pc.path(&format!("manifests-cache/manifests/a/Acme/{name}/2.0.0"));
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("1"), format!("InstallerType: nullsoft\nElevationRequirement: elevatesSelf\nInstallers:\n{installers}")).unwrap();
        let mut app = pc.install_in("Machine", name, None);
        app.winget.as_mut().unwrap().installed_scope = None;
        let plan = pc.plan(vec![app], &runtime).await;
        assert_eq!(plan.items[0].block_code, blocked, "{name}");
        pc.run(&plan, &UpdateExecuteOptions::default(), &runtime).await;
        let command = fs::read_to_string(&ran).unwrap_or_default();
        assert_eq!(command.is_empty(), blocked.is_some(), "{name}");
        assert_eq!(command.contains("--scope"), argument.is_some(), "{name}: {command}");
        assert!(argument.is_none_or(|a| command.contains(a)), "{name}: {command}");
    }
}

/// `--scope`를 넘기면 winget은 범위가 적히지 않은 설치 파일을 뺀다. 이 설치본에 맞는 파일에 범위가 없으면 넘기지 않는다.
#[tokio::test]
async fn names_the_scope_only_for_an_installer_that_fits_this_app() {
    let pc = Pc::new();
    let ran = pc.path("ran.txt");
    let runtime = pc.runtime(&format!("echo %*>>\"{}\"\r\nexit /b {FAILED}", ran.display()));
    let allow = UpdateExecuteOptions { allow_scope_change: true, ..Default::default() };
    let cases = [
        ("OtherArch", "exe", "InstallerType: nullsoft", "- Architecture: x64\n- Architecture: x86\n  Scope: machine\n", false),
        ("OtherKind", "exe", "InstallerType: nullsoft", "- Architecture: x64\n- Architecture: x64\n  InstallerType: wix\n  Scope: machine\n", false),
        ("Portable", "", "InstallerType: portable", "- Architecture: x64\n", false),
        ("Store", "", "InstallerType: msix", "- Architecture: x64\n", false),
        // winget이 범위를 모르면 현재 사용자용을 먼저 고르므로 확인을 거친다.
        ("UserFirst", "exe", "InstallerType: nullsoft", "- Architecture: x64\n- Architecture: x64\n  Scope: user\n", true),
    ];
    for (name, category, root, installers, asks) in cases {
        let folder = pc.path(&format!("manifests-cache/manifests/a/Acme/{name}/2.0.0"));
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("1"), format!("{root}\nElevationRequirement: elevatesSelf\nInstallers:\n{installers}")).unwrap();
        let mut app = pc.install_in("Machine", name, None);
        let winget = app.winget.as_mut().unwrap();
        (winget.installed_scope, winget.installed_architecture) = (None, Some("X64".into()));
        winget.installer_category = Some(category.to_string()).filter(|c| !c.is_empty());
        let plan = pc.plan(vec![app], &runtime).await;
        assert_eq!((plan.items[0].block_code, plan.items[0].scope_warning.is_some()), (None, asks), "{name}");
        for (options, runs) in [(UpdateExecuteOptions::default(), !asks), (allow.clone(), true)] {
            let _ = fs::remove_file(&ran);
            pc.run(&plan, &options, &runtime).await;
            let command = fs::read_to_string(&ran).unwrap_or_default();
            assert_eq!(!command.is_empty(), runs, "{name}");
            assert!(!command.contains("--scope"), "{name}: {command}");
        }
    }
}

/// 설치 프로그램은 PatchCrab의 관리자 권한을 물려받아 모든 사용자용으로 하나 더 설치할 수 있다.
#[tokio::test]
async fn asks_before_an_admin_window_updates_an_app_of_the_current_user() {
    let pc = Pc::new();
    let ran = pc.path("ran.txt");
    let runtime = |admin: bool| UpdateRuntime {
        mock_running_as_admin: Some(admin),
        ..pc.runtime(&format!("echo ran>>\"{}\"\r\nexit /b {FAILED}", ran.display()))
    };
    let allow = UpdateExecuteOptions { allow_scope_change: true, ..Default::default() };
    let cases = [
        ("Unsure", "User", ScopeSupport::Unlisted, true, true),
        ("Unsure", "User", ScopeSupport::Unlisted, false, false),
        ("Certain", "User", ScopeSupport::Listed, true, false),
        ("Shared", "Machine", ScopeSupport::Unlisted, true, false),
    ];
    for (name, scope, support, admin, asks) in cases {
        let app = pc.install_in(scope, name, Some(facts(support)));
        let plan = pc.plan(vec![app.clone()], &runtime(admin)).await;
        assert_eq!((plan.items[0].scope_warning.is_some(), plan.items[0].block_code), (asks, None), "{name} {admin}");
        // 일반 권한으로 만든 계획을 관리자 권한 창에서 실행해도 확인을 거친다.
        let elsewhere = pc.plan(vec![app], &runtime(false)).await;
        for (options, runs) in [(UpdateExecuteOptions::default(), !asks), (allow.clone(), true)] {
            let _ = fs::remove_file(&ran);
            let result = pc.run(&elsewhere, &options, &runtime(admin)).await.results.remove(0);
            assert_eq!(ran.exists(), runs, "{name} {admin}: {}", result.reason);
            assert_eq!(result.block_code == Some(BlockCode::ScopeDiffers), !runs, "{name} {admin}");
        }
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

/// 켜져 있는지를 시험이 바꾸는 가짜 서비스. 하나마다 폴더와 켜짐을 적는다.
struct SwitchedServices(Vec<(std::path::PathBuf, std::sync::atomic::AtomicBool)>);

impl SwitchedServices {
    fn on(&self, name: &str) -> &std::sync::atomic::AtomicBool {
        &self.0[name.strip_prefix("Service").unwrap().parse::<usize>().unwrap()].1
    }
}

impl ServiceControl for SwitchedServices {
    fn list(&self) -> Option<Vec<ServiceInfo>> {
        let info = |(index, (folder, on)): (usize, &(std::path::PathBuf, std::sync::atomic::AtomicBool))| {
            let on = on.load(Ordering::Relaxed);
            ServiceInfo {
                name: format!("Service{index}"),
                display_name: format!("Sample Service {index}"),
                image: Some(folder.join(format!("svc{index}.exe"))),
                state: if on { ServiceState::Running } else { ServiceState::Stopped },
                // 이 번호의 프로세스는 없다. 프로세스는 번호가 4의 배수이다.
                pid: if on { 999_999_999 - 4 * index as u32 } else { 0 },
                accepts_stop: true,
                auto_start: true,
            }
        };
        Some(self.0.iter().enumerate().map(info).collect())
    }

    fn has_dependents(&self, _name: &str) -> Option<bool> {
        Some(false)
    }

    fn state(&self, name: &str) -> Option<ServiceState> {
        self.list()?.into_iter().find(|s| s.name == name).map(|s| s.state)
    }

    fn stop(&self, name: &str) -> Result<(), u32> {
        self.on(name).store(false, Ordering::Relaxed);
        Ok(())
    }

    fn start(&self, name: &str) -> Result<(), u32> {
        self.on(name).store(true, Ordering::Relaxed);
        Ok(())
    }
}

/// 데스크톱은 카드에 보인 서비스만 동의한 것으로 보낸다. 계획을 만든 뒤에 켜진 서비스는 멈추지 않고, 다시 만든 계획의 카드에 나타난다.
#[tokio::test]
async fn a_service_started_after_the_plan_is_shown_by_the_next_one() {
    let pc = Pc::new();
    let ran = pc.path("ran.txt");
    let mut app = pc.install_in("Machine", "Sample", None);
    app.install_location = Some(pc.path("Sample").to_string_lossy().into());
    let service = Arc::new(SwitchedServices(vec![(pc.path("Sample"), Default::default())]));
    let runtime = UpdateRuntime {
        mock_running_as_admin: Some(true),
        mock_running_processes: None,
        services: Some(service.clone()),
        ..pc.runtime(&format!("echo ran>>\"{}\"", ran.display()))
    };
    let plan = pc.plan(vec![app.clone()], &runtime).await;
    assert_eq!((plan.items[0].block_code, plan.items[0].services.len()), (None, 0), "{:?}", plan.items[0]);

    service.on("Service0").store(true, Ordering::Relaxed);
    let result = pc.run(&plan, &UpdateExecuteOptions::default(), &runtime).await.results.remove(0);
    assert_eq!(result.block_code, Some(BlockCode::ServiceRunning), "{}", result.reason);
    assert_eq!(result.next_action_i18n.map(|next| next.code), Some(MessageCode::NextAllowStopServices));
    assert!(!ran.exists());

    assert_eq!(pc.plan(vec![app], &runtime).await.items[0].services.len(), 1);
}

/// CLI의 서비스를 멈추는 동의는 계획 전체에 하나이지만, 그 항목의 카드에 적힌 서비스에만 쓴다.
#[tokio::test]
async fn consent_covers_only_the_services_listed_for_that_app() {
    let pc = Pc::new();
    let ran = pc.path("ran.txt");
    let apps = ["Alpha", "Beta"].map(|name| {
        let mut app = pc.install_in("Machine", name, None);
        app.install_location = Some(pc.path(name).to_string_lossy().into());
        app
    });
    // 0번과 1번은 Alpha, 2번은 Beta의 서비스이다. 계획을 만들 때는 0번만 켜져 있다.
    let services = Arc::new(SwitchedServices(["Alpha", "Alpha", "Beta"].map(|name| (pc.path(name), Default::default())).into()));
    services.on("Service0").store(true, Ordering::Relaxed);
    let runtime = UpdateRuntime {
        mock_running_as_admin: Some(true),
        mock_running_processes: None,
        services: Some(services.clone()),
        ..pc.runtime(&format!("echo ran>>\"{}\"", ran.display()))
    };
    let allow = UpdateExecuteOptions { allow_stop_services: true, ..Default::default() };
    let running = || [0, 1, 2].map(|i| services.on(&format!("Service{i}")).load(Ordering::Relaxed));

    let plan = pc.plan(apps.to_vec(), &runtime).await;
    services.on("Service1").store(true, Ordering::Relaxed);
    services.on("Service2").store(true, Ordering::Relaxed);
    let blocked = pc.run(&plan, &allow, &runtime).await.results;
    for (app, unseen) in [("Alpha", "Sample Service 1"), ("Beta", "Sample Service 2")] {
        let result = blocked.iter().find(|r| r.app_name == app).unwrap();
        assert_eq!(result.block_code, Some(BlockCode::ServiceRunning), "{app}: {}", result.reason);
        assert_eq!(result.reason_i18n.as_ref().unwrap().params["services"], unseen.into(), "카드에 없던 서비스만 알린다");
        // 이미 붙인 옵션을 다시 붙이라고 하지 않는다.
        assert_eq!(result.next_action_i18n.as_ref().map(|next| next.code), Some(MessageCode::NextRecreatePlan));
    }
    assert!(!ran.exists());
    assert_eq!(running(), [true; 3], "아무 서비스도 멈추지 않는다");

    // 다시 만든 계획에는 모두 적혀 있으므로 멈췄다가 다시 켠다. 하나가 그사이 꺼져도 막지 않는다.
    let plan = pc.plan(apps.to_vec(), &runtime).await;
    services.on("Service1").store(false, Ordering::Relaxed);
    let done = pc.run(&plan, &allow, &runtime).await.results;
    assert!(done.iter().all(|r| r.block_code.is_none()), "{done:?}");
    assert!(ran.exists());
    assert_eq!(running(), [true, false, true]);
}

/// 옵션마다, 한 프로그램에 받은 확인은 같은 확인이 필요한 다른 프로그램에 쓰이지 않는다. 확인받지 못한 항목 뒤의 항목은 그대로 실행한다.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn consent_for_one_app_never_applies_to_another() {
    let serde_json::Value::Object(none) = serde_json::to_value(UpdateExecuteOptions::default()).unwrap() else { unreachable!() };
    // 함께 바뀌는 패키지의 확인은 `system_packages.rs`에서 시험한다. 이전 버전으로 바꾸는 계획에는 프로그램이 하나만 들어간다.
    let elsewhere = ["allow_system_changes", "allow_downgrade"];
    let options = none.keys().filter(|key| key.starts_with("allow_") && !elsewhere.contains(&key.as_str())).cloned();
    let mut checks: tokio::task::JoinSet<()> = options.map(|key| consent_stays_with_its_app(key, none.clone())).collect();
    while let Some(done) = checks.join_next().await {
        done.unwrap();
    }
}

async fn consent_stays_with_its_app(key: String, none: serde_json::Map<String, serde_json::Value>) {
    let with = |all: bool| {
        let given = none.keys().map(|k| (k.clone(), (k.starts_with("allow_") && all != (*k == key)).into())).collect();
        serde_json::from_value::<UpdateExecuteOptions>(serde_json::Value::Object(given)).unwrap()
    };
    let pc = Pc::new();
    let ran = pc.path("ran.txt");
    let [other, chosen] = ["Other", "Chosen"].map(|name| {
        let mut app = pc.install_in("Machine", name, None);
        app.install_location = Some(pc.path(name).to_string_lossy().into());
        fs::write(pc.path(name).join("tool.exe"), "installed").unwrap();
        app
    });
    let sha256 = compute_file_sha256(&pc.path("Other").join("tool.exe")).unwrap();
    let root = pc.path("");
    let details = move |id: &str| {
        let target = root.join(id.rsplit('\\').next().unwrap()).join("tool.exe");
        EntryDetails { portable: Some(PortableRecord { target, sha256: sha256.clone() }), language: None }
    };
    let services = Arc::new(SwitchedServices(["Other", "Chosen"].map(|name| (pc.path(name), Default::default())).into()));
    let runtime = UpdateRuntime {
        mock_running_as_admin: Some(true),
        mock_running_processes: None,
        services: Some(services.clone()),
        read_drivers: Some(Arc::new(Vec::new)),
        read_pending_files: Some(Arc::new(Vec::new)),
        read_details: Some(Arc::new(details.clone())),
        ..pc.runtime(&format!("echo %*>>\"{}\"\r\nexit /b 0", ran.display()))
    };
    if key == "allow_stop_services" {
        services.0.iter().for_each(|(_, on)| on.store(true, Ordering::Relaxed));
    }
    let mut plan = pc.plan(vec![other.clone(), chosen.clone()], &runtime).await;
    assert_eq!(plan.items.iter().map(|i| (&i.app_id, i.block_code)).collect::<Vec<_>>(), [(&other.id, None), (&chosen.id, None)]);
    plan.for_admin = true;
    let mut code = None;
    for (item, app) in plan.items.iter_mut().zip([&other, &chosen]) {
        code = Some(match key.as_str() {
            "allow_unverified" => {
                item.verification.kind = VerificationKind::None;
                BlockCode::UnverifiedAsset
            }
            "allow_owner_change" => {
                item.owner_changed = true;
                BlockCode::OwnerChanged
            }
            // 계획을 만든 뒤에 보호한 프로그램
            "allow_protected" => BlockCode::ProtectedApp,
            "allow_recent" => {
                item.is_recent = true;
                BlockCode::RecentRelease
            }
            "allow_phased" => {
                item.phased = true;
                BlockCode::RecentRelease
            }
            "allow_version_mismatch" => {
                item.asset_version_mismatch = true;
                BlockCode::AssetVersionMismatch
            }
            "allow_scope_change" => {
                item.scope_warning = Some("x".into());
                BlockCode::ScopeDiffers
            }
            "allow_stop_services" => {
                assert_eq!(item.services.len(), 1);
                BlockCode::ServiceRunning
            }
            "allow_overwrite_modified" => {
                fs::write(pc.path(&app.name).join("tool.exe"), "changed").unwrap();
                item.modified_portable = details(app.registry_arp_id.as_ref().unwrap()).modified();
                assert!(item.modified_portable.is_some());
                BlockCode::PortableModified
            }
            "allow_locale_change" => {
                item.locale_change = Some(LocaleChange { installed: "ko-KR".into(), new: "en-US".into() });
                BlockCode::LocaleDiffers
            }
            "allow_uninstall_previous" => {
                item.upgrade_behavior = Some(UpgradeBehavior::UninstallPrevious);
                BlockCode::UninstallsPrevious
            }
            "allow_driver_update" => {
                item.driver = true;
                BlockCode::DriverUpdate
            }
            new => panic!("시험에 없는 옵션: {new}"),
        });
    }
    PlanStore::new(pc.paths.plans_dir()).save(&plan).unwrap();
    if key == "allow_protected" {
        let store = InventoryStore::new(pc.paths.inventory_path());
        let mut snapshot = store.load().unwrap().unwrap();
        snapshot.apps.iter_mut().for_each(|app| app.protected = true);
        store.save(&snapshot).unwrap();
    }

    // 다른 프로그램에는 이 확인만 빼고 모두 받은 상태로, 고른 프로그램에는 이 확인만 받은 상태로 실행한다.
    let consents = AppConsents(HashMap::from([(other.id.clone(), with(true)), (chosen.id.clone(), with(false))]));
    let check = |path: &str, results: &serde_json::Value| {
        let codes = [0, 1].map(|i| results[i]["block_code"].clone());
        assert_eq!(codes[0], serde_json::to_value(code).unwrap(), "{key} {path}: {results}");
        assert_ne!(codes[1], codes[0], "{key} {path}: {results}");
        let commands = fs::read_to_string(&ran).unwrap_or_default();
        assert!(commands.contains("Acme.Chosen") && !commands.contains("Acme.Other"), "{key} {path}: {commands}");
        fs::remove_file(&ran).unwrap();
    };
    let run = |consent: Consent| execute_update_plan_with_runtime(&pc.paths, &plan.plan_id, consent, RunControl::default(), &runtime, None);
    check("일반", &serde_json::to_value(run(consents.clone().into()).await.unwrap().results).unwrap());

    let handoff = Handoff::create(&RunLock::hold(&pc.paths).unwrap(), &pc.paths, &plan, &consents).unwrap();
    let [_, request, sha256] = handoff.arguments();
    assert!(handoff::apply(Path::new(&request), &sha256, &runtime).await);
    let reply = fs::read(Path::new(&request).with_file_name("result.json")).unwrap();
    check("관리자 권한", &serde_json::from_slice::<serde_json::Value>(&reply).unwrap()["done"]["results"]);

    // CLI의 옵션은 계획 전체에 적용한다.
    run((&with(false)).into()).await.unwrap();
    let commands = fs::read_to_string(&ran).unwrap();
    assert!(commands.contains("Acme.Chosen") && commands.contains("Acme.Other"), "{key}: {commands}");
}
