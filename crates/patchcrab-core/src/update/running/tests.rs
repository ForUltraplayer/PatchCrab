//! @file tests.rs
//! @brief 프로그램 폴더 판정과 닫지 않는 이유 시험(임시 폴더에 복사한 `ping.exe`만 실행)

use super::*;
use crate::detect::merge::merge_sources;
use crate::detect::registry::RegistryRawEntry;
use crate::model::InstallerKind;
use std::collections::HashMap;
use std::process::{Child, Command, Stdio};

struct Sample {
    name: &'static str,
    location: Option<PathBuf>,
    exe: Option<PathBuf>,
    publisher: Option<&'static str>,
}

impl Sample {
    fn new(name: &'static str) -> Self {
        Self { name, location: None, exe: None, publisher: Some("Acme") }
    }

    fn at(self, dir: &Path) -> Self {
        Self { location: Some(dir.to_path_buf()), ..self }
    }

    fn exe(self, exe: &Path) -> Self {
        Self { exe: Some(exe.to_path_buf()), ..self }
    }

    fn app(self) -> AppEntry {
        let text = |p: Option<PathBuf>| p.map(|p| p.to_string_lossy().into_owned());
        // 읽을 수 없는 등록 이름이어야 실제 제거 목록과 겹치지 않는다.
        let subkey = format!("PatchCrabTest-{}", self.name);
        let raw = RegistryRawEntry {
            arp_id: format!(r"ARP\User\X64\{subkey}"),
            subkey,
            display_name: self.name.into(),
            display_version: Some("1.0".into()),
            publisher: self.publisher.map(Into::into),
            install_location: text(self.location),
            install_date: None,
            executable_path: text(self.exe),
            display_icon: None,
            installer_kind: InstallerKind::Exe,
            github_repo: None,
            github_owner: None,
            zone_github: None,
            site_origin: None,
        };
        merge_sources(vec![raw], vec![], vec![], &HashMap::new(), &AppConfig::default()).remove(0)
    }
}

fn touch(path: &Path) -> PathBuf {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, b"x").unwrap();
    path.to_path_buf()
}

fn dir_of(app: &AppEntry, others: &[AppEntry], uninstaller: Option<&Path>) -> Option<PathBuf> {
    program_dir(&RunningScope { app, apps: others, config: &AppConfig::default(), services: None }, uninstaller, |_| Vec::new())
}

/// 시험이 실패해도 남지 않게 한다.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// 기다리기만 하는 프로그램을 원하는 이름으로 실행한다. 셸은 입력이 닫힐 때까지 기다린다.
#[cfg(not(windows))]
fn start(exe: &Path) -> Running {
    std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
    std::fs::copy("/bin/sh", exe).unwrap();
    // 다른 시험이 같은 순간에 프로세스를 만들면 방금 쓴 파일이 잠시 열려 있어 실행하지 못한다.
    let run = || Command::new(exe).args(["-c", "read line"]).stdin(Stdio::piped()).spawn();
    let child = std::iter::repeat_with(run).take(50).find_map(|c| c.map_err(|_| std::thread::sleep(std::time::Duration::from_millis(20))).ok());
    Running(child.unwrap())
}

/// 창 없이 기다리기만 하는 프로그램을 원하는 이름으로 실행한다.
#[cfg(windows)]
fn start(exe: &Path) -> Running {
    use std::os::windows::process::CommandExt;
    std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
    std::fs::copy(r"C:\Windows\System32\ping.exe", exe).unwrap();
    let child = Command::new(exe)
        .args(["-n", "60", "127.0.0.1"])
        .stdout(Stdio::null())
        .creation_flags(0x0800_0000)
        .spawn()
        .unwrap();
    Running(child)
}

fn blocks(app: &AppEntry, others: &[AppEntry]) -> Vec<(String, Option<CloseBlock>)> {
    let check = RunningScope { app, apps: others, config: &AppConfig::default(), services: None }.check();
    let mut found: Vec<_> = check.processes.into_iter().map(|p| (p.name, p.close_block)).collect();
    found.sort_by(|a, b| a.0.cmp(&b.0));
    found
}

/// 설치 위치가 비어 있고 실행 파일 자리에 제거 프로그램이 등록된 프로그램의 폴더에서 `python.exe`가 실행 중이다.
#[test]
fn finds_processes_when_only_the_uninstaller_is_registered() {
    let tmp = tempfile::tempdir().unwrap();
    let folder = tmp.path().join("snake3");
    let app = Sample::new("Snake3 2025.12-1 (Python 3.13)").exe(&touch(&folder.join("Uninstall-Snake3.exe"))).app();
    assert!(blocks(&app, &[]).is_empty());
    let _python = start(&folder.join("python.exe"));
    let scope = RunningScope { app: &app, apps: &[], config: &AppConfig::default(), services: None };
    let check = scope.check();
    assert_eq!(check.processes.len(), 1);
    // 다른 작업이 쓰는 중일 수 있으므로 닫지 않고, 실행한 프로그램을 알려 준다.
    assert_eq!(check.close_block(), Some(CloseBlock::SharedRuntime));
    let own = std::env::current_exe().unwrap().file_name().unwrap().to_string_lossy().into_owned();
    assert_eq!((check.names(), started_by(&check.processes)), (vec!["python.exe".to_string()], vec![own]));

    // 폴더도 실행 파일도 모르면 "실행 중이 아님"과 구분한다.
    let blind = Sample::new("Blind").app();
    assert!(RunningScope { app: &blind, apps: &[], config: &AppConfig::default(), services: None }.check().unknown);
}

#[test]
fn guesses_the_program_folder_without_reaching_other_programs() {
    let tmp = tempfile::tempdir().unwrap();
    let studio = tmp.path().join("Studio");
    let remover = touch(&studio.join("uninstall.exe"));
    let app = Sample::new("Studio").exe(&touch(&studio.join("bin/studio.exe"))).app();
    assert_eq!(dir_of(&app, &[], Some(&remover)).as_deref(), Some(studio.as_path()));
    assert_eq!(dir_of(&app, &[], None).as_deref(), Some(studio.join("bin").as_path()));

    // 추정한 폴더에 다른 프로그램이 있으면 그 폴더 전체를 이 프로그램의 것으로 보지 않는다.
    let neighbor = Sample::new("Neighbor").exe(&touch(&studio.join("tools/other.exe"))).app();
    assert_eq!(dir_of(&app, std::slice::from_ref(&neighbor), Some(&remover)), None);
    // 32비트와 64비트로 등록이 나뉜 같은 프로그램은 다른 프로그램이 아니다.
    let twin = Sample::new("Studio (x86)").exe(&touch(&studio.join("bin32/studio.exe"))).app();
    assert_eq!(dir_of(&app, &[twin], Some(&remover)).as_deref(), Some(studio.as_path()));

    // 제거 프로그램만 모아 둔 공용 폴더는 추정에도, 등록된 위치에도 쓰지 않는다.
    #[cfg(windows)]
    {
        let cache = tmp.path().join("Package Cache");
        let cached = touch(&cache.join("{1}/setup.exe"));
        assert_eq!(dir_of(&Sample::new("Cached").app(), &[], Some(&cached)), None);
        assert_eq!(dir_of(&Sample::new("Cached").at(&cache).app(), &[], None), None);
        let program_files = PathBuf::from(std::env::var("ProgramFiles").unwrap_or(r"C:\Program Files".into()));
        assert_eq!(dir_of(&Sample::new("Wide").at(&program_files).app(), &[], None), None);
    }
    #[cfg(not(windows))]
    for shared in ["/usr/bin", "/opt", "/usr/local/bin"].map(Path::new) {
        assert_eq!(dir_of(&Sample::new("Wide").at(shared).app(), &[], None), None);
        assert_eq!(dir_of(&Sample::new("Wide").exe(&shared.join("wide")).app(), &[], None), None);
    }
}

/// 설치 위치가 등록되어 있어도 그 안의 모든 프로세스가 이 프로그램의 것은 아니다.
#[test]
fn never_closes_another_program_in_the_registered_folder() {
    let tmp = tempfile::tempdir().unwrap();
    let shared = tmp.path().join("Shared");
    let (own_exe, other_exe) = (shared.join("own.exe"), shared.join("other.exe"));
    let app = || Sample::new("Own").at(&shared).exe(&own_exe).app();
    let (_own, _other) = (start(&own_exe), start(&other_exe));
    let own = ("own.exe".to_string(), None);
    let other = |block| ("other.exe".to_string(), block);

    assert_eq!(blocks(&app(), &[]), [other(None), own.clone()]);
    let cases = [
        // 설치 위치가 같음
        Sample::new("Other").at(&shared),
        // 실행 파일만 등록됨
        Sample::new("Other").exe(&other_exe),
    ];
    for case in cases {
        let found = blocks(&app(), &[case.app()]);
        assert_eq!(found, [other(Some(CloseBlock::OtherProgram)), own.clone()]);
    }
    // 다른 프로그램이 같은 폴더를 쓰면 어느 쪽의 것인지 모르는 보조 프로세스도 닫지 않는다.
    let helper_exe = shared.join("a-helper.exe");
    let helper = start(&helper_exe);
    let unclear = |block| ("a-helper.exe".to_string(), block);
    assert_eq!(blocks(&app(), &[]), [unclear(None), other(None), own.clone()]);
    let beside = Sample::new("Other").exe(&other_exe).app();
    let blocked = Some(CloseBlock::OtherProgram);
    assert_eq!(blocks(&app(), &[beside]), [unclear(blocked), other(blocked), own.clone()]);
    drop(helper);
    // 같은 프로그램의 등록이 둘이면 정상 닫기를 막지 않는다.
    let twin = Sample::new("Own (64-bit)").at(&shared).exe(&other_exe).app();
    assert_eq!(blocks(&app(), &[twin]), [other(None), own.clone()]);
    // 위쪽 폴더에 설치된 프로그램은 이 프로그램보다 넓게 잡힌 것이다.
    let suite = Sample::new("Suite").at(tmp.path()).app();
    assert_eq!(blocks(&app(), &[suite]), [other(None), own]);
}

#[test]
fn never_closes_shared_tools_games_or_unchecked_programs() {
    let tmp = tempfile::tempdir().unwrap();
    let closed = |name: &'static str, publisher: &'static str| {
        let dir = tmp.path().join(name.replace(['.', ' '], "_"));
        let exe = dir.join("main.exe");
        let _running = start(&exe);
        blocks(&Sample { publisher: Some(publisher), ..Sample::new(name).at(&dir).exe(&exe) }.app(), &[])[0].1
    };
    for name in ["Python 3.13.1 (64-bit)", "Miniconda3 py312", "Node.js", "Eclipse Temurin JDK", "Microsoft .NET SDK 9.0.100", "Git"] {
        assert_eq!(closed(name, "Acme"), Some(CloseBlock::SharedRuntime), "{name}");
    }
    // 안티치트가 게임 폴더 밖에 설치되면 폴더에는 흔적이 없으므로 게시자로 알아낸다.
    assert_eq!(closed("Sample Shooter", "Riot Games, Inc"), Some(CloseBlock::Game));
    assert_eq!(closed("Notes", "Acme"), None);

    // 서비스 목록을 읽지 못한 것은 "서비스가 아님"이 아니다.
    let dir = tmp.path().join("Plain");
    let running = start(&dir.join("plain.exe"));
    let app = Sample::new("Plain").at(&dir).app();
    let scope = RunningScope { app: &app, apps: &[], config: &AppConfig::default(), services: None };
    let mut processes = scope.check().processes;
    let mut block = |services: Option<Vec<u32>>| {
        scope.mark_blocks(&mut processes, Some(&dir), services.map(|ids| ids.into_iter().collect()));
        processes[0].close_block
    };
    assert_eq!(block(Some(vec![])), None);
    assert_eq!(block(Some(vec![running.0.id()])), Some(CloseBlock::Service));
    assert_eq!(block(None), Some(CloseBlock::Unchecked));

    for marker in ["EasyAntiCheat", "BEService_BattlEye.exe", "AntiCheatExpert", "BlackCipher64.aes", "HoYoKProtect.sys", "PnkBstrA.exe", "Riot Vanguard"] {
        let dir = tempfile::tempdir().unwrap();
        touch(&dir.path().join("Binaries").join(marker));
        assert_eq!(has_anticheat(dir.path(), 100), Some(true), "{marker}");
    }
    let many = tempfile::tempdir().unwrap();
    (0..5).for_each(|i| {
        touch(&many.path().join(format!("{i}.dat")));
    });
    assert_eq!(has_anticheat(many.path(), 100), Some(false));
    // 끝까지 보지 못했으면 "없음"으로 보지 않는다.
    assert_eq!(has_anticheat(many.path(), 3), None);
}

/// npm 도구는 실행 파일 경로와 명령줄 두 방법으로 찾으므로 같은 프로세스가 두 번 잡힐 수 있다.
#[test]
fn lists_a_tool_process_once() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("node_modules/sample-tool");
    let exe = dir.join("node.exe");
    let mut app = Sample::new("sample-tool").at(&dir).app();
    app.package = Some(crate::detect::tool_command::new_info(
        PackageManager::Npm,
        "sample-tool".into(),
        crate::model::PackageOrigin::PublicRegistry,
    ));
    // 전체 경로로 실행하므로 명령줄에도 도구 폴더가 들어간다.
    let running = start(&exe);
    let found = RunningScope { app: &app, apps: &[], config: &AppConfig::default(), services: None }.check().processes;
    assert_eq!(found.iter().map(|p| p.pid).collect::<Vec<_>>(), [running.0.id()]);
}

/// 설치 위치도 실행 파일도 등록하지 않는 MSI 프로그램. 구성 요소의 실행 파일로 폴더를 정한다.
#[test]
fn finds_the_folder_of_an_msi_from_its_installed_files() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("앱");
    let mut app = Sample::new("Relay").app();
    app.installer_kind = InstallerKind::Msi;
    app.registry_arp_id = Some(r"ARP\Machine\X64\{0A1B2C3D-0000-0000-0000-000000000000}".into());
    let find = |app: &AppEntry, others: &[AppEntry], files: Vec<PathBuf>| {
        // 실제 제거 명령은 경로 없이 적혀 있거나 Windows 폴더의 파일을 가리킨다.
        let found = ["MsiExec.exe", r"C:\Windows\System32\msiexec.exe"].map(|command| {
            let scope = RunningScope { app, apps: others, config: &AppConfig::default(), services: None };
            program_dir(&scope, Some(Path::new(command)), |code| {
                assert_eq!(code, "{0A1B2C3D-0000-0000-0000-000000000000}");
                files.clone()
            })
        });
        assert_eq!(found[0], found[1]);
        found.into_iter().next().unwrap()
    };
    let (main, tool) = (root.join("relay/relay.exe"), root.join("relay/tools/relay-cli.exe"));
    assert_eq!(find(&app, &[], vec![tool.clone(), main.clone()]), Some(root.join("relay")));
    assert_eq!(find(&app, &[], vec![]), None);
    // 실행 파일이 깊은 곳에 하나뿐이어도 다른 파일까지 보고 전체 폴더를 정한다. 시작 메뉴의 파일은 세지 않는다.
    let (library, menu) = (root.join("relay/lib/core.dll"), PathBuf::from(crate::paths::sample(r"C:\ProgramData\Menu\relay.lnk")));
    assert_eq!(find(&app, &[], vec![menu, tool.clone(), library.clone()]), Some(root.join("relay")));
    assert_eq!(find(&app, &[], vec![library]), None);
    // 그 폴더에 다른 프로그램도 있으면 정하지 않는다.
    let neighbor = Sample::new("Neighbor").at(&root.join("relay/other")).app();
    assert_eq!(find(&app, &[neighbor], vec![main.clone(), tool]), None);
    // MSI로 등록되지 않은 프로그램은 묻지 않는다.
    app.installer_kind = InstallerKind::Exe;
    assert_eq!(find(&app, &[], vec![main]), None);
}
