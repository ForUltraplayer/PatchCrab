//! @file real_update.rs
//! @brief 실제 업데이트에서 겪은 상황을 실제 winget 패키지 정보와 가짜 winget으로 다시 만든 통합 시험
#![cfg(windows)]

mod common;

use appkeep_core::detect::portable_entry::{EntryDetails, PortableRecord};
use appkeep_core::detect::winget_manifest::read_manifest;
use appkeep_core::diagnostics::run::recover_with;
use appkeep_core::message::MessageCode;
use appkeep_core::model::{AppEntry, AppStatus};
use appkeep_core::status::evaluate_app;
use appkeep_core::update::drivers::DriverService;
use appkeep_core::update::handoff::{self, Handoff};
use appkeep_core::update::services::{ServiceControl, ServiceInfo, ServiceRestore, ServiceState};
use appkeep_core::update::sys::ShellExecOutcome;
use appkeep_core::update::runner::{LocaleChange, choose_update_method};
use appkeep_core::update::verify::compute_file_sha256;
use appkeep_core::update::{
    BlockCode, HistoryOutcome, InstallState, RunControl, RunLock, UpdateExecuteOptions, UpdatePlan, UpdateRunSummary,
    UpdateRuntime, prepare_admin_plan,
};
use common::{FAILED, Pc};
use std::collections::HashMap;
use std::fs;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

/// 실제 패키지 정보를 winget이 저장하는 위치에 두고, 그 패키지로 설치된 프로그램을 만든다.
fn real(pc: &Pc, name: &str, id: &str, (scope, category): (Option<&str>, &str), (from, to): (&str, &str)) -> AppEntry {
    let (first, path) = (id[..1].to_ascii_lowercase(), id.replace('.', "/"));
    let saved = pc.path(&format!("manifests-cache/manifests/{first}/{path}/{to}"));
    fs::create_dir_all(&saved).unwrap();
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/winget").join(format!("{id}.yaml"));
    fs::copy(source, saved.join("1")).unwrap();
    let mut app = pc.install_in(scope.unwrap_or("User"), name, None);
    let file = if scope == Some("Machine") { name.to_string() } else { format!("user#{name}") };
    fs::write(pc.path("arp").join(file), from).unwrap();
    (app.installed_version_raw, app.latest_version_raw) = (Some(from.into()), Some(to.into()));
    let winget = app.winget.as_mut().unwrap();
    winget.package_id = id.into();
    (winget.installed_version, winget.available_version) = (Some(from.into()), Some(to.into()));
    (winget.installed_scope, winget.installer_category) = (scope.map(Into::into), Some(category.into()));
    app
}

struct Watched {
    ran: PathBuf,
    runtime: UpdateRuntime,
}

/// 실행한 명령을 파일에 남기고 `then`을 이어서 실행하는 가짜 winget
fn watched(pc: &Pc, admin: bool, then: &str) -> Watched {
    let ran = pc.path("ran.txt");
    let _ = fs::remove_file(&ran);
    let runtime = UpdateRuntime {
        mock_running_as_admin: Some(admin),
        read_drivers: Some(Arc::new(Vec::new)),
        read_pending_files: Some(Arc::new(Vec::new)),
        ..pc.runtime(&format!("echo %*>>\"{}\"\r\n{then}", ran.display()))
    };
    Watched { ran, runtime }
}

impl Watched {
    fn commands(&self) -> String {
        fs::read_to_string(&self.ran).unwrap_or_default()
    }
}

fn parsec(pc: &Pc) -> AppEntry {
    real(pc, "Parsec Virtual USB Adapter Driver", "Parsec.ParsecVUD", (Some("Machine"), "exe"), ("0.2.8.0", "0.3.10.0"))
}

/// 일반 권한으로 실행한 설치 파일이 이전 버전만 지우고 종료 코드 5로 끝나 드라이버가 없어졌다.
#[tokio::test]
async fn parsec_driver_is_not_started_without_admin_rights() {
    let pc = Pc::new();
    let arp = pc.path("arp").join("Parsec Virtual USB Adapter Driver");
    let removed = format!("del \"{}\"\r\necho Installer failed with exit code: 5\r\nexit /b {FAILED}", arp.display());
    let app = parsec(&pc);
    let normal = watched(&pc, false, &removed);
    let plan = pc.plan(vec![app.clone()], &normal.runtime).await;
    assert_eq!(plan.items[0].block_code, Some(BlockCode::AdminRequired));
    let everything = UpdateExecuteOptions { allow_driver_update: true, allow_unverified: true, allow_scope_change: true, ..Default::default() };
    let result = pc.run(&plan, &everything, &normal.runtime).await.results.remove(0);
    assert_eq!(result.block_code, Some(BlockCode::AdminRequired), "{}", result.reason);
    assert!(normal.commands().is_empty() && arp.exists());

    // 관리자 권한이어도 드라이버가 없어질 수 있다는 확인을 거친다.
    let admin = watched(&pc, true, &removed);
    let plan = pc.plan(vec![app], &admin.runtime).await;
    assert_eq!((plan.items[0].block_code, plan.items[0].driver), (None, true));
    let result = pc.run(&plan, &UpdateExecuteOptions::default(), &admin.runtime).await.results.remove(0);
    assert_eq!(result.block_code, Some(BlockCode::DriverUpdate));
    assert!(admin.commands().is_empty());
    let options = UpdateExecuteOptions { allow_driver_update: true, ..Default::default() };
    let result = pc.run(&plan, &options, &admin.runtime).await.results.remove(0);
    assert_eq!((result.outcome, result.install_state), (HistoryOutcome::Failed, Some(InstallState::Removed)));
}

/// 패키지 정보에 관리자 권한이 필요하다고 적혀 있는데도 실행되어 0x80073D28로 실패했다.
#[tokio::test]
async fn wsl_waits_for_admin_rights() {
    let pc = Pc::new();
    let app = real(&pc, "Windows Subsystem for Linux", "Microsoft.WSL", (None, "msix"), ("2.7.14.0", "3.0.5"));
    let normal = watched(&pc, false, "exit /b -2147009240");
    let plan = pc.plan(vec![app.clone()], &normal.runtime).await;
    assert_eq!(plan.items[0].block_code, Some(BlockCode::AdminRequired));
    let mut summary = pc.run(&plan, &UpdateExecuteOptions::default(), &normal.runtime).await;
    assert_eq!(summary.results.remove(0).block_code, Some(BlockCode::AdminRequired));
    let command = format!("appkeep update {}", app.id);
    assert_eq!((plan.admin_command.as_ref(), summary.admin_command.as_ref()), (Some(&command), Some(&command)));
    assert!(normal.commands().is_empty());
    let admin = watched(&pc, true, "exit /b 0");
    assert_eq!(pc.plan(vec![app], &admin.runtime).await.items[0].block_code, None);
}

/// 권한 표기가 없는 Windows Installer 형식과, 스스로 권한을 요청한다고 적힌 설치 파일은 일반 권한에서 정상으로 끝났다.
#[tokio::test]
async fn installers_that_ask_for_rights_themselves_still_run() {
    let pc = Pc::new();
    let cases = [
        ("Tailscale", "Tailscale.Tailscale", "msi", "1.104.0", "1.106.6"),
        ("HWiNFO", "REALiX.HWiNFO", "exe", "8.60", "8.70"),
        ("Git", "Git.Git", "exe", "2.55.0", "2.56.1.2"),
    ];
    for (name, id, category, from, to) in cases {
        let app = real(&pc, name, id, (Some("Machine"), category), (from, to));
        let normal = watched(&pc, false, &format!("echo {to}>\"{}\"\r\nexit /b 0", pc.path("arp").join(name).display()));
        let plan = pc.plan(vec![app], &normal.runtime).await;
        assert_eq!(plan.items[0].block_code, None, "{name}");
        let result = pc.run(&plan, &UpdateExecuteOptions::default(), &normal.runtime).await.results.remove(0);
        assert_eq!(result.outcome, HistoryOutcome::Succeeded, "{name}: {}", result.reason);
        assert!(normal.commands().contains(id), "{name}");
    }
}

/// 이름에 드라이버라고 적혀 있지 않아도 같은 이름의 드라이버 서비스를 등록했으면 확인을 거친다.
#[tokio::test]
async fn a_program_with_its_own_kernel_driver_counts_as_a_driver() {
    let pc = Pc::new();
    let service = |name: &str| DriverService { name: name.into(), delete_pending: false };
    let app = real(&pc, "PawnIO", "namazso.PawnIO", (Some("Machine"), "exe"), ("2.1.0.0", "2.2.0"));
    for (services, driver) in [(vec![service("disk"), service("PawnIO")], true), (vec![service("disk")], false)] {
        let runtime = UpdateRuntime {
            read_drivers: Some(Arc::new(move || services.clone())),
            ..watched(&pc, false, "exit /b 0").runtime
        };
        assert_eq!(pc.plan(vec![app.clone()], &runtime).await.items[0].driver, driver);
    }
}

/// 관리자 권한 프로세스를 띄우지 않고, 넘긴 인자로 같은 일을 하는 함수를 부른다.
fn hand_over(
    pc: &Pc,
    plan: &UpdatePlan,
    options: &UpdateExecuteOptions,
    elevated: &UpdateRuntime,
    before: impl FnOnce(&Path),
) -> (appkeep_core::Result<UpdateRunSummary>, Vec<String>) {
    let lock = RunLock::hold(&pc.paths).unwrap();
    let handoff = Handoff::create(&lock, &pc.paths, plan, options).unwrap();
    let [flag, request, sha256] = handoff.arguments();
    assert_eq!(flag, handoff::APPLY_ARGUMENT);
    drop(lock);
    before(Path::new(&request));
    let stages = Mutex::new(Vec::new());
    let result = tokio::task::block_in_place(|| {
        handoff.run(&RunControl::default(), &|event| stages.lock().unwrap().push(event.stage), |parameters, relay| {
            assert!(parameters.contains(&request) && parameters.contains(&sha256));
            relay();
            tokio::runtime::Handle::current().block_on(handoff::apply(Path::new(&request), &sha256, elevated));
            ShellExecOutcome::Exited(0)
        })
    });
    (result, stages.into_inner().unwrap())
}

#[tokio::test(flavor = "multi_thread")]
async fn runs_only_the_confirmed_plan_with_admin_rights() {
    let pc = Pc::new();
    let app = parsec(&pc);
    let arp = pc.path("arp").join("Parsec Virtual USB Adapter Driver");
    let done = format!("echo 0.3.10.0>\"{}\"\r\nexit /b 0", arp.display());
    let normal = watched(&pc, false, &done);
    pc.save(vec![app.clone()]);
    let plan = prepare_admin_plan(&pc.paths, std::slice::from_ref(&app.id), &HashMap::new(), Some(&normal.runtime)).await.unwrap();
    assert!(plan.for_admin && plan.items[0].block_code.is_none());
    let options = UpdateExecuteOptions { allow_driver_update: true, ..Default::default() };
    // 이 계획을 일반 권한에서 실행하면 막힌다.
    let refused = pc.run(&plan, &options, &normal.runtime).await.results.remove(0);
    assert_eq!(refused.block_code, Some(BlockCode::AdminRequired));

    let admin = watched(&pc, true, &done);
    let inventory = pc.paths.inventory_path();
    let saved = fs::read(&inventory).unwrap();
    // 확인한 뒤에 요청이나 목록이 바뀌면 실행하지 않는다.
    let edit = |path: &Path| fs::write(path, fs::read_to_string(path).unwrap().replace("Parsec.ParsecVUD", "Other.Package")).unwrap();
    let (result, _) = hand_over(&pc, &plan, &options, &admin.runtime, edit);
    assert!(result.unwrap_err().to_string().contains("바뀌어"));
    let (result, _) = hand_over(&pc, &plan, &options, &admin.runtime, |_| edit(&inventory));
    assert!(result.unwrap_err().to_string().contains("바뀌어"));
    fs::write(&inventory, &saved).unwrap();
    // 다른 창이 먼저 실행을 시작했으면 겹쳐서 실행하지 않는다.
    let mut other = None;
    let (result, _) = hand_over(&pc, &plan, &options, &admin.runtime, |_| other = Some(RunLock::hold(&pc.paths).unwrap()));
    assert!(result.is_err());
    drop(other);
    assert!(admin.commands().is_empty());

    let (result, stages) = hand_over(&pc, &plan, &options, &admin.runtime, |_| {});
    let summary = result.unwrap();
    assert_eq!((summary.succeeded, summary.total), (1, 1), "{:?}", summary.results);
    assert!(stages.iter().any(|s| s == "apply"), "{stages:?}");
    assert!(admin.commands().contains("--id Parsec.ParsecVUD"));
    assert!(fs::read_dir(pc.paths.cache_dir.join("handoff")).unwrap().next().is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn passes_the_stop_request_on_and_explains_a_missing_result() {
    let pc = Pc::new();
    let app = parsec(&pc);
    let admin = watched(&pc, true, "exit /b 0");
    pc.save(vec![app.clone()]);
    let plan = prepare_admin_plan(&pc.paths, &[app.id], &HashMap::new(), Some(&admin.runtime)).await.unwrap();
    let lock = RunLock::hold(&pc.paths).unwrap();
    let create = || Handoff::create(&lock, &pc.paths, &plan, &UpdateExecuteOptions::default()).unwrap();
    let control = RunControl::default();
    let handoff = create();
    let folder = Path::new(&handoff.arguments()[1]).parent().unwrap().to_path_buf();
    let result = handoff.run(&control, &|_| {}, |_, relay| {
        relay();
        assert!(!folder.join("stop").exists());
        control.stop_after_current.store(true, Ordering::Relaxed);
        relay();
        assert!(folder.join("stop").exists());
        control.stop_after_current.store(false, Ordering::Relaxed);
        relay();
        assert!(!folder.join("stop").exists());
        ShellExecOutcome::Exited(-1)
    });
    assert!(result.unwrap_err().to_string().contains("결과를 남기지 않고"));
    let result = create().run(&control, &|_| {}, |_, _| ShellExecOutcome::UserCancelled);
    assert!(result.unwrap_err().to_string().contains("거절해"));
}

/// 임시 폴더에 복사한 `ping.exe`를 서비스의 프로세스로 삼는 가짜 서비스. 실행 중이면 `flag` 파일이 있다.
struct FakeService {
    exe: PathBuf,
    flag: PathBuf,
    process: Mutex<Option<Child>>,
}

impl FakeService {
    fn new(folder: &Path) -> Arc<Self> {
        fs::create_dir_all(folder).unwrap();
        let exe = folder.join("sample-svc.exe");
        fs::copy(r"C:\Windows\System32\ping.exe", &exe).unwrap();
        let service = Arc::new(Self { exe, flag: folder.join("running.flag"), process: Mutex::new(None) });
        service.start("SampleService").unwrap();
        service
    }
}

impl ServiceControl for FakeService {
    fn list(&self) -> Option<Vec<ServiceInfo>> {
        let pid = self.process.lock().unwrap().as_ref().map(Child::id);
        Some(vec![ServiceInfo {
            name: "SampleService".into(),
            display_name: "Sample Service".into(),
            image: Some(self.exe.clone()),
            state: if pid.is_some() { ServiceState::Running } else { ServiceState::Stopped },
            pid: pid.unwrap_or(0),
            accepts_stop: true,
        }])
    }

    fn has_dependents(&self, _name: &str) -> Option<bool> {
        Some(false)
    }

    fn state(&self, _name: &str) -> Option<ServiceState> {
        self.list().map(|all| all[0].state)
    }

    fn stop(&self, _name: &str) -> Result<(), u32> {
        if let Some(mut child) = self.process.lock().unwrap().take() {
            child.kill().and_then(|()| child.wait()).unwrap();
        }
        let _ = fs::remove_file(&self.flag);
        Ok(())
    }

    fn start(&self, _name: &str) -> Result<(), u32> {
        let mut command = Command::new(&self.exe);
        let child = command.args(["-n", "300", "127.0.0.1"]).stdout(Stdio::null()).creation_flags(0x0800_0000).spawn();
        *self.process.lock().unwrap() = Some(child.map_err(|_| 2u32)?);
        fs::write(&self.flag, "").unwrap();
        Ok(())
    }
}

impl Drop for FakeService {
    fn drop(&mut self) {
        let _ = self.stop("");
    }
}

/// Claude, ChatGPT, GameInput은 창이 없는 서비스만 실행 중이어서 닫을 방법이 없었고, 관리자 권한에서도 멈춘 채였다.
#[tokio::test]
async fn a_running_service_is_stopped_for_the_update_and_started_again() {
    let pc = Pc::new();
    let folder = pc.path("Microsoft GameInput");
    let service = FakeService::new(&folder);
    let mut app = real(&pc, "Microsoft GameInput", "Microsoft.GameInput", (Some("Machine"), "msi"), ("3.4.0.0", "4.1.327"));
    app.install_location = Some(folder.to_string_lossy().into());
    let with_service = |admin: bool, then: &str| {
        let busy = format!("if exist \"{}\" exit /b {FAILED}\r\n{then}", service.flag.display());
        let watched = watched(&pc, admin, &busy);
        let runtime = UpdateRuntime { mock_running_processes: None, services: Some(service.clone()), ..watched.runtime };
        Watched { ran: watched.ran, runtime }
    };

    // Windows Installer는 스스로 권한을 요청하고 서비스를 멈추므로 일반 권한에서도 막지 않는다(Tailscale도 그렇게 끝났다).
    let normal = with_service(false, "exit /b 0");
    let plan = pc.plan(vec![app.clone()], &normal.runtime).await;
    let item = &plan.items[0];
    assert_eq!((item.block_code, item.close_block, item.running_processes.len()), (None, None, 0));
    assert!(item.services.is_empty());
    // 그 밖의 형식은 AppKeep이 서비스를 멈춰야 하므로 관리자 권한으로 이어서 하게 한다.
    let mut other = real(&pc, "HWiNFO", "REALiX.HWiNFO", (Some("Machine"), "exe"), ("8.60", "8.70"));
    other.install_location = app.install_location.clone();
    let plan = pc.plan(vec![other.clone()], &normal.runtime).await;
    assert_eq!((plan.items[0].block_code, plan.items[0].close_block), (Some(BlockCode::AdminRequired), None));
    assert_eq!(plan.items[0].services[0].display_name, "Sample Service");
    assert_eq!(plan.admin_command, Some(format!("appkeep update {}", other.id)));
    let result = pc.run(&plan, &UpdateExecuteOptions::default(), &normal.runtime).await.results.remove(0);
    assert_eq!(result.block_code, Some(BlockCode::AdminRequired));
    assert!(normal.commands().is_empty() && service.flag.exists());

    let done = format!("echo 4.1.327>\"{}\"\r\nexit /b 0", pc.path("arp").join("Microsoft GameInput").display());
    let allow = UpdateExecuteOptions { allow_stop_services: true, ..Default::default() };
    for (then, outcome) in [("exit /b 1", HistoryOutcome::Failed), (done.as_str(), HistoryOutcome::Succeeded)] {
        let admin = with_service(true, then);
        let plan = pc.plan(vec![app.clone()], &admin.runtime).await;
        assert_eq!(plan.items[0].block_code, None);
        let asked = pc.run(&plan, &UpdateExecuteOptions::default(), &admin.runtime).await.results.remove(0);
        assert_eq!(asked.block_code, Some(BlockCode::ServiceRunning));
        assert!(admin.commands().is_empty() && service.flag.exists());

        // 실패해도 서비스는 다시 켜진다.
        let result = pc.run(&plan, &allow, &admin.runtime).await.results.remove(0);
        assert_eq!(result.outcome, outcome, "{}", result.reason);
        assert_eq!(result.services[0].restore, ServiceRestore::Running);
        assert!(service.flag.exists() && !admin.commands().is_empty());
    }
}

/// 서비스를 멈춘 채로 꺼졌으면 다음에 시작할 때 다시 켜고, 켜지 못하면 이름을 알린다.
#[tokio::test]
async fn starts_a_service_left_stopped_by_an_interrupted_run() {
    let pc = Pc::new();
    let service = FakeService::new(&pc.path("Sample"));
    let app = pc.install_in("Machine", "Sample", None);
    pc.save(vec![app.clone()]);
    let runtime = UpdateRuntime { services: Some(service.clone()), ..pc.runtime("exit /b 0") };
    let marker = serde_json::json!({
        "run_id": "run", "kind": "update", "started_at": "2026-12-26T00:00:00Z", "stage": "apply",
        "app": { "id": app.id, "name": app.name, "method": "winget", "from_version": "1.0.0", "to_version": "2.0.0" },
        "services": [{ "name": "SampleService", "display_name": "Sample Service", "process": "sample-svc.exe" }]
    });
    for missing in [false, true] {
        service.stop("").unwrap();
        if missing {
            fs::remove_file(&service.exe).unwrap();
        }
        fs::write(pc.paths.data_dir.join("running.json"), marker.to_string()).unwrap();
        let found = recover_with(&pc.paths, &runtime).await.unwrap();
        assert_eq!(service.flag.exists(), !missing);
        assert_eq!(found.stopped_services, if missing { vec!["SampleService".to_string()] } else { vec![] });
        assert_eq!(found.message.contains("SampleService"), missing, "{}", found.message);
    }
}

/// 패키지 정보에서 읽은 값을 확인 결과로 저장한 목록처럼 채운 뒤 상태를 판정한다.
async fn judged(pc: &Pc, mut app: AppEntry) -> AppEntry {
    let winget = app.winget.as_mut().unwrap();
    let version = winget.available_version.clone().unwrap();
    let (behavior, installer, locales) = read_manifest(winget, &version, None, Some(&pc.path("manifests-cache"))).await;
    (winget.upgrade_behavior, winget.installer, winget.installer_locales) = (Some(behavior), installer, locales);
    evaluate_app(&mut app, 3, "2026-12-26T00:00:00Z".parse().unwrap());
    app
}

/// 160.0.8193.0은 설치 파일의 번호라 26.12.154.2보다 높아 보였다. 첫 자리만 크게 다른 정상 업데이트는 숨기지 않는다.
#[tokio::test]
async fn play_games_numbering_is_not_taken_for_a_new_version() {
    let pc = Pc::new();
    let cases = [
        ("Google Play Games", "Google.PlayGames", "26.12.154.2", "160.0.8193.0", AppStatus::NeedsCheck),
        ("Google Play Games", "Google.PlayGames", "26.10.1.0", "160.0.8193.0", AppStatus::Outdated),
        ("Google Play Games", "Google.PlayGames", "159.0.1.0", "160.0.8193.0", AppStatus::Outdated),
        ("Windows Subsystem for Linux", "Microsoft.WSL", "2.7.14.0", "3.0.5", AppStatus::Outdated),
        ("yt-dlp", "yt-dlp.yt-dlp", "2026.11.20", "2026.12.12", AppStatus::Outdated),
    ];
    for (name, id, from, to, status) in cases {
        let app = judged(&pc, real(&pc, name, id, (Some("Machine"), "exe"), (from, to))).await;
        assert_eq!(app.status, status, "{name} {from}: {}", app.status_reason);
    }
}

/// 이 도구의 새 버전을 설치하면 Windows 업그레이드가 시작될 수 있다.
#[tokio::test]
async fn the_windows_upgrade_tool_is_not_updated() {
    let pc = Pc::new();
    let id = "Microsoft.WindowsInstallationAssistant";
    let app = real(&pc, "Windows 11 Installation Assistant", id, (Some("Machine"), "exe"), ("1.4.19041.5003", "1.4.19041.7779"));
    let app = judged(&pc, app).await;
    assert_eq!((app.status, app.latest_version_raw.as_ref()), (AppStatus::Untracked, None));
    assert_eq!(app.status_reason_i18n.as_ref().unwrap().code, MessageCode::WindowsUpgradeTool);
    // 예전 목록이나 CLI로 직접 고른 때도 실행하지 않는다.
    assert!(choose_update_method(&app).is_err());
}

/// 스스로 업데이트한 yt-dlp는 등록된 해시와 달라 winget이 0x8A150057로 멈췄다.
#[tokio::test]
async fn a_self_updated_portable_file_is_overwritten_only_when_confirmed() {
    let pc = Pc::new();
    let app = real(&pc, "yt-dlp", "yt-dlp.yt-dlp", (Some("User"), "portable"), ("2026.11.20", "2026.12.12"));
    let target = pc.path("yt-dlp.exe");
    fs::write(&target, "installed").unwrap();
    let record = PortableRecord { target: target.clone(), sha256: compute_file_sha256(&target).unwrap() };
    let done = format!(
        "echo %*| %SystemRoot%\\System32\\find.exe \"--force\" >nul || exit /b -1978335145\r\necho 2026.12.12>\"{}\"\r\nexit /b 0",
        pc.path("arp").join("user#yt-dlp").display()
    );
    let watched = watched(&pc, false, &done);
    let runtime = UpdateRuntime {
        read_details: Some(Arc::new(move |_| EntryDetails { portable: Some(record.clone()), language: None })),
        ..watched.runtime.clone()
    };
    let watched = Watched { runtime, ..watched };
    let force = UpdateExecuteOptions { allow_overwrite_modified: true, ..Default::default() };

    // 그대로이면 묻지 않고, 확인란을 골라도 --force를 붙이지 않는다.
    let plan = pc.plan(vec![app.clone()], &watched.runtime).await;
    assert_eq!(plan.items[0].modified_portable, None);
    pc.run(&plan, &force, &watched.runtime).await;
    assert!(!watched.commands().is_empty() && !watched.commands().contains("--force"));
    fs::remove_file(&watched.ran).unwrap();

    // 계획을 만든 뒤에 바뀐 때도 실행하기 전에 다시 묻는다.
    fs::write(&target, "updated itself").unwrap();
    let asked = pc.run(&plan, &UpdateExecuteOptions::default(), &watched.runtime).await.results.remove(0);
    assert_eq!(asked.block_code, Some(BlockCode::PortableModified), "{}", asked.reason);
    let plan = pc.plan(vec![app], &watched.runtime).await;
    assert_eq!(plan.items[0].modified_portable.as_ref().unwrap().file, "yt-dlp.exe");
    assert!(watched.commands().is_empty());
    let result = pc.run(&plan, &force, &watched.runtime).await.results.remove(0);
    assert_eq!(result.outcome, HistoryOutcome::Succeeded, "{}", result.reason);
    assert!(watched.commands().contains("--force"));
}

/// 설치된 것은 ko-KR이고 새 버전은 en-US만 있어 0x8A150010으로 실패했다.
#[tokio::test]
async fn bonjour_changes_its_language_only_when_confirmed() {
    let pc = Pc::new();
    let app = real(&pc, "Bonjour", "Apple.Bonjour", (Some("Machine"), "wix"), ("3.0.0.10", "3.1.0.1"));
    let done = format!(
        "echo %*| %SystemRoot%\\System32\\find.exe \"--locale en-US\" >nul || exit /b -1978335216\r\necho 3.1.0.1>\"{}\"\r\nexit /b 0",
        pc.path("arp").join("Bonjour").display()
    );
    let watched = watched(&pc, false, &done);
    let in_language = |language: Option<&'static str>| UpdateRuntime {
        read_details: Some(Arc::new(move |_| EntryDetails { portable: None, language: language.map(Into::into) })),
        ..watched.runtime.clone()
    };
    let korean = in_language(Some("ko-KR"));
    let plan = pc.plan(vec![app.clone()], &korean).await;
    assert_eq!(plan.items[0].locale_change, Some(LocaleChange { installed: "ko-KR".into(), new: "en-US".into() }));
    let asked = pc.run(&plan, &UpdateExecuteOptions::default(), &korean).await.results.remove(0);
    assert_eq!(asked.block_code, Some(BlockCode::LocaleDiffers));
    assert!(watched.commands().is_empty());

    // 영어로 설치되어 있으면 묻지 않는다. 언어를 읽지 못했으면 실패한 뒤에 언어가 원인일 수 있음을 알린다.
    assert_eq!(pc.plan(vec![app.clone()], &in_language(Some("en-GB"))).await.items[0].locale_change, None);
    let unread = in_language(None);
    let plan = pc.plan(vec![judged(&pc, app.clone()).await], &unread).await;
    let failed = pc.run(&plan, &UpdateExecuteOptions::default(), &unread).await.results.remove(0);
    assert!(failed.outcome == HistoryOutcome::Failed && failed.reason.contains("en-US"), "{}", failed.reason);

    let plan = pc.plan(vec![app], &korean).await;
    let allow = UpdateExecuteOptions { allow_locale_change: true, ..Default::default() };
    let result = pc.run(&plan, &allow, &korean).await.results.remove(0);
    assert_eq!(result.outcome, HistoryOutcome::Succeeded, "{}", result.reason);
}

/// PawnIO의 설치 파일은 0으로 끝났지만 새 드라이버는 다시 시작해야 적용되었다.
#[tokio::test]
async fn a_replaced_driver_asks_for_a_restart() {
    let pc = Pc::new();
    let driver = |delete_pending: bool| DriverService { name: "PawnIO".into(), delete_pending };
    let renamed = vec![r"\??\C:\Windows\System32\drivers\PawnIO.sys".to_string(), String::new()];
    let other = vec![r"\??\C:\Users\Sample\AppData\Local\Temp\sample.tmp".to_string(), String::new()];
    let cases = [
        (driver(true), vec![], HistoryOutcome::RebootRequired, MessageCode::NextRestartPc),
        (driver(false), renamed, HistoryOutcome::RebootRequired, MessageCode::NextRestartPc),
        (driver(false), other, HistoryOutcome::Succeeded, MessageCode::NextRestartAdvised),
    ];
    for (service, files, outcome, next) in cases {
        let app = real(&pc, "PawnIO", "namazso.PawnIO", (Some("Machine"), "exe"), ("2.1.0.0", "2.2.0"));
        let done = format!("echo 2.2.0>\"{}\"\r\nexit /b 0", pc.path("arp").join("PawnIO").display());
        let watched = watched(&pc, true, &done);
        let (ran, also_ran) = (watched.ran.clone(), watched.ran.clone());
        let runtime = UpdateRuntime {
            read_drivers: Some(Arc::new(move || vec![if ran.exists() { service.clone() } else { driver(false) }])),
            read_pending_files: Some(Arc::new(move || if also_ran.exists() { files.clone() } else { vec![] })),
            ..watched.runtime
        };
        let plan = pc.plan(vec![app], &runtime).await;
        let options = UpdateExecuteOptions { allow_driver_update: true, ..Default::default() };
        let result = pc.run(&plan, &options, &runtime).await.results.remove(0);
        assert_eq!((result.outcome, result.next_action_i18n.map(|n| n.code)), (outcome, Some(next)), "{}", result.reason);
    }
}

/// 지운 드라이버의 삭제가 예약된 채로 다시 설치하면 종료 코드 13으로 실패했다. 다시 시작하기 전에는 될 수 없다.
#[tokio::test]
async fn a_driver_waiting_to_be_deleted_needs_a_restart_first() {
    let pc = Pc::new();
    let app = parsec(&pc);
    let leftovers = || {
        ["parsecvusba", "parsecvirtualds"].map(|name| DriverService { name: name.into(), delete_pending: true }).to_vec()
    };
    let arp = pc.path("arp").join("Parsec Virtual USB Adapter Driver");
    let removed = format!("del \"{}\"\r\necho Installer failed with exit code: 13\r\nexit /b {FAILED}", arp.display());
    let watched = watched(&pc, true, &removed);
    let ran = watched.ran.clone();
    let during = UpdateRuntime {
        read_drivers: Some(Arc::new(move || if ran.exists() { leftovers() } else { vec![] })),
        ..watched.runtime.clone()
    };
    let options = UpdateExecuteOptions { allow_driver_update: true, ..Default::default() };
    let plan = pc.plan(vec![app.clone()], &during).await;
    let result = pc.run(&plan, &options, &during).await.results.remove(0);
    assert_eq!((result.outcome, result.install_state), (HistoryOutcome::Failed, Some(InstallState::Removed)));
    assert!(result.reason.contains("parsecvusba, parsecvirtualds") && result.reason.contains("13"), "{}", result.reason);
    assert_eq!(result.next_action_i18n.unwrap().code, MessageCode::NextRestartThenReinstall);

    fs::remove_file(&watched.ran).unwrap();
    fs::write(&arp, "0.2.8.0").unwrap();
    let before = UpdateRuntime { read_drivers: Some(Arc::new(leftovers)), ..watched.runtime.clone() };
    let plan = pc.plan(vec![app], &before).await;
    assert_eq!(plan.items[0].block_code, Some(BlockCode::RebootRequiredBeforeInstall));
    let result = pc.run(&plan, &options, &before).await.results.remove(0);
    assert_eq!(result.block_code, Some(BlockCode::RebootRequiredBeforeInstall));
    assert!(watched.commands().is_empty());
}
