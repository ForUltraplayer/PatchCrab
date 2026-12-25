//! @file portable.rs
//! @brief 무설치(포터블) 프로그램 폴더 탐색 · PE 버전 · Zone.Identifier 출처 결합

use crate::detect::pe_version;
use crate::detect::zone::{self, DownloadsOrigin};
use crate::state::{AppliedPortableVersion, normalize_exe_path_key};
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
    pub downloads_origin: Option<DownloadsOrigin>,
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

    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        let p = PathBuf::from(local).join("Programs");
        if p.is_dir() && seen.insert(p.to_string_lossy().to_ascii_lowercase()) {
            dirs.push((p, 3usize));
        }
    }
    for raw in user_dirs {
        let p = PathBuf::from(raw.trim().trim_matches('"'));
        if p.is_dir() && seen.insert(p.to_string_lossy().to_ascii_lowercase()) {
            dirs.push((p, 2usize));
        }
    }
    dirs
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
    let mut results = Vec::new();
    let mut seen_exe = HashSet::new();

    for (root, max_depth) in dirs {
        scan_dir_recursive(
            root,
            root,
            0,
            *max_depth,
            downloads_map,
            applied_versions,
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
            if depth < max_depth
                && !file_name.starts_with('.')
                && !is_hidden_dir(&entry)
                && !SKIP_DIRS.contains(&lower.as_str())
            {
                subdirs.push(path);
            }
        } else if path.is_file() {
            let is_exe = path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("exe"));
            if is_exe && !is_excluded_exe(&file_name) {
                let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
                exes.push((path, size));
            }
        }
    }

    if dir == root {
        // 루트에 직접 놓인 단일 실행 파일은 각각 별도 프로그램으로 취급한다.
        for (exe_path, _) in exes {
            let key = exe_path.to_string_lossy().to_ascii_lowercase();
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
        let key = chosen.to_string_lossy().to_ascii_lowercase();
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
            seen_exe,
            results,
        );
    }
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
    let norm_folder = zone::normalize_match_key(folder_name);
    if !norm_folder.is_empty()
        && let Some((path, _)) = exes.iter().find(|(p, _)| {
            let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or_default();
            zone::normalize_match_key(stem) == norm_folder
        })
    {
        return path.clone();
    }
    exes.iter()
        .max_by_key(|(_, size)| *size)
        .map(|(p, _)| p.clone())
        .expect("exes non-empty")
}

fn build_entry(
    exe_path: &Path,
    install_dir: &Path,
    folder_name: Option<&str>,
    downloads_map: &HashMap<String, DownloadsOrigin>,
    applied_versions: &HashMap<String, AppliedPortableVersion>,
) -> PortableRawEntry {
    let pe = pe_version::read_pe_metadata(exe_path);
    let stem = exe_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("app")
        .to_string();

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
            let cleaned = pe_version::strip_version_from_name(&raw_name);
            if cleaned != raw_name {
                (cleaned, Some(raw_name))
            } else {
                (raw_name, None)
            }
        }
    };

    let pe_version = pe.as_ref().and_then(|m| m.best_version());
    let version = pe_version
        .or_else(|| {
            let key = normalize_exe_path_key(&exe_path.to_string_lossy());
            let rec = applied_versions.get(&key)?;
            let actual_sha = crate::update::verify::compute_file_sha256(exe_path).ok()?;
            if actual_sha.eq_ignore_ascii_case(&rec.exe_sha256) {
                Some(rec.version.clone())
            } else {
                None
            }
        })
        .or_else(|| folder_name.and_then(pe_version::extract_version_from_name))
        .or_else(|| pe_version::extract_version_from_name(&stem));

    let publisher = pe.as_ref().and_then(|m| m.company_name.clone());

    let github_zone = zone::read_zone_identifier(exe_path).and_then(|z| {
        let (owner, repo, url) = zone::github_repo_from_zone(&z)?;
        Some((owner, repo, exe_path.to_string_lossy().to_string(), url))
    });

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
        downloads_origin,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skips_dot_and_backup_subdirectories() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();

        let hidden_prev = root.join(".sample-update-1234").join("previous").join("tools");
        fs::create_dir_all(&hidden_prev).unwrap();
        fs::write(hidden_prev.join("node.exe"), b"fake").unwrap();

        let backup_dir = root.join("MyApp").join("backup");
        fs::create_dir_all(&backup_dir).unwrap();
        fs::write(backup_dir.join("old.exe"), b"fake").unwrap();

        let runtime_dir = root.join("runtime");
        fs::create_dir_all(&runtime_dir).unwrap();
        fs::write(runtime_dir.join("python.exe"), b"fake").unwrap();

        let real_app = root.join("RealTool");
        fs::create_dir_all(&real_app).unwrap();
        fs::write(real_app.join("RealTool.exe"), b"fake").unwrap();

        let entries = scan_portable_dirs(&[(root.to_path_buf(), 3)], &HashMap::new());
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "RealTool");
    }

    #[test]
    fn uses_recorded_version_only_when_no_pe_and_hash_matches_and_strips_folder_version() {
        let tmp = tempfile::tempdir().unwrap();
        let app_dir = tmp.path().join("mirror-win64-v5.1");
        fs::create_dir_all(&app_dir).unwrap();
        let exe_path = app_dir.join("mirror.exe");
        let v52_bytes = b"fake-mirror-v5.2";
        fs::write(&exe_path, v52_bytes).unwrap();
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

        fs::write(&exe_path, b"external-modified").unwrap();
        let mismatched = scan_portable_dirs_with_versions(
            &[(tmp.path().to_path_buf(), 2)],
            &HashMap::new(),
            &applied,
        );
        assert_eq!(mismatched[0].version.as_deref(), Some("5.1"));
    }
}
