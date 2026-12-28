//! @file install_health.rs
//! @brief 등록은 남아 있으나 실행 파일과 제거 프로그램이 없어진 프로그램을 가려냄
//!
//! 백신이 격리하거나 폴더만 지우면 제거 목록의 등록은 그대로 남는다. 이런 항목은 업데이트가 아니라 정리하거나 다시 설치할 대상이다.
//! 파일을 확인할 수 없는 것(분리한 드라이브, 권한이 없는 폴더)은 없는 것으로 보지 않는다.

use crate::detect::registry;
use crate::model::{AppEntry, SourceKind};
use crate::paths::folder_key;
use crate::state::normalize_exe_path_key;
use crate::uninstall::expand_env;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// 여러 프로그램의 등록이 함께 쓰는 Windows의 실행 파일. 있거나 없는 것이 이 프로그램의 상태를 알려 주지 않는다.
const SYSTEM_PROGRAMS: [&str; 10] = [
    "msiexec.exe",
    "rundll32.exe",
    "cmd.exe",
    "powershell.exe",
    "pwsh.exe",
    "wscript.exe",
    "cscript.exe",
    "regsvr32.exe",
    "explorer.exe",
    "winget.exe",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RegisteredFile {
    /// 등록 정보의 `DisplayIcon`이 가리키는 실행 파일
    DisplayIcon,
    /// 제거 명령의 실행 파일
    Uninstaller,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MissingFile {
    pub role: RegisteredFile,
    pub path: String,
}

/// 등록된 파일 가운데 없는 것이 있을 때만 있다.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstallHealth {
    /// 프로그램이 등록만 남고 실제로는 없는 것으로 보임. 일부만 없으면 거짓이고 `missing`에만 적는다.
    pub missing_files: bool,
    pub missing: Vec<MissingFile>,
}

/// 등록된 값에서 실행 파일의 경로만 읽는다. 파일이 없으면 공백이 든 경로의 끝을 알 수 없으므로 `.exe`까지를 경로로 본다.
fn program_of(raw: &str) -> Option<PathBuf> {
    let raw = expand_env(raw.trim());
    let path = match raw.strip_prefix('"') {
        Some(quoted) => quoted.split('"').next()?,
        None => &raw[..raw.to_ascii_lowercase().find(".exe")? + 4],
    };
    let path = PathBuf::from(path.trim());
    let name = path.file_name()?.to_str()?.to_ascii_lowercase();
    let windows = std::env::var("SystemRoot").map(|root| folder_key(&root));
    let in_windows = windows.is_ok_and(|root| normalize_exe_path_key(&path.to_string_lossy()).starts_with(&root));
    (path.is_absolute() && name.ends_with(".exe") && !SYSTEM_PROGRAMS.contains(&name.as_str()) && !in_windows).then_some(path)
}

/// 없는 것을 확인했을 때만 참이다.
fn is_missing(path: &Path) -> bool {
    path.ancestors().last().is_some_and(Path::exists) && matches!(path.try_exists(), Ok(false))
}

fn assess(app: &AppEntry, uninstall_command: Option<&str>) -> Option<InstallHealth> {
    let registered: Vec<(RegisteredFile, PathBuf)> = [
        (RegisteredFile::DisplayIcon, app.display_icon.as_deref()),
        (RegisteredFile::Uninstaller, uninstall_command),
    ]
    .into_iter()
    .filter_map(|(role, raw)| Some((role, program_of(raw?)?)))
    .collect();
    let missing: Vec<MissingFile> = registered
        .iter()
        .filter(|(_, path)| is_missing(path))
        .map(|(role, path)| MissingFile { role: *role, path: path.to_string_lossy().into_owned() })
        .collect();
    if missing.is_empty() {
        return None;
    }
    // 아이콘의 경로만 낡은 채 잘 쓰고 있는 프로그램이 있다. 제거 프로그램이나 설치 폴더까지 없어야 프로그램이 없는 것으로 본다.
    let gone = missing.iter().any(|m| m.role == RegisteredFile::Uninstaller)
        || app.install_location.as_deref().is_some_and(|dir| is_missing(Path::new(dir)));
    let runs = app.executable_path.as_deref().is_some_and(|exe| !is_missing(Path::new(exe)));
    Some(InstallHealth { missing_files: gone && !runs && missing.len() == registered.len(), missing })
}

/// 제거 목록에 등록된 프로그램만 확인한다. 목록을 다시 읽지 않고 상태만 새로 판정할 때도 부른다.
pub fn check(apps: &mut [AppEntry]) {
    for app in apps {
        let command = app
            .registry_arp_id
            .as_deref()
            .filter(|_| app.sources.contains(&SourceKind::Registry))
            .and_then(registry::read_uninstall_info)
            .and_then(|info| info.uninstall_string);
        app.install_health = if app.sources.contains(&SourceKind::Registry) { assess(app, command.as_deref()) } else { None };
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::detect::merge::merge_sources;
    use crate::detect::registry::RegistryRawEntry;
    use crate::model::{AppConfig, InstallerKind};
    use std::collections::HashMap;

    fn app(icon: Option<String>, exe: Option<String>, location: Option<String>) -> AppEntry {
        let raw = RegistryRawEntry {
            arp_id: r"ARP\User\X64\PatchCrabTest-WinRust".into(),
            subkey: "PatchCrabTest-WinRust".into(),
            display_name: "WinRust".into(),
            display_version: Some("0.8.7".into()),
            publisher: Some("Acme".into()),
            install_location: location,
            install_date: None,
            executable_path: exe,
            display_icon: icon,
            installer_kind: InstallerKind::Exe,
            github_repo: None,
            github_owner: None,
            zone_github: None,
            site_origin: None,
        };
        merge_sources(vec![raw], vec![], vec![], &HashMap::new(), &AppConfig::default()).remove(0)
    }

    /// 백신이 `WinRust.exe`를 격리했고, 제거 명령도 같은 파일을 가리킨다.
    #[test]
    fn tells_a_quarantined_app_from_a_stale_icon() {
        let tmp = tempfile::tempdir().unwrap();
        let text = |p: PathBuf| p.to_string_lossy().into_owned();
        let exe = text(tmp.path().join(r"Win Rust\WinRust.exe"));
        let removed = app(Some(format!("{exe},0")), None, None);
        let health = assess(&removed, Some(&format!("{exe} --uninstall"))).unwrap();
        assert!(health.missing_files);
        assert_eq!(health.missing.iter().map(|m| m.role).collect::<Vec<_>>(), [RegisteredFile::DisplayIcon, RegisteredFile::Uninstaller]);
        assert!(health.missing.iter().all(|m| m.path == exe), "{health:?}");

        // 제거 프로그램은 있다.
        let uninstaller = tmp.path().join("unins000.exe");
        std::fs::write(&uninstaller, b"x").unwrap();
        let partly = assess(&removed, Some(&format!("\"{}\" /S", uninstaller.display()))).unwrap();
        assert_eq!((partly.missing_files, partly.missing.len()), (false, 1));

        // MSI이고 아이콘의 경로만 낡았다. `MsiExec.exe`는 근거로 쓰지 않는다.
        assert!(!assess(&removed, Some("MsiExec.exe /X{F2EA0000-0000-0000-0000-000000000000}")).unwrap().missing_files);
        let folder_gone = app(Some(exe.clone()), None, Some(text(tmp.path().join("Win Rust"))));
        assert!(assess(&folder_gone, Some("MsiExec.exe /X{F2EA0000-0000-0000-0000-000000000000}")).unwrap().missing_files);

        // 다른 실행 파일이 남아 있으면 쓸 수 있는 프로그램이다.
        let running = app(Some(exe.clone()), Some(text(uninstaller.clone())), None);
        assert!(!assess(&running, Some(&exe)).unwrap().missing_files);
    }

    #[test]
    fn does_not_judge_what_it_cannot_check() {
        assert_eq!(assess(&app(None, None, None), None), None);
        assert_eq!(assess(&app(Some(r"C:\Windows\Installer\{A}\icon.exe".into()), None, None), Some("rundll32.exe x.dll,Remove")), None);
        // 연결되어 있지 않은 드라이브
        let detached = ('D'..='Z').rev().map(|c| format!(r"{c}:\App\app.exe")).find(|p| !Path::new(&p[..3]).exists()).unwrap();
        assert_eq!(assess(&app(Some(detached.clone()), None, None), Some(&detached)), None);
        assert_eq!(assess(&app(Some("app.ico".into()), None, None), Some("setup.exe /x")), None);
    }
}
