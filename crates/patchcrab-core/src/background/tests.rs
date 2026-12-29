//! @file tests.rs
//! @brief 주기적 확인 시험. 실제 `schtasks`와 `systemctl`은 부르지 않고 인자만 기록함

use super::*;
use crate::self_update::OwnInstall;
use serde_json::json;
use std::sync::Mutex;

#[derive(Clone, Default)]
struct Calls(Arc<Mutex<Vec<String>>>);

impl Calls {
    fn all(&self) -> Vec<String> {
        std::mem::take(&mut self.0.lock().unwrap())
    }
}

/// 시험에만 쓰는 계정
const SID: &str = "S-1-5-21-1-2-3-1001";
const OTHER_SID: &str = "S-1-5-21-1-2-3-1002";
const OWN_TASK: &str = "PatchCrab update check S-1-5-21-1-2-3-1001";
const MISSING: &str = "ERROR: The system cannot find the file specified.";
const DENIED: &str = "ERROR: Access is denied.";

struct Pc {
    dir: tempfile::TempDir,
    paths: AppPaths,
    host: OwnHost,
    calls: Calls,
    /// 이 PC에 등록된 작업의 이름과 XML. systemd의 타이머는 켜져 있을 때만 들어 있다.
    tasks: Arc<Mutex<BTreeMap<String, String>>>,
}

impl Pc {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Patch & Crab");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join(product::app_file()), "app").unwrap();
        let fixed = Some(OwnInstall { form: OwnForm::WindowsPortable, location: root });
        let host = OwnHost { fixed, ..OwnHost::current() };
        Self { paths: AppPaths::from_root(dir.path().join("data")), dir, host, calls: Calls::default(), tasks: Arc::default() }
    }

    /// 실제와 같이 등록한 것만 조회되는 가짜 예약 기능. `broken`이 든 명령은 권한이 없어 실패한다.
    fn scheduler(&self, kind: SchedulerKind, broken: &'static str) -> Scheduler {
        let (calls, tasks) = (self.calls.clone(), self.tasks.clone());
        let run: RunTool = Arc::new(move |tool, args| {
            let line = format!("{tool} {}", args.join(" "));
            calls.0.lock().unwrap().push(line.clone());
            let ended = |code: i32, text: &str| Ok(ToolOutput { code: Some(code), text: text.into() });
            if !broken.is_empty() && line.contains(broken) {
                return ended(1, DENIED);
            }
            let mut tasks = tasks.lock().unwrap();
            let name = || args[2].clone();
            match (tool, args[0].as_str(), args.get(1).map(String::as_str)) {
                ("schtasks", "/Query", _) => tasks.get(&name()).map_or_else(|| ended(1, MISSING), |xml| ended(0, xml)),
                ("schtasks", "/Create", _) => {
                    let units: Vec<u16> = fs::read(&args[4]).unwrap()[2..].chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
                    tasks.insert(name(), String::from_utf16(&units).unwrap());
                    ended(0, "")
                }
                ("schtasks", "/Delete", _) => if tasks.remove(&name()).is_some() { ended(0, "") } else { ended(1, MISSING) },
                (_, _, Some("enable" | "restart")) => {
                    tasks.insert(UNIT.into(), String::new());
                    ended(0, "")
                }
                (_, _, Some("stop" | "disable")) => if tasks.remove(UNIT).is_some() { ended(0, "") } else { ended(5, "Unit patchcrab-check.timer not loaded.") },
                (_, _, Some("show")) => ended(0, if tasks.contains_key(UNIT) { "ActiveState=active\nUnitFileState=enabled\n" } else { "ActiveState=inactive\nUnitFileState=\n" }),
                _ => ended(0, ""),
            }
        });
        Scheduler { kind, folder: self.dir.path().join("units"), run, account: Some(SID.into()), isolated: false }
    }

    /// 0.2.0-rc.1이 모든 계정에서 쓰던 이름의 작업
    fn shared_task(&self, sid: &str, command: &str) {
        let xml = task_xml(Path::new(command), 24, Utc::now(), sid);
        self.tasks.lock().unwrap().insert(TASK.into(), xml);
    }

    fn tasks(&self) -> Vec<String> {
        self.tasks.lock().unwrap().keys().cloned().collect()
    }

    async fn set(&self, enabled: bool, interval_hours: u32, scheduler: &Scheduler) -> Result<BackgroundStatus> {
        set_background_check_with(&self.paths, BackgroundCheck { enabled, interval_hours }, scheduler, &self.host, &UpdateRuntime::default()).await
    }

    fn is_enabled(&self) -> bool {
        load_config(&self.paths).unwrap().background_check.enabled
    }

    fn leftovers(&self) -> usize {
        fs::read_dir(self.dir.path().join("units")).map_or(0, |files| files.count())
    }
}

fn snapshot(apps: &[(&str, &str, &str)]) -> InventorySnapshot {
    let apps: Vec<_> = apps
        .iter()
        .map(|(id, status, latest)| {
            json!({"id": id, "canonical_key": id, "name": format!("App {id}"), "disambiguator": null, "publisher": null, "sources": ["portable"],
                "management": "github", "status": status, "status_reason": "", "candidates": [], "installed_version_raw": "1.0", "installed_version_display": "1.0",
                "latest_version_raw": latest, "latest_version_display": latest, "install_location": null, "executable_path": null,
                "registry_arp_id": null, "installer_kind": "unknown", "github": null, "winget": null, "release": null,
                "ignored": false, "check_meta": {"checked_at": null, "from_cache": false, "error": null, "stale_due_to_rate_limit": false}})
        })
        .collect();
    serde_json::from_value(json!({"schema_version": "2.0", "scanned_at": "2026-01-01T00:00:00Z", "checked_at": null, "min_release_age_days": 3,
        "winget_error": null, "warnings": [], "apps": apps}))
    .unwrap()
}

#[tokio::test]
async fn nothing_is_registered_until_the_user_turns_it_on() {
    let pc = Pc::new();
    let scheduler = pc.scheduler(SchedulerKind::Tasks, "");
    let status = background_status_with(&pc.paths, &scheduler, &pc.host, &UpdateRuntime::default()).await.unwrap();
    assert_eq!((status.enabled, status.registered, status.supported, status.interval_hours), (false, false, true, 24));
    let ran = run_background_check_with(&pc.paths, Utc::now(), || async { panic!("꺼져 있으면 확인하지 않는다.") }, |_| panic!()).await;
    assert_eq!(ran, BackgroundOutcome::Disabled);
    pc.set(false, 24, &scheduler).await.unwrap();
    assert!(pc.calls.all().iter().all(|line| line.contains("/Query")), "조회만 하고 등록을 바꾸지 않는다.");
    assert!(!pc.paths.background_path().exists());
}

#[tokio::test]
async fn turning_it_off_removes_everything_it_registered() {
    for (kind, on, off) in [
        (SchedulerKind::Tasks, "schtasks /Create /TN PatchCrab update check S-1-5-21-1-2-3-1001 /XML", "schtasks /Delete /TN PatchCrab update check S-1-5-21-1-2-3-1001 /F"),
        (SchedulerKind::Systemd, "systemctl --user enable patchcrab-check.timer", "systemctl --user disable patchcrab-check.timer"),
    ] {
        let pc = Pc::new();
        let scheduler = pc.scheduler(kind, "");
        let status = pc.set(true, 12, &scheduler).await.unwrap();
        assert_eq!((status.enabled, status.registered, status.interval_hours, status.app_moved), (true, true, 12, false));
        assert!(pc.calls.all().iter().any(|line| line.starts_with(on)));
        assert_eq!(pc.leftovers(), if kind == SchedulerKind::Tasks { 0 } else { 2 }, "작업 스케줄러에 넘긴 파일은 남기지 않는다.");
        let status = pc.set(false, 12, &scheduler).await.unwrap();
        assert_eq!((status.enabled, status.registered), (false, false));
        assert!(pc.calls.all().iter().any(|line| line == off));
        assert_eq!(pc.leftovers(), 0);
        assert!(!pc.paths.background_path().exists());
    }
}

#[tokio::test]
async fn a_failed_registration_leaves_it_off() {
    for (kind, broken) in [(SchedulerKind::Tasks, "/Create"), (SchedulerKind::Systemd, " enable "), (SchedulerKind::Systemd, "restart")] {
        let pc = Pc::new();
        let error = pc.set(true, 24, &pc.scheduler(kind, broken)).await.unwrap_err().to_string();
        assert!(!pc.is_enabled() && pc.leftovers() == 0 && pc.tasks().is_empty());
        assert!(error.contains(&format!("{} 종료 코드 1 ({DENIED})", if broken == "/Create" { "schtasks /Create".into() } else { format!("systemctl {}", broken.trim()) })), "{error}");
    }
    let pc = Pc::new();
    assert!(pc.set(true, 1, &pc.scheduler(SchedulerKind::Tasks, "")).await.is_err(), "너무 짧은 간격");
    assert!(pc.calls.all().is_empty());
    // 지우지 못하면 알리되, 설정은 꺼서 남은 예약이 아무것도 하지 않게 한다.
    let scheduler = pc.scheduler(SchedulerKind::Tasks, "/Delete");
    pc.set(true, 24, &scheduler).await.unwrap();
    let status = pc.set(false, 24, &scheduler).await.unwrap();
    assert_eq!((status.enabled, status.registration, pc.is_enabled()), (false, RegistrationState::Present, false));
    assert!(status.problem.unwrap().contains("schtasks /Delete 종료 코드 1"));
}

/// 예약 이름은 PC 전체에서 하나뿐이다. 계정마다 다른 이름을 쓰고, 이전의 공용 이름은 이 계정이 만든 것만 지운다.
#[tokio::test]
async fn each_account_has_its_own_task_and_only_its_old_one_is_replaced() {
    let app = format!(r"C:\Tools\PatchCrab\{}", product::app_file());
    for (sid, command, remains) in [(SID, app.as_str(), false), (OTHER_SID, app.as_str(), true), (SID, r"C:\Tools\other.exe", true)] {
        let pc = Pc::new();
        pc.shared_task(sid, command);
        let scheduler = pc.scheduler(SchedulerKind::Tasks, "");
        assert_eq!(scheduler.registration(true) == Registration::Present, !remains, "이 계정의 것만 켜져 있는 것으로 본다.");
        pc.set(true, 24, &scheduler).await.unwrap();
        assert_eq!(pc.tasks(), if remains { vec![TASK.to_string(), OWN_TASK.into()] } else { vec![OWN_TASK.into()] });
        pc.set(false, 24, &scheduler).await.unwrap();
        assert_eq!(pc.tasks(), if remains { vec![TASK.to_string()] } else { vec![] });
    }
    // 새 이름으로 등록하지 못하면 이전 예약을 그대로 두고 켜진 채로 둔다.
    let pc = Pc::new();
    pc.shared_task(SID, &app);
    let mut config = edit_config(&pc.paths, false).unwrap();
    config.background_check.enabled = true;
    config.save().unwrap();
    assert!(pc.set(true, 12, &pc.scheduler(SchedulerKind::Tasks, "/Create")).await.is_err());
    assert_eq!((pc.tasks(), pc.is_enabled()), (vec![TASK.to_string()], true));
    // 새 예약은 만들었지만 이전 것을 지우지 못하면 둘 다 알린다.
    let status = pc.set(true, 12, &pc.scheduler(SchedulerKind::Tasks, "/Delete")).await.unwrap();
    assert!(status.enabled && status.registered && status.problem.is_some());
}

/// 권한이 없어 확인하지 못한 것을 예약이 없는 것으로 보지 않는다.
#[tokio::test]
async fn an_unanswered_query_is_not_reported_as_removed() {
    let pc = Pc::new();
    pc.set(true, 24, &pc.scheduler(SchedulerKind::Tasks, "")).await.unwrap();
    let blind = pc.scheduler(SchedulerKind::Tasks, "/Query");
    let status = background_status_with(&pc.paths, &blind, &pc.host, &UpdateRuntime::default()).await.unwrap();
    assert_eq!((status.enabled, status.registered, status.registration), (true, false, RegistrationState::Unknown));
    assert!(status.problem.unwrap().contains("schtasks /Query 종료 코드 1"));
    let status = pc.set(false, 24, &blind).await.unwrap();
    assert!(!status.enabled && status.problem.is_some() && pc.tasks() == [OWN_TASK]);

    // 아무것도 출력하지 않고 실패해도 없는 것으로 보지 않고, 이유가 없으면 빈 괄호를 남기지 않는다.
    let silent = Scheduler { run: Arc::new(|_, _| Ok(ToolOutput { code: Some(1), text: " \r\n".into() })), ..pc.scheduler(SchedulerKind::Tasks, "") };
    let Registration::Unknown(said) = silent.registration(true) else { panic!("확인하지 못한 것이어야 한다.") };
    assert_eq!(said.to_string(), "schtasks /Query 종료 코드 1");

    // 켠 적이 없는 계정에서 다른 계정의 이전 예약을 읽지 못하는 것은 문제가 아니다.
    let pc = Pc::new();
    let others = pc.scheduler(SchedulerKind::Tasks, "check /XML");
    assert_eq!((others.registration(false), others.unregister(false)), (Registration::Absent, Ok(())));
    assert!(matches!(others.registration(true), Registration::Unknown(_)) && others.unregister(true).is_err());

    let missing = |detail: &str| is_missing_task(&msg!(BackgroundStepExit, command = "schtasks /Query", code = "1", detail = detail));
    assert!(missing(MISSING) && !missing(DENIED) && !missing(""));
    #[cfg(windows)]
    {
        let said = |code| format!("오류: {}", io::Error::from_raw_os_error(code).to_string().split(" (os").next().unwrap());
        assert!(missing(&said(2)) && !missing(&said(5)), "이 PC의 언어로 적힌 문장");
    }
}

/// 유닛 파일이 없어도 이미 읽어 들인 타이머는 돌고 있을 수 있다.
#[tokio::test]
async fn a_running_timer_without_its_files_is_still_turned_off() {
    let pc = Pc::new();
    pc.tasks.lock().unwrap().insert(UNIT.into(), String::new());
    assert_eq!(pc.scheduler(SchedulerKind::Systemd, "").registration(false), Registration::Present);
    let stuck = pc.set(false, 24, &pc.scheduler(SchedulerKind::Systemd, "stop")).await.unwrap();
    assert!(stuck.problem.is_none(), "멈추지 못해도 끄는 명령으로 없어졌으면 된 것이다.");
    pc.tasks.lock().unwrap().insert(UNIT.into(), String::new());
    let scheduler = pc.scheduler(SchedulerKind::Systemd, "patchcrab-check.timer");
    assert_eq!(scheduler.registration(false), Registration::Absent, "systemd를 쓰지 않는 PC");
    assert!(matches!(scheduler.registration(true), Registration::Unknown(_)));

    let pc = Pc::new();
    pc.set(true, 24, &pc.scheduler(SchedulerKind::Systemd, "")).await.unwrap();
    let status = pc.set(false, 24, &pc.scheduler(SchedulerKind::Systemd, "daemon-reload")).await.unwrap();
    assert!(status.problem.unwrap().contains("systemctl daemon-reload") && pc.leftovers() == 0);

    // 간격을 바꾸다가 실패하면 이전 타이머와 파일이 그대로 남는다.
    let pc = Pc::new();
    pc.set(true, 24, &pc.scheduler(SchedulerKind::Systemd, "")).await.unwrap();
    assert!(pc.set(true, 12, &pc.scheduler(SchedulerKind::Systemd, " enable ")).await.is_err());
    let timer = fs::read_to_string(pc.dir.path().join("units/patchcrab-check.timer")).unwrap();
    assert!(timer.contains("OnUnitActiveSec=24h") && pc.is_enabled());
}

#[tokio::test]
async fn an_unknown_or_development_copy_is_not_registered() {
    let mut pc = Pc::new();
    pc.host.fixed = None;
    let scheduler = pc.scheduler(SchedulerKind::Tasks, "");
    assert!(pc.set(true, 24, &scheduler).await.is_err());
    assert!(pc.calls.all().is_empty() && !pc.is_enabled());
}

#[tokio::test]
async fn a_damaged_settings_file_does_not_leave_the_schedule_behind() {
    let pc = Pc::new();
    let scheduler = pc.scheduler(SchedulerKind::Tasks, "");
    pc.set(false, 24, &scheduler).await.unwrap();
    assert!(!pc.paths.config_path().exists(), "켠 적이 없으면 설정 파일도 만들지 않는다.");
    pc.set(true, 24, &scheduler).await.unwrap();
    fs::write(pc.paths.config_path(), "{ damaged").unwrap();
    let status = pc.set(false, 24, &scheduler).await.unwrap();
    assert!(status.settings_error.is_some() && status.problem.is_none() && pc.tasks().is_empty());
    assert_eq!(fs::read_to_string(pc.paths.config_path()).unwrap(), "{ damaged", "고칠 수 있게 그대로 둔다.");
    // 예약도 지우지 못하면 두 가지를 모두 알린다.
    fs::remove_file(pc.paths.config_path()).unwrap();
    pc.set(true, 24, &scheduler).await.unwrap();
    fs::write(pc.paths.config_path(), "{ damaged").unwrap();
    let status = pc.set(false, 24, &pc.scheduler(SchedulerKind::Tasks, "/Delete")).await.unwrap();
    assert!(status.settings_error.is_some() && status.problem.is_some() && pc.tasks() == [OWN_TASK]);
}

/// 자료 폴더를 따로 지정한 실행이 이 PC의 실제 예약을 만들거나 지우면 안 된다.
#[tokio::test]
async fn an_isolated_run_never_touches_the_real_schedule() {
    for kind in [SchedulerKind::Tasks, SchedulerKind::Systemd] {
        let pc = Pc::new();
        let scheduler = Scheduler { isolated: true, ..pc.scheduler(kind, "") };
        assert!(pc.set(true, 24, &scheduler).await.is_err());
        pc.set(false, 24, &scheduler).await.unwrap();
        assert!(pc.calls.all().is_empty() && pc.leftovers() == 0 && !pc.is_enabled());
    }
}

#[test]
fn registrations_run_this_app_as_the_normal_user() {
    let now = DateTime::parse_from_rfc3339("2026-01-01T00:00:00Z").unwrap().with_timezone(&Utc);
    let xml = task_xml(Path::new(r"C:\Tools\R&D\patchcrab-desktop.exe"), 24, now, SID);
    for part in [
        "<UserId>S-1-5-21-1-2-3-1001</UserId>",
        r"<Command>C:\Tools\R&amp;D\patchcrab-desktop.exe</Command><Arguments>--background-check</Arguments>",
        "<Interval>PT24H</Interval>",
        "<StartBoundary>2026-01-02T00:00:00Z</StartBoundary>",
        "<RunLevel>LeastPrivilege</RunLevel>",
        "<LogonType>InteractiveToken</LogonType>",
    ] {
        assert!(xml.contains(part), "{part}\n{xml}");
    }
    #[cfg(windows)]
    assert!(crate::update::sys::current_user_sid().is_some_and(|sid| sid.starts_with("S-1-5-")));
    assert_eq!(utf16("<a")[..4], [0xff, 0xfe, b'<', 0]);
    let service = service_unit(Path::new("/home/me/100% apps/PatchCrab.AppImage"));
    assert!(service.contains("ExecStart=\"/home/me/100%% apps/PatchCrab.AppImage\" --background-check\n"), "{service}");
    assert!(timer_unit(12).contains("OnUnitActiveSec=12h\n"));
}

#[tokio::test]
async fn each_new_version_is_announced_once() {
    let pc = Pc::new();
    pc.set(true, 24, &pc.scheduler(SchedulerKind::Tasks, "")).await.unwrap();
    let start = Utc::now();
    let told = Mutex::new(Vec::new());
    let run = |hours: i64, apps: Result<InventorySnapshot>, shown: bool| {
        let (paths, told) = (&pc.paths, &told);
        async move {
            run_background_check_with(paths, start + chrono::Duration::hours(hours), || async { apps }, |notice| {
                told.lock().unwrap().push(notice.names.clone());
                shown
            })
            .await
        }
    };
    let first = || Ok(snapshot(&[("a", "outdated", "2.0"), ("b", "recent", "3.0"), ("c", "up_to_date", "1.0")]));
    assert_eq!(run(0, first(), false).await, BackgroundOutcome::Failed, "알리지 못했으면 다음에 다시 알린다.");
    assert_eq!(run(1, first(), true).await, BackgroundOutcome::TooSoon);
    assert_eq!(run(24, first(), true).await, BackgroundOutcome::Notified);
    assert_eq!(run(48, first(), true).await, BackgroundOutcome::NothingNew);
    assert_eq!(run(72, Ok(snapshot(&[("a", "outdated", "2.0"), ("b", "outdated", "3.0")])), true).await, BackgroundOutcome::Notified);
    assert_eq!(run(96, Ok(snapshot(&[("a", "outdated", "2.1"), ("b", "outdated", "3.0")])), true).await, BackgroundOutcome::Notified);
    assert_eq!(run(120, Err(PatchCrabError::InvalidInput(msg!(ScanRequired))), true).await, BackgroundOutcome::Failed);
    let named = |names: &[&str]| names.iter().map(ToString::to_string).collect::<Vec<_>>();
    assert_eq!(told.into_inner().unwrap(), [named(&["App a"]), named(&["App a"]), named(&["App b"]), named(&["App a"])]);

    let held = RunLock::hold(&pc.paths).unwrap();
    let busy = run_background_check_with(&pc.paths, start + chrono::Duration::hours(200), || async { panic!() }, |_| panic!()).await;
    assert_eq!(busy, BackgroundOutcome::Busy);
    drop(held);
}

/// 고정한 프로그램은 알리지 않고, 보안 수정이 나오면 그 버전을 한 번만 알린다.
#[tokio::test]
async fn a_pinned_app_is_announced_once_for_a_security_fix() {
    use crate::model::{PinState, PinStatus, VersionPin};
    let pc = Pc::new();
    pc.set(true, 24, &pc.scheduler(SchedulerKind::Tasks, "")).await.unwrap();
    let start = Utc::now();
    let run = |days: i64, version: &'static str, state: Option<PinState>| {
        let mut read = snapshot(&[("a", "outdated", version)]);
        let pin = VersionPin { tag: None, version: "1.0".into(), pinned_at: "2026-01-01T00:00:00Z".into(), reason: None };
        read.apps[0].pin = state.map(|state| PinStatus { pin, state, matches: true });
        run_background_check_with(&pc.paths, start + chrono::Duration::days(days), || async { Ok(read) }, |_| true)
    };
    assert_eq!(run(0, "2.0", None).await, BackgroundOutcome::Notified);
    assert_eq!(run(1, "2.1", Some(PinState::UpdateAvailable)).await, BackgroundOutcome::NothingNew);
    // 고정하기 전에 같은 버전을 이미 알렸어도 보안 수정은 알린다.
    assert_eq!(run(2, "2.0", Some(PinState::SecurityFix)).await, BackgroundOutcome::Notified);
    assert_eq!(run(3, "2.0", Some(PinState::SecurityFix)).await, BackgroundOutcome::NothingNew);
    assert_eq!(run(4, "2.2", Some(PinState::SecurityFix)).await, BackgroundOutcome::Notified);
}
