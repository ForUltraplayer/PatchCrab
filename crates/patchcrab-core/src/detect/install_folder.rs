//! @file install_folder.rs
//! @brief 등록 정보에 설치 폴더가 없는 프로그램의 폴더를 아이콘 · 제거 프로그램 · 시작 메뉴 바로 가기 · 실행 파일에서 찾는다
//!
//! 찾은 폴더는 `install_location`과 섞지 않는다. 그 값은 삭제할 파일과 백업할 폴더를 정하는 데도 쓰기 때문이다.
//! 찾은 폴더는 화면에 보여 주고, 실행 중인지 확인할 다른 근거가 없을 때만 쓴다.

use crate::detect::pe_version::is_helper_exe;
use crate::detect::portable::is_drive_root;
use crate::detect::zone::same_program_name;
use crate::model::{AppEntry, SourceKind};
use crate::paths;
use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};

const MAX_SHORTCUTS: usize = 5000;
const MAX_DEPTH: usize = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LocationSource {
    DisplayIcon,
    Uninstaller,
    StartMenu,
    Executable,
}

/// 등록 정보에 없어 다른 근거로 찾은 설치 폴더
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FoundLocation {
    pub path: String,
    pub source: LocationSource,
}

/// 시작 메뉴의 바로 가기 하나
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shortcut {
    pub name: String,
    pub target: PathBuf,
}

/// 여러 프로그램이 함께 쓰거나 설치 파일만 두는 폴더. 이 안의 파일로는 설치 폴더를 정하지 않는다.
const SHARED_INSIDE: [&str; 8] = [
    r"\package cache\",
    r"\installshield installation information\",
    r"\common files\",
    r"\windows\",
    r"\temp\",
    r"\downloads\",
    r"\start menu\",
    r"\windowsapps\",
];
/// 그 자체로는 프로그램 하나의 폴더가 아닌 곳
const SHARED_ITSELF: [&str; 7] =
    [r"\program files\", r"\program files (x86)\", r"\programs\", r"\local\", r"\roaming\", r"\programdata\", r"\desktop\"];

fn usable(dir: &Path) -> bool {
    let folder = paths::PathStyle::Windows.folder_key(&dir.to_string_lossy());
    dir.is_absolute()
        && !dir.components().any(|c| c == Component::ParentDir)
        && !is_drive_root(dir)
        && !SHARED_INSIDE.iter().any(|part| folder.contains(part))
        && !SHARED_ITSELF.iter().any(|end| folder.ends_with(end))
        && dir.is_dir()
}

/// `"C:\path\app.exe",0`과 `C:\path\app.exe,0`에서 파일 경로만 읽는다.
fn icon_file(raw: &str) -> &str {
    let raw = raw.trim();
    match raw.strip_prefix('"') {
        Some(rest) => rest.split('"').next().unwrap_or_default(),
        None => raw.rsplit_once(',').filter(|(_, index)| index.trim().parse::<i32>().is_ok()).map_or(raw, |(path, _)| path),
    }
    .trim()
}

/// 설치 폴더가 등록되지 않은 프로그램에 찾은 폴더를 적는다.
pub fn find_missing(apps: &mut [AppEntry]) {
    let missing = |app: &AppEntry| app.install_location.is_none() && app.sources.contains(&SourceKind::Registry);
    apps.iter_mut().for_each(|app| app.found_location = None);
    if !apps.iter().any(missing) {
        return;
    }
    let shortcuts = start_menu();
    apps.iter_mut().filter(|app| missing(app)).for_each(|app| {
        let uninstaller = crate::update::running::registered_uninstaller(app);
        app.found_location = find(app, uninstaller.as_deref(), &shortcuts);
    });
}

fn find(app: &AppEntry, uninstaller: Option<&Path>, shortcuts: &[Shortcut]) -> Option<FoundLocation> {
    let folder_of = |file: &Path| Some(file.parent()?.to_path_buf()).filter(|dir| file.is_file() && usable(dir));
    // `App\uninstall.exe`와 `App\bin\app.exe`이면 위쪽 폴더가 프로그램 전체이다.
    let remover = uninstaller
        .filter(|exe| !exe.file_name().is_some_and(|name| name.eq_ignore_ascii_case("msiexec.exe")))
        .and_then(folder_of);
    let widest = |dir: PathBuf| match &remover {
        Some(outer) if paths::folder_key(&dir.to_string_lossy()).starts_with(&paths::folder_key(&outer.to_string_lossy())) => outer.clone(),
        _ => dir,
    };
    let icon = app.display_icon.as_deref().map(|raw| Path::new(icon_file(raw))).and_then(folder_of).map(widest);
    let shortcut = || {
        let folders: Vec<PathBuf> = shortcuts
            .iter()
            .filter(|s| same_program_name(&s.name, &app.name) && !is_helper_exe(&s.target))
            .filter_map(|s| folder_of(&s.target))
            .collect();
        // 이름이 같은 바로 가기가 다른 폴더를 가리키면 어느 것이 이 프로그램인지 알 수 없다.
        let first = folders.first()?;
        let same = |dir: &PathBuf| paths::key(&dir.to_string_lossy()) == paths::key(&first.to_string_lossy());
        folders.iter().all(same).then(|| first.clone())
    };
    let (dir, source) = icon
        .map(|dir| (dir, LocationSource::DisplayIcon))
        .or_else(|| Some((remover.clone()?, LocationSource::Uninstaller)))
        .or_else(|| Some((shortcut()?, LocationSource::StartMenu)))
        .or_else(|| Some((folder_of(Path::new(app.executable_path.as_deref()?))?, LocationSource::Executable)))?;
    Some(FoundLocation { path: dir.to_string_lossy().into_owned(), source })
}

/// 모든 사용자와 현재 사용자의 시작 메뉴에 있는 바로 가기
fn start_menu() -> Vec<Shortcut> {
    if cfg!(not(windows)) {
        return Vec::new();
    }
    ["ProgramData", "APPDATA"]
        .iter()
        .filter_map(|name| Some(PathBuf::from(std::env::var_os(name)?).join(r"Microsoft\Windows\Start Menu\Programs")))
        .flat_map(|dir| shortcuts_in(&dir))
        .collect()
}

pub(crate) fn shortcuts_in(root: &Path) -> Vec<Shortcut> {
    let mut found = Vec::new();
    let mut pending = vec![(root.to_path_buf(), 0)];
    while let Some((dir, depth)) = pending.pop() {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            match entry.file_type() {
                Ok(kind) if kind.is_dir() && depth < MAX_DEPTH => pending.push((path, depth + 1)),
                Ok(kind) if kind.is_file() && path.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk")) => {
                    if found.len() >= MAX_SHORTCUTS {
                        return found;
                    }
                    let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                    let small = entry.metadata().is_ok_and(|m| m.len() <= 64 * 1024);
                    let target = small.then(|| std::fs::read(&path).ok()).flatten().and_then(|bytes| link_target(&bytes));
                    found.extend(target.map(|target| Shortcut { name, target }));
                }
                _ => {}
            }
        }
    }
    found
}

/// 바로 가기(`.lnk`)가 가리키는 이 PC의 파일. Microsoft의 MS-SHLLINK 형식에서 `LinkInfo`의 경로만 읽는다.
/// 네트워크 경로와, 실행할 때 Windows Installer가 경로를 정하는 바로 가기는 다루지 않는다.
fn link_target(bytes: &[u8]) -> Option<PathBuf> {
    const HEADER: usize = 0x4C;
    let u32_at = |at: usize| Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?) as usize);
    let u16_at = |at: usize| Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?));
    let flags = u32_at(0x14).filter(|_| u32_at(0) == Some(HEADER))?;
    let (has_id_list, has_link_info) = (flags & 1 != 0, flags & 2 != 0);
    if !has_link_info {
        return None;
    }
    let info = HEADER + if has_id_list { 2 + usize::from(u16_at(HEADER)?) } else { 0 };
    let (header_size, info_flags) = (u32_at(info + 4)?, u32_at(info + 8)?);
    if info_flags & 1 == 0 {
        return None;
    }
    let wide = |at: usize| {
        let units: Vec<u16> = (0..).map_while(|i| u16_at(at + i * 2).filter(|unit| *unit != 0)).take(1024).collect();
        String::from_utf16(&units).ok()
    };
    // 유니코드 경로가 없으면 PC의 글자표로 적혀 있다. 글자표를 모르므로 ASCII로만 된 경로를 읽는다.
    let narrow = |at: usize| {
        let text: Vec<u8> = bytes.get(at..)?.iter().copied().take_while(|b| *b != 0).take(1024).collect();
        String::from_utf8(text).ok().filter(|t| t.is_ascii())
    };
    let (base, suffix) = if header_size >= 0x24 {
        (wide(info + u32_at(info + 0x1C)?)?, wide(info + u32_at(info + 0x20)?)?)
    } else {
        (narrow(info + u32_at(info + 0x10)?)?, narrow(info + u32_at(info + 0x18)?)?)
    };
    Some(PathBuf::from(base + &suffix)).filter(|path| path.is_absolute())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// `LinkInfo`만 있는 바로 가기. `wide`이면 유니코드 경로를 함께 적는다.
    fn link(target: &str, wide: bool, id_list: usize) -> Vec<u8> {
        let mut bytes = vec![0u8; 0x4C];
        bytes[0] = 0x4C;
        bytes[0x14] = if id_list > 0 { 3 } else { 2 };
        if id_list > 0 {
            bytes.extend((id_list as u16).to_le_bytes());
            bytes.extend(vec![7u8; id_list]);
        }
        let header = if wide { 0x24usize } else { 0x1C };
        let ansi: Vec<u8> = if target.is_ascii() { target.bytes().chain([0]).collect() } else { vec![b'?', 0] };
        let unicode: Vec<u8> = target.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        let (base, suffix) = (header, header + ansi.len());
        let (base_wide, suffix_wide) = (suffix + 1, suffix + 1 + unicode.len());
        let fields = [suffix_wide + 2, header, 1, 0, base, 0, suffix, base_wide, suffix_wide];
        fields[..header / 4].iter().for_each(|n| bytes.extend((*n as u32).to_le_bytes()));
        bytes.extend(ansi);
        bytes.push(0);
        if wide {
            bytes.extend(unicode);
            bytes.extend([0, 0]);
        }
        bytes
    }

    #[cfg(windows)]
    #[test]
    fn reads_the_target_of_a_shortcut() {
        let target = |bytes: &[u8]| link_target(bytes).map(|p| p.to_string_lossy().into_owned());
        assert_eq!(target(&link(r"C:\Apps\Sample\Sample.exe", false, 0)).as_deref(), Some(r"C:\Apps\Sample\Sample.exe"));
        assert_eq!(target(&link(r"C:\프로그램\예시.exe", true, 40)).as_deref(), Some(r"C:\프로그램\예시.exe"));
        // 잘린 파일과 바로 가기가 아닌 파일
        let whole = link(r"C:\Apps\Sample\Sample.exe", true, 40);
        (0..whole.len()).for_each(|end| drop(link_target(&whole[..end])));
        assert_eq!(target(b"not a shortcut"), None);
        assert_eq!(target(&[]), None);
    }

    fn app(name: &str) -> AppEntry {
        serde_json::from_value(serde_json::json!({
            "id": "a", "canonical_key": "registry:a", "name": name, "publisher": null, "installed_version_raw": null,
            "installed_version_display": null, "latest_version_raw": null, "latest_version_display": null, "status": "needs_check",
            "status_reason": "", "management": "unmanaged", "sources": ["registry"], "install_location": null, "executable_path": null,
            "display_icon": null, "registry_arp_id": null, "winget": null, "github": null, "release": null, "candidates": [],
            "ignored": false, "skipped_version": null, "check_meta": crate::model::CheckMeta::default()
        }))
        .unwrap()
    }

    /// 임시 폴더는 `Temp` 아래라 실제로는 쓰지 않는 위치이다. 시험에서는 프로젝트의 `target` 아래에 만든다.
    fn folder() -> tempfile::TempDir {
        let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
        tempfile::tempdir_in(target.canonicalize().map_or(target, |p| PathBuf::from(p.to_string_lossy().trim_start_matches(r"\\?\")))).unwrap()
    }

    #[test]
    fn finds_a_folder_only_from_files_that_exist() {
        let root = folder();
        let touch = |rel: &str| {
            let path = root.path().join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, b"x").unwrap();
            path
        };
        let (exe, remover) = (touch("CapFrameX/CapFrameX.exe"), touch("Sample/uninstall.exe"));
        let inner = touch("Sample/bin/sample.exe");
        let (cached, helper) = (touch("Package Cache/{1}/CapFrameXBootstrapper.exe"), touch("Other/uninstall.exe"));
        let text = |path: &Path| path.to_string_lossy().into_owned();
        let found = |app: &AppEntry, uninstaller: Option<&Path>, shortcuts: &[Shortcut]| {
            find(app, uninstaller, shortcuts).map(|f| (PathBuf::from(f.path).strip_prefix(root.path()).unwrap().to_owned(), f.source))
        };

        // 실제 CapFrameX처럼 아이콘과 제거 프로그램이 모두 설치 파일 보관 폴더에 있다.
        let burn = AppEntry { display_icon: Some(format!("{},0", text(&cached))), ..app("CapFrameX") };
        let menu = [
            Shortcut { name: "CapFrameX".into(), target: exe.clone() },
            Shortcut { name: "Uninstall CapFrameX".into(), target: helper },
        ];
        assert_eq!(found(&burn, Some(&cached), &menu), Some(("CapFrameX".into(), LocationSource::StartMenu)));
        assert_eq!(found(&burn, Some(&cached), &[]), None);
        let twin = [menu[0].clone(), Shortcut { name: "CapFrameX".into(), target: inner.clone() }];
        assert_eq!(found(&burn, None, &twin), None, "가리키는 폴더가 둘이면 정하지 않는다.");

        let icon = AppEntry { display_icon: Some(format!("\"{}\",0", text(&inner))), ..app("Sample") };
        assert_eq!(found(&icon, Some(&remover), &[]), Some(("Sample".into(), LocationSource::DisplayIcon)));
        assert_eq!(found(&icon, None, &[]), Some(("Sample/bin".into(), LocationSource::DisplayIcon)));
        assert_eq!(found(&app("Sample"), Some(&remover), &[]), Some(("Sample".into(), LocationSource::Uninstaller)));
        let gone = AppEntry { display_icon: Some(text(&root.path().join("Gone/a.exe"))), ..app("Gone") };
        assert_eq!(found(&gone, None, &[]), None);
        let running = AppEntry { executable_path: Some(text(&exe)), ..app("X") };
        assert_eq!(found(&running, None, &[]), Some(("CapFrameX".into(), LocationSource::Executable)));
    }
}
