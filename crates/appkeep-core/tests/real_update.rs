//! @file real_update.rs
//! @brief 실제 업데이트에서 겪은 상황을 실제 winget 패키지 정보와 가짜 winget으로 다시 만든 통합 시험
#![cfg(windows)]

mod common;

use appkeep_core::model::AppEntry;
use appkeep_core::update::drivers::DriverService;
use appkeep_core::update::handoff::{self, Handoff};
use appkeep_core::update::sys::ShellExecOutcome;
use appkeep_core::update::{
    BlockCode, HistoryOutcome, InstallState, RunControl, RunLock, UpdateExecuteOptions, UpdatePlan, UpdateRunSummary,
    UpdateRuntime, prepare_admin_plan,
};
use common::{FAILED, Pc};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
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
