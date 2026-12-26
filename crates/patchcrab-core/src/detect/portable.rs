//! @file portable.rs
//! @brief 무설치(포터블) 프로그램 폴더 탐색 · PE 버전 · Zone.Identifier 출처 결합

use crate::detect::{pe_version, program, received};
use crate::detect::zone::{self, DownloadsOrigin};
use crate::model::{DownloadsFileKind, ManualAppRegistration, SiteOrigin, SiteOriginEvidence};
use crate::state::{AppliedPortableVersion, normalize_exe_path_key};
use crate::{PatchCrabError, Result};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct PortableRawEntry {
    pub name: String,
    pub id_seed_name: Option<String>,
    pub version: Option<String>,
    pub publisher: Option<String>,
    pub install_location: Option<String>,
    pub executable_path: String,
    pub github_zone: Option<(String, String, String, String)>, // (owner, repo, file_path, url)
    /// 파일 안에 제작자가 적은 업데이트 위치(소유자, 저장소)
    pub update_repo: Option<(String, String)>,
    pub downloads_origin: Option<DownloadsOrigin>,
    pub site_origin: Option<SiteOrigin>,
    pub manual_registered: bool,
    pub downloads_file: Option<DownloadsFileKind>,
}

const SKIP_DIRS: &[&str] = &[
    "node_modules",
    ".git",
    "__pycache__",
    "locales",
    "resources",
    "licenses",
    "cache",
    "logs",
    "temp",
    "tmp",
    "previous",
    "backup",
    "backups",
    "staging",
    "old",
    "rollback",
    "ext-runtime",
    "runtime",
];

const SKIP_EXE_PREFIXES: &[&str] = &[
    "unins",
    "uninstall",
    "setup",
    "update",
    "updater",
    "crash",
    "helper",
    "elevate",
    "vc_redist",
    "createdump",
    "squirrel",
    "createdmp",
];

/// 기본 `%LOCALAPPDATA%\Programs`와 사용자 지정 폴더 목록을 중복 제거해 돌려준다.
pub fn effective_portable_dirs(user_dirs: &[String]) -> Vec<(PathBuf, usize)> {
    let mut dirs = Vec::new();
    let mut seen = HashSet::new();

    #[cfg(not(windows))]
    for (path, depth) in default_dirs() {
        if path.is_dir() && seen.insert(path.to_string_lossy().into_owned()) {
            dirs.push((path, depth));
        }
    }
    #[cfg(windows)]
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        let p = PathBuf::from(local).join("Programs");
        if p.is_dir() && seen.insert(normalize_dir_key(&p)) {
            dirs.push((p, 3usize));
        }
    }
    for raw in user_dirs {
        let trimmed = raw.trim().trim_matches('"');
        let normalized = if trimmed.len() == 2
            && trimmed.as_bytes()[0].is_ascii_alphabetic()
            && trimmed.as_bytes()[1] == b':'
        {
            format!("{trimmed}\\")
        } else {
            trimmed.to_string()
        };
        let p = PathBuf::from(&normalized);
        if p.is_dir() && seen.insert(normalize_dir_key(&p)) {
            dirs.push((p, 2usize));
        }
    }
    dirs
}

/// 폴더째 설치하는 곳을 먼저 본다. `bin` 폴더의 링크가 가리키는 프로그램은 폴더 전체로 다루어야 한다.
#[cfg(not(windows))]
fn default_dirs() -> Vec<(PathBuf, usize)> {
    let home = std::env::var_os("HOME").map(PathBuf::from).filter(|h| h.is_absolute());
    let in_home = |name: &str, depth| home.as_ref().map(|h| (h.join(name), depth));
    [
        Some((PathBuf::from("/opt"), 3)),
        in_home("Applications", 2),
        in_home(".local/bin", 0),
        in_home("bin", 0),
        Some((PathBuf::from("/usr/local/bin"), 0)),
    ]
    .into_iter()
    .flatten()
    .collect()
}

fn normalize_dir_key(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let stripped = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    normalize_exe_path_key(stripped)
}

/// 경로가 드라이브 루트(`C:\`, `D:/`, `\\?\C:\`)인지 판별한다.
pub fn is_drive_root(path: &Path) -> bool {
    use std::path::Component;
    let mut has_root = false;
    for comp in path.components() {
        match comp {
            Component::Prefix(_) => {}
            Component::RootDir => has_root = true,
            Component::CurDir | Component::ParentDir | Component::Normal(_) => return false,
        }
    }
    has_root
}

/// 드라이브 루트 탐색 시 제외할 실제 Windows 시스템 경로 목록을 반환한다.
/// 폴더 이름 문자열이 아니라 환경 변수 기반 실제 경로와 해당 드라이브의 시스템 특수 폴더를 사용한다.
pub fn resolve_drive_root_system_exclusions(root: &Path) -> HashSet<String> {
    let mut excluded = HashSet::new();
    if !is_drive_root(root) {
        return excluded;
    }
    let sys_drive = std::env::var("SystemDrive")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(|s| format!("{}\\", s.trim().trim_end_matches(['\\', '/'])))
        .unwrap_or_else(|| r"C:\".to_string());
    let sys_root_base = PathBuf::from(&sys_drive);

    let win_dir = std::env::var("WINDIR")
        .or_else(|_| std::env::var("SystemRoot"))
        .map(PathBuf::from)
        .unwrap_or_else(|_| sys_root_base.join("Windows"));
    let prog_files = std::env::var("ProgramFiles")
        .map(PathBuf::from)
        .unwrap_or_else(|_| sys_root_base.join("Program Files"));
    let prog_files_x86 = std::env::var("ProgramFiles(x86)")
        .map(PathBuf::from)
        .unwrap_or_else(|_| sys_root_base.join("Program Files (x86)"));
    let prog_data = std::env::var("ProgramData")
        .map(PathBuf::from)
        .unwrap_or_else(|_| sys_root_base.join("ProgramData"));
    let users_dir = std::env::var("USERPROFILE")
        .ok()
        .and_then(|u| PathBuf::from(u).parent().map(Path::to_path_buf))
        .unwrap_or_else(|| sys_root_base.join("Users"));

    for sys_path in [
        win_dir,
        prog_files,
        prog_files_x86,
        prog_data,
        users_dir,
        root.join("$Recycle.Bin"),
        root.join("System Volume Information"),
    ] {
        excluded.insert(normalize_dir_key(&sys_path));
    }
    excluded
}

pub fn scan_portable_dirs(
    dirs: &[(PathBuf, usize)],
    downloads_map: &HashMap<String, DownloadsOrigin>,
) -> Vec<PortableRawEntry> {
    scan_portable_dirs_with_versions(dirs, downloads_map, &HashMap::new())
}

pub fn scan_portable_dirs_with_versions(
    dirs: &[(PathBuf, usize)],
    downloads_map: &HashMap<String, DownloadsOrigin>,
    applied_versions: &HashMap<String, AppliedPortableVersion>,
) -> Vec<PortableRawEntry> {
    scan_portable_dirs_with_exclusions(dirs, downloads_map, applied_versions, None)
}

fn scan_portable_dirs_with_exclusions(
    dirs: &[(PathBuf, usize)],
    downloads_map: &HashMap<String, DownloadsOrigin>,
    applied_versions: &HashMap<String, AppliedPortableVersion>,
    override_exclusions: Option<&HashSet<String>>,
) -> Vec<PortableRawEntry> {
    let mut results = Vec::new();
    let mut seen_exe = HashSet::new();

    for (root, max_depth) in dirs {
        let excluded_paths = match override_exclusions {
            Some(custom) => custom.clone(),
            None => resolve_drive_root_system_exclusions(root),
        };
        scan_dir_recursive(
            root,
            root,
            0,
            *max_depth,
            downloads_map,
            applied_versions,
            &excluded_paths,
            &mut seen_exe,
            &mut results,
        );
    }
    results
}

#[allow(clippy::too_many_arguments)]
fn scan_dir_recursive(
    root: &Path,
    dir: &Path,
    depth: usize,
    max_depth: usize,
    downloads_map: &HashMap<String, DownloadsOrigin>,
    applied_versions: &HashMap<String, AppliedPortableVersion>,
    excluded_paths: &HashSet<String>,
    seen_exe: &mut HashSet<String>,
    results: &mut Vec<PortableRawEntry>,
) {
    let Ok(read_dir) = fs::read_dir(dir) else {
        return;
    };

    let mut exes = Vec::new();
    let mut subdirs = Vec::new();

    for entry in read_dir.flatten() {
        let path = entry.path();
        let file_name = entry.file_name().to_string_lossy().to_string();
        if path.is_dir() {
            let lower = file_name.to_ascii_lowercase();
            let norm_path = normalize_dir_key(&path);
            if depth < max_depth
                && !excluded_paths.contains(&norm_path)
                && !file_name.starts_with('.')
                && !is_hidden_dir(&entry)
                && !SKIP_DIRS.contains(&lower.as_str())
            {
                subdirs.push(path);
            }
        } else if path.is_file() {
            if program::is_program_file(&path) && !is_excluded_exe(&file_name) && !is_managed_link(&path) {
                let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
                exes.push((path, size));
            }
        }
    }

    // Linux에서는 `이름-1.2.3/bin/이름`처럼 푸는 압축이 많다. 이때 프로그램 폴더는 `bin`의 위쪽이다.
    if cfg!(not(windows)) && dir != root && exes.is_empty() {
        exes = programs_in(&dir.join("bin"));
    }

    if dir == root {
        // 루트에 직접 놓인 단일 실행 파일은 각각 별도 프로그램으로 취급한다.
        for (exe_path, _) in exes {
            let key = file_key(&exe_path);
            if seen_exe.insert(key) {
                results.push(build_entry(
                    &exe_path,
                    dir,
                    None,
                    downloads_map,
                    applied_versions,
                ));
            }
        }
    } else if !exes.is_empty() {
        let folder_name = dir
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        let chosen = pick_primary_exe(&exes, folder_name);
        let key = file_key(&chosen);
        if seen_exe.insert(key) {
            results.push(build_entry(
                &chosen,
                dir,
                Some(folder_name),
                downloads_map,
                applied_versions,
            ));
        }
        // 실행 파일이 있는 폴더는 그 하위 디렉터리를 다시 앱으로 오인하지 않는다.
        return;
    }

    for sub in subdirs {
        scan_dir_recursive(
            root,
            &sub,
            depth + 1,
            max_depth,
            downloads_map,
            applied_versions,
            excluded_paths,
            seen_exe,
            results,
        );
    }
}

/// 같은 파일을 가리키는 링크를 두 번 세지 않게 한다.
fn file_key(path: &Path) -> String {
    let real = if cfg!(windows) { None } else { fs::canonicalize(path).ok() };
    normalize_exe_path_key(&real.as_deref().unwrap_or(path).to_string_lossy())
}

fn programs_in(dir: &Path) -> Vec<(PathBuf, u64)> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| program::is_program_file(path) && !is_managed_link(path))
        .filter(|path| !is_excluded_exe(&path.file_name().unwrap_or_default().to_string_lossy()))
        .map(|path| (path.clone(), fs::metadata(&path).map_or(0, |m| m.len())))
        .collect()
}

/// npm, uv, snap처럼 따로 조회하는 도구가 만든 링크. 이 도구들이 관리하는 파일은 바꾸지 않는다.
fn is_managed_link(path: &Path) -> bool {
    if cfg!(windows) || !path.is_symlink() {
        return false;
    }
    let real = fs::canonicalize(path).unwrap_or_default().to_string_lossy().into_owned();
    ["/node_modules/", "/uv/tools/", "/uv/python/", "/pipx/venvs/", "/flatpak/"].iter().any(|part| real.contains(part))
        || ["/snap/", "/usr/bin/", "/usr/lib/", "/usr/share/"].iter().any(|root| real.starts_with(root))
}

fn is_hidden_dir(entry: &fs::DirEntry) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
        entry
            .metadata()
            .is_ok_and(|m| (m.file_attributes() & FILE_ATTRIBUTE_HIDDEN) != 0)
    }
    #[cfg(not(windows))]
    {
        let _ = entry;
        false
    }
}

fn is_excluded_exe(file_name: &str) -> bool {
    let lower = file_name.to_ascii_lowercase();
    SKIP_EXE_PREFIXES.iter().any(|p| lower.starts_with(p))
        || lower.ends_with(".vshost.exe")
        || lower.contains("uninst")
}

fn pick_primary_exe(exes: &[(PathBuf, u64)], folder_name: &str) -> PathBuf {
    let folder = if cfg!(windows) { folder_name.to_string() } else { display_name(folder_name) };
    let norm_folder = zone::normalize_match_key(&folder);
    if !norm_folder.is_empty()
        && let Some((path, _)) = exes.iter().find(|(p, _)| {
            zone::normalize_match_key(&program::stem(p)) == norm_folder
        })
    {
        return path.clone();
    }
    exes.iter()
        .max_by_key(|(_, size)| *size)
        .map(|(p, _)| p.clone())
        .expect("exes non-empty")
}

/// 폴더나 파일 이름에서 버전과, Linux 배포 파일에 붙는 운영체제와 CPU 표시를 뺀 이름
fn display_name(raw: &str) -> String {
    let name = pe_version::strip_version_from_name(raw);
    if cfg!(windows) { name } else { pe_version::strip_version_from_name(&program::without_platform(&name)) }
}

/// 실행 파일에 들어 있는 이름과 버전. AppImage에서는 안에 든 desktop 파일의 값이다.
#[cfg(windows)]
fn read_update_repo(_path: &Path) -> Option<(String, String)> {
    None
}

#[cfg(not(windows))]
fn read_update_repo(path: &Path) -> Option<(String, String)> {
    super::appimage::read(path)?.update_repo
}

#[cfg(windows)]
fn read_metadata(path: &Path) -> Option<pe_version::PeMetadata> {
    pe_version::read_pe_metadata(path)
}

#[cfg(not(windows))]
fn read_metadata(path: &Path) -> Option<pe_version::PeMetadata> {
    let info = super::appimage::read(path)?;
    Some(pe_version::PeMetadata { product_name: info.name, product_version: info.version, ..Default::default() })
}

fn build_entry(
    exe_path: &Path,
    install_dir: &Path,
    folder_name: Option<&str>,
    downloads_map: &HashMap<String, DownloadsOrigin>,
    applied_versions: &HashMap<String, AppliedPortableVersion>,
) -> PortableRawEntry {
    let pe = read_metadata(exe_path);
    let stem = program::stem(exe_path);

    let (name, id_seed_name) = match pe
        .as_ref()
        .and_then(|m| m.product_name.clone())
        .filter(|s| !s.trim().is_empty() && !s.eq_ignore_ascii_case("unknown"))
    {
        Some(prod) => (prod, None),
        None => {
            let raw_name = folder_name
                .map(str::to_string)
                .unwrap_or_else(|| stem.clone());
            let cleaned = display_name(&raw_name);
            if cleaned != raw_name {
                (cleaned, Some(raw_name))
            } else {
                (raw_name, None)
            }
        }
    };

    let pe_version = pe.as_ref().and_then(|m| m.best_version());
    let recorded = || {
        let key = normalize_exe_path_key(&exe_path.to_string_lossy());
        let rec = applied_versions.get(&key)?;
        let actual_sha = crate::update::verify::compute_file_sha256(exe_path).ok()?;
        actual_sha.eq_ignore_ascii_case(&rec.exe_sha256).then(|| rec.version.clone())
    };
    // `~/.local/bin/이름`이 `이름-1.2.3` 파일을 가리키는 링크이면 버전은 가리키는 파일의 이름에 있다.
    let linked = || {
        let target = fs::canonicalize(exe_path).ok().filter(|_| exe_path.is_symlink())?;
        pe_version::extract_version_from_name(&program::stem(&target))
    };
    // Windows의 실행 파일에는 버전이 들어 있다. AppImage의 버전은 제작자가 적지 않거나 다르게 적을 때가 많아 기록한 해시를 먼저 쓴다.
    let version = if cfg!(windows) { pe_version.or_else(recorded) } else { recorded().or(pe_version) }
        .or_else(|| folder_name.and_then(pe_version::extract_version_from_name))
        .or_else(|| pe_version::extract_version_from_name(&stem))
        .or_else(linked);

    let publisher = pe.as_ref().and_then(|m| m.company_name.clone());

    let mut github_zone = None;
    let mut site_origin = None;
    if let Some(z) = zone::read_zone_identifier(exe_path) {
        if let Some((owner, repo, url)) = zone::github_repo_from_zone(&z) {
            github_zone = Some((owner, repo, exe_path.to_string_lossy().to_string(), url));
        } else if let Some((host, clean_url)) = zone::site_origin_from_zone(&z) {
            site_origin = Some(SiteOrigin {
                host,
                url: clean_url,
                evidence: SiteOriginEvidence::ZoneIdentifier {
                    file_path: exe_path.to_string_lossy().to_string(),
                },
            });
        }
    }

    let downloads_origin = zone::match_downloads_origin(
        downloads_map,
        folder_name,
        &name,
        version.as_deref(),
    )
    .or_else(|| zone::match_downloads_origin(downloads_map, folder_name, &stem, version.as_deref()));

    PortableRawEntry {
        name,
        id_seed_name,
        version,
        publisher,
        install_location: folder_name.map(|_| install_dir.to_string_lossy().to_string()),
        executable_path: exe_path.to_string_lossy().to_string(),
        github_zone,
        update_repo: read_update_repo(exe_path),
        downloads_origin,
        site_origin,
        manual_registered: false,
        downloads_file: received::classify_downloads_file(exe_path, pe.as_ref()),
    }
}

/// 사용자가 직접 등록하려고 선택한 파일 또는 폴더에서 주 실행 파일 경로와 설치 폴더를 결정한다.
/// 파일을 옮기거나 실행하지 않고 경로만 확인한다.
pub fn resolve_manual_registration_target(input_path: &Path) -> Result<(PathBuf, Option<PathBuf>)> {
    if !input_path.exists() {
        return Err(PatchCrabError::InvalidInput(msg!(PathNotFound, path = input_path.display())));
    }
    if input_path.is_file() {
        if !program::is_program_file(input_path) {
            return Err(PatchCrabError::InvalidInput(
                msg!(RegisterExeOrFolderOnly),
            ));
        }
        return Ok((input_path.to_path_buf(), None));
    }
    if input_path.is_dir() {
        fs::read_dir(input_path)?;
        let mut exes = programs_in(input_path);
        if cfg!(not(windows)) && exes.is_empty() {
            exes = programs_in(&input_path.join("bin"));
        }
        if exes.is_empty() {
            return Err(PatchCrabError::InvalidInput(msg!(FolderHasNoExe, path = input_path.display())));
        }
        let folder_name = input_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        let chosen = pick_primary_exe(&exes, folder_name);
        return Ok((chosen, Some(input_path.to_path_buf())));
    }
    Err(PatchCrabError::InvalidInput(
        msg!(RegisterExeOrFolderOnly),
    ))
}

/// 직접 등록된 무설치 항목을 `PortableRawEntry`로 변환한다.
pub fn build_manual_portable_entry(
    reg: &ManualAppRegistration,
    downloads_map: &HashMap<String, DownloadsOrigin>,
    applied_versions: &HashMap<String, AppliedPortableVersion>,
) -> PortableRawEntry {
    let exe_path = Path::new(&reg.executable_path);
    let install_dir = reg
        .install_location
        .as_deref()
        .map(Path::new)
        .or_else(|| exe_path.parent())
        .unwrap_or_else(|| Path::new(""));
    let folder_name = reg
        .install_location
        .as_deref()
        .and_then(|d| Path::new(d).file_name().and_then(|n| n.to_str()));

    let mut entry = if exe_path.is_file() {
        build_entry(exe_path, install_dir, folder_name, downloads_map, applied_versions)
    } else {
        let stem = program::stem(exe_path);
        PortableRawEntry {
            name: display_name(folder_name.unwrap_or(&stem)),
            id_seed_name: None,
            version: folder_name
                .and_then(pe_version::extract_version_from_name)
                .or_else(|| pe_version::extract_version_from_name(&stem)),
            publisher: None,
            install_location: reg.install_location.clone(),
            executable_path: reg.executable_path.clone(),
            github_zone: None,
            update_repo: None,
            downloads_origin: None,
            site_origin: None,
            manual_registered: true,
            downloads_file: None,
        }
    };
    if let Some(custom) = reg.name.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        entry.name = custom.to_string();
    }
    entry.install_location = reg.install_location.clone();
    entry.manual_registered = true;
    entry
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{exe_name, write_program};

    #[test]
    fn skips_dot_and_backup_subdirectories() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();

        let hidden_prev = root.join(".sample-update-1234").join("previous").join("tools");
        fs::create_dir_all(&hidden_prev).unwrap();
        write_program(&hidden_prev, "node", b"fake");

        let backup_dir = root.join("MyApp").join("backup");
        fs::create_dir_all(&backup_dir).unwrap();
        write_program(&backup_dir, "old", b"fake");

        let runtime_dir = root.join("runtime");
        fs::create_dir_all(&runtime_dir).unwrap();
        write_program(&runtime_dir, "python", b"fake");

        let real_app = root.join("RealTool");
        fs::create_dir_all(&real_app).unwrap();
        write_program(&real_app, "RealTool", b"fake");

        let entries = scan_portable_dirs(&[(root.to_path_buf(), 3)], &HashMap::new());
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "RealTool");
    }

    #[test]
    fn uses_recorded_version_only_when_no_pe_and_hash_matches_and_strips_folder_version() {
        let tmp = tempfile::tempdir().unwrap();
        let app_dir = tmp.path().join("mirror-win64-v5.1");
        fs::create_dir_all(&app_dir).unwrap();
        let exe_path = write_program(&app_dir, "mirror", b"fake-mirror-v5.2");
        let v52_sha = crate::update::verify::compute_file_sha256(&exe_path).unwrap();

        let base_entries = scan_portable_dirs(&[(tmp.path().to_path_buf(), 2)], &HashMap::new());
        assert_eq!(base_entries.len(), 1);
        assert_eq!(base_entries[0].name, "mirror-win64");
        assert_eq!(
            base_entries[0].id_seed_name.as_deref(),
            Some("mirror-win64-v5.1")
        );
        assert_eq!(base_entries[0].version.as_deref(), Some("5.1"));

        let key = normalize_exe_path_key(&exe_path.to_string_lossy());
        let mut applied = HashMap::new();
        applied.insert(
            key.clone(),
            AppliedPortableVersion {
                canonical_key: format!("portable:{key}"),
                executable_path: exe_path.to_string_lossy().to_string(),
                version: "v5.2".into(),
                exe_sha256: v52_sha,
                applied_at: "2026-12-25T00:00:00Z".into(),
            },
        );
        let matched = scan_portable_dirs_with_versions(
            &[(tmp.path().to_path_buf(), 2)],
            &HashMap::new(),
            &applied,
        );
        assert_eq!(matched[0].version.as_deref(), Some("v5.2"));
        assert_eq!(matched[0].name, "mirror-win64");

        write_program(&app_dir, "mirror", b"external-modified");
        let mismatched = scan_portable_dirs_with_versions(
            &[(tmp.path().to_path_buf(), 2)],
            &HashMap::new(),
            &applied,
        );
        assert_eq!(mismatched[0].version.as_deref(), Some("5.1"));
    }

    #[test]
    fn excludes_real_system_paths_on_drive_root_only_and_keeps_explicit_subdirs() {
        #[cfg(windows)]
        for root in [r"C:\", "D:/", r"\\?\C:\"] {
            assert!(is_drive_root(Path::new(root)), "{root}");
        }
        #[cfg(not(windows))]
        assert!(is_drive_root(Path::new("/")));
        assert!(!is_drive_root(Path::new("/opt")));
        assert!(!is_drive_root(Path::new(r"C:\Tools")));
        assert!(!is_drive_root(Path::new(r"C:\Program Files")));
        assert!(!is_drive_root(Path::new(r"C:\Users\Dev\Apps")));

        let tmp = tempfile::tempdir().unwrap();
        let fake_c = tmp.path();
        let sys_dirs = [
            "Windows",
            "Program Files",
            "Program Files (x86)",
            "ProgramData",
            "Users",
            "$Recycle.Bin",
            "System Volume Information",
        ];
        let mut exclusions = HashSet::new();
        for name in sys_dirs {
            let dir = fake_c.join(name).join("NestedApp");
            fs::create_dir_all(&dir).unwrap();
            write_program(&dir, "NestedApp", b"sys");
            exclusions.insert(normalize_dir_key(&fake_c.join(name)));
        }

        let sample_dir = fake_c.join("Sample-v1.0");
        fs::create_dir_all(&sample_dir).unwrap();
        write_program(&sample_dir, "Sample", b"portable");
        write_program(&fake_c, "RootTool", b"root");

        let from_root = scan_portable_dirs_with_exclusions(
            &[(fake_c.to_path_buf(), 2)],
            &HashMap::new(),
            &HashMap::new(),
            Some(&exclusions),
        );
        let mut names: Vec<String> = from_root.into_iter().map(|e| e.name).collect();
        names.sort();
        assert_eq!(names, vec!["RootTool", "Sample"]);

        // 시스템 경로 안이라도 사용자가 직접 하위 폴더를 지정하면 탐색한다.
        let explicit_pf = fake_c.join("Program Files").join("NestedApp");
        let from_explicit = scan_portable_dirs_with_exclusions(
            &[(explicit_pf, 2)],
            &HashMap::new(),
            &HashMap::new(),
            Some(&HashSet::new()),
        );
        assert_eq!(from_explicit.len(), 1);
        assert_eq!(from_explicit[0].name, "NestedApp");

        // 일반 폴더 안에 이름이 "Windows"나 "Users"인 폴더가 있으면 이름만 보고 제외하지 않는다.
        let custom_root = tmp.path().join("CustomPortableRoot");
        fs::create_dir_all(custom_root.join("Windows")).unwrap();
        write_program(&custom_root.join("Windows"), "WinTool", b"ok");
        fs::create_dir_all(custom_root.join("Users")).unwrap();
        write_program(&custom_root.join("Users"), "UserTool", b"ok");
        let non_sys = scan_portable_dirs_with_exclusions(
            &[(custom_root, 2)],
            &HashMap::new(),
            &HashMap::new(),
            Some(&resolve_drive_root_system_exclusions(Path::new(r"C:\Tools"))),
        );
        let mut non_sys_names: Vec<String> = non_sys.iter().map(|e| e.name.clone()).collect();
        non_sys_names.sort();
        assert_eq!(non_sys_names, vec!["Users", "Windows"]);
        let mut non_sys_exes: Vec<String> = non_sys
            .iter()
            .filter_map(|e| {
                Path::new(&e.executable_path)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(str::to_string)
            })
            .collect();
        non_sys_exes.sort();
        assert_eq!(non_sys_exes, [exe_name("UserTool"), exe_name("WinTool")]);
    }
}
