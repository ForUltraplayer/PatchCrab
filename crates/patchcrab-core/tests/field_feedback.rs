//! @file field_feedback.rs
//! @brief 0.1.0을 실제로 쓰면서 나온 문제를 같은 버전 · 코드 · 로그로 되풀이한 시험(가짜 winget만 실행함)
#![cfg(windows)]

mod common;

use common::{FAILED, Pc};
use patchcrab_core::message::MessageCode;
use patchcrab_core::model::{AppConfig, AppEntry, AppStatus, RepoLink};
use patchcrab_core::state::{ConfigStore, InventoryStore};
use patchcrab_core::update::services::{ServiceControl, ServiceInfo, ServiceState};
use patchcrab_core::update::winget_watch::{Downloader, Received};
use patchcrab_core::update::{
    BlockCode, FailureCode, HistoryOutcome, HistoryStore, NotRunReason, ProgressPhase, ProgressWait, RunControl, RunningProcess,
    UpdateExecuteOptions, UpdateItemResult, UpdateProgressEvent, UpdateRunSummary, UpdateRuntime,
    execute_update_plan_with_runtime, prepare_admin_plan,
};
use std::collections::HashMap;
use std::fs;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// 등록된 버전과 winget의 새 버전을 실제 값으로 바꾼다.
fn with_versions(pc: &Pc, name: &str, id: &str, from: &str, to: &str) -> AppEntry {
    let mut app = pc.install(name);
    fs::write(pc.path("arp").join(name), from).unwrap();
    app.installed_version_raw = Some(from.into());
    app.latest_version_raw = Some(to.into());
    let winget = app.winget.as_mut().unwrap();
    winget.package_id = id.into();
    winget.installed_version = Some(from.into());
    winget.available_version = Some(to.into());
    app
}

/// winget이 로그를 쓰는 폴더. 가짜 winget은 `LOG`로 적는다.
fn logging(pc: &Pc, id: &str, body: &str) -> UpdateRuntime {
    let logs = pc.path("winget-logs");
    fs::create_dir_all(&logs).unwrap();
    let start = format!("LOG [CLI ] WinGet invoked with arguments: 'upgrade' '--id' '{id}' '--exact'");
    let body = [start.as_str(), body].join("\r\n").replace("LOG ", &format!(">>\"{}\" echo ", logs.join("WinGet-new.log").display()));
    let runtime = pc.runtime(&body);
    // 실제 winget은 로그를 남긴 뒤에 설치를 알린다. 가짜가 먼저 출력하면 로그를 찾기 전에 설치 단계로 읽힌다.
    let fake = pc.path("winget.cmd");
    fs::write(&fake, fs::read_to_string(&fake).unwrap().replace("echo Starting package install...\r\n", "")).unwrap();
    UpdateRuntime { winget_log_dir: Some(logs), ..runtime }
}

async fn run(pc: &Pc, apps: Vec<AppEntry>, runtime: &UpdateRuntime, on_event: impl Fn(&UpdateProgressEvent, &RunControl) + Send + Sync) -> (UpdateRunSummary, Vec<UpdateProgressEvent>) {
    let plan = pc.plan(apps, runtime).await;
    let (control, events) = (RunControl::default(), Mutex::new(Vec::new()));
    let on_progress = |event: UpdateProgressEvent| {
        on_event(&event, &control);
        events.lock().unwrap().push(event);
    };
    let options = UpdateExecuteOptions::default();
    let summary = execute_update_plan_with_runtime(&pc.paths, &plan.plan_id, &options, control.clone(), runtime, Some(&on_progress)).await.unwrap();
    (summary, events.into_inner().unwrap())
}

fn codes(result: &UpdateItemResult) -> (HistoryOutcome, Option<MessageCode>, Option<MessageCode>) {
    (result.outcome, result.reason_i18n.as_ref().map(|m| m.code), result.next_action_i18n.as_ref().map(|m| m.code))
}

/// Slicer는 버전마다 등록을 새로 만들고 이름도 `Slicer`에서 `3D Slicer`로 바뀌었다.
#[tokio::test]
async fn a_new_version_in_a_separate_entry_is_a_success() {
    let pc = Pc::new();
    let app = with_versions(&pc, "Slicer 5.8.1", "Slicer.Slicer", "5.8.1", "5.12.4");
    let id = app.id.clone();
    let body = "echo 5.12.4>\"%~dp0arp\\3D Slicer 5.12.4\"\r\n\
        LOG [CLI ] The entry determined to be associated with the package is '3D Slicer 5.12.4', with publisher 'Acme'\r\n\
        exit /b 0";
    let runtime = logging(&pc, "Slicer.Slicer", body);
    let result = pc.run_one(app, &runtime).await;
    assert_eq!(codes(&result), (HistoryOutcome::Succeeded, Some(MessageCode::ResultInstalledSeparately), Some(MessageCode::NextRemoveOldVersion)));
    let found = result.separate_install.clone().unwrap();
    assert_eq!((found.name.as_str(), found.identifier.as_str(), found.previous_remains), ("3D Slicer 5.12.4", r"ARP\Machine\X64\3D Slicer 5.12.4", true));
    assert_eq!(result.verified_version.as_deref().map(str::trim), Some("5.12.4"));
    // 이전 항목의 버전을 새 버전으로 바꿔 적지 않는다.
    let saved = InventoryStore::new(pc.paths.inventory_path()).load().unwrap().unwrap();
    assert_eq!(saved.apps.iter().find(|a| a.id == id).unwrap().installed_version_raw.as_deref(), Some("5.8.1"));
    assert_eq!(HistoryStore::new(pc.paths.history_path()).load().unwrap()[0].separate_install, Some(found));
}

/// Unity Hub 2.4.4(EXE)를 업데이트하면 스토어 형식인 4.0.4.65535가 따로 설치된다.
#[tokio::test]
async fn a_store_package_next_to_the_old_installer_is_a_success() {
    for removed in [false, true] {
        let pc = Pc::new();
        let app = with_versions(&pc, "Unity Hub", "UnityTechnologies.UnityHub", "2.4.4", "4.0.4.65535");
        let list = "Unity Hub [UnityTechnologies.UnityHub]\r\nVersion: 4.0.4.65535\r\n\
            Local Identifier: MSIX\\UnityTechnologies.UnityHub_4.0.4.65535_x64__abc\r\nInstaller Category: msix\r\nOrigin Source: winget\r\n";
        fs::write(pc.path("list.txt"), list).unwrap();
        let remove = if removed { "del /q \"%~dp0arp\\Unity Hub\" \"%~dp0Unity Hub\\Uninstall.exe\"" } else { "rem" };
        let runtime = pc.runtime("exit /b 0");
        let body = format!("@echo off\r\nif \"%1\"==\"list\" (type \"%~dp0list.txt\" & exit /b 0)\r\n{remove}\r\nexit /b 0\r\n");
        fs::write(pc.path("winget.cmd"), body).unwrap();
        let result = pc.run_one(app, &runtime).await;
        assert_eq!(result.outcome, HistoryOutcome::Succeeded, "{removed} {}", result.reason);
        assert_eq!(result.verified_version.as_deref(), Some("4.0.4.65535"));
        if let Some(found) = &result.separate_install {
            assert!(found.identifier.starts_with(r"MSIX\UnityTechnologies.UnityHub_"));
            assert_eq!(found.previous_remains, !removed);
        } else {
            assert!(removed, "이전 항목이 남아 있으면 따로 설치된 것으로 알려야 함");
        }
    }
}

#[tokio::test]
async fn a_short_year_confirms_the_version_and_an_unconfirmed_one_keeps_its_log() {
    let pc = Pc::new();
    let nsight = || with_versions(&pc, "NVIDIA Nsight Compute", "Nvidia.NsightCompute", "25.3.1.0", "2026.4.1");
    let result = pc.run_one(nsight(), &pc.runtime("echo 26.4.1.0>\"%~dp0arp\\NVIDIA Nsight Compute\"\r\nexit /b 0")).await;
    assert_eq!((result.outcome, result.separate_install), (HistoryOutcome::Succeeded, None), "{}", result.reason);

    // 다른 버전이 설치되었으면 확인하지 못한 것이고, 성공 코드로 끝났어도 winget의 로그를 남긴다.
    let body = "LOG [CLI ] Installer args: /s\r\necho 26.3.1.0>\"%~dp0arp\\NVIDIA Nsight Compute\"\r\nexit /b 0";
    let result = pc.run_one(nsight(), &logging(&pc, "Nvidia.NsightCompute", body)).await;
    assert_eq!((result.outcome, result.exit_code), (HistoryOutcome::NeedsVerification, Some(0)));
    let kept = result.winget_log.expect("winget 로그 사본");
    let text = fs::read_to_string(pc.paths.data_dir.join("logs").join("winget").join(&kept)).unwrap();
    assert!(text.contains("Installer args"), "{text}");
    assert_eq!(HistoryStore::new(pc.paths.history_path()).load().unwrap()[0].winget_log.as_deref(), Some(kept.as_str()));
    let log = fs::read_to_string(pc.paths.data_dir.join("logs").join("patchcrab.jsonl")).unwrap();
    assert!(log.lines().any(|l| l.contains("item_finished") && l.contains(&kept)), "{log}");
}

/// 프로그램 폴더 밖(`Common Files`)에 있는 간편 실행 서비스
struct ClickToRun(String, &'static [&'static str]);

impl ServiceControl for ClickToRun {
    fn list(&self) -> Option<Vec<ServiceInfo>> {
        let service = |name: &&str| ServiceInfo {
            name: name.to_string(),
            display_name: "Microsoft Office Click-to-Run Service".into(),
            image: Some(self.0.clone().into()),
            state: ServiceState::Running,
            pid: 999_999_999,
            accepts_stop: true,
            auto_start: true,
        };
        Some(self.1.iter().map(service).collect())
    }
    fn has_dependents(&self, _: &str) -> Option<bool> {
        Some(false)
    }
    fn state(&self, _: &str) -> Option<ServiceState> {
        Some(ServiceState::Running)
    }
    fn stop(&self, name: &str) -> Result<(), u32> {
        panic!("{name} 서비스를 멈추면 안 됨")
    }
    fn start(&self, name: &str) -> Result<(), u32> {
        panic!("{name}")
    }
}

#[tokio::test]
async fn a_service_outside_the_folder_is_named_before_and_after() {
    let pc = Pc::new();
    let exe = pc.path(r"Common\ClickToRun\OfficeClickToRun.exe").to_string_lossy().into_owned();
    let mut app = with_versions(&pc, "Microsoft 365", "Microsoft.Office", "16.0.20326.20112", "16.0.20430.20092");
    app.install_location = Some(pc.path("Microsoft 365").to_string_lossy().into());
    app.executable_path = Some(exe.clone());
    pc.save(vec![app.clone()]);
    let ids = [app.id.clone()];
    let admin = UpdateRuntime {
        mock_running_processes: None,
        mock_running_as_admin: Some(true),
        services: Some(Arc::new(ClickToRun(exe, &["ClickToRunSvc"]))),
        ..pc.runtime("exit /b 0")
    };
    let normal = UpdateRuntime { mock_running_as_admin: Some(false), ..admin.clone() };

    // 일반 권한에서는 이 서비스가 보이지 않지만, 관리자 권한으로 이어서 할 계획에는 미리 나온다.
    let plan = prepare_admin_plan(&pc.paths, &ids, &HashMap::new(), None, Some(&normal)).await.unwrap();
    let [process] = plan.items[0].running.as_slice() else { panic!("{:?}", plan.items[0].running) };
    assert_eq!((process.name.as_str(), process.is_service, process.service_auto_start), ("OfficeClickToRun.exe", true, true));
    assert_eq!(process.service_name.as_deref(), Some("ClickToRunSvc"));

    let result = pc.run_one(app, &admin).await;
    assert_eq!(codes(&result), (HistoryOutcome::Failed, Some(MessageCode::ResultServiceProcessRunning), Some(MessageCode::NextStopService)));
    assert_eq!(result.block_code, Some(BlockCode::RunningProcess));
    assert_eq!(result.blocking_processes[0].service_name.as_deref(), Some("ClickToRunSvc"));
}

/// 프로그램 폴더 안의 한 프로세스가 서비스 둘을 실행해도, 멈출 수 있는 서비스를 닫을 수 없는 프로세스로 보지 않는다.
#[tokio::test]
async fn services_sharing_a_process_are_stopped_not_blocked() {
    let pc = Pc::new();
    let mut app = pc.install("Shared");
    app.install_location = Some(pc.path("Shared").to_string_lossy().into());
    let exe = pc.path(r"Shared\svc.exe").to_string_lossy().into_owned();
    let runtime = UpdateRuntime {
        mock_running_processes: None,
        mock_running_as_admin: Some(true),
        services: Some(Arc::new(ClickToRun(exe, &["First", "Second"]))),
        ..pc.runtime("exit /b 0")
    };
    let plan = pc.plan(vec![app], &runtime).await;
    assert_eq!(plan.items[0].running, []);
    assert_eq!(plan.items[0].services.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["First", "Second"]);
}

#[tokio::test]
async fn a_process_that_chrome_starts_again_names_chrome() {
    let pc = Pc::new();
    let app = with_versions(&pc, "ChatGPT", "OpenAI.ChatGPT", "1.0", "2.0");
    let path = r"C:\ChatGPT\extension-host.exe";
    // 1601년부터 100나노초 단위로 센 지금 시각
    let started = chrono::Utc::now().timestamp_micros() * 10 + 116_444_736_000_000_000;
    let host = RunningProcess {
        pid: 5000,
        started_at: Some(started.to_string()),
        name: "extension-host.exe".into(),
        path: path.into(),
        parent_pid: Some(4000),
        parent_name: Some("chrome.exe".into()),
        ..Default::default()
    };
    let runtime = UpdateRuntime { mock_running: Some(vec![host]), ..pc.runtime("exit /b 0") };
    // 닫은 적이 없으면 보통의 실행 중 안내이고, 누가 실행했는지는 값으로만 알린다.
    let first = pc.run_one(app.clone(), &runtime).await;
    assert_eq!(codes(&first), (HistoryOutcome::Failed, Some(MessageCode::ResultAppRunning), Some(MessageCode::NextCloseApp)));
    assert_eq!((first.blocking_processes[0].parent_name.as_deref(), first.blocking_processes[0].respawned), (Some("chrome.exe"), false));

    let closed = serde_json::json!([{ "app_id": app.id, "path": path, "closed_at": chrono::Utc::now() }]);
    fs::write(pc.paths.cache_dir.join("closed-processes.json"), closed.to_string()).unwrap();
    let plan = pc.plan(vec![app.clone()], &runtime).await;
    assert!(plan.items[0].running[0].respawned);
    let again = pc.run_one(app, &runtime).await;
    assert_eq!(codes(&again), (HistoryOutcome::Failed, Some(MessageCode::ResultProcessReopened), Some(MessageCode::NextCloseParent)));
    assert!(again.reason.contains("chrome.exe") && again.blocking_processes[0].respawned);
}

const DOWNLOADING: &str = "LOG [CLI ] Generated temp download path: C:\\none\\setup.exe\r\n\
    LOG [CORE] DeliveryOptimization downloading from url: https://example.invalid/setup.exe\r\n";
const WAIT: &str = "ping -n 3 127.0.0.1 >nul\r\n";

#[tokio::test]
async fn reports_the_phases_bytes_and_a_slow_download() {
    let pc = Pc::new();
    // 실제 설치 권한이 필요한 프로그램이어도 받는 동안에는 권한 확인을 기다린다고 하지 않는다.
    let app = with_versions(&pc, "Sample", "Acme.Sample", "1.0", "2.0.0");
    let body = format!(
        "{DOWNLOADING}{WAIT}LOG [CORE] Download completed.\r\nLOG [CLI ] Installer hash verified\r\nLOG [CLI ] Starting: 'setup.exe' with arguments '/S'\r\n{WAIT}echo 2.0.0>\"%~dp0arp\\Sample\"\r\nexit /b 0"
    );
    let asked = Arc::new(AtomicU64::new(0));
    let runtime = UpdateRuntime {
        // 514.7MB 가운데 114.2MB에서 멈춘 다운로드
        read_transfer: Some(Arc::new(move |_| {
            let grown = asked.fetch_add(1, Ordering::Relaxed).min(3);
            Some(Received { bytes: 85_000_000 + grown * 9_733_333, total: Some(514_700_000) })
        })),
        slow_after: Some(Duration::from_millis(500)),
        ..logging(&pc, "Acme.Sample", &body)
    };
    let (summary, events) = run(&pc, vec![app], &runtime, |_, _| {}).await;
    assert_eq!(summary.succeeded, 1, "{:?}", summary.results);

    let mut phases: Vec<_> = events.iter().map(|e| e.phase).collect();
    phases.dedup();
    assert_eq!(phases, [ProgressPhase::Preparing, ProgressPhase::Downloading, ProgressPhase::Installing, ProgressPhase::Finishing]);
    for event in &events {
        assert_eq!(event.cancellable, matches!(event.stage.as_str(), "preflight" | "download"), "{}", event.stage);
        assert_eq!(event.waiting_for, (event.stage == "apply").then_some(ProgressWait::AdminApproval), "{}", event.stage);
        assert!(event.elevation_needed);
        assert!(event.run_downloaded_bytes <= event.run_total_bytes);
    }
    let downloading: Vec<_> = events.iter().filter(|e| e.stage == "download").collect();
    assert_eq!(downloading[0].downloader, Some(Downloader::DeliveryOptimization));
    assert!(!downloading[0].download_slow && downloading[0].downloader_hint.is_none());
    let bytes: Vec<_> = downloading.iter().map(|e| e.downloaded_bytes).collect();
    assert!(bytes.is_sorted() && bytes.first() < bytes.last(), "{bytes:?}");
    let slow = downloading.last().unwrap();
    assert_eq!((slow.download_slow, slow.downloader_hint, slow.total_bytes), (true, Some(Downloader::Wininet), Some(514_700_000)));
    assert_eq!((slow.run_total_bytes, slow.run_total_incomplete), (514_700_000, false));
    assert_eq!(slow.message_i18n.code, MessageCode::ProgressWingetDownloadSlow);
    // 크기를 알기 전에는 전체 크기가 다 더해지지 않은 것을 알린다.
    assert!(events[0].run_total_incomplete);
    let json = serde_json::to_value(slow).unwrap();
    assert_eq!((&json["phase"], &json["downloader_hint"], &json["download_slow"]), (&"downloading".into(), &"wininet".into(), &true.into()));
}

#[tokio::test]
async fn a_winget_download_can_be_cancelled_but_an_install_cannot() {
    let pc = Pc::new();
    let apps = || vec![with_versions(&pc, "First", "Acme.First", "1.0", "2.0.0"), with_versions(&pc, "Second", "Acme.Second", "1.0", "2.0.0")];
    let finish = "echo 2.0.0>\"%~dp0arp\\First\"\r\necho done>\"%~dp0installed\"\r\nexit /b 0";
    let cancel_at = |stage: &'static str| {
        move |event: &UpdateProgressEvent, control: &RunControl| {
            if event.stage == stage {
                control.cancel.store(true, Ordering::Relaxed);
            }
        }
    };

    let body = format!("{DOWNLOADING}ping -n 20 127.0.0.1 >nul\r\n{finish}");
    let started = Instant::now();
    let (summary, _) = run(&pc, apps(), &logging(&pc, "Acme.First", &body), cancel_at("download")).await;
    assert!(started.elapsed() < Duration::from_secs(15), "{:?}", started.elapsed());
    let result = &summary.results[0];
    assert_eq!((codes(result).0, codes(result).1, result.block_code), (HistoryOutcome::UserCancelled, Some(MessageCode::ResultDownloadCancelled), Some(BlockCode::UserCancelled)));
    assert_eq!((result.exit_code, summary.user_cancelled, summary.failed), (None, 1, 0));
    assert_eq!(summary.not_run.iter().map(|n| n.reason).collect::<Vec<_>>(), [NotRunReason::Cancelled]);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!pc.path("installed").exists());

    // 설치가 시작된 뒤에 취소하면 이 항목은 끝까지 하고 다음 항목부터 하지 않는다.
    fs::remove_file(pc.path("winget-logs").join("WinGet-new.log")).unwrap();
    let body = format!("{DOWNLOADING}LOG [CLI ] Installer hash verified\r\n{WAIT}{finish}");
    let (summary, _) = run(&pc, apps(), &logging(&pc, "Acme.First", &body), cancel_at("apply")).await;
    assert_eq!((summary.succeeded, summary.not_run.len()), (1, 1), "{:?}", summary.results);
    assert!(pc.path("installed").exists());
}

#[tokio::test]
async fn an_antivirus_block_is_not_worth_retrying() {
    let pc = Pc::new();
    let blocked = [
        format!("exit /b {}", 0x8007_00E1_u32 as i32),
        format!("echo Installer failed with exit code: 225\r\nexit /b {FAILED}"),
    ];
    for body in blocked {
        let result = pc.run_one(pc.install("WinRust"), &pc.runtime(&body)).await;
        assert_eq!(codes(&result), (HistoryOutcome::Failed, Some(MessageCode::ResultAntivirusBlocked), Some(MessageCode::NextCheckAntivirus)), "{body}");
        assert_eq!((result.block_code, result.retry_recommended), (Some(BlockCode::AntivirusBlocked), false));
    }
    let other = pc.run_one(pc.install("WinRust"), &pc.runtime(&format!("exit /b {FAILED}"))).await;
    assert_eq!((other.outcome, other.retry_recommended), (HistoryOutcome::Failed, true));
}

/// winget이 이름만 같은 `DORON177.BatteryHub` 2.1.4를 연결했지만, 실제로는 GitHub의 v1.1.5가 최신이다.
#[tokio::test]
async fn unlinking_winget_lets_github_decide() {
    let pc = Pc::new();
    let mut app = with_versions(&pc, "BatteryHub", "DORON177.BatteryHub", "1.1.5", "2.1.4");
    let key = r"reg:arp\user\x64\{7e0b5c2a-3f4d-4c8e-9b61-2d5a8f1c4e93}_is1";
    app.registry_arp_id = Some(r"ARP\User\X64\{7E0B5C2A-3F4D-4C8E-9B61-2D5A8F1C4E93}_is1".into());
    app.canonical_key = key.into();
    let github: RepoLink = serde_json::from_value(serde_json::json!({
        "owner": "krisgfx9", "repo": "Wireless-Device-Battery-Monitor", "full_name": "krisgfx9/Wireless-Device-Battery-Monitor",
        "html_url": "https://github.com/krisgfx9/Wireless-Device-Battery-Monitor", "original_full_name": null,
        "owner_changed": false, "repo_renamed": false, "archived": false, "evidence": { "kind": "user_manual" }
    }))
    .unwrap();
    app.github = Some(github);
    app.release = serde_json::from_value(serde_json::json!({
        "tag_name": "v1.1.5", "display_version": "1.1.5", "name": null, "published_at": "2026-12-01T00:00:00Z", "age_days": 27,
        "html_url": "https://github.com/krisgfx9/Wireless-Device-Battery-Monitor/releases/tag/v1.1.5", "prerelease": false,
        "is_prerelease": false, "assets": [], "release_notes": null
    }))
    .unwrap();
    app.check_meta.checked_at = Some("2026-12-28T00:00:00Z".into());
    let id = app.id.clone();
    let config_store = ConfigStore::new(pc.paths.config_path());
    let mut config = AppConfig::default();
    config.links.insert(key.into(), "krisgfx9/Wireless-Device-Battery-Monitor".into());
    config_store.save(&config).unwrap();
    pc.save(vec![app.clone()]);

    let read = || InventoryStore::new(pc.paths.inventory_path()).load().unwrap().unwrap().apps.remove(0);
    let (_, before, after) = patchcrab_core::set_winget_id(&pc.paths, &id, None, true).await.unwrap();
    assert_eq!((before.as_deref(), after), (Some("DORON177.BatteryHub"), None));
    assert!(!read().winget_unlinked && config_store.load().unwrap().unlinked_winget.is_empty(), "미리 보기는 저장하지 않음");

    let (app_after, before, _) = patchcrab_core::set_winget_id(&pc.paths, &id, None, false).await.unwrap();
    assert_eq!(before.as_deref(), Some("DORON177.BatteryHub"));
    assert_eq!((app_after.status, app_after.winget.is_none(), app_after.winget_unlinked), (AppStatus::UpToDate, true, true), "{}", app_after.status_reason);
    assert_eq!(app_after.unlinked_winget_id.as_deref(), Some("DORON177.BatteryHub"));
    let mut config = config_store.load().unwrap();
    assert!(config.unlinked_winget.contains(key));
    assert_eq!(patchcrab_core::update::choose_update_method(&app_after).unwrap(), patchcrab_core::update::UpdateMethod::GithubInstaller);

    // 다시 검색해 winget이 또 연결해도 설정이 이긴다.
    pc.save(vec![app]);
    let snapshot = patchcrab_core::save_config_and_refresh(&pc.paths, patchcrab_core::edit_config(&pc.paths, false).unwrap()).unwrap().unwrap();
    assert_eq!((snapshot.apps[0].status, snapshot.apps[0].winget.is_none()), (AppStatus::UpToDate, true));

    config.set_winget_link(key, Some("DORON177.BatteryHub".into()));
    assert!(config.unlinked_winget.is_empty() && config.winget_ids[key] == "DORON177.BatteryHub");
}

/// CapFrameX 1.9.3은 .NET 11이 없으면 1603으로 끝난다. winget은 설치 파일의 로그를 자기 로그와 같은 폴더에 받는다.
#[tokio::test]
async fn says_which_runtime_a_failed_installer_needs() {
    let pc = Pc::new();
    let app = with_versions(&pc, "CapFrameX", "CXWorld.CapFrameX", "1.7.8.0", "1.9.3");
    let log = pc.path("winget-logs").join("CXWorld.CapFrameX.1.9.3-26-12-28-01-02-03.log");
    let body = format!(
        ">\"{}\" echo Product: CapFrameX -- CapFrameX requires the .NET 11 Desktop Runtime ^(x64^).\r\n\
         echo Installer failed with exit code: 1603\r\nexit /b {}",
        log.display(),
        common::FAILED
    );
    let result = pc.run_one(app, &logging(&pc, "CXWorld.CapFrameX", &body)).await;
    assert_eq!(codes(&result), (HistoryOutcome::Failed, Some(MessageCode::FailureNeedsComponent), Some(MessageCode::NextInstallComponent)));
    let failure = result.failure.clone().unwrap();
    assert_eq!((failure.code, failure.component.as_deref()), (FailureCode::MissingComponent, Some(".NET 11 Desktop Runtime (x64)")));
    assert_eq!((result.installer_exit_code.as_deref(), result.retry_recommended), (Some("1603"), false));
    assert_eq!(HistoryStore::new(pc.paths.history_path()).load().unwrap()[0].failure, Some(failure));
}
