//! @file tests.rs
//! @brief 서비스를 가려내고 멈췄다가 되돌리는 동작을 가짜 서비스로 확인하는 시험
//!
//! 서비스는 Windows에만 있다. `C:\`로 시작하는 경로의 폴더를 비교하는 시험은 Windows에서만 실행한다.

use super::*;
use std::sync::Mutex;

const DIR: &str = r"C:\Program Files\Sample";

/// 멈추라고 한 뒤 `revives`만큼 스스로 다시 켜지는 가짜 서비스
#[derive(Default)]
struct Fake {
    services: Mutex<Vec<ServiceInfo>>,
    dependents: Vec<String>,
    revives: Mutex<usize>,
    refuses_start: bool,
    /// 켜라는 요청을 받은 뒤 등록이 없어짐
    vanishes: bool,
    calls: Mutex<Vec<String>>,
}

fn service(name: &str, image: &str, pid: u32) -> ServiceInfo {
    ServiceInfo {
        name: name.into(),
        display_name: format!("{name} 서비스"),
        image: Some(image.into()),
        state: ServiceState::Running,
        pid,
        accepts_stop: true,
        auto_start: true,
    }
}

impl Fake {
    fn new(services: Vec<ServiceInfo>) -> Self {
        Self { services: Mutex::new(services), ..Self::default() }
    }

    fn change(&self, name: &str, state: ServiceState) -> Result<(), u32> {
        self.services.lock().unwrap().iter_mut().find(|s| s.name == name).ok_or(1060u32)?.state = state;
        Ok(())
    }
}

impl ServiceControl for Fake {
    fn list(&self) -> Option<Vec<ServiceInfo>> {
        Some(self.services.lock().unwrap().clone())
    }

    fn has_dependents(&self, name: &str) -> Option<bool> {
        Some(self.dependents.iter().any(|d| d == name))
    }

    fn state(&self, name: &str) -> Option<ServiceState> {
        let state = self.services.lock().unwrap().iter().find(|s| s.name == name)?.state;
        let mut revives = self.revives.lock().unwrap();
        // 멈춘 것을 한 번 보인 뒤 다시 켜진다.
        if state == ServiceState::Stopped && *revives > 0 {
            *revives -= 1;
            self.change(name, ServiceState::Running).unwrap();
        }
        Some(state)
    }

    fn stop(&self, name: &str) -> Result<(), u32> {
        self.calls.lock().unwrap().push(format!("stop {name}"));
        self.change(name, ServiceState::Stopped)
    }

    fn start(&self, name: &str) -> Result<(), u32> {
        self.calls.lock().unwrap().push(format!("start {name}"));
        if self.vanishes {
            self.services.lock().unwrap().retain(|s| s.name != name);
            return Ok(());
        }
        if self.refuses_start { Err(1058) } else { self.change(name, ServiceState::Running) }
    }
}

fn process(pid: u32, path: &str) -> RunningProcess {
    RunningProcess {
        pid,
        started_at: Some("1".into()),
        name: file_name(Path::new(path)),
        path: path.into(),
        ..RunningProcess::default()
    }
}

/// 서비스의 프로세스는 권한이 없으면 열 수 없으므로 서비스 목록만으로 찾는다.
#[cfg(windows)]
#[test]
fn names_the_services_behind_a_process() {
    let image = r"C:\Program Files\Common Files\microsoft shared\ClickToRun\OfficeClickToRun.exe";
    let mut all = vec![service("ClickToRunSvc", image, 77), service("Second", image, 77), service("Other", r"C:\Other\svc.exe", 78)];
    all.push(ServiceInfo { state: ServiceState::Stopped, pid: 0, ..service("Off", image, 0) });
    let found = running_processes(&all, &|path| path == image.to_lowercase());
    let [process] = found.as_slice() else { panic!("{found:?}") };
    assert_eq!((process.pid, process.is_service, process.service_auto_start), (77, true, true));
    assert_eq!((process.name.as_str(), process.service_name.as_deref()), ("OfficeClickToRun.exe", Some("ClickToRunSvc, Second")));
    assert_eq!(process.close_block, Some(CloseBlock::Service));

    let mut processes = [self::process(78, r"C:\Other\svc.exe"), self::process(79, r"C:\Other\app.exe")];
    name_processes(&mut processes, &all);
    assert_eq!(processes[0].service_display_name.as_deref(), Some("Other 서비스"));
    assert_eq!((processes[1].is_service, processes[1].service_name.as_deref()), (false, None));
}

#[cfg(windows)]
#[test]
fn finds_only_the_services_of_this_program() {
    let own = r"C:\Program Files\Sample\x64\sample-svc.exe";
    let found = |fake: &Fake| -> Vec<String> {
        let other = |path: &str| path.contains(r"\other\");
        describe(&stoppable_in(Path::new(DIR), fake, &other)).into_iter().map(|s| s.name).collect()
    };
    assert_eq!(found(&Fake::new(vec![service("Sample", own, 10)])), ["Sample"]);
    let refused = |fake: Fake, reason: &str| assert!(found(&fake).is_empty(), "{reason}");
    refused(Fake::new(vec![service("Windows", r"C:\Windows\System32\svc.exe", 10)]), "등록된 실행 파일이 폴더 밖에 있음");
    refused(Fake::new(vec![service("Near", r"C:\Program Files\Sample Two\svc.exe", 10)]), "이름이 비슷한 다른 폴더");
    refused(Fake::new(vec![service("Inner", r"C:\Program Files\Sample\Other\svc.exe", 10)]), "그 아래에 따로 설치된 프로그램");
    refused(Fake::new(vec![ServiceInfo { image: None, ..service("Unread", own, 10) }]), "실행 파일을 읽지 못함");
    refused(Fake::new(vec![ServiceInfo { accepts_stop: false, ..service("Fixed", own, 10) }]), "멈출 수 없음");
    refused(Fake::new(vec![ServiceInfo { state: ServiceState::Changing, ..service("Busy", own, 10) }]), "켜지는 중");
    refused(Fake::new(vec![ServiceInfo { state: ServiceState::Stopped, ..service("Off", own, 0) }]), "켜져 있지 않음");
    refused(Fake { dependents: vec!["Needed".into()], ..Fake::new(vec![service("Needed", own, 10)]) }, "다른 서비스가 의존함");
    refused(
        Fake::new(vec![service("Own", own, 10), service("Shared", r"C:\Windows\System32\svc.exe", 10)]),
        "한 프로세스를 다른 서비스와 함께 씀",
    );
}

/// GameInput의 서비스는 사용자 화면에 같은 실행 파일을 하나 더 띄운다. 다른 프로그램이 띄운 것과 창이 있는 프로그램은 남긴다.
#[test]
fn a_copy_started_by_the_service_ends_with_it() {
    let own = r"C:\Program Files\Sample\x64\sample-svc.exe";
    let list = || vec![process(10, own), process(11, own), process(12, own), process(20, r"C:\Program Files\Sample\sample.exe")];
    let parents = HashMap::from([(11, 10), (12, 4), (20, 10)]);
    for skip in [0, 1] {
        // 일반 권한에서는 서비스의 프로세스(10)가 목록에 없다.
        let mut processes: Vec<_> = list().into_iter().skip(skip).collect();
        set_apart(&mut processes, &[service("Sample", own, 10)], &parents);
        assert_eq!(processes.iter().map(|p| p.pid).collect::<Vec<_>>(), [12, 20]);
    }
}

fn stop<'a>(fake: &'a Fake) -> Result<Stopped<'a>, (Message, Vec<ServiceOutcome>)> {
    let services = [ProgramService { name: "Sample".into(), display_name: "샘플 서비스".into(), process: "sample-svc.exe".into() }];
    Stopped::stop(fake, &services, &|| true)
}

fn restored(fake: &Fake, stopped: Stopped<'_>, updated: bool) -> (ServiceRestore, Option<String>, bool) {
    let outcome = stopped.restore(&[PathBuf::from(DIR)], updated).remove(0);
    let calls = fake.calls.lock().unwrap();
    assert_eq!(outcome.warning.is_some(), outcome.restore != ServiceRestore::Running, "{outcome:?} {calls:?}");
    (outcome.restore, outcome.renamed_to, outcome.warning_i18n.is_some())
}

#[test]
fn starts_the_service_again_whether_or_not_the_update_worked() {
    for updated in [true, false] {
        let fake = Fake::new(vec![service("Sample", r"C:\Program Files\Sample\sample-svc.exe", 10)]);
        let stopped = stop(&fake).ok().unwrap();
        assert_eq!(fake.state("Sample"), Some(ServiceState::Stopped));
        assert_eq!(restored(&fake, stopped, updated), (ServiceRestore::Running, None, false));
        assert_eq!(*fake.calls.lock().unwrap(), ["stop Sample", "start Sample"]);
    }
}

#[test]
fn stops_once_more_and_gives_up_when_the_service_keeps_coming_back() {
    let fake = Fake { revives: Mutex::new(1), ..Fake::new(vec![service("Sample", r"C:\x\sample-svc.exe", 10)]) };
    let stopped = stop(&fake).ok().unwrap();
    assert_eq!(*fake.calls.lock().unwrap(), ["stop Sample", "stop Sample"]);
    drop(stopped);

    let stubborn = Fake { revives: Mutex::new(9), ..Fake::new(vec![service("Sample", r"C:\x\sample-svc.exe", 10)]) };
    let (reason, outcomes) = stop(&stubborn).err().unwrap();
    assert_eq!(reason, msg!(ServiceRestartsItself, name = "샘플 서비스"));
    assert_eq!(outcomes[0].restore, ServiceRestore::Running);
}

#[cfg(windows)]
#[test]
fn follows_a_renamed_service_and_reports_what_it_cannot_restore() {
    let replace = |fake: &Fake, services: Vec<ServiceInfo>| *fake.services.lock().unwrap() = services;
    let new = |name: &str, image: &str| ServiceInfo { state: ServiceState::Stopped, ..service(name, image, 0) };
    let other = service("Printer", r"C:\Program Files\Sample\printer.exe", 5);
    let fresh = || Fake::new(vec![service("Sample", r"C:\Program Files\Sample\sample-svc.exe", 10), other.clone()]);

    let fake = fresh();
    let stopped = stop(&fake).ok().unwrap();
    replace(&fake, vec![other.clone(), new("Sample2", r"C:\Program Files\Sample\bin\Sample-Svc.exe")]);
    assert_eq!(restored(&fake, stopped, true), (ServiceRestore::Running, Some("Sample2".into()), false));

    // 같은 폴더에 있던 다른 서비스나, 둘 가운데 어느 것인지 알 수 없는 서비스는 켜지 않는다.
    for after in [
        vec![other.clone()],
        vec![new("A", r"C:\Program Files\Sample\sample-svc.exe"), new("B", r"C:\Program Files\Sample\sample-svc.exe")],
    ] {
        let fake = fresh();
        let stopped = stop(&fake).ok().unwrap();
        replace(&fake, after);
        assert_eq!(restored(&fake, stopped, true), (ServiceRestore::Gone, None, true));
        assert_eq!(*fake.calls.lock().unwrap(), ["stop Sample"]);
    }

    let refusing = Fake { refuses_start: true, ..fresh() };
    let stopped = stop(&refusing).ok().unwrap();
    let outcome = stopped.restore(&[PathBuf::from(DIR)], false).remove(0);
    assert_eq!(outcome.restore, ServiceRestore::NotStarted);
    assert!(outcome.warning.unwrap().contains("1058"));

    // 켜기를 기다리는 동안 등록이 없어지면 켜진 것으로 보지 않는다.
    let vanishing = Fake { vanishes: true, ..fresh() };
    let stopped = stop(&vanishing).ok().unwrap();
    assert_eq!(restored(&vanishing, stopped, true), (ServiceRestore::NotStarted, None, true));
}

#[cfg(windows)]
#[test]
fn a_new_version_folder_of_the_same_msix_package_is_the_same_place() {
    let old = Path::new(r"C:\Program Files\WindowsApps\Sample_1.0.0.0_x64__abcdefgh12345");
    let inside = |folder: &str| holds(old, &Path::new(r"C:\Program Files\WindowsApps").join(folder).join(r"app\svc.exe"));
    assert!(inside("Sample_2.0.0.0_x64__abcdefgh12345"));
    assert!(!inside("Sample_2.0.0.0_x64__zzzzzzzz12345") && !inside("Sample.Two_2.0.0.0_x64__abcdefgh12345"));
    assert!(!holds(Path::new(DIR), Path::new(r"C:\Program Files\WindowsApps\Sample_1.0.0.0_x64__abcdefgh12345\svc.exe")));
}

#[cfg(windows)]
#[test]
fn reads_the_registered_program_of_a_service() {
    let image = |command: &str| windows::image_of(command).map(|p| p.to_string_lossy().into_owned());
    assert_eq!(image(r#""C:\Program Files\Sample\svc.exe" -k run"#).as_deref(), Some(r"C:\Program Files\Sample\svc.exe"));
    assert_eq!(image(r"C:\Program Files\샘플\svc.EXE --run").as_deref(), Some(r"C:\Program Files\샘플\svc.EXE"));
    assert_eq!(image(r"\??\C:\Sample\svc.exe").as_deref(), Some(r"C:\Sample\svc.exe"));
    assert_eq!(image(r"system32\drivers\sample.sys"), None);

    // 이 PC의 서비스는 읽기만 한다. 어느 Windows에나 있는 서비스로 확인한다.
    let system = system().unwrap();
    let all = system.list().unwrap();
    let rpc = all.iter().find(|s| s.name.eq_ignore_ascii_case("RpcSs")).unwrap();
    assert!(rpc.state == ServiceState::Running && rpc.pid != 0 && !rpc.accepts_stop);
    assert!(rpc.image.as_ref().unwrap().ends_with("svchost.exe"));
    assert_eq!(system.state("RpcSs"), Some(ServiceState::Running));
    for expected in [true, false] {
        assert!(all.iter().any(|s| system.has_dependents(&s.name) == Some(expected)), "{expected}");
    }
    assert_eq!(system.state("PatchCrab-없는-서비스"), None);
}
