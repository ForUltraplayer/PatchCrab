//! @file lib.rs
//! @brief PatchCrab 핵심 라이브러리 진입점 · 공통 스캔/확인/상태 변경 오케스트레이션

#[macro_use]
pub mod message;
pub mod background;
pub mod catalog;
pub mod detect;
pub mod diagnostics;
pub mod github;
pub mod icons;
pub mod inspect;
pub mod install;
pub mod installed_release;
pub mod model;
pub mod origin;
pub mod paths;
pub mod product;
#[cfg(test)]
#[path = "../tests/common/program.rs"]
mod testing;
pub mod refresh;
pub mod releases;
pub mod risk;
pub mod security;
pub mod self_update;
pub mod setup;
pub mod state;
pub mod status;
pub mod uninstall;
pub mod update;
pub mod version;

use chrono::{DateTime, Utc};
use detect::winget_link;
use diagnostics::log::{Event, Log};
use github::{GitHubClient, ReleaseFileMatch, RepoCheckOutcome, SearchError};
use message::{Message, MessageCode};
use model::{
    AppConfig, AppEntry, AppStatus, InventorySnapshot, LinkEvidence, ManualAppRegistration,
    PackageManager, RegisterOutcome, RepoCandidate, RepoLink, SCHEMA_VERSION, ScanSummary,
    SourceKind, ToolScanError, UntrustedText, VersionEvidence, VersionPin, WingetCandidateReport, WingetInfo,
    WingetMatch,
};
use security::cache::SecurityCacheStore;
use security::fetch::{Endpoints, RefreshOptions};
use serde::{Deserialize, Serialize};
pub use state::ConfigEdit;
use state::{AppPaths, CacheStore, ConfigStore, InventoryStore};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use thiserror::Error;
use tokio::sync::Semaphore;

pub const DEFAULT_MIN_RELEASE_AGE_DAYS: u32 = 3;
pub const DEFAULT_CACHE_TTL_SECS: i64 = 3600;
const WINGET_DESC_CACHE_TTL_SECS: i64 = 7 * 24 * 3600;
const WINGET_DESC_BATCH_LIMIT: usize = 15;
const GITHUB_CONCURRENCY: usize = 6;
/// 한 번 확인할 때 파일 해시로 릴리스를 찾는 프로그램 수 상한. 프로그램 하나에 호출은 최대 1회이다.
const DIGEST_LOOKUP_LIMIT: usize = 10;
/// 이보다 오래된 apt 패키지 목록이면 새 버전이 빠져 있을 수 있다고 알린다.
const APT_INDEX_OLD_DAYS: i64 = 7;

/// `Display`는 기존 JSON `error` 필드와 같은 한국어 문장이다. 화면과 CLI는 [`PatchCrabError::message`]의 코드로 문장을 만든다.
#[derive(Debug, Error)]
#[error("{}", self.compat_message())]
pub enum PatchCrabError {
    Io(#[from] std::io::Error),
    Json(#[from] serde_json::Error),
    InvalidInput(Message),
    NotFound(Message),
    Command(Message),
    GitHub(Message),
    /// 다른 창이나 명령이 업데이트 · 삭제 · 되돌리기를 실행 중임
    Busy(Message),
}

impl PatchCrabError {
    fn compat_message(&self) -> Message {
        match self {
            Self::Io(e) => msg!(ErrorIo, detail = e),
            Self::Json(e) => msg!(ErrorJson, detail = e.to_string()),
            Self::InvalidInput(m) => msg!(ErrorInvalidInput, detail = m),
            Self::NotFound(m) => msg!(ErrorNotFound, detail = m),
            Self::Command(m) => msg!(ErrorCommand, detail = m),
            Self::GitHub(m) => msg!(ErrorGithub, detail = m),
            Self::Busy(m) => m.clone(),
        }
    }

    pub fn message(&self) -> Message {
        match self {
            // 프로그램 ID가 아닌 대상(업데이트 계획, 백업)은 안쪽 문장이 이미 대상을 밝힌다.
            Self::NotFound(m) if m.code != MessageCode::External => m.clone(),
            _ => self.compat_message(),
        }
    }
}

/// 데스크톱 명령은 오류를 코드와 값으로 화면에 넘긴다.
impl From<PatchCrabError> for Message {
    fn from(e: PatchCrabError) -> Self {
        e.message()
    }
}

pub type Result<T> = std::result::Result<T, PatchCrabError>;

/// 설치된 프로그램 전체를 탐지해 병합하고 설정(수동 연결, 무시, 건너뛰기)을 적용한다.
pub async fn scan_inventory(config: &AppConfig, now: DateTime<Utc>) -> (InventorySnapshot, Vec<Message>) {
    scan_inventory_with_paths(&AppPaths::resolve(), config, now).await
}

/// 지정한 `AppPaths`의 기록된 무설치 버전 정보를 반영해 설치된 프로그램 전체를 탐지한다.
pub async fn scan_inventory_with_paths(
    paths: &AppPaths,
    config: &AppConfig,
    now: DateTime<Utc>,
) -> (InventorySnapshot, Vec<Message>) {
    scan_inventory_with(paths, config, now, true).await
}

/// 목록이 없는 PC에서 처음 만드는 목록. 이미 설치되었는지 확인하는 데 쓰므로 오래 걸리는 파일 읽기는 다음 검색에 맡긴다.
pub async fn scan_for_first_use(paths: &AppPaths, config: &AppConfig) -> Result<InventorySnapshot> {
    let (snapshot, _) = scan_inventory_with(paths, config, Utc::now(), false).await;
    inspect::save_first(paths, snapshot)
}

/// `read_files`가 거짓이면 다운로드 폴더의 해시와 실행 파일의 서명을 새로 읽지 않는다. 처음 읽을 때는 1분 넘게 걸릴 수 있다.
async fn scan_inventory_with(
    paths: &AppPaths,
    config: &AppConfig,
    now: DateTime<Utc>,
    read_files: bool,
) -> (InventorySnapshot, Vec<Message>) {
    let mut warnings = Vec::new();
    let downloads_map = detect::zone::scan_downloads_zone_map();

    let registry_apps = detect::registry::scan_registry();
    // 확정한 winget ID는 전체 목록에 나오지 않아 따로 조회한다. 제거된 프로그램의 ID는 조회하지 않는다.
    let confirmed_ids = registry_apps
        .iter()
        .filter_map(|r| config.winget_ids.get(&format!("reg:{}", r.arp_id.to_ascii_lowercase())))
        .cloned()
        .collect();
    // npm · uv 명령은 winget 조회(약 1초)와 동시에 실행해 검색 시간을 늘리지 않는다.
    let system_tools = detect::system::Tools::default();
    let (winget, confirmed_winget, mut npm_tools, uv_tools, system_packages) = tokio::join!(
        detect::winget::scan_winget(),
        winget_link::query_installed_ids(confirmed_ids),
        detect::npm::scan_npm(),
        detect::uv::scan_uv(),
        detect::system::scan(&system_tools),
    );
    let winget_error = winget.error;
    if let Some(err) = &winget_error {
        warnings.push(err.clone());
    }

    let portable_dirs = detect::portable::effective_portable_dirs(&config.portable_dirs);
    let origin_store = origin::OriginRecordStore::new(paths.origin_records_path());
    let origin_load = origin_store.load_or_recover_for_write(now);
    let mut origin_data = origin_load.data;
    let can_save_origin = origin_load.can_save;
    if let Some(w) = origin_load.warning {
        warnings.push(w);
    }
    let mut origin_scan_dirs = Vec::new();
    if let Ok(profile) = std::env::var("USERPROFILE") {
        let dl = Path::new(&profile).join("Downloads");
        if dl.is_dir() {
            origin_scan_dirs.push((dl, 0usize));
        }
    }
    for (dir, _depth) in &portable_dirs {
        // 사용자 지정 탐색 폴더(기본 Programs 제외 여부는 portable_dirs의 포함 목록으로 동일하게 사용)
        let is_default_programs = std::env::var("LOCALAPPDATA")
            .ok()
            .is_some_and(|local| {
                let def = Path::new(&local).join("Programs");
                def.to_string_lossy().eq_ignore_ascii_case(&dir.to_string_lossy())
            });
        if !is_default_programs {
            origin_scan_dirs.push((dir.clone(), 2usize));
        }
    }
    if read_files {
        origin::collect_origin_records_in(&origin_scan_dirs, &mut origin_data, now);
    }

    let applied_versions = state::PortableVersionStore::new(paths.portable_versions_path())
        .load()
        .unwrap_or_default();
    let mut portable_apps = detect::portable::scan_portable_dirs_with_versions(
        &portable_dirs,
        &downloads_map,
        &applied_versions,
    );
    // 배포판 패키지가 설치한 파일은 그 패키지의 항목으로만 보여 준다.
    let files: Vec<&Path> = portable_apps
        .iter()
        .map(|p| Path::new(&p.executable_path))
        .chain(npm_tools.entries.iter().map(|t| t.install_path.as_path()))
        .collect();
    let owned = detect::system::owned_files(&system_tools, &files).await;
    portable_apps.retain(|p| !owned.contains(Path::new(&p.executable_path)));
    npm_tools.entries.retain(|t| !owned.contains(&t.install_path));
    for manual in &config.manual_apps {
        portable_apps.push(detect::portable::build_manual_portable_entry(
            manual,
            &downloads_map,
            &applied_versions,
        ));
    }

    let mut apps = detect::merge::merge_sources(
        registry_apps,
        winget.entries,
        portable_apps,
        &downloads_map,
        config,
    );
    let tool_scan_errors: Vec<ToolScanError> = [
        (PackageManager::Npm, npm_tools.error),
        (PackageManager::Uv, uv_tools.error),
    ]
    .into_iter()
    .filter_map(|(manager, code)| code.map(|code| ToolScanError { manager, code }))
    .collect();
    detect::merge::add_tool_packages(
        &mut apps,
        npm_tools.entries.into_iter().chain(uv_tools.entries).collect(),
        config,
    );
    detect::merge::add_system_packages(&mut apps, system_packages.entries, config);
    // 배포판은 보통 매일 목록을 새로 받는다. 자동 업데이트를 껐거나 오래 켜지 않은 PC에서만 알린다.
    if let Some(received) = detect::system::apt::index_time(&system_tools).filter(|t| now - *t > chrono::Duration::days(APT_INDEX_OLD_DAYS))
        && apps.iter().any(|a| a.system_package.as_ref().is_some_and(|p| p.manager == model::SystemManager::Apt))
    {
        warnings.push(msg!(AptIndexOld, date = received.with_timezone(&chrono::Local).format("%Y-%m-%d").to_string()));
    }
    for info in apps.iter_mut().filter_map(AppEntry::listed_winget_mut) {
        info.lookup_failed = !winget.upgrades_read;
        info.checked_at = winget.upgrades_read.then(|| now.to_rfc3339());
    }
    for app in &mut apps {
        if let Some(package_id) = config.winget_ids.get(&app.canonical_key)
            && winget_link::is_linkable(app)
            && let Some(result) = confirmed_winget.get(package_id)
        {
            attach_confirmed_winget(app, winget_link::match_installed(app, package_id, result), now);
        }
    }
    let history = update::HistoryStore::new(paths.history_path()).load().unwrap_or_default();
    detect::superseded::mark(&mut apps, &history, config);
    detect::received::apply(&mut apps, config);
    detect::pe_version::read_executable_versions(&mut apps);
    detect::install_health::check(&mut apps);
    detect::install_folder::find_missing(&mut apps);
    let release_digests = CacheStore::new(paths.cache_path())
        .load()
        .unwrap_or_default()
        .release_digests;
    for app in &mut apps {
        if let Some((link, path)) = version_unknown_file(app)
            && let Some(sha256) = origin::cached_file_sha256(path, &origin_data.file_stat_cache)
            && let Some(found) = release_digests
                .get(&github::release_digest_key(link.stable_name(), &sha256))
                .and_then(|c| c.found.clone())
        {
            set_version_from_release_file(app, found);
        }
    }
    let download_archives = detect::zone::collect_unmatched_download_archives(&downloads_map, &apps);

    for app in apps.iter_mut().filter(|a| a.github.is_none()) {
        if let Some(info) = app.winget.as_ref().filter(|w| w.lookup_failed) {
            let error = match info.confirmed_match {
                Some(_) => Some(msg!(WingetIdCheckFailed, package_id = &info.package_id)),
                None => winget_error.clone(),
            };
            app.check_meta.set_error(error);
        }
    }

    let now_rfc3339 = now.to_rfc3339();
    for app in &mut apps {
        let seen = origin_data
            .first_seen_apps
            .entry(app.canonical_key.clone())
            .or_insert_with(|| now_rfc3339.clone());
        app.first_seen_at = Some(seen.clone());
        app.origin_candidates = origin::match_origin_candidates(app, &origin_data.records);
    }
    if read_files {
        origin::populate_signatures_with_cache(&mut apps, &mut origin_data.signature_cache, false);
    }
    let security_cache = SecurityCacheStore::new(paths.security_cache_path()).load();
    for app in &mut apps {
        app.origin = origin::compute_origin_summary(app);
        app.unknown_origin_exclusion =
            origin::compute_unknown_origin_exclusion(app, &config.origin_hidden);
        security::refresh_app(app, &security_cache, config.min_release_age_days, now);
    }
    if can_save_origin && let Err(err) = origin_store.save(&origin_data) {
        warnings.push(msg!(OriginSaveFailed, detail = err));
    }
    finish_judgements(&mut apps, config);
    sort_apps(&mut apps);

    let snapshot = InventorySnapshot {
        schema_version: SCHEMA_VERSION.to_string(),
        scanned_at: now.to_rfc3339(),
        checked_at: None,
        min_release_age_days: config.min_release_age_days,
        winget_error: winget_error.as_ref().map(Message::to_string),
        winget_error_i18n: winget_error,
        tool_scan_errors,
        system_scan_errors: system_packages.errors,
        warnings: warnings.iter().map(Message::to_string).collect(),
        warnings_i18n: warnings.clone(),
        apps,
        download_archives,
    };
    (snapshot, warnings)
}

fn attach_confirmed_winget(app: &mut AppEntry, info: WingetInfo, now: DateTime<Utc>) {
    app.winget = Some(WingetInfo { checked_at: (!info.lookup_failed).then(|| now.to_rfc3339()), ..info });
    app.other_winget = None;
    if !app.sources.contains(&SourceKind::Winget) {
        app.sources.push(SourceKind::Winget);
    }
    app.management = app.management_channel();
}

/// 저장소는 연결했으나 버전을 읽지 못해 릴리스 파일의 해시와 대조할 실행 파일.
fn version_unknown_file(app: &AppEntry) -> Option<(&RepoLink, &str)> {
    if app.installed_version_raw.is_some() || app.received_file.is_some() {
        return None;
    }
    app.github.as_ref().zip(app.executable_path.as_deref())
}

fn set_version_from_release_file(app: &mut AppEntry, found: ReleaseFileMatch) {
    let Some(link) = &app.github else {
        return;
    };
    let raw = version::tag_version(&found.tag).to_string();
    app.version_evidence = Some(VersionEvidence::ReleaseDigest {
        repo: link.stable_name().to_string(),
        tag: found.tag,
        file_name: found.file_name,
    });
    app.installed_version_display = Some(version::display_version(&raw));
    app.installed_version_raw = Some(raw);
}

/// 스캔 결과에서 GitHub 연결(및 소유자 URL 기반 저장소)의 최신 릴리스를 확인한다.
/// `only_id`가 주어지면 해당 ID만 갱신하고 나머지는 기존 스냅샷 상태를 유지한다.
pub async fn check_updates(
    paths: &AppPaths,
    config: &AppConfig,
    existing: Option<InventorySnapshot>,
    only_id: Option<&str>,
    force: bool,
    rescan: bool,
    on_progress: Option<&(dyn Fn(Message) + Send + Sync)>,
) -> Result<(InventorySnapshot, ScanSummary)> {
    let single = only_id.map(|id| {
        let mut s = HashSet::new();
        s.insert(id.to_string());
        s
    });
    check_updates_with_filter(paths, config, existing, single.as_ref(), force, rescan, on_progress).await
}

/// 확인의 시작과 끝을 로그에 남긴다.
async fn check_updates_with_filter(
    paths: &AppPaths,
    config: &AppConfig,
    existing: Option<InventorySnapshot>,
    only_ids: Option<&HashSet<String>>,
    force: bool,
    rescan: bool,
    on_progress: Option<&(dyn Fn(Message) + Send + Sync)>,
) -> Result<(InventorySnapshot, ScanSummary)> {
    let log = Log::new(paths);
    log.write(&Event::CheckStarted { force, rescan, only: only_ids.map_or(0, HashSet::len) });
    let started = std::time::Instant::now();
    let result = run_check(paths, config, existing, only_ids, force, rescan, on_progress).await;
    let elapsed_ms = started.elapsed().as_millis() as u64;
    match &result {
        Ok((snapshot, summary)) => log.write(&Event::CheckFinished {
            elapsed_ms,
            apps: snapshot.apps.len(),
            outdated: summary.outdated,
            rate_limited: snapshot.apps.iter().any(|a| a.check_meta.stale_due_to_rate_limit),
            winget_error: snapshot.winget_error_i18n.as_ref(),
            warnings: &snapshot.warnings_i18n,
        }),
        Err(e) => log.write(&Event::CheckFailed { elapsed_ms, reason: e.message() }),
    }
    result
}

async fn run_check(
    paths: &AppPaths,
    mut config: &AppConfig,
    existing: Option<InventorySnapshot>,
    only_ids: Option<&HashSet<String>>,
    force: bool,
    rescan: bool,
    on_progress: Option<&(dyn Fn(Message) + Send + Sync)>,
) -> Result<(InventorySnapshot, ScanSummary)> {
    let now = Utc::now();
    let moved_config;
    let mut moves = Vec::new();
    let (mut snapshot, scan_warnings) = if rescan || existing.is_none() {
        if let Some(cb) = on_progress {
            cb(msg!(ProgressListing));
        }
        match existing {
            // 등록 키가 바뀐 프로그램이 있으면 설정도 새 키로 옮겨 저장한다.
            Some(previous) => {
                let mut moved = config.clone();
                let (snapshot, warnings, renames) = refresh::rescan(paths, &mut moved, previous, now, true).await?;
                (moved_config, moves) = (moved, renames);
                config = &moved_config;
                (snapshot, warnings)
            }
            None => scan_inventory_with_paths(paths, config, now).await,
        }
    } else {
        let mut snap = existing.unwrap();
        // 수동 연결·무시·건너뛰기 등 최신 설정을 즉시 반영한다.
        for app in &mut snap.apps {
            detect::merge::apply_config_overrides(app, config);
        }
        detect::received::apply(&mut snap.apps, config);
        // 프로그램이 그사이 스스로 업데이트했을 수 있다.
        detect::pe_version::read_executable_versions(&mut snap.apps);
        detect::install_health::check(&mut snap.apps);
        (snap, Vec::new())
    };

    if let Some(target_ids) = only_ids
        && let Some(missing) = target_ids
            .iter()
            .find(|id| !snapshot.apps.iter().any(|a| &a.id == *id))
    {
        return Err(PatchCrabError::NotFound(Message::external(missing)));
    }

    let cache_store = CacheStore::new(paths.cache_path());
    let cache = cache_store.load().unwrap_or_default();
    let client = Arc::new(GitHubClient::new(cache, DEFAULT_CACHE_TTL_SECS)?);
    if let Some(cb) = on_progress {
        if client.has_token() {
            cb(msg!(ProgressTokenUsed));
        } else {
            cb(msg!(ProgressAnonymous));
        }
    }

    let mut targets: Vec<usize> = snapshot
        .apps
        .iter()
        .enumerate()
        .filter(|(_, app)| match only_ids {
            Some(ids) => ids.contains(&app.id),
            None => !app.ignored && app.received_file.is_none(),
        })
        .filter(|(_, app)| {
            app.github.is_some()
                || (!config.unlinked.contains(&app.canonical_key)
                    && app.pending_owner_url().is_some())
        })
        .map(|(idx, _)| idx)
        .collect();
    oldest_check_first(&snapshot.apps, &mut targets);

    if let Some(cb) = on_progress {
        cb(msg!(ProgressCheckingRepos, count = targets.len()));
    }

    // 먼저 지우는 업데이트는 `모두 선택`에서 빠져야 하므로 계획을 만들기 전에 확인한다. GitHub 확인과 동시에 실행한다.
    let winget_targets: Vec<_> = snapshot
        .apps
        .iter()
        .filter(|app| only_ids.map_or(!app.ignored, |ids| ids.contains(&app.id)))
        .filter_map(detect::winget_manifest::target)
        .filter(|(_, winget)| winget.available_version.is_some())
        .collect();
    let winget_client = Arc::clone(&client);
    let winget_checks = tokio::spawn(async move {
        let source = detect::winget_manifest::WingetCheckSource {
            client: Some(&winget_client),
            cache_dir: None,
            winget_exe: Some(update::sys::resolve_winget_exe()),
        };
        detect::winget_manifest::check_updates(winget_targets, source).await
    });

    let sem = Arc::new(Semaphore::new(GITHUB_CONCURRENCY));
    let mut handles = Vec::with_capacity(targets.len());

    for idx in targets {
        let app = snapshot.apps[idx].clone();
        let client_ref = Arc::clone(&client);
        let sem_ref = Arc::clone(&sem);
        let include_pre = config.include_prerelease;
        // 정한 순서대로 시작하도록 자리가 난 뒤에 작업을 만든다.
        let permit = sem_ref.acquire_owned().await.expect("semaphore closed");
        handles.push(tokio::spawn(async move {
            let _permit = permit;
            let outcome = check_single_app(&client_ref, &app, include_pre, force).await;
            (idx, outcome)
        }));
    }

    let mut extra_warnings = scan_warnings;
    let mut rate_limited_seen = false;
    for handle in handles {
        let (idx, outcome) = handle
            .await
            .map_err(|e| PatchCrabError::GitHub(msg!(AsyncTaskFailed, detail = e)))?;
        let app = &mut snapshot.apps[idx];
        match outcome {
            SingleCheckResult::Resolved {
                link,
                release_outcome,
            } => {
                let mut updated_link = link;
                if release_outcome.archived.is_some() {
                    updated_link.archived = release_outcome.archived;
                }
                if release_outcome.error.is_none() {
                    updated_link.packages = release_outcome.tag_packages.clone();
                }
                if let Some(desc) = release_outcome
                    .repo_description
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    upsert_description(
                        &mut app.descriptions,
                        UntrustedText::github_repo_description(desc.to_string()),
                    );
                }
                app.github = Some(updated_link);
                apply_release_outcome(app, release_outcome, now);
                if app.check_meta.stale_due_to_rate_limit {
                    rate_limited_seen = true;
                }
            }
            SingleCheckResult::NotLinked { error } => {
                if error.is_some() {
                    app.check_meta.set_error(error);
                }
            }
        }
    }

    let winget_checks = winget_checks
        .await
        .map_err(|e| PatchCrabError::Command(msg!(AsyncTaskFailed, detail = e)))?;
    for app in &mut snapshot.apps {
        if let Some(check) = winget_checks.get(&app.id)
            && let Some(winget) = app.listed_winget_mut()
        {
            winget.upgrade_behavior = check.behavior;
            winget.installer = check.installer;
            winget.installer_locales = check.installer_locales.clone();
            winget.found_by_id = check.found_by_id;
            winget.installer_repo = check.installer_repo.clone();
        }
    }

    detect::system::check_updates(&detect::system::Tools::default(), &mut snapshot.apps, only_ids, now).await;

    if rate_limited_seen {
        extra_warnings.push(
            msg!(RateLimitKeptPrevious),
        );
    }

    identify_unknown_versions(paths, &mut snapshot.apps, only_ids, &client, now).await;
    // 릴리스 파일 이름까지 알아야 이름이 다른 이전 파일을 찾을 수 있다.
    detect::received::apply(&mut snapshot.apps, config);

    // 사용자가 설정에서 켠 경우에만 미매칭 다운로드 보관함의 최신 릴리스를 조회한다.
    if config.show_download_archives {
        for arch in &mut snapshot.download_archives {
            if let Some((owner, repo)) = split_full_name(&arch.github_full_name) {
                let outcome = client.fetch_repo_and_release(owner, repo, None, config.include_prerelease, force).await;
                if let Some(rel) = outcome.release {
                    arch.latest_version = Some(rel.display_version.clone());
                    arch.latest_release_url = Some(rel.html_url.clone());
                    arch.has_update = match arch.extracted_version.as_deref() {
                        Some(inst) => matches!(
                            version::compare_versions(inst, rel.version_raw()),
                            version::VersionCompare::Older
                        ),
                        None => false,
                    };
                }
            }
        }
    }

    // 보안 자료는 릴리스 확인이 끝난 뒤 조회해 GitHub 호출 한도를 먼저 쓰지 않는다.
    if let Some(cb) = on_progress {
        cb(msg!(ProgressSecurity));
    }
    let security_store = SecurityCacheStore::new(paths.security_cache_path());
    let mut security_cache = security_store.load();
    security::fetch::refresh(
        &mut security_cache,
        &snapshot.apps,
        &client,
        Endpoints::default(),
        RefreshOptions {
            only_ids,
            force_latest: force,
            latest_ttl_secs: DEFAULT_CACHE_TTL_SECS,
            now,
        },
    )
    .await?;
    security_store.save(&mut security_cache)?;

    let history = update::HistoryStore::new(paths.history_path()).load().unwrap_or_default();
    status::mark_unchanged(&mut snapshot.apps, &history);
    installed_release::InstalledReleaseStore::new(paths.installed_releases_path()).apply(&mut snapshot.apps, &history, now, detect::registry::written_at, &chrono::Local);
    detect::portable_entry::mark_modified(&mut snapshot.apps, &detect::portable_entry::read);
    for app in &mut snapshot.apps {
        security::refresh_app(app, &security_cache, config.min_release_age_days, now);
    }
    finish_judgements(&mut snapshot.apps, config);
    sort_apps(&mut snapshot.apps);

    snapshot.checked_at = Some(now.to_rfc3339());
    snapshot.min_release_age_days = config.min_release_age_days;
    snapshot.warnings_i18n = dedup_warnings(extra_warnings);
    snapshot.warnings = snapshot.warnings_i18n.iter().map(Message::to_string).collect();

    // 캐시와 인벤토리를 영속화한다(토큰은 절대 포함되지 않음).
    let mut cache_snapshot = client.export_cache().await;
    // winget 패키지 설명은 캐시에서 먼저 채우고, 미캐시 항목은 소수만 시간 제한 내에 보강한다.
    let mut pending_winget_ids = Vec::new();
    for app in &snapshot.apps {
        if let Some(ids) = only_ids
            && !ids.contains(&app.id)
        {
            continue;
        }
        let Some(pkg_id) = app
            .winget
            .as_ref()
            // 설치본과 맞지 않는 ID의 소개는 다른 프로그램의 설명이다.
            .filter(|w| w.confirmed_match != Some(WingetMatch::NotMatched))
            .map(|w| w.package_id.as_str())
            .filter(|id| detect::winget::is_catalog_package_id(id))
        else {
            continue;
        };
        let key = pkg_id.to_ascii_lowercase();
        let cached_fresh = cache_snapshot
            .winget_descriptions
            .get(&key)
            .is_some_and(|c| is_rfc3339_fresh(&c.fetched_at, now, WINGET_DESC_CACHE_TTL_SECS));
        if !cached_fresh && !pending_winget_ids.iter().any(|x: &String| x.eq_ignore_ascii_case(pkg_id)) {
            pending_winget_ids.push(pkg_id.to_string());
        }
    }
    if only_ids.is_none() {
        pending_winget_ids.truncate(WINGET_DESC_BATCH_LIMIT);
    }
    if !pending_winget_ids.is_empty() {
        let wg_sem = Arc::new(Semaphore::new(4));
        let mut wg_handles = Vec::new();
        for pkg_id in pending_winget_ids {
            let sem_ref = Arc::clone(&wg_sem);
            wg_handles.push(tokio::spawn(async move {
                let _permit = sem_ref.acquire().await.ok()?;
                let desc = tokio::time::timeout(
                    std::time::Duration::from_secs(6),
                    detect::winget::fetch_winget_description(&pkg_id),
                )
                .await
                .ok()
                .flatten();
                Some((pkg_id, desc))
            }));
        }
        for h in wg_handles {
            if let Ok(Some((pkg_id, desc))) = h.await {
                cache_snapshot.winget_descriptions.insert(
                    pkg_id.to_ascii_lowercase(),
                    state::CachedWingetDescription {
                        description: desc,
                        fetched_at: now.to_rfc3339(),
                    },
                );
            }
        }
    }
    for app in &mut snapshot.apps {
        if let Some(pkg_id) = app
            .winget
            .as_ref()
            .filter(|w| w.confirmed_match != Some(WingetMatch::NotMatched))
            .map(|w| w.package_id.as_str())
            .filter(|id| !id.is_empty())
            && let Some(cached) = cache_snapshot
                .winget_descriptions
                .get(&pkg_id.to_ascii_lowercase())
            && let Some(desc) = cached
                .description
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        {
            upsert_description(
                &mut app.descriptions,
                UntrustedText::winget_package_description(desc.to_string()),
            );
        }
        app.origin = origin::compute_origin_summary(app);
        app.unknown_origin_exclusion =
            origin::compute_unknown_origin_exclusion(app, &config.origin_hidden);
    }

    cache_store.save(&cache_snapshot)?;
    save_scanned(paths, &mut snapshot, config, &moves)?;

    let mut summary = status::summarize(&snapshot.apps);
    if (snapshot.winget_error.is_some() || !snapshot.tool_scan_errors.is_empty() || !snapshot.system_scan_errors.is_empty())
        && summary.partial_failures == 0
    {
        summary.partial_failures = 1;
    }
    Ok((snapshot, summary))
}

/// 버전을 모르는 실행 파일의 SHA-256을 릴리스 파일의 `digest`와 대조해 설치 버전을 정한다.
async fn identify_unknown_versions(
    paths: &AppPaths,
    apps: &mut [AppEntry],
    only_ids: Option<&HashSet<String>>,
    client: &GitHubClient,
    now: DateTime<Utc>,
) {
    let targets: Vec<usize> = (0..apps.len())
        .filter(|&i| only_ids.map_or(!apps[i].ignored, |ids| ids.contains(&apps[i].id)))
        .filter(|&i| version_unknown_file(&apps[i]).is_some())
        .collect();
    if targets.is_empty() {
        return;
    }
    let store = origin::OriginRecordStore::new(paths.origin_records_path());
    let mut records = store.load_or_recover_for_write(now);
    let hashes_before = records.data.file_stat_cache.len();
    let mut lookups_left = DIGEST_LOOKUP_LIMIT;
    for i in targets {
        let Some((link, path)) = version_unknown_file(&apps[i]) else {
            continue;
        };
        let Some(sha256) = origin::file_sha256(path, &mut records.data.file_stat_cache) else {
            continue;
        };
        let found = match client.cached_release_by_digest(link.stable_name(), &sha256).await {
            Some(cached) => cached.found,
            None if lookups_left > 0 => {
                lookups_left -= 1;
                let Some((owner, repo)) = split_full_name(link.stable_name()) else {
                    continue;
                };
                // 조회하지 못하면 버전을 모르는 상태로 두고 다음 확인 때 다시 찾는다.
                client
                    .find_release_by_digest(owner, repo, apps[i].release.as_ref(), &sha256)
                    .await
                    .unwrap_or_default()
            }
            None => None,
        };
        if let Some(found) = found {
            set_version_from_release_file(&mut apps[i], found);
        }
    }
    if records.can_save && records.data.file_stat_cache.len() != hashes_before {
        let _ = store.save(&records.data);
    }
}

enum SingleCheckResult {
    Resolved {
        link: RepoLink,
        release_outcome: RepoCheckOutcome,
    },
    NotLinked {
        error: Option<Message>,
    },
}

async fn check_single_app(
    client: &GitHubClient,
    app: &AppEntry,
    include_prerelease: bool,
    force: bool,
) -> SingleCheckResult {
    let link = if let Some(existing) = &app.github {
        existing.clone()
    } else if let Some((field, owner_url, owner)) = app.pending_owner_url() {
        let slugs = detect::zone::build_owner_repo_slugs(
            &app.name,
            app.registry_arp_id.as_deref(),
            app.executable_path.as_deref(),
        );
        match client.resolve_owner_repo(&owner, &slugs).await {
            Ok(Some(found)) => RepoLink {
                owner: found.owner,
                repo: found.repo,
                full_name: found.full_name,
                html_url: found.html_url,
                original_full_name: None,
                owner_changed: false,
                repo_renamed: false,
                archived: None,
                evidence: LinkEvidence::RegistryOwnerUrl {
                    field,
                    url: owner_url,
                },
                package: None,
                packages: Vec::new(),
                repo_id: None,
                repo_replaced: false,
            },
            Ok(None) => return SingleCheckResult::NotLinked { error: None },
            Err(e) => return SingleCheckResult::NotLinked { error: Some(e) },
        }
    } else {
        return SingleCheckResult::NotLinked { error: None };
    };

    let release_outcome = client
        .fetch_repo_and_release(
            &link.owner,
            &link.repo,
            link.package.as_deref(),
            include_prerelease,
            force,
        )
        .await;

    SingleCheckResult::Resolved {
        link: follow_repo(link, &release_outcome),
        release_outcome,
    }
}

/// 한 번도 확인하지 못한 것, 확인한 지 오래된 것의 순서로 놓는다.
/// GitHub에 로그인하지 않으면 한 시간에 약 30개만 확인할 수 있어, 순서가 늘 같으면 뒤쪽은 계속 확인하지 못한다.
fn oldest_check_first(apps: &[AppEntry], targets: &mut [usize]) {
    targets.sort_by_cached_key(|&i| {
        apps[i].check_meta.checked_at.as_deref().and_then(|at| DateTime::parse_from_rfc3339(at).ok())
    });
}

/// 확인한 결과에 따라 연결을 지금의 이름으로 바꾸고, 소유자나 저장소 자체가 바뀌었는지 적는다.
fn follow_repo(mut link: RepoLink, checked: &RepoCheckOutcome) -> RepoLink {
    if let Some(resolved_repo) = &checked.resolved_full_name {
        let orig = link
            .original_full_name
            .clone()
            .unwrap_or_else(|| link.full_name.clone());
        if !resolved_repo.eq_ignore_ascii_case(&orig) {
            let (orig_owner, orig_repo) = split_full_name(&orig).unwrap_or(("", ""));
            let (new_owner, new_repo) = split_full_name(resolved_repo).unwrap_or(("", ""));
            link.owner_changed = !orig_owner.eq_ignore_ascii_case(new_owner);
            link.repo_renamed = !orig_repo.eq_ignore_ascii_case(new_repo);
            link.original_full_name = Some(orig);
            link.owner = new_owner.to_string();
            link.repo = new_repo.to_string();
            link.full_name = resolved_repo.clone();
            link.html_url = format!("https://github.com/{resolved_repo}");
        } else if link.repo_replaced {
            link.owner_changed = false;
        }
    }
    if let Some(id) = checked.repo_id {
        // 이름이 같아도 번호가 다르면 처음 연결한 저장소가 아니다. 소유자가 바뀐 것과 똑같이 사용자의 확인을 받는다.
        link.repo_replaced = *link.repo_id.get_or_insert(id) != id;
        if link.repo_replaced {
            link.owner_changed = true;
            link.original_full_name.get_or_insert_with(|| link.full_name.clone());
        }
    }
    link
}

fn apply_release_outcome(app: &mut AppEntry, outcome: RepoCheckOutcome, now: DateTime<Utc>) {
    app.check_meta.from_cache = outcome.from_cache;
    app.check_meta.stale_due_to_rate_limit = outcome.stale_due_to_rate_limit;
    app.check_meta.rate_limit_reset_at = outcome.rate_limit_reset_at;
    app.check_meta.set_error(outcome.error);

    // 보관해 둔 결과 없이 실패했으면 화면에 남아 있는 릴리스를 확인한 시각을 바꾸지 않는다.
    let keeps_release = app.check_meta.error.is_some() && outcome.release.is_none() && app.release.is_some();
    if let Some(checked_at) = outcome.checked_at.filter(|_| !keeps_release) {
        app.check_meta.checked_at = Some(checked_at);
    } else if app.check_meta.error.is_none() {
        app.check_meta.checked_at = Some(now.to_rfc3339());
    }

    if let Some(mut rel) = outcome.release {
        rel.age_days = rel
            .published_at
            .as_deref()
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .map(|dt| (now - dt.with_timezone(&Utc)).num_days().max(0));
        app.release = Some(rel);
    } else if app.check_meta.error.is_none()
        && app.github.as_ref().is_some_and(|g| g.package.is_some() || g.packages.len() > 1)
    {
        // 다른 패키지의 이전 릴리스와 비교하지 않는다.
        app.release = None;
    }
}

fn same_repo(a: &Option<RepoLink>, b: &Option<RepoLink>) -> bool {
    match (a, b) {
        (Some(ra), Some(rb)) => {
            ra.full_name.eq_ignore_ascii_case(&rb.full_name)
                || ra
                    .original_full_name
                    .as_deref()
                    .is_some_and(|o| o.eq_ignore_ascii_case(&rb.full_name))
                || rb
                    .original_full_name
                    .as_deref()
                    .is_some_and(|o| o.eq_ignore_ascii_case(&ra.full_name))
        }
        _ => false,
    }
}

pub fn split_full_name(full_name: &str) -> Option<(&str, &str)> {
    let trimmed = full_name.trim().trim_matches('/');
    let mut parts = trimmed.split('/');
    let owner = parts.next()?;
    let repo = parts.next()?;
    if parts.next().is_some() || owner.is_empty() || repo.is_empty() {
        return None;
    }
    if !owner
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        || !repo
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
    {
        return None;
    }
    Some((owner, repo.trim_end_matches(".git")))
}

pub fn sort_apps(apps: &mut [AppEntry]) {
    apps.sort_by(|a, b| {
        status_rank(a.status)
            .cmp(&status_rank(b.status))
            .then_with(|| {
                let rank = |app: &AppEntry| match app.status {
                    AppStatus::Outdated => security::sort_rank(app.security.fixed_by_update),
                    _ => 0,
                };
                // 고정해 둔 프로그램은 할 일이 없으므로 뒤에 둔다.
                (a.is_quietly_pinned(), rank(a)).cmp(&(b.is_quietly_pinned(), rank(b)))
            })
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.id.cmp(&b.id))
    });
}

fn status_rank(s: AppStatus) -> u8 {
    match s {
        AppStatus::Outdated => 0,
        AppStatus::Recent => 1,
        AppStatus::NeedsCheck => 2,
        AppStatus::UpToDate => 3,
        AppStatus::Untracked => 4,
        AppStatus::Ignored => 5,
    }
}

fn dedup_warnings(mut warnings: Vec<Message>) -> Vec<Message> {
    let mut seen = HashSet::new();
    warnings.retain(|w| seen.insert(w.to_string()));
    warnings
}

#[derive(Debug, Clone)]
pub struct BatchSuggestOptions {
    pub limit: Option<usize>,
    pub force: bool,
    pub max_rate_limit_wait_secs: u64,
}

impl Default for BatchSuggestOptions {
    fn default() -> Self {
        Self {
            limit: None,
            force: false,
            max_rate_limit_wait_secs: 65,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatchSuggestProgress {
    pub current: usize,
    pub total: usize,
    pub app_id: String,
    pub app_name: String,
    pub stage: String,
    pub message: String,
    pub message_i18n: Message,
    pub waiting_secs: Option<u64>,
    pub strong_found: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatchSuggestErrorItem {
    pub app_id: String,
    pub app_name: String,
    pub error: String,
    pub error_i18n: Message,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatchSuggestItem {
    pub id: String,
    pub name: String,
    pub publisher: Option<String>,
    pub installed_version_raw: Option<String>,
    pub strong_candidates: Vec<RepoCandidate>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatchSuggestReport {
    pub eligible: usize,
    pub checked_now: usize,
    pub skipped_cached: usize,
    pub remaining: usize,
    pub strong_apps_found: usize,
    pub cancelled: bool,
    pub rate_limited: bool,
    pub rate_limit_reset_at: Option<String>,
    pub errors: Vec<BatchSuggestErrorItem>,
    pub items: Vec<BatchSuggestItem>,
}

/// 지정한 ID의 GitHub 저장소 후보를 검색해 반환한다(자동 연결하지 않음).
pub async fn suggest_repos(
    paths: &AppPaths,
    app_id: &str,
) -> Result<(AppEntry, Vec<model::RepoCandidate>)> {
    let inv_store = InventoryStore::new(paths.inventory_path());
    let mut snapshot = inv_store
        .load()?
        .ok_or_else(|| PatchCrabError::InvalidInput(msg!(ScanRequired)))?;
    let idx = snapshot
        .apps
        .iter()
        .position(|a| a.id == app_id)
        .ok_or_else(|| PatchCrabError::NotFound(Message::external(app_id)))?;

    let cache_store = CacheStore::new(paths.cache_path());
    let cache = cache_store.load().unwrap_or_default();
    let client = GitHubClient::new(cache, DEFAULT_CACHE_TTL_SECS)?;
    let app = &snapshot.apps[idx];
    let outcome = client
        .search_candidates_detailed(
            &app.name,
            app.publisher.as_deref(),
            app.installed_version_raw.as_deref(),
            5,
        )
        .await
        .map_err(|e| PatchCrabError::GitHub(e.message()))?;

    let now = Utc::now();
    let config = load_config(paths).unwrap_or_default();
    snapshot.apps[idx].candidates = outcome.candidates.clone();
    snapshot.apps[idx].suggest_checked_at = Some(now.to_rfc3339());
    status::evaluate_app(&mut snapshot.apps[idx], config.min_release_age_days, now);
    let updated_app = snapshot.apps[idx].clone();
    sort_apps(&mut snapshot.apps);
    inv_store.save(&snapshot)?;
    cache_store.save(&client.export_cache().await)?;
    Ok((updated_app, outcome.candidates))
}

/// 추적하지 않는 검색 대상 프로그램의 GitHub 저장소 후보를 한꺼번에 검색한다(자동 연결 없음).
pub async fn suggest_all_repos(
    paths: &AppPaths,
    options: BatchSuggestOptions,
    cancel: Arc<AtomicBool>,
    on_progress: Option<&(dyn Fn(BatchSuggestProgress) + Send + Sync)>,
) -> Result<(InventorySnapshot, ScanSummary, BatchSuggestReport)> {
    let cache_store = CacheStore::new(paths.cache_path());
    let cache = cache_store.load().unwrap_or_default();
    let client = GitHubClient::new(cache, DEFAULT_CACHE_TTL_SECS)?;
    suggest_all_with_client(paths, &client, options, cancel, on_progress).await
}

async fn suggest_all_with_client(
    paths: &AppPaths,
    client: &GitHubClient,
    options: BatchSuggestOptions,
    cancel: Arc<AtomicBool>,
    on_progress: Option<&(dyn Fn(BatchSuggestProgress) + Send + Sync)>,
) -> Result<(InventorySnapshot, ScanSummary, BatchSuggestReport)> {
    let inv_store = InventoryStore::new(paths.inventory_path());
    let cache_store = CacheStore::new(paths.cache_path());
    let config = load_config(paths).unwrap_or_default();
    let mut snapshot = inv_store
        .load()?
        .ok_or_else(|| PatchCrabError::InvalidInput(msg!(ScanRequired)))?;

    let eligible_indices: Vec<usize> = snapshot
        .apps
        .iter()
        .enumerate()
        .filter(|(_, a)| a.suggest_eligible && !config.unlinked.contains(&a.canonical_key))
        .map(|(idx, _)| idx)
        .collect();
    let eligible = eligible_indices.len();

    let mut targets: Vec<usize> = eligible_indices
        .into_iter()
        .filter(|&idx| options.force || snapshot.apps[idx].suggest_checked_at.is_none())
        .collect();
    let skipped_cached = if options.force {
        0
    } else {
        eligible.saturating_sub(targets.len())
    };
    if let Some(lim) = options.limit {
        targets.truncate(lim);
    }

    let total = targets.len();
    let mut checked_now = 0usize;
    let mut cancelled = false;
    let mut rate_limited = false;
    let mut rate_limit_reset_at: Option<String> = None;
    let mut errors = Vec::new();

    for (pos, idx) in targets.iter().copied().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            cancelled = true;
            break;
        }
        let app_id = snapshot.apps[idx].id.clone();
        let app_name = snapshot.apps[idx].name.clone();
        let publisher = snapshot.apps[idx].publisher.clone();
        let installed_ver = snapshot.apps[idx].installed_version_raw.clone();

        if let Some(cb) = on_progress {
            let strong_found = count_strong_apps(&snapshot.apps);
            let message = msg!(ProgressSuggest, current = pos + 1, total = total, name = &app_name);
            cb(BatchSuggestProgress {
                current: pos + 1,
                total,
                app_id: app_id.clone(),
                app_name: app_name.clone(),
                stage: "searching".to_string(),
                message: message.to_string(),
                message_i18n: message,
                waiting_secs: None,
                strong_found,
            });
        }

        match client
            .search_candidates_detailed(
                &app_name,
                publisher.as_deref(),
                installed_ver.as_deref(),
                5,
            )
            .await
        {
            Ok(outcome) => {
                let now = Utc::now();
                snapshot.apps[idx].candidates = outcome.candidates;
                snapshot.apps[idx].suggest_checked_at = Some(now.to_rfc3339());
                status::evaluate_app(&mut snapshot.apps[idx], config.min_release_age_days, now);
                checked_now += 1;

                if checked_now % 5 == 0 {
                    inv_store.save(&snapshot)?;
                    cache_store.save(&client.export_cache().await)?;
                }

                let has_more = pos + 1 < total;
                if has_more && !outcome.from_cache && outcome.rate_limit_remaining == Some(0) {
                    inv_store.save(&snapshot)?;
                    cache_store.save(&client.export_cache().await)?;

                    let wait_secs = compute_wait_secs(outcome.rate_limit_reset_at.as_deref());
                    if options.max_rate_limit_wait_secs == 0
                        || wait_secs > options.max_rate_limit_wait_secs
                    {
                        rate_limited = true;
                        rate_limit_reset_at = outcome.rate_limit_reset_at;
                        break;
                    }
                    let woke_cancelled = wait_with_cancel(
                        wait_secs,
                        pos + 1,
                        total,
                        &app_id,
                        &app_name,
                        count_strong_apps(&snapshot.apps),
                        &cancel,
                        on_progress,
                    )
                    .await;
                    if woke_cancelled {
                        cancelled = true;
                        break;
                    }
                }
            }
            Err(SearchError::RateLimited { reset_at }) => {
                rate_limited = true;
                rate_limit_reset_at = reset_at;
                break;
            }
            Err(SearchError::Other(err)) => {
                errors.push(BatchSuggestErrorItem {
                    app_id,
                    app_name,
                    error: err.to_string(),
                    error_i18n: err,
                });
            }
        }
    }

    let now = Utc::now();
    for app in &mut snapshot.apps {
        status::evaluate_app(app, config.min_release_age_days, now);
    }
    finish_judgements(&mut snapshot.apps, &config);
    sort_apps(&mut snapshot.apps);
    inv_store.save(&snapshot)?;
    cache_store.save(&client.export_cache().await)?;

    let summary = status::summarize(&snapshot.apps);
    let remaining = snapshot
        .apps
        .iter()
        .filter(|a| {
            a.suggest_eligible
                && !config.unlinked.contains(&a.canonical_key)
                && a.suggest_checked_at.is_none()
        })
        .count();
    let items: Vec<BatchSuggestItem> = snapshot
        .apps
        .iter()
        .filter(|a| !a.ignored && a.github.is_none() && status::has_strong_candidate(&a.candidates))
        .map(|a| BatchSuggestItem {
            id: a.id.clone(),
            name: a.name.clone(),
            publisher: a.publisher.clone(),
            installed_version_raw: a.installed_version_raw.clone(),
            strong_candidates: a
                .candidates
                .iter()
                .filter(|c| c.strong_match)
                .cloned()
                .collect(),
        })
        .collect();
    let strong_apps_found = items.len();

    let report = BatchSuggestReport {
        eligible,
        checked_now,
        skipped_cached,
        remaining,
        strong_apps_found,
        cancelled,
        rate_limited,
        rate_limit_reset_at,
        errors,
        items,
    };
    Ok((snapshot, summary, report))
}

fn count_strong_apps(apps: &[AppEntry]) -> usize {
    apps.iter()
        .filter(|a| !a.ignored && a.github.is_none() && status::has_strong_candidate(&a.candidates))
        .count()
}

fn compute_wait_secs(reset_at: Option<&str>) -> u64 {
    let Some(ts) = reset_at else {
        return 62;
    };
    let Ok(dt) = DateTime::parse_from_rfc3339(ts) else {
        return 62;
    };
    let diff = (dt.with_timezone(&Utc) - Utc::now()).num_seconds() + 2;
    diff.clamp(1, 70) as u64
}

#[allow(clippy::too_many_arguments)]
async fn wait_with_cancel(
    wait_secs: u64,
    current: usize,
    total: usize,
    app_id: &str,
    app_name: &str,
    strong_found: usize,
    cancel: &AtomicBool,
    on_progress: Option<&(dyn Fn(BatchSuggestProgress) + Send + Sync)>,
) -> bool {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(wait_secs);
    let mut last_reported = u64::MAX;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return true;
        }
        let now = std::time::Instant::now();
        if now >= deadline {
            return false;
        }
        let left = (deadline - now).as_secs().max(1);
        if left != last_reported
            && let Some(cb) = on_progress
        {
            last_reported = left;
            let message = msg!(ProgressSuggestWait, seconds = left);
            cb(BatchSuggestProgress {
                current,
                total,
                app_id: app_id.to_string(),
                app_name: app_name.to_string(),
                stage: "rate_limit_wait".to_string(),
                message: message.to_string(),
                message_i18n: message,
                waiting_secs: Some(left),
                strong_found,
            });
        }
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }
}

/// 선택한 여러 프로그램에 GitHub 저장소를 일괄 연결하고 해당 항목만 다시 확인한다.
pub async fn link_repos_batch(
    paths: &AppPaths,
    links: &[(String, String)],
) -> Result<(InventorySnapshot, ScanSummary)> {
    if links.is_empty() {
        return Err(PatchCrabError::InvalidInput(msg!(NothingToLink)));
    }
    let mut config = edit_config(paths, false)?;
    let inv_store = InventoryStore::new(paths.inventory_path());
    let snap = inv_store
        .load()?
        .ok_or_else(|| PatchCrabError::InvalidInput(msg!(ScanRequired)))?;

    let (mut target_ids, mut keys) = (HashSet::new(), Vec::new());
    for (app_id, repo) in links {
        let Some((owner, name)) = split_full_name(repo) else {
            return Err(PatchCrabError::InvalidInput(msg!(RepoFormatInvalid, repo = repo)));
        };
        let app = snap
            .apps
            .iter()
            .find(|a| &a.id == app_id)
            .ok_or_else(|| PatchCrabError::NotFound(Message::external(app_id)))?;
        config.link_repo(&app.canonical_key, format!("{owner}/{name}"), None);
        target_ids.insert(app.id.clone());
        keys.push(app.canonical_key.clone());
    }

    let refreshed = save_links_and_refresh(paths, config, &keys)?
        .ok_or_else(|| PatchCrabError::InvalidInput(msg!(InventoryUpdateFailed)))?;

    check_updates_with_filter(
        paths,
        &load_config(paths)?,
        Some(refreshed),
        Some(&target_ids),
        true,
        false,
        None,
    )
    .await
}

/// 설정 파일을 로드하고 없으면 기본값을 반환한다.
pub fn load_config(paths: &AppPaths) -> Result<AppConfig> {
    ConfigStore::new(paths.config_path()).load()
}

/// 설정을 고치려고 연다. 저장하지 않을 `dry_run`이 아니면 저장하거나 버릴 때까지 다른 곳에서 고치지 못한다.
pub fn edit_config(paths: &AppPaths, dry_run: bool) -> Result<ConfigEdit> {
    ConfigEdit::open(paths, dry_run)
}

/// 고친 설정을 저장하고 인벤토리가 있으면 상태를 재평가해 반영한다.
pub fn save_config_and_refresh(paths: &AppPaths, config: ConfigEdit) -> Result<Option<InventorySnapshot>> {
    save_links_and_refresh(paths, config, &[])
}

/// `relinked`는 사용자가 방금 저장소를 연결한 프로그램의 키이다. 같은 저장소를 다시 연결해도 이전에 확인한 번호와 응답을 버리고,
/// 지금 GitHub에 있는 저장소를 처음 연결한 것으로 본다.
pub fn save_links_and_refresh(paths: &AppPaths, config: ConfigEdit, relinked: &[String]) -> Result<Option<InventorySnapshot>> {
    if !relinked.is_empty() {
        let store = CacheStore::new(paths.cache_path());
        let mut cache = store.load()?;
        relinked.iter().filter_map(|key| config.links.get(key)).for_each(|repo| cache.forget_repo(repo));
        store.save(&cache)?;
    }
    config.write()?;
    let inv_store = InventoryStore::new(paths.inventory_path());
    if let Some(mut snap) = inv_store.load()? {
        snap.apps.iter_mut().filter(|app| relinked.contains(&app.canonical_key)).filter_map(|app| app.github.as_mut()).for_each(RepoLink::forget_identity);
        apply_config(paths, &mut snap, &config);
        inv_store.save(&snap)?;
        return Ok(Some(snap));
    }
    Ok(None)
}

fn apply_config(paths: &AppPaths, snap: &mut InventorySnapshot, config: &AppConfig) {
    let now = Utc::now();
    let security_cache = SecurityCacheStore::new(paths.security_cache_path()).load();
    for app in &mut snap.apps {
        detect::merge::apply_config_overrides(app, config);
    }
    detect::received::apply(&mut snap.apps, config);
    for app in &mut snap.apps {
        app.unknown_origin_exclusion =
            origin::compute_unknown_origin_exclusion(app, &config.origin_hidden);
        security::refresh_app(app, &security_cache, config.min_release_age_days, now);
    }
    finish_judgements(&mut snap.apps, config);
    sort_apps(&mut snap.apps);
}

/// 오래 걸린 검색 · 확인의 결과를 저장한다. 그동안 설정을 고쳤으면 시작할 때 읽은 `used`가 아니라 지금 설정을 목록에 반영한다.
/// `moves`는 검색에서 알아낸 등록 키의 변경이다. 그사이 이전 키로 저장한 설정도 새 키로 옮긴다.
pub fn save_scanned(paths: &AppPaths, snapshot: &mut InventorySnapshot, used: &AppConfig, moves: &[(String, String)]) -> Result<()> {
    let mut config = edit_config(paths, false)?;
    if refresh::move_settings(&mut config, moves) {
        config.write()?;
    }
    if *config != *used {
        apply_config(paths, snapshot, &config);
    }
    InventoryStore::new(paths.inventory_path()).save(snapshot)
}

fn upsert_description(list: &mut Vec<UntrustedText>, item: UntrustedText) {
    if let Some(pos) = list.iter().position(|existing| existing.source == item.source) {
        list[pos] = item;
    } else {
        list.push(item);
    }
}

fn is_rfc3339_fresh(ts: &str, now: DateTime<Utc>, ttl_secs: i64) -> bool {
    DateTime::parse_from_rfc3339(ts)
        .is_ok_and(|dt| (now - dt.with_timezone(&Utc)).num_seconds() < ttl_secs)
}

/// 합치고 이어받은 값이 모두 정해진 뒤 계산하는 판정. 목록을 저장하거나 보여 주기 전에 부른다.
pub(crate) fn finish_judgements(apps: &mut [AppEntry], config: &AppConfig) {
    risk::apply_risk_to_apps(apps, config);
    for app in apps {
        app.install_scope = detect::scope::judge(app, detect::scope::KnownFolders::system());
    }
}

/// 자동으로 찾은 저장소를 사용자가 같은 주소로 다시 골랐는지는 설정에만 있다. 이전 버전이 저장한 목록이면 winget의 새 버전이 남아 있으므로,
/// 목록을 보여 주거나 계획을 만들고 실행하기 전에 맞춘다. 맞춘 목록은 다음에 저장할 때 남는다.
pub(crate) fn prefer_linked_repos(apps: &mut [AppEntry], config: &AppConfig) {
    for app in apps.iter_mut().filter(|a| a.winget.is_some() && config.links.contains_key(&a.canonical_key)) {
        detect::merge::apply_config_overrides(app, config);
        if app.winget.is_none() {
            status::evaluate_app(app, config.min_release_age_days, Utc::now());
        }
    }
}

/// 구버전 또는 미채움 `inventory.json`을 읽기 전용으로 보강해 뷰(CLI/GUI)에 제공한다.
/// `origin-records.json`과 `cache.json`의 기존 캐시를 읽어 메모·숨김·서명·출처 후보·요약을 반영한다.
pub fn hydrate_snapshot_for_view(
    paths: &AppPaths,
    config: &AppConfig,
    snapshot: &mut InventorySnapshot,
) {
    prefer_linked_repos(&mut snapshot.apps, config);
    let mut origin_data =
        origin::OriginRecordStore::new(paths.origin_records_path()).load_readonly();
    let cache = CacheStore::new(paths.cache_path())
        .load()
        .unwrap_or_default();
    let manual_keys: HashSet<String> = config
        .manual_apps
        .iter()
        .map(|m| {
            format!(
                "portable:{}",
                state::normalize_exe_path_key(&m.executable_path)
            )
        })
        .collect();

    for app in &mut snapshot.apps {
        detect::merge::apply_config_overrides(app, config);
        // 이 값이 없던 버전이 저장한 목록이거나, 저장한 뒤에 PatchCrab을 다른 폴더로 옮겼을 수 있다.
        app.itself = product::is_itself(app);
        if manual_keys.contains(&app.canonical_key) {
            app.manual_registered = true;
        }
        if app.first_seen_at.is_none()
            && let Some(seen) = origin_data.first_seen_apps.get(&app.canonical_key)
        {
            app.first_seen_at = Some(seen.clone());
        }
        if app.origin_candidates.is_empty() && !origin_data.records.is_empty() {
            app.origin_candidates = origin::match_origin_candidates(app, &origin_data.records);
        }
        if let Some(pkg_id) = app
            .winget
            .as_ref()
            .map(|w| w.package_id.as_str())
            .filter(|id| !id.is_empty())
            && !app
                .descriptions
                .iter()
                .any(|d| d.source == "winget_package_description")
            && let Some(cached) = cache
                .winget_descriptions
                .get(&pkg_id.to_ascii_lowercase())
            && let Some(desc) = cached
                .description
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        {
            upsert_description(
                &mut app.descriptions,
                UntrustedText::winget_package_description(desc.to_string()),
            );
        }
        if let Some(gh) = &mut app.github
            && let Some(cached) = cache.repos.get(&gh.full_name.to_ascii_lowercase())
        {
            if gh.archived.is_none() {
                gh.archived = cached.archived;
            }
            if !app
                .descriptions
                .iter()
                .any(|d| d.source == "github_repo_description")
                && let Some(desc) = cached
                    .description
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            {
                upsert_description(
                    &mut app.descriptions,
                    UntrustedText::github_repo_description(desc.to_string()),
                );
            }
        }
    }

    origin::populate_signatures_with_cache(&mut snapshot.apps, &mut origin_data.signature_cache, true);
    let security_cache = SecurityCacheStore::new(paths.security_cache_path()).load();
    let now = Utc::now();
    for app in &mut snapshot.apps {
        app.origin = origin::compute_origin_summary(app);
        security::reassess(app, &security_cache, now);
    }
    finish_judgements(&mut snapshot.apps, config);
}

/// 프로그램의 한 줄 메모(200자 이하)를 저장하거나 삭제한다.
pub fn set_app_note(
    paths: &AppPaths,
    app_id: &str,
    note: Option<&str>,
    dry_run: bool,
) -> Result<(AppEntry, Option<String>, Option<String>)> {
    let mut config = edit_config(paths, dry_run)?;
    let inv_store = InventoryStore::new(paths.inventory_path());
    let snap = inv_store
        .load()?
        .ok_or_else(|| PatchCrabError::InvalidInput(msg!(ScanRequired)))?;
    let app = snap
        .apps
        .into_iter()
        .find(|a| a.id == app_id)
        .ok_or_else(|| PatchCrabError::NotFound(Message::external(app_id)))?;

    let normalized = match note {
        Some(raw) => model::normalize_note(raw)?,
        None => None,
    };
    let before = config.notes.get(&app.canonical_key).cloned();
    if !dry_run {
        match &normalized {
            Some(text) => {
                config.notes.insert(app.canonical_key.clone(), text.clone());
            }
            None => {
                config.notes.remove(&app.canonical_key);
            }
        }
        save_config_and_refresh(paths, config)?;
    }
    Ok((app, before, normalized))
}

/// 프로그램을 지금 설치된 버전에 고정한다. 이미 고정했으면 지금 버전과 이유로 바꾼다.
/// 고정하기 전의 값과 고정한 값을 함께 돌려준다.
pub fn pin_app(paths: &AppPaths, app_id: &str, reason: Option<&str>, dry_run: bool) -> Result<(AppEntry, Option<VersionPin>, VersionPin)> {
    let app = load_app(paths, app_id)?;
    if app.itself {
        return Err(PatchCrabError::InvalidInput(msg!(PinItself)));
    }
    let version = app.current_version().ok_or_else(|| PatchCrabError::InvalidInput(msg!(PinVersionUnknown)))?.to_string();
    let recorded = app.setup.as_ref().and_then(|s| s.installed.as_ref()).map(|i| i.tag.clone());
    let latest = app.release.as_ref().map(|r| r.tag_name.clone());
    let pin = VersionPin {
        tag: recorded.into_iter().chain(latest).find(|tag| app.github.is_some() && version::same_version(&version, tag)),
        version,
        pinned_at: Utc::now().to_rfc3339(),
        reason: reason.map(setup::checked_reason).transpose()?,
    };
    let before = edit_pin(paths, &app.canonical_key, Some(pin.clone()), dry_run)?;
    Ok((app, before, pin))
}

pub fn unpin_app(paths: &AppPaths, app_id: &str, dry_run: bool) -> Result<(AppEntry, Option<VersionPin>)> {
    let app = load_app(paths, app_id)?;
    let before = edit_pin(paths, &app.canonical_key, None, dry_run)?;
    Ok((app, before))
}

fn edit_pin(paths: &AppPaths, key: &str, pin: Option<VersionPin>, dry_run: bool) -> Result<Option<VersionPin>> {
    let mut config = edit_config(paths, dry_run)?;
    let before = match pin {
        Some(pin) => config.pinned_versions.insert(key.to_string(), pin),
        None => config.pinned_versions.remove(key),
    };
    if !dry_run {
        save_config_and_refresh(paths, config)?;
    }
    Ok(before)
}

/// 출처 모름 묶음에서만 항목을 숨기거나 다시 표시한다(기존 `ignored`와 분리).
pub fn set_origin_hidden(
    paths: &AppPaths,
    app_id: &str,
    hidden: bool,
    dry_run: bool,
) -> Result<(AppEntry, bool, bool)> {
    let mut config = edit_config(paths, dry_run)?;
    let inv_store = InventoryStore::new(paths.inventory_path());
    let snap = inv_store
        .load()?
        .ok_or_else(|| PatchCrabError::InvalidInput(msg!(ScanRequired)))?;
    let app = snap
        .apps
        .into_iter()
        .find(|a| a.id == app_id)
        .ok_or_else(|| PatchCrabError::NotFound(Message::external(app_id)))?;

    let before = config.origin_hidden.contains(&app.canonical_key);
    if !dry_run {
        if hidden {
            config.origin_hidden.insert(app.canonical_key.clone());
        } else {
            config.origin_hidden.remove(&app.canonical_key);
        }
        save_config_and_refresh(paths, config)?;
    }
    Ok((app, before, hidden))
}

/// Downloads의 실행 파일을 "받은 파일" 묶음에서 꺼내 프로그램 목록에 두거나 되돌린다.
pub fn set_received_shown(
    paths: &AppPaths,
    app_id: &str,
    shown: bool,
    dry_run: bool,
) -> Result<(AppEntry, bool, bool)> {
    let mut config = edit_config(paths, dry_run)?;
    let app = load_app(paths, app_id)?;
    if app.downloads_file.is_none() {
        return Err(PatchCrabError::InvalidInput(msg!(ReceivedOnlyDownloads, name = &app.name)));
    }
    let before = config.received_shown.contains(&app.canonical_key);
    if !dry_run {
        if shown {
            config.received_shown.insert(app.canonical_key.clone());
        } else {
            config.received_shown.remove(&app.canonical_key);
        }
        save_config_and_refresh(paths, config)?;
    }
    Ok((app, before, shown))
}

pub fn load_app(paths: &AppPaths, app_id: &str) -> Result<AppEntry> {
    let mut app = InventoryStore::new(paths.inventory_path())
        .load()?
        .ok_or_else(|| PatchCrabError::InvalidInput(msg!(ScanRequired)))?
        .apps
        .into_iter()
        .find(|a| a.id == app_id)
        .ok_or_else(|| PatchCrabError::NotFound(Message::external(app_id)))?;
    prefer_linked_repos(std::slice::from_mut(&mut app), &load_config(paths)?);
    Ok(app)
}

/// 같은 이름의 winget 패키지를 찾아 설치본과 대조한다. 연결은 하지 않는다.
pub async fn find_winget_candidates(paths: &AppPaths, app_id: &str) -> Result<(AppEntry, WingetCandidateReport)> {
    let app = load_app(paths, app_id)?;
    if !winget_link::is_linkable(&app) {
        return Err(PatchCrabError::InvalidInput(msg!(WingetIdNotLinkable, name = &app.name)));
    }
    let report = winget_link::find_candidates(&app).await.map_err(PatchCrabError::Command)?;
    Ok((app, report))
}

/// winget ID를 설치본과 대조한 뒤 확정하거나, `None`이면 확정을 취소하고 winget이 스스로 연결한 패키지도 쓰지 않는다.
/// 바뀌기 전 ID, 바뀐 ID, 저장한 뒤의 항목을 돌려준다.
pub async fn set_winget_id(
    paths: &AppPaths,
    app_id: &str,
    package_id: Option<&str>,
    dry_run: bool,
) -> Result<(AppEntry, Option<String>, Option<String>)> {
    set_winget_id_with(paths, app_id, package_id, dry_run, detect::winget::resolve_winget_exe()).await
}

/// 시험에서 실제 winget 대신 `exe`를 실행한다.
async fn set_winget_id_with(
    paths: &AppPaths,
    app_id: &str,
    package_id: Option<&str>,
    dry_run: bool,
    exe: String,
) -> Result<(AppEntry, Option<String>, Option<String>)> {
    let app = load_app(paths, app_id)?;
    let info = match package_id {
        Some(id) => {
            if !winget_link::is_valid_package_id(id) {
                return Err(PatchCrabError::InvalidInput(msg!(WingetIdInvalid, package_id = id)));
            }
            if !winget_link::is_linkable(&app) {
                return Err(PatchCrabError::InvalidInput(msg!(WingetIdNotLinkable, name = &app.name)));
            }
            let results = winget_link::query_installed_ids_with(exe, [id.to_string()].into()).await;
            let result = results
                .get(id)
                .ok_or_else(|| PatchCrabError::Command(msg!(WingetIdCheckFailed, package_id = id)))?;
            let info = winget_link::match_installed(&app, id, result);
            match info.confirmed_match {
                Some(WingetMatch::Matched) => Some(info),
                Some(WingetMatch::NotMatched) => {
                    return Err(PatchCrabError::InvalidInput(msg!(WingetIdNotMatched, package_id = id)));
                }
                _ => return Err(PatchCrabError::Command(msg!(WingetIdCheckFailed, package_id = id))),
            }
        }
        None => None,
    };

    // winget 응답을 기다리는 동안 끝난 다른 저장을 덮어쓰지 않도록 다시 읽는다.
    let mut config = edit_config(paths, dry_run)?;
    let before = config.winget_ids.get(&app.canonical_key).cloned().or_else(|| Some(app.listed_winget()?.package_id.clone()));
    let after = info.as_ref().map(|i| i.package_id.clone());
    if dry_run {
        return Ok((app, before, after));
    }
    config.set_winget_link(&app.canonical_key, after.clone());
    if !app.sources.contains(&SourceKind::Registry) {
        // 제거 목록에 없는 프로그램은 winget 목록에서 찾은 것이라, 끊은 연결을 되돌리면 ID를 확정하지 않아도 다시 이어진다.
        config.winget_ids.remove(&app.canonical_key);
    }
    let inv_store = InventoryStore::new(paths.inventory_path());
    if let Some(info) = info
        && let Some(mut snap) = inv_store.load()?
        && let Some(target) = snap.apps.iter_mut().find(|a| a.id == app_id)
    {
        let confirmed_match = info.confirmed_match.filter(|_| target.sources.contains(&SourceKind::Registry));
        attach_confirmed_winget(target, WingetInfo { confirmed_match, ..info }, Utc::now());
        inv_store.save(&snap)?;
    }
    save_config_and_refresh(paths, config)?;
    Ok((load_app(paths, app_id)?, before, after))
}

/// 저장소에 패키지가 여럿일 때 비교할 패키지를 고르거나 선택을 취소한다. 저장소 연결은 바꾸지 않는다.
pub fn set_link_package(
    paths: &AppPaths,
    app_id: &str,
    package: Option<&str>,
    dry_run: bool,
) -> Result<(AppEntry, Option<String>, Option<String>)> {
    let mut config = edit_config(paths, dry_run)?;
    let app = load_app(paths, app_id)?;
    if app.github.is_none() {
        return Err(PatchCrabError::InvalidInput(msg!(TagPackageNeedsRepo, name = &app.name)));
    }
    if let Some(name) = package.filter(|p| !version::is_package_name(p)) {
        return Err(PatchCrabError::InvalidInput(msg!(TagPackageInvalid, package = name)));
    }
    let before = config.link_packages.get(&app.canonical_key).cloned();
    let after = package.map(str::to_string);
    if !dry_run {
        config.set_link_package(&app.canonical_key, after.clone());
        save_config_and_refresh(paths, config)?;
    }
    Ok((app, before, after))
}

/// 실행 파일 또는 폴더를 무설치 프로그램으로 직접 등록한다.
/// 파일을 옮기거나 실행하지 않으며, 이미 찾은 프로그램이면 새로 만들지 않고 기존 항목을 반환한다.
pub fn register_manual_app(
    paths: &AppPaths,
    input_path: &Path,
    custom_name: Option<&str>,
    dry_run: bool,
) -> Result<(RegisterOutcome, AppEntry)> {
    let (exe_path, install_dir) = detect::portable::resolve_manual_registration_target(input_path)?;
    let exe_str = exe_path.to_string_lossy().to_string();
    let exe_key = state::normalize_exe_path_key(&exe_str);
    let canonical_key = format!("portable:{exe_key}");
    let install_location = install_dir.map(|d| d.to_string_lossy().to_string());
    let mut config = edit_config(paths, dry_run)?;
    let inv_store = InventoryStore::new(paths.inventory_path());
    let now = Utc::now();
    let mut snapshot = inv_store.load()?.unwrap_or_else(|| InventorySnapshot {
        schema_version: SCHEMA_VERSION.to_string(),
        scanned_at: now.to_rfc3339(),
        checked_at: None,
        min_release_age_days: config.min_release_age_days,
        winget_error: None,
        winget_error_i18n: None,
        tool_scan_errors: Vec::new(),
        system_scan_errors: Vec::new(),
        warnings: Vec::new(),
        warnings_i18n: Vec::new(),
        apps: Vec::new(),
        download_archives: Vec::new(),
    });

    if let Some(existing) = snapshot.apps.iter().find(|a| {
        a.canonical_key == canonical_key
            || a.executable_path
                .as_deref()
                .is_some_and(|ep| state::normalize_exe_path_key(ep) == exe_key)
    }) {
        // 받은 파일 묶음에 있던 파일을 등록하면 프로그램 목록으로 꺼낸다.
        if existing.received_file.is_some() && !dry_run {
            let id = existing.id.clone();
            drop(config);
            set_received_shown(paths, &id, true, false)?;
            return Ok((RegisterOutcome::AlreadyExists, load_app(paths, &id)?));
        }
        return Ok((RegisterOutcome::AlreadyExists, existing.clone()));
    }

    let cleaned_name = custom_name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let reg = ManualAppRegistration {
        executable_path: exe_str,
        install_location,
        name: cleaned_name,
        registered_at: now.to_rfc3339(),
    };
    let applied = state::PortableVersionStore::new(paths.portable_versions_path())
        .load()
        .unwrap_or_default();
    let raw = detect::portable::build_manual_portable_entry(&reg, &HashMap::new(), &applied);
    let mut built = detect::merge::merge_sources(vec![], vec![], vec![raw], &HashMap::new(), &config)
        .into_iter()
        .next()
        .ok_or_else(|| PatchCrabError::InvalidInput(msg!(RegisterFailed)))?;
    built.manual_registered = true;
    built.first_seen_at = Some(now.to_rfc3339());

    let origin_store = origin::OriginRecordStore::new(paths.origin_records_path());
    let (mut origin_data, can_save_origin) = if dry_run {
        (origin_store.load_readonly(), false)
    } else {
        let loaded = origin_store.load_or_recover_for_write(now);
        (loaded.data, loaded.can_save)
    };
    built.origin_candidates = origin::match_origin_candidates(&built, &origin_data.records);
    let mut one = vec![built];
    origin::populate_signatures_with_cache(&mut one, &mut origin_data.signature_cache, false);
    let mut entry = one.pop().expect("single item");
    entry.origin = origin::compute_origin_summary(&entry);
    entry.unknown_origin_exclusion =
        origin::compute_unknown_origin_exclusion(&entry, &config.origin_hidden);
    let security_cache = SecurityCacheStore::new(paths.security_cache_path()).load();
    security::refresh_app(&mut entry, &security_cache, config.min_release_age_days, now);
    let user_risk = config.risk_overrides.get(&entry.canonical_key).copied();
    risk::evaluate_app_risk(&mut entry, user_risk);

    if !dry_run {
        if !config
            .manual_apps
            .iter()
            .any(|m| state::normalize_exe_path_key(&m.executable_path) == exe_key)
        {
            config.manual_apps.push(reg);
        }
        origin_data
            .first_seen_apps
            .entry(entry.canonical_key.clone())
            .or_insert_with(|| now.to_rfc3339());
        if can_save_origin {
            let _ = origin_store.save(&origin_data);
        }
        config.write()?;
        snapshot.apps.push(entry.clone());
        detect::merge::assign_disambiguators(&mut snapshot.apps);
        sort_apps(&mut snapshot.apps);
        inv_store.save(&snapshot)?;
    }

    Ok((RegisterOutcome::Registered, entry))
}

/// 직접 등록한 무설치 프로그램을 PatchCrab 목록에서만 해제한다(디스크 파일은 삭제하지 않음).
pub fn unregister_manual_app(
    paths: &AppPaths,
    app_id: &str,
    dry_run: bool,
) -> Result<AppEntry> {
    let mut config = edit_config(paths, dry_run)?;
    let inv_store = InventoryStore::new(paths.inventory_path());
    let mut snapshot = inv_store
        .load()?
        .ok_or_else(|| PatchCrabError::InvalidInput(msg!(ScanRequired)))?;
    let idx = snapshot
        .apps
        .iter()
        .position(|a| a.id == app_id)
        .ok_or_else(|| PatchCrabError::NotFound(Message::external(app_id)))?;
    let target = snapshot.apps[idx].clone();
    let exe_key = target
        .executable_path
        .as_deref()
        .map(state::normalize_exe_path_key);
    let in_manual = config.manual_apps.iter().any(|m| {
        let mk = state::normalize_exe_path_key(&m.executable_path);
        exe_key.as_deref() == Some(mk.as_str()) || target.canonical_key == format!("portable:{mk}")
    });
    if !in_manual && !target.manual_registered {
        return Err(PatchCrabError::InvalidInput(
            msg!(UnregisterManualOnly),
        ));
    }

    if !dry_run {
        config.manual_apps.retain(|m| {
            let mk = state::normalize_exe_path_key(&m.executable_path);
            exe_key.as_deref() != Some(mk.as_str())
                && target.canonical_key != format!("portable:{mk}")
        });
        config.write()?;
        snapshot.apps.remove(idx);
        detect::merge::assign_disambiguators(&mut snapshot.apps);
        inv_store.save(&snapshot)?;
    }

    Ok(target)
}

/// 단건 winget 패키지 설명 조회 결과(대상 프로그램 ID와 외부 원문).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct WingetDescriptionUpdate {
    pub app_id: String,
    pub description: UntrustedText,
}

/// 선택된 winget 프로그램의 설명을 캐시 우선으로 1건 조회해 저장한다(실패 시 기존 상태 유지).
/// 조회 대기 중 끝난 다른 저장(메모 · 업데이트 확인 · 재스캔)을 덮어쓰지 않도록
/// 응답 수신 뒤 캐시와 인벤토리를 다시 읽고 대상 항목만 갱신한다.
pub async fn fetch_single_winget_description(
    paths: &AppPaths,
    app_id: &str,
) -> Result<Option<WingetDescriptionUpdate>> {
    fetch_single_winget_description_with(paths, app_id, |pkg_id| async move {
        tokio::time::timeout(
            std::time::Duration::from_secs(6),
            detect::winget::fetch_winget_description(&pkg_id),
        )
        .await
        .ok()
        .flatten()
    })
    .await
}

async fn fetch_single_winget_description_with<F, Fut>(
    paths: &AppPaths,
    app_id: &str,
    fetcher: F,
) -> Result<Option<WingetDescriptionUpdate>>
where
    F: FnOnce(String) -> Fut,
    Fut: std::future::Future<Output = Option<String>>,
{
    let inv_store = InventoryStore::new(paths.inventory_path());
    let cache_store = CacheStore::new(paths.cache_path());

    let (pkg_id, cached_fresh) = {
        let Some(snapshot) = inv_store.load()? else {
            return Ok(None);
        };
        let Some(pkg_id) = snapshot
            .apps
            .iter()
            .find(|a| a.id == app_id)
            .and_then(|a| a.winget.as_ref())
            .map(|w| w.package_id.clone())
            .filter(|id| detect::winget::is_catalog_package_id(id))
        else {
            return Ok(None);
        };
        let now = Utc::now();
        let cache = cache_store.load().unwrap_or_default();
        let key = pkg_id.to_ascii_lowercase();
        let fresh = cache
            .winget_descriptions
            .get(&key)
            .filter(|c| is_rfc3339_fresh(&c.fetched_at, now, WINGET_DESC_CACHE_TTL_SECS))
            .map(|c| c.description.clone());
        (pkg_id, fresh)
    };

    let (should_write_cache, desc, fetched_at) = match cached_fresh {
        Some(cached_desc) => (false, cached_desc, String::new()),
        None => {
            let fetched = fetcher(pkg_id.clone()).await;
            (true, fetched, Utc::now().to_rfc3339())
        }
    };

    if should_write_cache && let Ok(mut fresh_cache) = cache_store.load() {
        fresh_cache.winget_descriptions.insert(
            pkg_id.to_ascii_lowercase(),
            state::CachedWingetDescription {
                description: desc.clone(),
                fetched_at,
            },
        );
        let _ = cache_store.save(&fresh_cache);
    }

    let Some(trimmed) = desc.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };

    let Some(mut fresh_snapshot) = inv_store.load()? else {
        return Ok(None);
    };
    let Some(target) = fresh_snapshot.apps.iter_mut().find(|a| a.id == app_id) else {
        return Ok(None);
    };
    let item = UntrustedText::winget_package_description(trimmed.to_string());
    upsert_description(&mut target.descriptions, item.clone());
    inv_store.save(&fresh_snapshot)?;

    Ok(Some(WingetDescriptionUpdate {
        app_id: app_id.to_string(),
        description: item,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{CheckMeta, ManagementChannel, SourceKind};
    use crate::state::ApiCache;
    use tokio::net::TcpListener;

    #[test]
    fn unchecked_and_oldest_apps_are_checked_first() {
        let apps = ["2026-12-26T09:00:00+00:00", "", "2026-12-25T09:00:00+00:00", "2026-12-26T08:00:00.123456789+00:00"].map(|at| {
            let mut app = untracked_entry("a", "A", "P", "1");
            app.check_meta.checked_at = (!at.is_empty()).then(|| at.into());
            app
        });
        let mut targets = vec![0, 1, 2, 3];
        oldest_check_first(&apps, &mut targets);
        assert_eq!(targets, [1, 2, 3, 0]);
    }

    fn untracked_entry(id: &str, name: &str, publisher: &str, version: &str) -> AppEntry {
        AppEntry {
            pin: None,
            id: id.into(),
            canonical_key: format!("reg:{id}"),
            name: name.into(),
            publisher: Some(publisher.into()),
            installed_version_raw: Some(version.into()),
            installed_version_display: Some(version.into()),
            latest_version_raw: None,
            latest_version_display: None,
            status: AppStatus::Untracked,
            status_reason: "연결된 업데이트 출처 없음".into(),
            status_reason_i18n: None,
            management: ManagementChannel::Unmanaged,
            sources: vec![SourceKind::Registry],
            install_location: None,
            executable_path: None,
            display_icon: None,
            registry_arp_id: Some(format!(r"ARP\User\X64\{id}")),
            installer_kind: crate::model::InstallerKind::Unknown,
            owner_url_hint: None,
            winget: None,
            github: None,
            release: None,
            candidates: Vec::new(),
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
            update_risk: model::UpdateRiskInfo::default(),
            installed_at: None,
            first_seen_at: None,
            signature: None,
            origin: model::OriginSummary::default(),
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

    /// 같은 이름이라도 번호가 다르면 다른 저장소이다. 처음 연결한 번호를 기억하고 사용자의 확인을 받게 한다.
    #[test]
    fn a_repo_made_again_under_the_same_name_is_not_trusted() {
        let seen = |id: u64, name: &str| RepoCheckOutcome { repo_id: Some(id), resolved_full_name: Some(name.into()), ..Default::default() };
        let link: RepoLink = serde_json::from_value(serde_json::json!({"owner": "acme", "repo": "tool", "full_name": "acme/tool", "html_url": "https://github.com/acme/tool",
            "original_full_name": null, "owner_changed": false, "repo_renamed": false, "evidence": {"kind": "user_manual"}}))
        .unwrap();
        let first = follow_repo(link, &seen(1, "acme/tool"));
        assert_eq!((first.repo_id, first.owner_changed), (Some(1), false));
        let again = follow_repo(first.clone(), &seen(2, "acme/tool"));
        assert_eq!((again.repo_id, again.repo_replaced, again.owner_changed), (Some(1), true, true));
        let back = follow_repo(again, &seen(1, "acme/tool"));
        assert_eq!((back.repo_replaced, back.owner_changed), (false, false));
        let moved = follow_repo(first, &seen(1, "other/tool"));
        assert_eq!((moved.repo_replaced, moved.owner_changed, moved.full_name.as_str()), (false, true, "other/tool"));
    }

    /// 같은 이름의 저장소를 사용자가 다시 연결하면, 지금 GitHub에 있는 저장소를 새로 확인해 그 번호를 기억한다.
    #[test]
    fn linking_the_same_repo_again_accepts_the_one_there_now() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().join("data"));
        let replaced = |name: &str| {
            let mut app = detect::merge::new_entry(name, format!("portable:{name}"), SourceKind::Portable);
            app.github = Some(RepoLink {
                repo_id: Some(1),
                repo_replaced: true,
                owner_changed: true,
                original_full_name: Some("acme/tool".into()),
                ..detect::merge::make_link("acme", "tool", LinkEvidence::UserManual)
            });
            app
        };
        let (mine, other) = (replaced("mine"), replaced("other"));
        let mut config = edit_config(&paths, false).unwrap();
        for app in [&mine, &other] {
            config.link_repo(&app.canonical_key, "acme/tool".into(), None);
        }
        config.write().unwrap();
        drop(config);
        let snap: InventorySnapshot = serde_json::from_value(serde_json::json!({"schema_version": SCHEMA_VERSION, "scanned_at": Utc::now().to_rfc3339(),
            "checked_at": null, "min_release_age_days": 3, "winget_error": null, "warnings": [], "apps": []})).unwrap();
        InventoryStore::new(paths.inventory_path()).save(&InventorySnapshot { apps: vec![mine.clone(), other], ..snap }).unwrap();
        let mut cache = ApiCache::default();
        for (key, name) in [("acme/tool", "acme/tool"), ("acme/tool#cli", "acme/tool"), ("old/tool", "Acme/Tool"), ("acme/tools", "acme/tools")] {
            let entry = serde_json::from_value(serde_json::json!({"full_name": name, "html_url": "", "include_prerelease": false, "repo_id": 1, "repo_fetched_at": Utc::now().to_rfc3339()})).unwrap();
            cache.repos.insert(key.into(), entry);
        }
        CacheStore::new(paths.cache_path()).save(&cache).unwrap();

        // 다른 설정만 고칠 때는 경고와 저장한 응답이 그대로이다.
        let kept = save_config_and_refresh(&paths, edit_config(&paths, false).unwrap()).unwrap().unwrap();
        assert!(kept.apps.iter().all(|a| a.github.as_ref().is_some_and(|g| g.repo_replaced && g.repo_id == Some(1))));

        let mut config = edit_config(&paths, false).unwrap();
        config.link_repo(&mine.canonical_key, "acme/tool".into(), None);
        let linked = save_links_and_refresh(&paths, config, std::slice::from_ref(&mine.canonical_key)).unwrap().unwrap();
        let link = |snap: &InventorySnapshot, name: &str| snap.apps.iter().find(|a| a.name == name).unwrap().github.clone().unwrap();
        let again = link(&linked, "mine");
        assert_eq!((again.repo_id, again.repo_replaced, again.owner_changed, again.original_full_name.clone()), (None, false, false, None));
        assert!(link(&linked, "other").repo_replaced, "다시 연결하지 않은 프로그램에는 계속 알린다.");
        assert_eq!(CacheStore::new(paths.cache_path()).load().unwrap().repos.into_keys().collect::<Vec<_>>(), ["acme/tools"]);

        let seen = |id: u64| RepoCheckOutcome { repo_id: Some(id), resolved_full_name: Some("acme/tool".into()), ..Default::default() };
        let now = follow_repo(again, &seen(2));
        assert_eq!((now.repo_id, now.owner_changed), (Some(2), false));
        assert!(follow_repo(now, &seen(3)).repo_replaced, "그 뒤에 또 바뀌면 다시 알린다.");
    }

    /// 저장소를 바꾸면 winget의 새 버전이 바로 사라지고, 사용자가 winget을 다시 고르면 되돌아온다. 이전 버전이 저장한 목록도 열 때 고쳐진다.
    #[cfg(windows)]
    #[tokio::test]
    async fn changing_the_repo_drops_another_makers_winget_version_at_once() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().join("data"));
        let exe = tmp.path().join("winget.cmd");
        let entry = r"ARP\User\X64\{11111111-2222-3333-4444-555555555555}_is1";
        let listed = format!(
            "Battery Hub [OtherMaker.BatteryHub]\r\nVersion: 1.1.5\r\nLocal Identifier: {entry}\r\nInstaller Category: exe\r\nOrigin Source: winget\r\nAvailable Upgrades:\r\n  winget [2.1.4]\r\n"
        );
        std::fs::write(tmp.path().join("list.txt"), listed).unwrap();
        std::fs::write(&exe, "@type \"%~dp0list.txt\"\r\n").unwrap();
        let mut app = untracked_entry("hub-1", "Battery Hub", "Acme", "1.1.5");
        (app.registry_arp_id, app.sources) = (Some(entry.into()), vec![SourceKind::Registry, SourceKind::Winget]);
        app.winget = Some(WingetInfo { package_id: "OtherMaker.BatteryHub".into(), available_version: Some("2.1.4".into()), found_by_id: Some(true), ..Default::default() });
        status::evaluate_app(&mut app, 3, Utc::now());
        assert_eq!((app.status, app.latest_version_display.as_deref()), (AppStatus::Outdated, Some("2.1.4")));
        let (key, old_app) = (app.canonical_key.clone(), app.clone());
        let mut snapshot: InventorySnapshot = serde_json::from_value(serde_json::json!({
            "schema_version": SCHEMA_VERSION, "scanned_at": "2026-12-28T00:00:00Z", "checked_at": null,
            "min_release_age_days": 3, "winget_error": null, "warnings": [], "apps": [app]
        }))
        .unwrap();
        let store = InventoryStore::new(paths.inventory_path());
        store.save(&snapshot).unwrap();

        let mut config = edit_config(&paths, false).unwrap();
        config.link_repo(&key, "acme/battery-monitor".into(), None);
        let linked = save_config_and_refresh(&paths, config).unwrap().unwrap().apps.remove(0);
        assert_eq!((linked.status, linked.management, linked.latest_version_raw.as_deref()), (AppStatus::NeedsCheck, ManagementChannel::Github, None));
        assert_eq!(linked.other_winget.unwrap().package_id, "OtherMaker.BatteryHub");

        // 이전 버전이 저장한 목록. 자동으로 찾은 저장소를 사용자가 다시 고른 것도 직접 연결한 것이다.
        let found = LinkEvidence::RegistryUrl { field: "URLInfoAbout".into(), url: "https://github.com/acme/battery-monitor".into() };
        for evidence in [LinkEvidence::UserManual, found] {
            let github = linked.github.clone().map(|link| RepoLink { evidence, ..link });
            snapshot.apps = vec![AppEntry { github, management: ManagementChannel::Both, ..old_app.clone() }];
            store.save(&snapshot).unwrap();
            let mut read = store.load().unwrap().unwrap();
            hydrate_snapshot_for_view(&paths, &load_config(&paths).unwrap(), &mut read);
            let shown = &read.apps[0];
            assert_eq!((shown.status, shown.management, shown.latest_version_raw.as_deref()), (AppStatus::NeedsCheck, ManagementChannel::Github, None));
        }

        let (chosen, before, _) = set_winget_id_with(&paths, "hub-1", Some("OtherMaker.BatteryHub"), false, exe.to_string_lossy().into()).await.unwrap();
        assert_eq!(before.as_deref(), Some("OtherMaker.BatteryHub"));
        assert_eq!((chosen.management, chosen.latest_version_display.as_deref(), chosen.other_winget.is_none()), (ManagementChannel::Both, Some("2.1.4"), true));
        let (off, ..) = set_winget_id_with(&paths, "hub-1", None, false, exe.to_string_lossy().into()).await.unwrap();
        assert_eq!((off.management, off.winget_unlinked, off.other_winget.is_none()), (ManagementChannel::Github, true, true));
    }

    /// 연결을 끊은 프로그램을 다시 연결한다. 제거 목록에 없는 스토어 프로그램은 ID를 확정하지 않고 자동 연결로 되돌린다.
    #[cfg(windows)]
    #[tokio::test]
    async fn linking_winget_again_turns_it_back_on() {
        let msix = r"MSIX\Acme.Hub_2.0.0.0_x64__acme";
        let cases = [(r"ARP\User\X64\Hub", SourceKind::Registry, Some("Acme.Hub")), (msix, SourceKind::Winget, None)];
        for (entry, source, pinned) in cases {
            let tmp = tempfile::tempdir().unwrap();
            let paths = AppPaths::from_root(tmp.path().join("data"));
            let exe = tmp.path().join("winget.cmd");
            let listed = format!(
                "Hub [Acme.Hub]\r\nVersion: 1.0\r\nLocal Identifier: {entry}\r\nInstaller Category: exe\r\nOrigin Source: winget\r\nAvailable Upgrades:\r\n  winget [2.0]\r\n"
            );
            std::fs::write(tmp.path().join("list.txt"), listed).unwrap();
            std::fs::write(&exe, "@type \"%~dp0list.txt\"\r\n").unwrap();
            let mut app = untracked_entry("hub-1", "Hub", "Acme", "1.0");
            (app.registry_arp_id, app.sources) = (Some(entry.into()), vec![source]);
            app.winget = Some(WingetInfo { package_id: "Acme.Hub".into(), available_version: Some("2.0".into()), ..Default::default() });
            let key = app.canonical_key.clone();
            let snapshot: InventorySnapshot = serde_json::from_value(serde_json::json!({
                "schema_version": SCHEMA_VERSION, "scanned_at": "2026-12-28T00:00:00Z", "checked_at": null,
                "min_release_age_days": 3, "winget_error": null, "warnings": [], "apps": [app]
            }))
            .unwrap();
            InventoryStore::new(paths.inventory_path()).save(&snapshot).unwrap();
            let set = async |id: Option<&str>| {
                set_winget_id_with(&paths, "hub-1", id, false, exe.to_string_lossy().into()).await.map(|(app, ..)| app)
            };

            let off = set(None).await.unwrap();
            assert_eq!((off.winget.is_none(), off.winget_unlinked, off.status), (true, true, AppStatus::Untracked), "{entry}");
            // 설치된 프로그램과 맞지 않는 ID로는 연결을 되살리지 않는다.
            assert!(set(Some("Acme.Other")).await.is_err());
            assert!(load_config(&paths).unwrap().unlinked_winget.contains(&key));

            let on = set(off.unlinked_winget_id.as_deref()).await.unwrap();
            assert_eq!((on.winget_unlinked, on.unlinked_winget_id.is_none(), on.status), (false, true, AppStatus::Outdated), "{entry}");
            assert_eq!(on.winget.unwrap().package_id, "Acme.Hub");
            let config = load_config(&paths).unwrap();
            assert!(config.unlinked_winget.is_empty());
            assert_eq!(config.winget_ids.get(&key).map(String::as_str), pinned);
        }
    }

    async fn spawn_batch_server(
        fail_on_second: Arc<AtomicBool>,
    ) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let flag = Arc::clone(&fail_on_second);
                tokio::spawn(async move {
                    let Some(req) = testing::read_request(&mut sock).await else { return };
                    let path = req
                        .lines()
                        .next()
                        .unwrap_or("")
                        .split_whitespace()
                        .nth(1)
                        .unwrap_or("/");
                    let (status, headers, body) = if path.starts_with("/search/repositories")
                        && path.contains("Alpha")
                    {
                        (
                            200,
                            vec![("X-RateLimit-Remaining", "29")],
                            r#"{"items":[{"full_name":"acme/Alpha","owner":{"login":"acme"},"html_url":"https://github.com/acme/Alpha","description":"Alpha","stargazers_count":500,"updated_at":"2026-12-20T00:00:00Z"}]}"#,
                        )
                    } else if path == "/repos/acme/Alpha/releases?per_page=30" {
                        (
                            200,
                            vec![],
                            r#"[{"tag_name":"v1.0.0","published_at":"2026-12-10T00:00:00Z","prerelease":false,"draft":false,"html_url":"https://github.com/acme/Alpha/releases/tag/v1.0.0","body":null}]"#,
                        )
                    } else if path.starts_with("/search/repositories") && path.contains("Beta") {
                        if flag.load(Ordering::Relaxed) {
                            (
                                403,
                                vec![
                                    ("X-RateLimit-Remaining", "0"),
                                    ("X-RateLimit-Reset", "1900000000"),
                                ],
                                r#"{"message":"API rate limit exceeded"}"#,
                            )
                        } else {
                            (
                                200,
                                vec![("X-RateLimit-Remaining", "28")],
                                r#"{"items":[{"full_name":"betaorg/Beta","owner":{"login":"betaorg"},"html_url":"https://github.com/betaorg/Beta","description":"Beta","stargazers_count":200,"updated_at":"2026-12-20T00:00:00Z"}]}"#,
                            )
                        }
                    } else if path == "/repos/betaorg/Beta/releases?per_page=30" {
                        (
                            200,
                            vec![],
                            r#"[{"tag_name":"v2.0.0","published_at":"2026-12-15T00:00:00Z","prerelease":false,"draft":false,"html_url":"https://github.com/betaorg/Beta/releases/tag/v2.0.0","body":null}]"#,
                        )
                    } else {
                        (404, vec![], "{}")
                    };
                    let mut resp = format!(
                        "HTTP/1.1 {status} OK\r\nContent-Length: {}\r\nConnection: close\r\nContent-Type: application/json\r\n",
                        body.len()
                    );
                    for (k, v) in headers {
                        resp.push_str(&format!("{k}: {v}\r\n"));
                    }
                    resp.push_str("\r\n");
                    resp.push_str(body);
                    testing::reply(sock, resp.as_bytes()).await;
                });
            }
        });
        format!("http://127.0.0.1:{}", addr.port())
    }

    #[tokio::test]
    async fn batch_suggest_saves_partial_results_on_rate_limit_and_resumes() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf());
        let now = Utc::now().to_rfc3339();
        let snap = InventorySnapshot {
            schema_version: SCHEMA_VERSION.into(),
            scanned_at: now.clone(),
            checked_at: Some(now),
            min_release_age_days: 3,
            winget_error: None,
            winget_error_i18n: None,
            tool_scan_errors: Vec::new(),
        system_scan_errors: Vec::new(),
            warnings: vec![],
            warnings_i18n: Vec::new(),
            apps: vec![
                untracked_entry("alpha-11111111", "Alpha", "acme", "1.0.0"),
                untracked_entry("beta-22222222", "Beta", "betaorg", "2.0.0"),
            ],
            download_archives: vec![],
        };
        InventoryStore::new(paths.inventory_path()).save(&snap).unwrap();

        let rate_limit_beta = Arc::new(AtomicBool::new(true));
        let base = spawn_batch_server(Arc::clone(&rate_limit_beta)).await;
        let client = GitHubClient::with_base_url(base, None, ApiCache::default(), 3600).unwrap();

        // 1차 실행: Alpha 성공 저장 후 Beta에서 한도 초과 중단
        let (_, _, first_report) = suggest_all_with_client(
            &paths,
            &client,
            BatchSuggestOptions {
                limit: None,
                force: false,
                max_rate_limit_wait_secs: 0,
            },
            Arc::new(AtomicBool::new(false)),
            None,
        )
        .await
        .unwrap();
        assert!(first_report.rate_limited);
        assert_eq!(first_report.checked_now, 1);
        assert_eq!(first_report.remaining, 1);
        assert_eq!(first_report.strong_apps_found, 1);

        // 자동 연결이 절대 되지 않았는지 확인
        let saved = InventoryStore::new(paths.inventory_path()).load().unwrap().unwrap();
        assert!(saved.apps.iter().all(|a| a.github.is_none()));

        // 2차 재개: 한도 해제 후 Beta만 검색(Alpha는 건너뜀)
        rate_limit_beta.store(false, Ordering::Relaxed);
        let (_, _, second_report) = suggest_all_with_client(
            &paths,
            &client,
            BatchSuggestOptions::default(),
            Arc::new(AtomicBool::new(false)),
            None,
        )
        .await
        .unwrap();
        assert!(!second_report.rate_limited);
        assert_eq!(second_report.skipped_cached, 1);
        assert_eq!(second_report.checked_now, 1);
        assert_eq!(second_report.remaining, 0);
        assert_eq!(second_report.strong_apps_found, 2);
    }

    #[test]
    fn manual_register_unregister_and_note_preserve_files_and_dedup() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().join("data"));
        let app_dir = tmp.path().join("MyPortable");
        std::fs::create_dir_all(&app_dir).unwrap();
        let exe = testing::write_program(&app_dir, "SoloTool", b"MZ-fake-portable");

        // 파일 직접 등록 (dry_run 먼저 확인)
        let (dry_outcome, _) = register_manual_app(&paths, &exe, None, true).unwrap();
        assert_eq!(dry_outcome, RegisterOutcome::Registered);
        assert!(!paths.config_path().exists());

        let (outcome, registered) = register_manual_app(&paths, &exe, None, false).unwrap();
        assert_eq!(outcome, RegisterOutcome::Registered);
        assert!(registered.manual_registered);
        assert!(exe.is_file());

        // 같은 폴더 또는 같은 exe를 다시 등록하면 새로 만들지 않고 기존 항목 반환
        let (dup_outcome, dup_app) = register_manual_app(&paths, &app_dir, None, false).unwrap();
        assert_eq!(dup_outcome, RegisterOutcome::AlreadyExists);
        assert_eq!(dup_app.id, registered.id);

        // 메모 저장(한 줄 정규화), 201자 거부, 삭제
        let (_, before, after) = set_app_note(&paths, &registered.id, Some("테스트\n메모"), false).unwrap();
        assert_eq!(before, None);
        assert_eq!(after.as_deref(), Some("테스트 메모"));
        let over = "가".repeat(201);
        assert!(set_app_note(&paths, &registered.id, Some(&over), false).is_err());

        // 등록 해제 시 인벤토리·설정에서만 빠지고 원본 파일은 그대로 남는다.
        unregister_manual_app(&paths, &registered.id, false).unwrap();
        assert!(exe.is_file());
        let snap = InventoryStore::new(paths.inventory_path()).load().unwrap().unwrap();
        assert!(snap.apps.is_empty());
    }

    #[tokio::test]
    async fn winget_description_fetch_preserves_concurrent_note_check_and_cache_updates() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf());
        let inv_store = InventoryStore::new(paths.inventory_path());
        let cache_store = CacheStore::new(paths.cache_path());

        let mut app_a = untracked_entry("widget-11111111", "Widget", "Example Org", "1.0.0");
        app_a.management = ManagementChannel::Winget;
        app_a.sources = vec![SourceKind::Winget];
        app_a.winget = Some(model::WingetInfo {
            package_id: "Example.Widget".into(),
            installed_version: Some("1.0.0".into()),
            available_version: None,
            source: Some("winget".into()),
            local_identifier: None,
            installed_scope: None,
            installer_category: None,
            confirmed_match: None,
            ..Default::default()
        });
        let app_b = untracked_entry("other-22222222", "Other", "Other Org", "2.0.0");

        let now = Utc::now().to_rfc3339();
        inv_store
            .save(&InventorySnapshot {
                schema_version: SCHEMA_VERSION.into(),
                scanned_at: now.clone(),
                checked_at: None,
                min_release_age_days: 3,
                winget_error: None,
                winget_error_i18n: None,
                tool_scan_errors: Vec::new(),
        system_scan_errors: Vec::new(),
                warnings: vec![],
                warnings_i18n: Vec::new(),
                apps: vec![app_a.clone(), app_b.clone()],
                download_archives: vec![],
            })
            .unwrap();

        let mut initial_cache = ApiCache::default();
        initial_cache.repos.insert(
            "org/initial".into(),
            github::CachedRepoEntry {
                full_name: "org/initial".into(),
                html_url: "https://github.com/org/initial".into(),
                archived: Some(false),
                description: Some("Initial repo".into()),
                repo_fetched_at: Some(now.clone()),
                ..Default::default()
            },
        );
        cache_store.save(&initial_cache).unwrap();

        let (started_tx, started_rx) = tokio::sync::oneshot::channel::<()>();
        let (proceed_tx, proceed_rx) = tokio::sync::oneshot::channel::<()>();
        let paths_task = paths.clone();
        let app_a_id = app_a.id.clone();
        let task = tokio::spawn(async move {
            fetch_single_winget_description_with(&paths_task, &app_a_id, |_pkg_id| async move {
                let _ = started_tx.send(());
                let _ = proceed_rx.await;
                Some("Fetched winget summary".to_string())
            })
            .await
        });

        // Wait until the winget lookup is in flight.
        started_rx.await.unwrap();

        // Simulate concurrent note save, check result save, and cache write.
        set_app_note(&paths, &app_a.id, Some("동시 저장 메모"), false).unwrap();
        let mut concurrent_snap = inv_store.load().unwrap().unwrap();
        let checked_ts = Utc::now().to_rfc3339();
        concurrent_snap.checked_at = Some(checked_ts.clone());
        concurrent_snap.apps[0].check_meta.checked_at = Some(checked_ts.clone());
        concurrent_snap.apps[1].status = AppStatus::Outdated;
        inv_store.save(&concurrent_snap).unwrap();

        let mut concurrent_cache = cache_store.load().unwrap();
        concurrent_cache.repos.insert(
            "org/concurrent".into(),
            github::CachedRepoEntry {
                full_name: "org/concurrent".into(),
                html_url: "https://github.com/org/concurrent".into(),
                archived: Some(false),
                description: Some("Concurrent repo".into()),
                repo_fetched_at: Some(checked_ts.clone()),
                ..Default::default()
            },
        );
        cache_store.save(&concurrent_cache).unwrap();

        // Release lookup and verify both sides survived.
        proceed_tx.send(()).unwrap();
        let update = task.await.unwrap().unwrap().expect("expected description update");
        assert_eq!(update.app_id, app_a.id);
        assert_eq!(update.description.source, "winget_package_description");
        assert_eq!(update.description.content, "Fetched winget summary");

        let final_snap = inv_store.load().unwrap().unwrap();
        assert_eq!(final_snap.checked_at.as_deref(), Some(checked_ts.as_str()));
        let final_a = final_snap.apps.iter().find(|a| a.id == app_a.id).unwrap();
        assert_eq!(final_a.note.as_deref(), Some("동시 저장 메모"));
        assert_eq!(
            final_a.check_meta.checked_at.as_deref(),
            Some(checked_ts.as_str())
        );
        assert!(final_a.descriptions.iter().any(|d| {
            d.source == "winget_package_description" && d.content == "Fetched winget summary"
        }));
        let final_b = final_snap.apps.iter().find(|a| a.id == app_b.id).unwrap();
        assert_eq!(final_b.status, AppStatus::Outdated);

        let final_cache = cache_store.load().unwrap();
        assert!(final_cache.repos.contains_key("org/initial"));
        assert!(final_cache.repos.contains_key("org/concurrent"));
        assert_eq!(
            final_cache
                .winget_descriptions
                .get("example.widget")
                .and_then(|c| c.description.as_deref()),
            Some("Fetched winget summary")
        );
    }

    #[tokio::test]
    async fn identifies_version_by_file_hash_from_saved_result_without_network() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(dir.path().to_path_buf());
        let exe = dir.path().join("SampleBlocker.exe");
        std::fs::write(&exe, b"sample blocker 2.2.4").unwrap();
        let exe = exe.to_string_lossy().to_string();
        let sha256 = update::verify::compute_file_sha256(Path::new(&exe)).unwrap();
        let mut cache = ApiCache::default();
        cache.release_digests.insert(
            github::release_digest_key("acme/blocker", &sha256),
            github::CachedReleaseDigest {
                found: Some(ReleaseFileMatch { tag: "v2.2.4".into(), file_name: "SampleBlocker_amd64.exe".into() }),
                fetched_at: Utc::now().to_rfc3339(),
            },
        );
        let client = GitHubClient::with_base_url("http://127.0.0.1:9".into(), None, cache, 3600).unwrap();

        let unknown = |path: &str| {
            let mut app = untracked_entry("sample-blocker", "SampleBlocker", "Acme", "1");
            app.installed_version_raw = None;
            app.installed_version_display = None;
            app.executable_path = Some(path.to_string());
            let mut config = AppConfig::default();
            config.link_repo(&app.canonical_key, "acme/blocker".into(), None);
            detect::merge::apply_config_overrides(&mut app, &config);
            app
        };
        let mut apps = vec![unknown(&exe), unknown(r"C:\nope\missing.exe")];
        identify_unknown_versions(&paths, &mut apps, None, &client, Utc::now()).await;
        assert_eq!(apps[0].installed_version_display.as_deref(), Some("2.2.4"));
        assert_eq!(
            apps[0].version_evidence,
            Some(VersionEvidence::ReleaseDigest {
                repo: "acme/blocker".into(),
                tag: "v2.2.4".into(),
                file_name: "SampleBlocker_amd64.exe".into(),
            })
        );
        assert_eq!((apps[1].installed_version_raw.as_deref(), &apps[1].version_evidence), (None, &None));

        // 파일이 바뀌면 저장된 해시와 결과를 쓰지 않는다. 조회하지 못하면 버전을 모르는 상태로 둔다.
        std::fs::write(&exe, b"modified sample blocker").unwrap();
        let mut changed = vec![unknown(&exe)];
        identify_unknown_versions(&paths, &mut changed, None, &client, Utc::now()).await;
        assert_eq!(changed[0].installed_version_raw, None);
    }

    /// 확인하는 동안 다른 창과 명령에서 적은 설정 기록과 설정을 이전에 읽은 내용으로 덮지 않는다.
    #[test]
    fn settings_written_during_a_scan_are_kept() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(dir.path().to_path_buf());
        let app = untracked_entry("sample", "Sample", "Acme", "1.0");
        let key = app.canonical_key.clone();
        let snapshot: InventorySnapshot = serde_json::from_value(serde_json::json!({
            "schema_version": SCHEMA_VERSION, "scanned_at": "2026-12-26T00:00:00Z", "checked_at": null,
            "min_release_age_days": 3, "winget_error": null, "warnings": [], "apps": [app]
        }))
        .unwrap();
        let store = InventoryStore::new(paths.inventory_path());
        store.save(&snapshot).unwrap();
        let step = |text: String| setup::NewStep { kind: model::SetupKind::Config, text, source_url: None, how_to_revert: None };

        let used = load_config(&paths).unwrap();
        std::thread::scope(|scope| {
            for writer in 0..4 {
                let (paths, step) = (&paths, &step);
                scope.spawn(move || (0..5).for_each(|n| drop(setup::record_step(paths, "sample", step(format!("{writer}-{n}")), false).unwrap())));
            }
            scope.spawn(|| {
                (0..10).for_each(|n| {
                    let mut config = edit_config(&paths, false).unwrap();
                    config.background_check.interval_hours = 6 + n;
                    config.save().unwrap();
                });
            });
            // 확인이 끝난 것은 시작할 때의 설정과 목록을 들고 있다.
            scope.spawn(|| (0..5).for_each(|_| save_scanned(&paths, &mut snapshot.clone(), &used, &[]).unwrap()));
        });
        let config = load_config(&paths).unwrap();
        let ids: std::collections::BTreeSet<_> = config.setups[&key].steps.iter().map(|s| s.id.as_str()).collect();
        assert_eq!((ids.len(), config.background_check.interval_hours), (20, 15));

        // 그사이 등록 키가 바뀐 것을 알아냈으면 새로 적은 기록도 새 키로 옮기고, 저장하는 목록에도 넣는다.
        let mut scanned = snapshot.clone();
        scanned.apps[0].canonical_key = "moved".into();
        save_scanned(&paths, &mut scanned, &used, &[(key.clone(), "moved".into())]).unwrap();
        let config = load_config(&paths).unwrap();
        assert!(!config.setups.contains_key(&key) && config.setups["moved"].steps.len() == 20);
        assert_eq!(store.load().unwrap().unwrap().apps[0].setup.as_ref().unwrap().steps.len(), 20);
    }

    #[test]
    fn restores_a_received_file_to_the_list_and_back() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(dir.path().to_path_buf());
        let mut installer = untracked_entry("sample-setup", "Sample Setup", "Acme", "1.0");
        installer.downloads_file = Some(model::DownloadsFileKind::Installer);
        let mut other = untracked_entry("other", "Other", "Acme", "1.0");
        other.downloads_file = None;
        let snapshot: InventorySnapshot = serde_json::from_value(serde_json::json!({
            "schema_version": SCHEMA_VERSION, "scanned_at": "2026-12-26T00:00:00Z", "checked_at": null,
            "min_release_age_days": 3, "winget_error": null, "warnings": [], "apps": [installer, other]
        }))
        .unwrap();
        InventoryStore::new(paths.inventory_path()).save(&snapshot).unwrap();
        save_config_and_refresh(&paths, edit_config(&paths, false).unwrap()).unwrap();
        let received = || load_app(&paths, "sample-setup").unwrap().received_file.is_some();
        assert!(received());
        set_received_shown(&paths, "sample-setup", true, true).unwrap();
        assert!(received(), "dry-run");
        set_received_shown(&paths, "sample-setup", true, false).unwrap();
        assert!(!received());
        set_received_shown(&paths, "sample-setup", false, false).unwrap();
        assert!(received());
        assert!(set_received_shown(&paths, "other", true, false).is_err());
    }
}
