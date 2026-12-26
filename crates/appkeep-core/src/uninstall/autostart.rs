//! @file autostart.rs
//! @brief 프로그램을 가리키는 자동 시작 등록 조회(지우지 않음)

use crate::paths::folder_key;
use crate::state::normalize_exe_path_key;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutostartKind {
    RunKey,
    StartupFolder,
    ScheduledTask,
    Service,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutostartEntry {
    pub kind: AutostartKind,
    pub name: String,
}

/// 설치 폴더나 실행 파일 경로가 들어 있는 자동 시작 등록을 찾는다. 권한이 없어 읽지 못한 것은 건너뛴다.
pub fn find(install_location: Option<&str>, executable_path: Option<&str>) -> Vec<AutostartEntry> {
    let needles: Vec<String> = install_location
        .map(folder_key)
        // 드라이브 루트처럼 짧은 경로는 다른 프로그램까지 걸린다.
        .filter(|dir| dir.len() > 4)
        .into_iter()
        .chain(executable_path.map(normalize_exe_path_key).filter(|p| !p.is_empty()))
        .collect();
    if needles.is_empty() {
        return Vec::new();
    }
    let mut found = registered_values(&needles);
    for (dir, kind) in startup_dirs() {
        found.extend(matching_files(&dir, &needles, kind));
    }
    if cfg!(not(windows)) {
        return found;
    }
    let tasks = Path::new(&std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into()))
        .join("System32")
        .join("Tasks");
    found.extend(matching_files(&tasks, &needles, AutostartKind::ScheduledTask));
    found
}

/// 로그인할 때 프로그램을 시작하는 명령. 시작 프로그램 폴더의 바로 가기는 그 파일을 그대로 열면 된다.
#[cfg(windows)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StartCommand {
    pub path: PathBuf,
    pub args: String,
}

/// 설치 폴더 안의 실행 파일을 시작하는 `Run` 등록과 바로 가기. 예약 작업과 서비스는 조건이 따로 있어 넣지 않는다.
#[cfg(windows)]
pub(crate) fn start_commands(dir: &Path) -> Vec<StartCommand> {
    let own = [folder_key(&dir.to_string_lossy())];
    if own[0].len() <= 4 {
        return Vec::new();
    }
    let registered = run_values().into_iter().filter_map(|(_, value)| super::split_command(&value));
    let links = startup_dirs().into_iter().flat_map(|(root, kind)| {
        let files = matching_files(&root, &own, kind).into_iter().map(move |entry| root.join(entry.name));
        files.filter(|path| path.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk"))).collect::<Vec<_>>()
    });
    registered
        .filter(|(path, _)| normalize_exe_path_key(&path.to_string_lossy()).starts_with(&own[0]))
        .map(|(path, args)| StartCommand { path, args })
        .chain(links.map(|path| StartCommand { path, args: String::new() }))
        .collect()
}

fn mentions(text: &str, needles: &[String]) -> bool {
    let text = if cfg!(windows) { text.replace('/', "\\").to_lowercase() } else { text.to_string() };
    needles.iter().any(|n| text.contains(n))
}

#[cfg(windows)]
fn startup_dirs() -> Vec<(PathBuf, AutostartKind)> {
    ["APPDATA", "ProgramData"]
        .iter()
        .filter_map(|name| std::env::var_os(name))
        .map(|base| PathBuf::from(base).join(r"Microsoft\Windows\Start Menu\Programs\Startup"))
        .map(|dir| (dir, AutostartKind::StartupFolder))
        .collect()
}

/// 로그인할 때 여는 프로그램의 desktop 파일과, 사용자나 관리자가 만든 systemd 유닛
#[cfg(not(windows))]
fn startup_dirs() -> Vec<(PathBuf, AutostartKind)> {
    let config = crate::state::xdg_dir("XDG_CONFIG_HOME", ".config");
    let in_config = |name: &str, kind| config.as_ref().map(|dir| (dir.join(name), kind));
    [
        in_config("autostart", AutostartKind::StartupFolder),
        Some((PathBuf::from("/etc/xdg/autostart"), AutostartKind::StartupFolder)),
        in_config("systemd/user", AutostartKind::Service),
        Some((PathBuf::from("/etc/systemd/user"), AutostartKind::Service)),
        Some((PathBuf::from("/etc/systemd/system"), AutostartKind::Service)),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// snap은 설치 폴더를 연결하는 `.mount` 유닛을 앱마다 만든다. 프로그램을 시작하지 않으므로 보여 주지 않는다.
fn starts_programs(path: &Path) -> bool {
    path.extension().is_some_and(|e| ["desktop", "service", "timer", "socket", "path"].iter().any(|kind| e == *kind))
}

/// 바로 가기(.lnk)와 예약 작업 파일에는 대상 경로가 ANSI 또는 UTF-16으로 그대로 들어 있다.
fn matching_files(root: &Path, needles: &[String], kind: AutostartKind) -> Vec<AutostartEntry> {
    let mut found = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(&dir).into_iter().flatten().flatten() {
            let path = entry.path();
            let Ok(meta) = entry.metadata() else { continue };
            if meta.is_dir() {
                pending.push(path);
                continue;
            }
            if meta.len() > 1024 * 1024 || (cfg!(not(windows)) && (meta.is_symlink() || !starts_programs(&path))) {
                continue;
            }
            let Ok(bytes) = fs::read(&path) else { continue };
            // UTF-16 글자가 홀수 위치에서 시작할 수 있어 두 경우를 모두 읽는다.
            let wide = |skip: usize| {
                let units: Vec<u16> = bytes
                    .get(skip..)
                    .unwrap_or_default()
                    .chunks_exact(2)
                    .map(|c| u16::from_le_bytes([c[0], c[1]]))
                    .collect();
                String::from_utf16_lossy(&units)
            };
            if mentions(&String::from_utf8_lossy(&bytes), needles) || (0..2).any(|skip| mentions(&wide(skip), needles)) {
                let name = path.strip_prefix(root).unwrap_or(&path);
                found.push(AutostartEntry {
                    kind,
                    name: name.to_string_lossy().into_owned(),
                });
            }
        }
    }
    found
}

/// `Run` 키의 (이름, 명령)
#[cfg(windows)]
fn run_values() -> Vec<(String, String)> {
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY, KEY_WOW64_64KEY};
    const RUN: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run";
    let mut found = Vec::new();
    for (root, view) in [
        (HKEY_CURRENT_USER, KEY_WOW64_64KEY),
        (HKEY_LOCAL_MACHINE, KEY_WOW64_64KEY),
        (HKEY_LOCAL_MACHINE, KEY_WOW64_32KEY),
    ] {
        let Ok(key) = RegKey::predef(root).open_subkey_with_flags(RUN, KEY_READ | view) else {
            continue;
        };
        let names: Vec<String> = key.enum_values().flatten().map(|(name, _)| name).collect();
        found.extend(names.into_iter().filter_map(|name| {
            let value = key.get_value::<String, _>(&name).ok()?;
            Some((name, value))
        }));
    }
    found
}

#[cfg(windows)]
fn registered_values(needles: &[String]) -> Vec<AutostartEntry> {
    use winreg::RegKey;
    use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ};
    let mut found: Vec<AutostartEntry> = run_values()
        .into_iter()
        .filter(|(_, value)| mentions(value, needles))
        .map(|(name, _)| AutostartEntry { kind: AutostartKind::RunKey, name })
        .collect();
    if let Ok(services) =
        RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey_with_flags(r"SYSTEM\CurrentControlSet\Services", KEY_READ)
    {
        found.extend(
            services
                .enum_keys()
                .flatten()
                .filter(|name| {
                    services
                        .open_subkey_with_flags(name, KEY_READ)
                        .and_then(|k| k.get_value::<String, _>("ImagePath"))
                        .is_ok_and(|v| mentions(&v, needles))
                })
                .map(|name| AutostartEntry { kind: AutostartKind::Service, name }),
        );
    }
    found
}

#[cfg(not(windows))]
fn registered_values(_needles: &[String]) -> Vec<AutostartEntry> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(not(windows))]
    #[test]
    fn finds_programs_in_desktop_files_and_units() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("sample.desktop"), "[Desktop Entry]\nExec=\"/opt/Sample/sample\" --hidden\n").unwrap();
        fs::write(dir.path().join("other.desktop"), "[Desktop Entry]\nExec=/opt/sample/sample\n").unwrap();
        fs::write(dir.path().join("snap-sample-1.mount"), "[Mount]\nWhere=/opt/Sample/1\n").unwrap();
        // 켜 둔 유닛은 `*.wants` 폴더의 링크로도 보인다. 같은 유닛을 두 번 보여 주지 않는다.
        fs::create_dir(dir.path().join("default.target.wants")).unwrap();
        std::os::unix::fs::symlink("../sample.desktop", dir.path().join("default.target.wants/sample.desktop")).unwrap();
        let found = matching_files(dir.path(), &["/opt/Sample/".to_string()], AutostartKind::Service);
        assert_eq!(found.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["sample.desktop"]);
    }

    #[cfg(windows)]
    #[test]
    fn finds_paths_in_ansi_and_utf16_files() {
        let dir = tempfile::tempdir().unwrap();
        let utf16 = |text: &str, lead: &[u8]| {
            lead.iter().copied().chain(text.encode_utf16().flat_map(u16::to_le_bytes)).collect::<Vec<u8>>()
        };
        fs::create_dir(dir.path().join("Vendor")).unwrap();
        fs::write(dir.path().join("a.lnk"), b"\x4c\x00C:\\Apps\\Sample\\sample.exe\x00").unwrap();
        fs::write(dir.path().join("Vendor").join("task"), utf16(r"<Command>C:\Apps\SAMPLE\s.exe</Command>", &[0xff, 0xfe])).unwrap();
        fs::write(dir.path().join("odd.lnk"), utf16(r"C:\Apps\Sample\x.exe", &[1])).unwrap();
        fs::write(dir.path().join("other.lnk"), b"C:\\Apps\\Sample2\\sample.exe").unwrap();
        let mut names: Vec<String> = matching_files(dir.path(), &[r"c:\apps\sample\".to_string()], AutostartKind::StartupFolder)
            .into_iter()
            .map(|e| e.name)
            .collect();
        names.sort();
        assert_eq!(names, [r"Vendor\task", "a.lnk", "odd.lnk"]);
        assert!(find(None, None).is_empty());
    }
}
