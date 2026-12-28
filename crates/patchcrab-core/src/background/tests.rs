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

struct Pc {
    dir: tempfile::TempDir,
    paths: AppPaths,
    host: OwnHost,
    calls: Calls,
}

impl Pc {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Patch & Crab");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join(product::app_file()), "app").unwrap();
        let fixed = Some(OwnInstall { form: OwnForm::WindowsPortable, location: root });
        let host = OwnHost { fixed, ..OwnHost::current() };
        Self { paths: AppPaths::from_root(dir.path().join("data")), dir, host, calls: Calls::default() }
    }

    /// 실제와 같이 등록하면 조회에 성공하고 지우면 실패하는 가짜 예약 기능. `broken`인 명령은 실패한다.
    fn scheduler(&self, kind: SchedulerKind, broken: &'static str) -> Scheduler {
        let (calls, registered) = (self.calls.clone(), Arc::new(Mutex::new(false)));
        let run: RunTool = Arc::new(move |tool, args| {
            let line = format!("{tool} {}", args.join(" "));
            calls.0.lock().unwrap().push(line.clone());
            if !broken.is_empty() && line.contains(broken) {
                return Ok((false, "거부됨".into()));
            }
            let mut registered = registered.lock().unwrap();
            if line.contains("/Create") || line.contains(" enable ") {
                *registered = true;
            } else if line.contains("/Delete") || line.contains(" disable ") {
                *registered = false;
            }
            Ok((*registered || !(line.contains("/Query") || line.contains("is-enabled")), String::new()))
        });
        Scheduler { kind, folder: self.dir.path().join("units"), run, isolated: false }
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
        (SchedulerKind::Tasks, "schtasks /Create /TN PatchCrab update check /XML", "schtasks /Delete /TN PatchCrab update check /F"),
        (SchedulerKind::Systemd, "systemctl --user enable patchcrab-check.timer", "systemctl --user disable --now patchcrab-check.timer"),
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
        assert!(pc.set(true, 24, &pc.scheduler(kind, broken)).await.is_err());
        assert!(!pc.is_enabled() && pc.leftovers() == 0);
    }
    let pc = Pc::new();
    assert!(pc.set(true, 1, &pc.scheduler(SchedulerKind::Tasks, "")).await.is_err(), "너무 짧은 간격");
    assert!(pc.calls.all().is_empty());
    // 지우지 못하면 알리되, 설정은 꺼서 남은 예약이 아무것도 하지 않게 한다.
    let scheduler = pc.scheduler(SchedulerKind::Tasks, "/Delete");
    pc.set(true, 24, &scheduler).await.unwrap();
    assert!(pc.set(false, 24, &scheduler).await.is_err() && !pc.is_enabled());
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
    pc.calls.all();
    assert!(pc.set(false, 24, &scheduler).await.is_err());
    assert!(pc.calls.all().iter().any(|line| line.contains("/Delete")) && !scheduler.is_registered());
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
    let xml = task_xml(Path::new(r"C:\Tools\R&D\patchcrab-desktop.exe"), 24, now);
    for part in [
        r"<Command>C:\Tools\R&amp;D\patchcrab-desktop.exe</Command><Arguments>--background-check</Arguments>",
        "<Interval>PT24H</Interval>",
        "<StartBoundary>2026-01-02T00:00:00Z</StartBoundary>",
        "<RunLevel>LeastPrivilege</RunLevel>",
        "<LogonType>InteractiveToken</LogonType>",
    ] {
        assert!(xml.contains(part), "{part}\n{xml}");
    }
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
