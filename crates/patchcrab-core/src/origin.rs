//! @file origin.rs
//! @brief 다운로드 출처 기록 저장 · 압축 내부 실행 파일 추출 · 후보 매칭 · 서명 캐시 · 출처 모름 묶음 판정

use crate::detect::portable;
use crate::detect::{pe_version, program};
use crate::detect::zone;
use crate::message::Message;
use crate::model::{
    AppEntry, LinkEvidence, ManagementChannel, OriginCandidate, OriginEvidenceCode, OriginKind, OriginMatchReason,
    OriginSummary, PackageManager, SCHEMA_VERSION, SignatureInfo, SignatureStatus, SiteOriginEvidence,
    SystemManager, UnknownOriginExcludedItem, UnknownOriginExclusion, UnknownOriginSummary,
};
use crate::state::write_json_atomic;
use crate::status;
use crate::update::verify;
use crate::version;
use crate::{PatchCrabError, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

const ORIGIN_EXTENSIONS: &[&str] = if cfg!(windows) {
    &["exe", "msi", "msix", "zip", "7z"]
} else {
    &["appimage", "deb", "zip", "gz", "tgz", "xz", "txz"]
};
const MAX_ZIP_SCAN_ENTRIES: usize = 20_000;
const MAX_INNER_EXES: usize = 32;
const SKIP_INNER_EXE_PREFIXES: &[&str] = &["unins", "uninstall", "crash", "vc_redist", "createdump"];
const GENERIC_INNER_EXES: &[&str] = &[
    "app.exe",
    "main.exe",
    "run.exe",
    "start.exe",
    "launcher.exe",
    "client.exe",
    "server.exe",
    "setup.exe",
    "install.exe",
];
const SKIP_SCAN_DIRS: &[&str] = &[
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

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OriginRecord {
    pub file_name: String,
    pub size_bytes: u64,
    pub sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub download_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub referrer_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub download_site: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub github_repo: Option<String>,
    pub first_seen_at: String,
    #[serde(default)]
    pub inner_executables: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileStatCacheEntry {
    pub size_bytes: u64,
    pub mtime_secs: i64,
    pub mtime_nanos: u32,
    pub sha256: String,
    #[serde(default)]
    pub inner_executables: Vec<String>,
}

pub const SIGNATURE_CACHE_VERSION: u32 = 2;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignatureCacheEntry {
    pub size_bytes: u64,
    pub mtime_secs: i64,
    pub mtime_nanos: u32,
    pub signature: SignatureInfo,
    #[serde(default)]
    pub check_version: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OriginRecordsFile {
    pub schema_version: String,
    #[serde(default)]
    pub records: Vec<OriginRecord>,
    #[serde(default)]
    pub file_stat_cache: HashMap<String, FileStatCacheEntry>,
    #[serde(default)]
    pub signature_cache: HashMap<String, SignatureCacheEntry>,
    #[serde(default)]
    pub first_seen_apps: BTreeMap<String, String>,
}

impl Default for OriginRecordsFile {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION.to_string(),
            records: Vec::new(),
            file_stat_cache: HashMap::new(),
            signature_cache: HashMap::new(),
            first_seen_apps: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CollectStats {
    pub scanned_files: usize,
    pub zone_matched: usize,
    pub hashed_files: usize,
    pub cache_hits: usize,
    pub inserted: usize,
    pub updated: usize,
}

#[derive(Debug)]
pub enum OriginLoadStatus {
    Missing,
    Loaded(OriginRecordsFile),
    Corrupt { error: String },
    ReadError(std::io::Error),
}

#[derive(Debug)]
pub struct OriginLoadForWrite {
    pub data: OriginRecordsFile,
    pub can_save: bool,
    pub warning: Option<Message>,
    pub backup_path: Option<PathBuf>,
}

pub struct OriginRecordStore(PathBuf);

impl OriginRecordStore {
    pub fn new(path: PathBuf) -> Self {
        Self(path)
    }

    pub fn load_status(&self) -> OriginLoadStatus {
        match fs::read(&self.0) {
            Ok(bytes) => match serde_json::from_slice::<OriginRecordsFile>(&bytes) {
                Ok(data) => OriginLoadStatus::Loaded(data),
                Err(err) => OriginLoadStatus::Corrupt {
                    error: err.to_string(),
                },
            },
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => OriginLoadStatus::Missing,
            Err(err) => OriginLoadStatus::ReadError(err),
        }
    }

    pub fn load(&self) -> Result<OriginRecordsFile> {
        match self.load_status() {
            OriginLoadStatus::Missing => Ok(OriginRecordsFile::default()),
            OriginLoadStatus::Loaded(data) => Ok(data),
            OriginLoadStatus::ReadError(err) => Err(PatchCrabError::Io(err)),
            OriginLoadStatus::Corrupt { error } => Err(PatchCrabError::InvalidInput(msg!(OriginRecordsUnreadable, detail = error))),
        }
    }

    pub fn load_readonly(&self) -> OriginRecordsFile {
        match self.load_status() {
            OriginLoadStatus::Loaded(data) => data,
            OriginLoadStatus::Missing
            | OriginLoadStatus::Corrupt { .. }
            | OriginLoadStatus::ReadError(_) => OriginRecordsFile::default(),
        }
    }

    pub fn load_or_recover_for_write(&self, now: DateTime<Utc>) -> OriginLoadForWrite {
        match self.load_status() {
            OriginLoadStatus::Missing => OriginLoadForWrite {
                data: OriginRecordsFile::default(),
                can_save: true,
                warning: None,
                backup_path: None,
            },
            OriginLoadStatus::Loaded(data) => OriginLoadForWrite {
                data,
                can_save: true,
                warning: None,
                backup_path: None,
            },
            OriginLoadStatus::ReadError(err) => OriginLoadForWrite {
                data: OriginRecordsFile::default(),
                can_save: false,
                warning: Some(msg!(OriginRecordsReadFailed, detail = err)),
                backup_path: None,
            },
            OriginLoadStatus::Corrupt { error } => {
                let stamp = now.format("%Y%m%dT%H%M%SZ").to_string();
                let parent = self.0.parent().unwrap_or_else(|| Path::new("."));
                let mut backup_name = format!("origin-records.broken-{stamp}.json");
                let mut backup_path = parent.join(&backup_name);
                let mut suffix = 1u32;
                while backup_path.exists() {
                    backup_name = format!("origin-records.broken-{stamp}-{suffix}.json");
                    backup_path = parent.join(&backup_name);
                    suffix += 1;
                }
                match fs::rename(&self.0, &backup_path) {
                    Ok(()) => OriginLoadForWrite {
                        data: OriginRecordsFile::default(),
                        can_save: true,
                        warning: Some(msg!(OriginRecordsCorrupt, backup_name = backup_name, detail = error)),
                        backup_path: Some(backup_path),
                    },
                    Err(rename_err) => OriginLoadForWrite {
                        data: OriginRecordsFile::default(),
                        can_save: false,
                        warning: Some(msg!(OriginRecordsBackupFailed, detail = rename_err)),
                        backup_path: None,
                    },
                }
            }
        }
    }

    pub fn save(&self, data: &OriginRecordsFile) -> Result<()> {
        write_json_atomic(&self.0, data)
    }
}

/// 지정한 폴더들에서 `Zone.Identifier`가 남은 설치·압축 파일을 찾아 출처 기록에 누적 저장한다.
/// 크기와 수정 시각이 같은 파일은 해시와 압축 내부 목록을 다시 계산하지 않으며, 원본이 삭제돼도 기존 기록은 유지한다.
pub fn collect_origin_records_in(
    dirs: &[(PathBuf, usize)],
    data: &mut OriginRecordsFile,
    now: DateTime<Utc>,
) -> CollectStats {
    let mut stats = CollectStats::default();
    let now_rfc3339 = now.to_rfc3339();
    let mut seen_paths = HashSet::new();
    let mut index_by_key: HashMap<(String, String), usize> = data
        .records
        .iter()
        .enumerate()
        .map(|(idx, r)| {
            (
                (r.sha256.to_ascii_lowercase(), r.file_name.to_ascii_lowercase()),
                idx,
            )
        })
        .collect();

    for (root, max_depth) in dirs {
        if !root.is_dir() {
            continue;
        }
        let excluded = portable::resolve_drive_root_system_exclusions(root);
        collect_dir_recursive(
            root,
            0,
            *max_depth,
            &excluded,
            &now_rfc3339,
            data,
            &mut index_by_key,
            &mut seen_paths,
            &mut stats,
        );
    }

    stats
}

#[allow(clippy::too_many_arguments)]
fn collect_dir_recursive(
    dir: &Path,
    depth: usize,
    max_depth: usize,
    excluded_paths: &HashSet<String>,
    now_rfc3339: &str,
    data: &mut OriginRecordsFile,
    index_by_key: &mut HashMap<(String, String), usize>,
    seen_paths: &mut HashSet<String>,
    stats: &mut CollectStats,
) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };

    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if depth >= max_depth {
                continue;
            }
            let dir_name = entry.file_name().to_string_lossy().to_string();
            let lower = dir_name.to_ascii_lowercase();
            let norm = crate::state::normalize_exe_path_key(&path.to_string_lossy());
            if excluded_paths.contains(&norm)
                || dir_name.starts_with('.')
                || is_hidden_entry(&entry)
                || SKIP_SCAN_DIRS.contains(&lower.as_str())
            {
                continue;
            }
            collect_dir_recursive(
                &path,
                depth + 1,
                max_depth,
                excluded_paths,
                now_rfc3339,
                data,
                index_by_key,
                seen_paths,
                stats,
            );
            continue;
        }
        if !path.is_file() {
            continue;
        }
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_default();
        if !ORIGIN_EXTENSIONS.contains(&ext.as_str()) {
            continue;
        }
        stats.scanned_files += 1;

        let path_key = crate::state::normalize_exe_path_key(&path.to_string_lossy());
        if !seen_paths.insert(path_key.clone()) {
            continue;
        }

        // 1. Zone.Identifier 및 URL 정리 확인 (없으면 해시/메타데이터 계산 전 즉시 건너뜀)
        let Some(zone_info) = zone::read_zone_identifier(&path) else {
            continue;
        };
        let download_url = zone_info
            .host_url
            .as_deref()
            .and_then(zone::sanitize_origin_url);
        let referrer_url = zone_info
            .referrer_url
            .as_deref()
            .and_then(zone::sanitize_origin_url);
        if download_url.is_none() && referrer_url.is_none() {
            continue;
        }
        stats.zone_matched += 1;

        let Some(file_name) = path.file_name().and_then(|n| n.to_str()).map(str::to_string) else {
            continue;
        };
        let Ok(meta) = fs::metadata(&path) else {
            continue;
        };
        let size_bytes = meta.len();
        let (mtime_secs, mtime_nanos) = read_mtime(&meta);

        // 2. 크기와 수정 시각이 일치하면 SHA-256과 압축 내부 실행 파일 목록을 재계산하지 않는다.
        let (sha256, inner_executables) = match data.file_stat_cache.get(&path_key) {
            Some(cached)
                if cached.size_bytes == size_bytes
                    && cached.mtime_secs == mtime_secs
                    && cached.mtime_nanos == mtime_nanos =>
            {
                stats.cache_hits += 1;
                (cached.sha256.clone(), cached.inner_executables.clone())
            }
            _ => {
                let Ok(hash) = verify::compute_file_sha256(&path) else {
                    continue;
                };
                stats.hashed_files += 1;
                let inner = inner_programs(&path, &ext);
                data.file_stat_cache.insert(
                    path_key,
                    FileStatCacheEntry {
                        size_bytes,
                        mtime_secs,
                        mtime_nanos,
                        sha256: hash.clone(),
                        inner_executables: inner.clone(),
                    },
                );
                (hash, inner)
            }
        };

        let github_repo = zone::github_repo_from_zone(&zone::ZoneInfo {
            referrer_url: referrer_url.clone(),
            host_url: download_url.clone(),
        })
        .map(|(owner, repo, _)| format!("{owner}/{repo}"));

        let download_site = referrer_url
            .as_deref()
            .or(download_url.as_deref())
            .and_then(zone::extract_url_host);

        let dedup_key = (sha256.to_ascii_lowercase(), file_name.to_ascii_lowercase());
        if let Some(&idx) = index_by_key.get(&dedup_key) {
            let existing = &mut data.records[idx];
            let mut changed = false;
            if existing.download_url.is_none() && download_url.is_some() {
                existing.download_url = download_url;
                changed = true;
            }
            if existing.referrer_url.is_none() && referrer_url.is_some() {
                existing.referrer_url = referrer_url;
                changed = true;
            }
            if existing.download_site.is_none() && download_site.is_some() {
                existing.download_site = download_site;
                changed = true;
            }
            if existing.github_repo.is_none() && github_repo.is_some() {
                existing.github_repo = github_repo;
                changed = true;
            }
            if existing.inner_executables.is_empty() && !inner_executables.is_empty() {
                existing.inner_executables = inner_executables;
                changed = true;
            }
            if changed {
                stats.updated += 1;
            }
        } else {
            let new_idx = data.records.len();
            data.records.push(OriginRecord {
                file_name,
                size_bytes,
                sha256,
                download_url,
                referrer_url,
                download_site,
                github_repo,
                first_seen_at: now_rfc3339.to_string(),
                inner_executables,
            });
            index_by_key.insert(dedup_key, new_idx);
            stats.inserted += 1;
        }
    }
}

#[cfg(windows)]
fn inner_programs(path: &Path, ext: &str) -> Vec<String> {
    if matches!(ext, "zip" | "7z") { extract_archive_executables(path) } else { Vec::new() }
}

/// Linux의 실행 파일에는 확장자가 없어 압축에 적힌 실행 권한으로 찾는다.
#[cfg(not(windows))]
fn inner_programs(path: &Path, _ext: &str) -> Vec<String> {
    crate::update::archive::program_names(path)
        .into_iter()
        .filter(|name| !SKIP_INNER_EXE_PREFIXES.iter().any(|p| name.to_ascii_lowercase().starts_with(p)))
        .take(MAX_INNER_EXES)
        .collect()
}

/// 압축 파일(`.zip`, `.7z`)을 해제하지 않고 내부의 실행 파일 이름만 추출한다.
pub fn extract_archive_executables(path: &Path) -> Vec<String> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    let raw_names = match ext.as_str() {
        "zip" => list_zip_entry_names(path),
        "7z" => list_7z_entry_names(path),
        _ => Vec::new(),
    };
    filter_inner_executables(raw_names)
}

fn list_zip_entry_names(path: &Path) -> Vec<String> {
    let Ok(file) = File::open(path) else {
        return Vec::new();
    };
    let Ok(mut archive) = zip::ZipArchive::new(file) else {
        return Vec::new();
    };
    let limit = archive.len().min(MAX_ZIP_SCAN_ENTRIES);
    let mut out = Vec::new();
    for i in 0..limit {
        if let Ok(entry) = archive.by_index_raw(i)
            && let Ok(name) = entry.name()
        {
            out.push(name.to_string());
        }
    }
    out
}

#[cfg(windows)]
fn list_7z_entry_names(path: &Path) -> Vec<String> {
    use std::os::windows::process::CommandExt;
    let sys_root = std::env::var("SystemRoot")
        .or_else(|_| std::env::var("WINDIR"))
        .unwrap_or_else(|_| r"C:\Windows".to_string());
    let tar_exe = Path::new(&sys_root).join("System32").join("tar.exe");
    let exe = if tar_exe.is_file() {
        tar_exe
    } else {
        PathBuf::from("tar.exe")
    };
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("-t").arg("-f").arg(path);
    cmd.creation_flags(CREATE_NO_WINDOW);
    let Ok(output) = cmd.output() else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::to_string)
        .collect()
}

#[cfg(not(windows))]
fn list_7z_entry_names(_path: &Path) -> Vec<String> {
    Vec::new()
}

fn filter_inner_executables(entries: Vec<String>) -> Vec<String> {
    let mut seen = BTreeMap::new();
    for raw in entries {
        let normalized = raw.replace('\\', "/");
        let base = normalized.rsplit('/').next().unwrap_or("").trim();
        if base.is_empty() {
            continue;
        }
        let lower = base.to_ascii_lowercase();
        if !lower.ends_with(".exe") {
            continue;
        }
        if SKIP_INNER_EXE_PREFIXES.iter().any(|p| lower.starts_with(p))
            || lower.ends_with(".vshost.exe")
            || lower.contains("uninst")
        {
            continue;
        }
        seen.entry(lower).or_insert_with(|| base.to_string());
        if seen.len() >= MAX_INNER_EXES {
            break;
        }
    }
    seen.into_values().collect()
}

/// 저장된 출처 기록과 프로그램 항목을 파일 이름 · 내부 실행 파일 이름 · 버전으로 대조해 후보를 반환한다.
/// 설치 파일의 SHA-256 해시는 설치된 실행 파일과 다르므로 매칭 근거로 사용하지 않는다.
pub fn match_origin_candidates(app: &AppEntry, records: &[OriginRecord]) -> Vec<OriginCandidate> {
    if records.is_empty() {
        return Vec::new();
    }
    let exe_file_name = app
        .executable_path
        .as_deref()
        .and_then(|p| Path::new(p).file_name().and_then(|n| n.to_str()))
        .map(|s| s.to_string());
    let exe_stem = app
        .executable_path
        .as_deref()
        .map(|p| program::stem(Path::new(p)));
    let folder_name = app
        .install_location
        .as_deref()
        .and_then(|p| Path::new(p).file_name().and_then(|n| n.to_str()))
        .map(|s| s.to_string());

    let norm_app = zone::normalize_match_key(&app.name);
    let norm_exe_stem = exe_stem
        .as_deref()
        .map(zone::normalize_match_key)
        .unwrap_or_default();

    let mut ranked: Vec<(u8, OriginCandidate)> = Vec::new();

    for rec in records {
        let rec_stem = &program::stem(Path::new(&rec.file_name));
        let rec_version = pe_version::extract_version_from_name(rec_stem);
        let versions_equal = match (app.installed_version_raw.as_deref(), rec_version.as_deref()) {
            (Some(inst), Some(rv)) => {
                version::compare_versions(inst, rv) == version::VersionCompare::Equal
            }
            _ => false,
        };

        let mut reasons = Vec::new();
        let mut best_rank = u8::MAX;

        // 1. 압축 내부 실행 파일 이름(+ 선택적 버전) 일치
        if let Some(exe_name) = exe_file_name.as_deref() {
            let exe_lower = exe_name.to_ascii_lowercase();
            let stem = program::stem(Path::new(exe_name));
            // Linux의 도구 이름은 `rg`나 `bat`처럼 짧은 것이 많지만, 짧은 이름은 다른 프로그램과 겹치므로 같은 기준을 쓴다.
            if stem.chars().count() >= 4
                && !GENERIC_INNER_EXES.contains(&exe_lower.as_str())
                && !GENERIC_INNER_EXES.contains(&format!("{exe_lower}.exe").as_str())
                && let Some(matched_inner) = rec
                    .inner_executables
                    .iter()
                    .find(|ie| ie.eq_ignore_ascii_case(exe_name))
            {
                if versions_equal && let Some(v) = &rec_version {
                    reasons.push(OriginMatchReason::ArchiveInnerExeAndVersion {
                        file_name: rec.file_name.clone(),
                        inner_exe: matched_inner.clone(),
                        version: v.clone(),
                    });
                    best_rank = best_rank.min(0);
                } else {
                    reasons.push(OriginMatchReason::ArchiveInnerExe {
                        file_name: rec.file_name.clone(),
                        inner_exe: matched_inner.clone(),
                    });
                    best_rank = best_rank.min(1);
                }
            }
        }

        // 2. 설치 폴더명과 아카이브/설치 파일 스템 정확 일치
        if let Some(folder) = folder_name.as_deref()
            && rec_stem.chars().count() >= 4
            && folder.trim().eq_ignore_ascii_case(rec_stem.trim())
        {
            reasons.push(OriginMatchReason::FolderNameExact {
                file_name: rec.file_name.clone(),
                folder_name: folder.to_string(),
            });
            best_rank = best_rank.min(2);
        }

        // 3. 정규화된 파일 이름(+ 선택적 버전) 일치
        let rec_norm = zone::normalize_match_key(rec_stem);
        if rec_norm.len() >= 4
            && (rec_norm == norm_app || (!norm_exe_stem.is_empty() && rec_norm == norm_exe_stem))
        {
            match (app.installed_version_raw.as_deref(), rec_version.as_deref()) {
                (Some(_), Some(v)) if versions_equal => {
                    reasons.push(OriginMatchReason::FileNameAndVersion {
                        file_name: rec.file_name.clone(),
                        version: v.to_string(),
                    });
                    best_rank = best_rank.min(3);
                }
                (Some(_), Some(_)) => {
                    // 양쪽에 버전이 있고 서로 다를 때는 이름 단독 후보로 올리지 않는다.
                }
                _ => {
                    reasons.push(OriginMatchReason::FileNameNormalized {
                        file_name: rec.file_name.clone(),
                    });
                    best_rank = best_rank.min(4);
                }
            }
        }

        if !reasons.is_empty() {
            ranked.push((
                best_rank,
                OriginCandidate {
                    file_name: rec.file_name.clone(),
                    github_repo: rec.github_repo.clone(),
                    download_site: rec.download_site.clone(),
                    download_url: rec.download_url.clone(),
                    referrer_url: rec.referrer_url.clone(),
                    first_seen_at: rec.first_seen_at.clone(),
                    extracted_version: rec_version,
                    reasons,
                },
            ));
        }
    }

    ranked.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| b.1.github_repo.is_some().cmp(&a.1.github_repo.is_some()))
            .then_with(|| b.1.first_seen_at.cmp(&a.1.first_seen_at))
            .then_with(|| a.1.file_name.to_lowercase().cmp(&b.1.file_name.to_lowercase()))
    });

    let mut dedup = HashSet::new();
    let mut out = Vec::new();
    for (_, cand) in ranked {
        let key = (
            cand.github_repo
                .as_deref()
                .map(str::to_ascii_lowercase)
                .unwrap_or_default(),
            cand.download_site
                .as_deref()
                .map(str::to_ascii_lowercase)
                .unwrap_or_default(),
            cand.file_name.to_ascii_lowercase(),
        );
        if dedup.insert(key) {
            out.push(cand);
        }
    }
    out
}

/// 프로그램의 확정 출처 또는 후보 출처를 코드값 기반 요약으로 계산한다.
pub fn compute_origin_summary(app: &AppEntry) -> OriginSummary {
    if let Some(gh) = &app.github {
        let evidence_code = match &gh.evidence {
            LinkEvidence::UserManual => OriginEvidenceCode::UserManual,
            LinkEvidence::RegistryUrl { .. } => OriginEvidenceCode::RegistryUrl,
            LinkEvidence::RegistryOwnerUrl { .. } => OriginEvidenceCode::RegistryOwnerUrl,
            LinkEvidence::ZoneIdentifier { .. } => OriginEvidenceCode::ZoneIdentifier,
            LinkEvidence::AppImageUpdate { .. } => OriginEvidenceCode::AppImageUpdate,
            LinkEvidence::DownloadsZoneIdentifier { .. } => {
                OriginEvidenceCode::DownloadsZoneIdentifier
            }
        };
        return OriginSummary {
            kind: OriginKind::Github,
            confirmed: true,
            repo: Some(gh.full_name.clone()),
            site: Some("github.com".to_string()),
            url: Some(gh.html_url.clone()),
            evidence_code,
        };
    }

    if let Some(wg) = &app.winget
        && !wg.package_id.is_empty()
    {
        return OriginSummary {
            kind: OriginKind::Winget,
            confirmed: true,
            repo: None,
            site: wg.source.clone().or_else(|| Some("winget".to_string())),
            url: None,
            evidence_code: OriginEvidenceCode::WingetPackage,
        };
    }

    if let Some(package) = app.system_package.as_ref().filter(|p| !p.local) {
        return OriginSummary {
            kind: match package.manager {
                SystemManager::Apt => OriginKind::Apt,
                SystemManager::Flatpak => OriginKind::Flatpak,
                SystemManager::Snap => OriginKind::Snap,
            },
            confirmed: package.origin.is_some(),
            repo: None,
            site: package.origin.clone(),
            url: None,
            evidence_code: OriginEvidenceCode::SystemPackage,
        };
    }

    if let Some(pkg) = &app.package {
        let (kind, evidence_code, site) = match pkg.manager {
            PackageManager::Npm => (OriginKind::Npm, OriginEvidenceCode::NpmGlobalFolder, "registry.npmjs.org"),
            PackageManager::Uv => (OriginKind::Uv, OriginEvidenceCode::UvToolReceipt, "pypi.org"),
        };
        let public = pkg.origin.is_public();
        return OriginSummary {
            kind,
            confirmed: public,
            repo: None,
            site: public.then(|| site.to_string()),
            url: public.then(|| match pkg.manager {
                PackageManager::Npm => format!("https://www.npmjs.com/package/{}", pkg.name),
                PackageManager::Uv => format!("https://pypi.org/project/{}/", pkg.name),
            }),
            evidence_code,
        };
    }

    if let Some(site) = &app.origin_site {
        let evidence_code = match site.evidence {
            SiteOriginEvidence::ZoneIdentifier { .. } => OriginEvidenceCode::SiteZoneIdentifier,
            SiteOriginEvidence::RegistryUrl { .. } => OriginEvidenceCode::SiteRegistryUrl,
        };
        return OriginSummary {
            kind: OriginKind::Site,
            confirmed: false,
            repo: None,
            site: Some(site.host.clone()),
            url: Some(site.url.clone()),
            evidence_code,
        };
    }

    if let Some(cand) = app.origin_candidates.first() {
        return OriginSummary {
            kind: OriginKind::Candidate,
            confirmed: false,
            repo: cand.github_repo.clone(),
            site: cand.download_site.clone(),
            url: cand.referrer_url.clone().or_else(|| cand.download_url.clone()),
            evidence_code: OriginEvidenceCode::OriginRecordCandidate,
        };
    }

    OriginSummary {
        kind: OriginKind::None,
        confirmed: false,
        repo: None,
        site: None,
        url: None,
        evidence_code: OriginEvidenceCode::None,
    }
}

/// 출처 모름 묶음에서 제외할 사유 코드를 반환한다.
/// 관리 채널(GitHub · winget · npm · uv)에 연결됐거나 무시된 항목은 대상이 아니므로 `None`을 반환한다.
pub fn compute_unknown_origin_exclusion(
    app: &AppEntry,
    hidden_keys: &BTreeSet<String>,
) -> Option<UnknownOriginExclusion> {
    if app.management_channel() != ManagementChannel::Unmanaged || app.ignored || app.received_file.is_some() {
        return None;
    }
    unknown_origin_exclusion_reason(app, hidden_keys)
}

/// 출처 모름 묶음에서 제외할 사유 코드를 반환한다.
/// 서명이 유효한 프로그램은 제외하지 않고 정렬 순서만 뒤로 둔다.
pub fn unknown_origin_exclusion_reason(
    app: &AppEntry,
    hidden_keys: &BTreeSet<String>,
) -> Option<UnknownOriginExclusion> {
    if status::is_game_entry(app) {
        return Some(UnknownOriginExclusion::Game);
    }
    if status::is_driver_entry(app) {
        return Some(UnknownOriginExclusion::Driver);
    }
    if status::is_windows_component_entry(app) || status::is_runtime_entry(app) {
        return Some(UnknownOriginExclusion::SystemComponent);
    }
    if hidden_keys.contains(&app.canonical_key) {
        return Some(UnknownOriginExclusion::HiddenByUser);
    }
    None
}

/// 연결되지 않은 프로그램에서 게임 · 드라이버 · 시스템 구성 요소 · 사용자가 숨긴 항목을 제외하고
/// 서명 없음 → 확인하지 못함 → 서명 있음 순서로 정렬한 출처 모름 목록과 집계를 반환한다.
pub fn classify_unknown_origin(
    apps: &[AppEntry],
    hidden_keys: &BTreeSet<String>,
) -> (Vec<AppEntry>, UnknownOriginSummary) {
    let mut shown = Vec::new();
    let mut summary = UnknownOriginSummary::default();

    for app in apps {
        if app.management_channel() != ManagementChannel::Unmanaged || app.ignored || app.received_file.is_some() {
            continue;
        }
        summary.total_unmanaged += 1;
        if let Some(reason) = unknown_origin_exclusion_reason(app, hidden_keys) {
            summary.excluded_total += 1;
            match reason {
                UnknownOriginExclusion::Game => summary.excluded_by_reason.game += 1,
                UnknownOriginExclusion::Driver => summary.excluded_by_reason.driver += 1,
                UnknownOriginExclusion::SystemComponent => {
                    summary.excluded_by_reason.system_component += 1
                }
                UnknownOriginExclusion::HiddenByUser => {
                    summary.excluded_by_reason.hidden_by_user += 1
                }
            }
            summary.excluded_items.push(UnknownOriginExcludedItem {
                id: app.id.clone(),
                name: app.name.clone(),
                publisher: app.publisher.clone(),
                reason,
            });
            continue;
        }

        match app.signature.as_ref().map(|s| s.status) {
            Some(SignatureStatus::Unsigned) => summary.unsigned += 1,
            Some(SignatureStatus::Valid) => summary.signed += 1,
            Some(SignatureStatus::Unchecked) | None => summary.unchecked += 1,
        }
        shown.push(app.clone());
    }

    shown.sort_by(|a, b| {
        signature_sort_rank(a.signature.as_ref())
            .cmp(&signature_sort_rank(b.signature.as_ref()))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.id.cmp(&b.id))
    });
    summary
        .excluded_items
        .sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    summary.shown = shown.len();

    (shown, summary)
}

fn signature_sort_rank(sig: Option<&SignatureInfo>) -> u8 {
    match sig.map(|s| s.status) {
        Some(SignatureStatus::Unsigned) => 0,
        Some(SignatureStatus::Unchecked) | None => 1,
        Some(SignatureStatus::Valid) => 2,
    }
}

/// 앱 목록의 실행 파일 서명 상태를 캐시 기반으로 채운다.
pub fn populate_signatures_with_cache(
    apps: &mut [AppEntry],
    cache: &mut HashMap<String, SignatureCacheEntry>,
    only_missing: bool,
) -> bool {
    let mut dirty = false;
    for app in apps {
        if only_missing && app.signature.is_some() {
            continue;
        }
        let exe = resolve_app_executable(app);
        let Some(exe_path) = exe else {
            app.signature = Some(verify::inspect_authenticode_signature(None));
            continue;
        };
        let path_obj = Path::new(&exe_path);
        let Ok(meta) = fs::metadata(path_obj) else {
            app.signature = Some(verify::inspect_authenticode_signature(Some(path_obj)));
            continue;
        };
        let size_bytes = meta.len();
        let (mtime_secs, mtime_nanos) = read_mtime(&meta);
        let cache_key = crate::state::normalize_exe_path_key(&exe_path);

        if let Some(cached) = cache.get(&cache_key)
            && cached.size_bytes == size_bytes
            && cached.mtime_secs == mtime_secs
            && cached.mtime_nanos == mtime_nanos
            && (cached.check_version >= SIGNATURE_CACHE_VERSION
                || cached.signature.status != SignatureStatus::Unsigned)
        {
            app.signature = Some(cached.signature.clone());
            continue;
        }

        let info = verify::inspect_authenticode_signature(Some(path_obj));
        cache.insert(
            cache_key,
            SignatureCacheEntry {
                size_bytes,
                mtime_secs,
                mtime_nanos,
                signature: info.clone(),
                check_version: SIGNATURE_CACHE_VERSION,
            },
        );
        app.signature = Some(info);
        dirty = true;
    }
    dirty
}

fn resolve_app_executable(app: &AppEntry) -> Option<String> {
    if let Some(ep) = app.executable_path.as_deref()
        && !ep.trim().is_empty()
    {
        return Some(ep.to_string());
    }
    let icon = app.display_icon.as_deref()?.trim();
    let path_part = if let Some(rest) = icon.strip_prefix('"') {
        rest.split('"').next().unwrap_or("")
    } else {
        icon.split(',').next().unwrap_or("")
    }
    .trim();
    if path_part.to_ascii_lowercase().ends_with(".exe") {
        Some(path_part.to_string())
    } else {
        None
    }
}

/// 크기와 수정 시각이 그대로인 파일의 저장된 SHA-256.
pub fn cached_file_sha256(path: &str, cache: &HashMap<String, FileStatCacheEntry>) -> Option<String> {
    let meta = fs::metadata(path).ok()?;
    let (mtime_secs, mtime_nanos) = read_mtime(&meta);
    cache
        .get(&crate::state::normalize_exe_path_key(path))
        .filter(|c| (c.size_bytes, c.mtime_secs, c.mtime_nanos) == (meta.len(), mtime_secs, mtime_nanos))
        .map(|c| c.sha256.clone())
}

/// 저장된 값이 없으면 파일을 읽어 계산하고 저장한다.
pub fn file_sha256(path: &str, cache: &mut HashMap<String, FileStatCacheEntry>) -> Option<String> {
    if let Some(sha256) = cached_file_sha256(path, cache) {
        return Some(sha256);
    }
    let meta = fs::metadata(path).ok()?;
    let sha256 = verify::compute_file_sha256(Path::new(path)).ok()?;
    let (mtime_secs, mtime_nanos) = read_mtime(&meta);
    cache.insert(
        crate::state::normalize_exe_path_key(path),
        FileStatCacheEntry {
            size_bytes: meta.len(),
            mtime_secs,
            mtime_nanos,
            sha256: sha256.clone(),
            inner_executables: Vec::new(),
        },
    );
    Some(sha256)
}

fn read_mtime(meta: &fs::Metadata) -> (i64, u32) {
    match meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()) {
        Some(dur) => (dur.as_secs() as i64, dur.subsec_nanos()),
        None => (0, 0),
    }
}

fn is_hidden_entry(entry: &fs::DirEntry) -> bool {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::sample;
    use crate::testing::exe_name;
    use crate::model::{
        AppStatus, CheckMeta, InstallerKind, ManagementChannel, SourceKind, UpdateRiskInfo,
    };
    use std::io::Write;
    use zip::write::SimpleFileOptions;
    use zip::ZipWriter;

    fn sample_unmanaged(id: &str, name: &str, exe: Option<&str>, sig: Option<SignatureInfo>) -> AppEntry {
        AppEntry {
            pin: None,
            id: id.into(),
            canonical_key: format!("reg:{id}"),
            name: name.into(),
            publisher: Some("Example Studio".into()),
            installed_version_raw: Some("1.0.0".into()),
            installed_version_display: Some("1.0.0".into()),
            latest_version_raw: None,
            latest_version_display: None,
            status: AppStatus::Untracked,
            status_reason: String::new(),
            status_reason_i18n: None,
            management: ManagementChannel::Unmanaged,
            sources: vec![SourceKind::Registry],
            install_location: None,
            executable_path: exe.map(str::to_string),
            display_icon: None,
            registry_arp_id: Some(format!(r"ARP\User\X64\{id}")),
            installer_kind: InstallerKind::Exe,
            owner_url_hint: None,
            winget: None,
            github: None,
            release: None,
            candidates: vec![],
            ignored: false,
            skipped_version: None,
            suggest_checked_at: None,
            earlier_result_at: None,
            suggest_eligible: true,
            disambiguator: None,
            disambiguator_i18n: None,
            protected: false,
            modified_warning: None,
            modified_warning_i18n: None,
            update_risk: UpdateRiskInfo::default(),
            installed_at: None,
            first_seen_at: None,
            signature: sig,
            origin: OriginSummary::default(),
            origin_site: None,
            origin_candidates: vec![],
            note: None,
            descriptions: vec![],
            origin_hidden: false,
            unknown_origin_exclusion: None,
            manual_registered: false,
            package: None,
            security: Default::default(),
            status_code: None,
            version_evidence: None,
            downloads_file: None,
            received_file: None,
            received_copies: Vec::new(),
            system_package: None,
            itself: false,
            no_update_file: false,
            executable_version: None,
            installed_release: None,
            own_version: None,
            install_scope: Default::default(),
            install_health: None,
            superseded_by: None,
            winget_unlinked: false,
            unlinked_winget_id: None,
            other_winget: None,
            found_location: None,
            setup: None,
            check_meta: CheckMeta::default(),
        }
    }

    #[test]
    fn collects_zone_records_caches_hash_dedups_and_keeps_after_delete() {
        let tmp = tempfile::tempdir().unwrap();
        let dl = tmp.path().join("Downloads");
        fs::create_dir_all(&dl).unwrap();

        let zip_path = dl.join("WidgetTool-v1.0.0-win-x64.zip");
        {
            let f = File::create(&zip_path).unwrap();
            let mut zw = ZipWriter::new(f);
            zw.start_file(format!("WidgetTool/{}", exe_name("WidgetCore")), SimpleFileOptions::default().unix_permissions(0o755))
                .unwrap();
            zw.write_all(b"exe-bytes").unwrap();
            zw.start_file(format!("WidgetTool/{}", exe_name("uninstall")), SimpleFileOptions::default().unix_permissions(0o755))
                .unwrap();
            zw.write_all(b"unins").unwrap();
            zw.finish().unwrap();
        }
        let ref_url = format!(
            "https://{}:{}@github.com/acme/widget-tool/releases/tag/v1.0.0?token=secret#frag",
            "demo", "placeholder"
        );
        verify::write_zone_identifier(
            &zip_path,
            &ref_url,
            "https://release-assets.githubusercontent.com/file.zip?X-Amz-Signature=deadbeef",
        )
        .unwrap();

        let msix_path = dl.join(if cfg!(windows) { "SampleApp-1.0.0.msix" } else { "SampleApp-1.0.0.AppImage" });
        fs::write(&msix_path, b"msix-payload").unwrap();
        verify::write_zone_identifier(
            &msix_path,
            "https://example.org/download?session=xyz#top",
            "https://cdn.example.org/SampleApp.msix?sig=123",
        )
        .unwrap();

        let no_zone = dl.join("NoZone.exe");
        fs::write(&no_zone, b"no-zone").unwrap();

        let mut data = OriginRecordsFile::default();
        let now = Utc::now();
        let first = collect_origin_records_in(&[(dl.clone(), 0)], &mut data, now);
        assert_eq!(first.zone_matched, 2);
        assert_eq!(first.hashed_files, 2);
        assert_eq!(first.inserted, 2);
        assert_eq!(data.records.len(), 2);

        let zip_rec = data
            .records
            .iter()
            .find(|r| r.file_name == "WidgetTool-v1.0.0-win-x64.zip")
            .unwrap();
        assert_eq!(zip_rec.github_repo.as_deref(), Some("acme/widget-tool"));
        assert_eq!(zip_rec.inner_executables, [exe_name("WidgetCore")]);
        assert!(
            !zip_rec.referrer_url.as_deref().unwrap().contains("token=")
                && !zip_rec.referrer_url.as_deref().unwrap().contains("placeholder")
                && !zip_rec.referrer_url.as_deref().unwrap().contains("#frag")
        );
        assert!(
            !zip_rec
                .download_url
                .as_deref()
                .unwrap()
                .contains("X-Amz-Signature")
        );

        // 재스캔 시 크기와 mtime이 같으므로 해시 재계산 0회, 중복 추가 0건
        let second = collect_origin_records_in(&[(dl.clone(), 0)], &mut data, now);
        assert_eq!(second.hashed_files, 0);
        assert_eq!(second.cache_hits, 2);
        assert_eq!(second.inserted, 0);
        assert_eq!(data.records.len(), 2);

        // 원본 파일을 삭제하고 다시 스캔해도 기존 기록은 유지된다.
        fs::remove_file(&zip_path).unwrap();
        fs::remove_file(&msix_path).unwrap();
        let third = collect_origin_records_in(&[(dl, 0)], &mut data, now);
        assert_eq!(third.zone_matched, 0);
        assert_eq!(data.records.len(), 2);
    }

    #[test]
    fn matches_origin_candidates_by_inner_exe_folder_or_name_never_hash() {
        let records = vec![OriginRecord {
            file_name: "PackedBundle-v1.0.0-win-x64.zip".into(),
            size_bytes: 1234,
            sha256: "deadbeef".into(),
            download_url: Some("https://release-assets.githubusercontent.com/packed.zip".into()),
            referrer_url: Some("https://github.com/acme/packed-bundle/releases/tag/v1.0.0".into()),
            download_site: Some("github.com".into()),
            github_repo: Some("acme/packed-bundle".into()),
            first_seen_at: "2026-12-25T00:00:00Z".into(),
            inner_executables: vec![exe_name("GadgetMain"), exe_name("app")],
        }];

        let mut app = sample_unmanaged(
            "gadget-11111111",
            "Gadget Helper",
            Some(&sample(&format!(r"C:\Portable\Gadget\{}", exe_name("GadgetMain")))),
            None,
        );
        let cands = match_origin_candidates(&app, &records);
        assert_eq!(cands.len(), 1);
        assert_eq!(cands[0].github_repo.as_deref(), Some("acme/packed-bundle"));
        assert!(matches!(
            cands[0].reasons[0],
            OriginMatchReason::ArchiveInnerExeAndVersion { .. }
        ));
        app.origin_candidates = cands;
        let summary = compute_origin_summary(&app);
        assert_eq!(summary.kind, OriginKind::Candidate);
        assert!(!summary.confirmed);
        assert_eq!(summary.evidence_code, OriginEvidenceCode::OriginRecordCandidate);
        // 후보만 있을 때는 업데이트 메서드를 고를 수 없어야 한다.
        assert!(crate::update::choose_update_method(&app).is_err());

        // 일반적인 실행 파일 이름(app.exe)만 같으면 후보로 올리지 않는다.
        let generic = sample_unmanaged(
            "generic-22222222",
            "Other Utility",
            Some(&sample(&format!(r"C:\Portable\Other\{}", exe_name("app")))),
            None,
        );
        assert!(match_origin_candidates(&generic, &records).is_empty());

        // 양쪽 모두 버전이 있는데 다르면 정규화 이름만 같아도 제외한다.
        let mut wrong_ver = sample_unmanaged("packed-33333333", "PackedBundle", None, None);
        wrong_ver.installed_version_raw = Some("9.9.9".into());
        assert!(match_origin_candidates(&wrong_ver, &records).is_empty());
    }

    #[test]
    fn classifies_unknown_origin_sorts_by_signature_and_separates_hide_from_ignore() {
        let mut game = sample_unmanaged("game-1", "Sample Game", None, None);
        game.registry_arp_id = Some(r"ARP\Machine\X64\Steam App 12345".into());

        let mut driver = sample_unmanaged("drv-1", "Sample USB Driver", None, None);
        driver.name = "Sample Audio Driver".into();

        let mut sys = sample_unmanaged("sys-1", "Update Health Tools", None, None);
        sys.publisher = Some("Microsoft Corporation".into());

        let signed = sample_unmanaged(
            "app-signed",
            "Alpha Signed",
            None,
            Some(SignatureInfo {
                status: SignatureStatus::Valid,
                signer: Some("Example Corp".into()),
                reason_code: None,
            }),
        );
        let unchecked = sample_unmanaged(
            "app-unchecked",
            "Beta Unchecked",
            None,
            Some(SignatureInfo {
                status: SignatureStatus::Unchecked,
                signer: None,
                reason_code: Some(crate::model::SignatureReasonCode::NoExecutable),
            }),
        );
        let unsigned = sample_unmanaged(
            "app-unsigned",
            "Gamma Unsigned",
            None,
            Some(SignatureInfo {
                status: SignatureStatus::Unsigned,
                signer: None,
                reason_code: None,
            }),
        );
        let hidden = sample_unmanaged("app-hidden", "Hidden Origin", None, None);
        let mut ignored = sample_unmanaged("app-ignored", "Ignored App", None, None);
        ignored.ignored = true;

        let mut hidden_keys = BTreeSet::new();
        hidden_keys.insert(hidden.canonical_key.clone());

        let (shown, summary) = classify_unknown_origin(
            &[game, driver, sys, signed, unchecked, unsigned, hidden.clone(), ignored],
            &hidden_keys,
        );
        assert_eq!(summary.total_unmanaged, 7);
        assert_eq!(summary.shown, 3);
        assert_eq!(summary.unsigned, 1);
        assert_eq!(summary.unchecked, 1);
        assert_eq!(summary.signed, 1);
        assert_eq!(summary.excluded_total, 4);
        assert_eq!(summary.excluded_by_reason.game, 1);
        assert_eq!(summary.excluded_by_reason.driver, 1);
        assert_eq!(summary.excluded_by_reason.system_component, 1);
        assert_eq!(summary.excluded_by_reason.hidden_by_user, 1);
        assert_eq!(
            shown.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(),
            vec!["app-unsigned", "app-unchecked", "app-signed"]
        );

        // 숨김 해제(되돌리기)하면 다시 목록에 나타난다.
        hidden_keys.remove(&hidden.canonical_key);
        let (restored, restored_summary) = classify_unknown_origin(&[hidden], &hidden_keys);
        assert_eq!(restored.len(), 1);
        assert_eq!(restored_summary.excluded_by_reason.hidden_by_user, 0);
    }

    #[test]
    fn filters_inner_executables_excluding_uninstallers_and_helpers() {
        let filtered = filter_inner_executables(vec![
            "App/MyTool.exe".into(),
            "App/mytool.exe".into(),
            "App/uninstall.exe".into(),
            "App/vc_redist.x64.exe".into(),
            "App/crashpad_handler.exe".into(),
            "App/README.md".into(),
            "Sub\\HelperCli.exe".into(),
        ]);
        assert_eq!(filtered, vec!["HelperCli.exe", "MyTool.exe"]);
    }

    #[cfg(windows)]
    #[test]
    fn collects_7z_inner_executables_via_system_tar() {
        let tmp = tempfile::tempdir().unwrap();
        let src_dir = tmp.path().join("src");
        let dl = tmp.path().join("Downloads");
        fs::create_dir_all(&src_dir).unwrap();
        fs::create_dir_all(&dl).unwrap();
        fs::write(src_dir.join("Tool7zCore.exe"), b"fake-7z-exe").unwrap();
        fs::write(src_dir.join("uninstall.exe"), b"fake-unins").unwrap();

        let archive_path = dl.join("Pack-v1.0.0.7z");
        let tar_exe = Path::new(r"C:\Windows\System32\tar.exe");
        let status = std::process::Command::new(tar_exe)
            .args([
                "--format=7zip",
                "-cf",
                archive_path.to_str().unwrap(),
                "-C",
                src_dir.to_str().unwrap(),
                "Tool7zCore.exe",
                "uninstall.exe",
            ])
            .status()
            .expect("run system tar.exe");
        assert!(status.success(), "tar.exe --format=7zip failed: {status}");

        verify::write_zone_identifier(
            &archive_path,
            "https://github.com/acme/pack-7z/releases/tag/v1.0.0?token=secret",
            "https://release-assets.githubusercontent.com/Pack-v1.0.0.7z?sig=abc",
        )
        .unwrap();

        let mut data = OriginRecordsFile::default();
        let stats = collect_origin_records_in(&[(dl, 0)], &mut data, Utc::now());
        assert_eq!(stats.inserted, 1);
        assert_eq!(data.records.len(), 1);
        assert_eq!(data.records[0].github_repo.as_deref(), Some("acme/pack-7z"));
        assert_eq!(data.records[0].inner_executables, vec!["Tool7zCore.exe"]);
    }

    #[test]
    fn preserves_corrupt_origin_records_as_broken_backup_and_warns() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("origin-records.json");
        let broken = "{ not-valid-json";
        fs::write(&path, broken).unwrap();

        let store = OriginRecordStore::new(path.clone());
        assert!(store.load().is_err());

        let now = DateTime::parse_from_rfc3339("2026-12-25T12:34:56Z")
            .unwrap()
            .with_timezone(&Utc);
        let loaded = store.load_or_recover_for_write(now);
        assert!(loaded.can_save);
        let warning = loaded.warning.expect("must warn on corrupt file");
        assert!(warning.to_string().contains("origin-records.broken-20261225T123456Z.json"));
        let backup = loaded.backup_path.expect("backup path must exist");
        assert_eq!(backup.parent(), path.parent());
        assert_eq!(fs::read_to_string(&backup).unwrap(), broken);
        assert!(!path.exists());

        store.save(&loaded.data).unwrap();
        assert!(path.is_file());
        assert_eq!(fs::read_to_string(&backup).unwrap(), broken);
    }

    #[test]
    fn skips_save_when_origin_records_read_fails() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("origin-records.json");
        #[cfg(windows)]
        {
            let original = r#"{"schema_version":"2.0","records":[]}"#;
            use std::os::windows::fs::OpenOptionsExt;
            fs::write(&path, original).unwrap();
            let lock = fs::OpenOptions::new()
                .read(true)
                .write(true)
                .share_mode(0)
                .open(&path)
                .unwrap();

            let store = OriginRecordStore::new(path.clone());
            let loaded = store.load_or_recover_for_write(Utc::now());
            assert!(!loaded.can_save);
            assert!(loaded.warning.is_some());
            assert!(loaded.backup_path.is_none());
            drop(lock);
            assert_eq!(fs::read_to_string(&path).unwrap(), original);
        }

        #[cfg(not(windows))]
        {
            fs::create_dir_all(&path).unwrap();
            let store = OriginRecordStore::new(path);
            let loaded = store.load_or_recover_for_write(Utc::now());
            assert!(!loaded.can_save);
            assert!(loaded.warning.is_some());
            assert!(loaded.backup_path.is_none());
        }
    }

    #[cfg(windows)]
    #[test]
    fn rechecks_legacy_unsigned_signature_cache_once_and_caches_v2() {
        let where_path = Path::new(r"C:\Windows\System32\where.exe");
        let where_meta = fs::metadata(where_path).unwrap();
        let (w_secs, w_nanos) = read_mtime(&where_meta);
        let where_key = crate::state::normalize_exe_path_key(&where_path.to_string_lossy());

        let tmp = tempfile::tempdir().unwrap();
        let unsigned_path = tmp.path().join("unsigned_cache_probe.exe");
        fs::copy(std::env::current_exe().unwrap(), &unsigned_path).unwrap();
        let uns_meta = fs::metadata(&unsigned_path).unwrap();
        let (u_secs, u_nanos) = read_mtime(&uns_meta);
        let uns_key = crate::state::normalize_exe_path_key(&unsigned_path.to_string_lossy());

        let legacy_json = serde_json::json!({
            "size_bytes": where_meta.len(),
            "mtime_secs": w_secs,
            "mtime_nanos": w_nanos,
            "signature": { "status": "unsigned" }
        });
        let legacy_where: SignatureCacheEntry = serde_json::from_value(legacy_json).unwrap();
        assert_eq!(legacy_where.check_version, 0);

        let legacy_uns_json = serde_json::json!({
            "size_bytes": uns_meta.len(),
            "mtime_secs": u_secs,
            "mtime_nanos": u_nanos,
            "signature": { "status": "unsigned" }
        });
        let legacy_uns: SignatureCacheEntry = serde_json::from_value(legacy_uns_json).unwrap();

        let mut cache = HashMap::new();
        cache.insert(where_key.clone(), legacy_where);
        cache.insert(uns_key.clone(), legacy_uns);

        let mut apps = vec![
            sample_unmanaged("where-1", "Where Tool", Some(r"C:\Windows\System32\where.exe"), None),
            sample_unmanaged(
                "uns-1",
                "Unsigned Probe",
                unsigned_path.to_str(),
                None,
            ),
        ];

        assert!(populate_signatures_with_cache(&mut apps, &mut cache, false));
        assert_eq!(
            apps[0].signature.as_ref().map(|s| s.status),
            Some(SignatureStatus::Valid)
        );
        assert!(apps[0].signature.as_ref().and_then(|s| s.signer.as_deref()).is_some());
        assert_eq!(cache[&where_key].check_version, SIGNATURE_CACHE_VERSION);

        assert_eq!(
            apps[1].signature.as_ref().map(|s| s.status),
            Some(SignatureStatus::Unsigned)
        );
        assert_eq!(cache[&uns_key].check_version, SIGNATURE_CACHE_VERSION);

        // Second pass hits the v2 cache without re-verifying.
        assert!(!populate_signatures_with_cache(&mut apps, &mut cache, false));
    }
}
