//! @file lib.rs
//! @brief AppKeep 핵심 라이브러리 진입점 · 공통 스캔/확인/상태 변경 오케스트레이션

pub mod detect;
pub mod github;
pub mod icons;
pub mod model;
pub mod risk;
pub mod state;
pub mod status;
pub mod update;
pub mod version;

use chrono::{DateTime, Utc};
use github::{GitHubClient, RepoCheckOutcome, SearchError};
use model::{
    AppConfig, AppEntry, AppStatus, InventorySnapshot, LinkEvidence, RepoCandidate, RepoLink,
    SCHEMA_VERSION, ScanSummary,
};
use serde::{Deserialize, Serialize};
use state::{AppPaths, CacheStore, ConfigStore, InventoryStore};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use thiserror::Error;
use tokio::sync::Semaphore;

pub const DEFAULT_MIN_RELEASE_AGE_DAYS: u32 = 3;
pub const DEFAULT_CACHE_TTL_SECS: i64 = 3600;
const GITHUB_CONCURRENCY: usize = 6;

#[derive(Debug, Error)]
pub enum AppKeepError {
    #[error("설정/상태 입출력 오류: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON 직렬화 오류: {0}")]
    Json(#[from] serde_json::Error),
    #[error("잘못된 입력: {0}")]
    InvalidInput(String),
    #[error("프로그램 ID를 찾지 못함: {0}")]
    NotFound(String),
    #[error("외부 명령 오류: {0}")]
    Command(String),
    #[error("GitHub API 오류: {0}")]
    GitHub(String),
}

pub type Result<T> = std::result::Result<T, AppKeepError>;

/// 설치된 프로그램 전체를 탐지해 병합하고 설정(수동 연결, 무시, 건너뛰기)을 적용한다.
pub async fn scan_inventory(config: &AppConfig, now: DateTime<Utc>) -> (InventorySnapshot, Vec<String>) {
    scan_inventory_with_paths(&AppPaths::resolve(), config, now).await
}

/// 지정한 `AppPaths`의 기록된 무설치 버전 정보를 반영해 설치된 프로그램 전체를 탐지한다.
pub async fn scan_inventory_with_paths(
    paths: &AppPaths,
    config: &AppConfig,
    now: DateTime<Utc>,
) -> (InventorySnapshot, Vec<String>) {
    let mut warnings = Vec::new();
    let downloads_map = detect::zone::scan_downloads_zone_map();

    let registry_apps = detect::registry::scan_registry();
    let (winget_apps, winget_error) = detect::winget::scan_winget().await;
    if let Some(err) = &winget_error {
        warnings.push(err.clone());
    }

    let portable_dirs = detect::portable::effective_portable_dirs(&config.portable_dirs);
    let applied_versions = state::PortableVersionStore::new(paths.portable_versions_path())
        .load()
        .unwrap_or_default();
    let portable_apps = detect::portable::scan_portable_dirs_with_versions(
        &portable_dirs,
        &downloads_map,
        &applied_versions,
    );

    let mut apps = detect::merge::merge_sources(
        registry_apps,
        winget_apps,
        portable_apps,
        &downloads_map,
        config,
    );
    let download_archives = detect::zone::collect_unmatched_download_archives(&downloads_map, &apps);

    if let Some(err) = &winget_error {
        for app in &mut apps {
            if app.winget.is_some() && app.github.is_none() {
                app.check_meta.error = Some(err.clone());
            }
        }
    }

    for app in &mut apps {
        status::evaluate_app(app, config.min_release_age_days, now);
    }
    risk::apply_risk_to_apps(&mut apps, config);
    sort_apps(&mut apps);

    let snapshot = InventorySnapshot {
        schema_version: SCHEMA_VERSION.to_string(),
        scanned_at: now.to_rfc3339(),
        checked_at: None,
        min_release_age_days: config.min_release_age_days,
        winget_error,
        warnings: warnings.clone(),
        apps,
        download_archives,
    };
    (snapshot, warnings)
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
    on_progress: Option<&(dyn Fn(String) + Send + Sync)>,
) -> Result<(InventorySnapshot, ScanSummary)> {
    let single = only_id.map(|id| {
        let mut s = HashSet::new();
        s.insert(id.to_string());
        s
    });
    check_updates_with_filter(paths, config, existing, single.as_ref(), force, rescan, on_progress).await
}

async fn check_updates_with_filter(
    paths: &AppPaths,
    config: &AppConfig,
    existing: Option<InventorySnapshot>,
    only_ids: Option<&HashSet<String>>,
    force: bool,
    rescan: bool,
    on_progress: Option<&(dyn Fn(String) + Send + Sync)>,
) -> Result<(InventorySnapshot, ScanSummary)> {
    let now = Utc::now();
    let (mut snapshot, scan_warnings) = if rescan || existing.is_none() {
        if let Some(cb) = on_progress {
            cb("설치된 프로그램 목록을 검색하는 중...".to_string());
        }
        let (mut snap, warns) = scan_inventory_with_paths(paths, config, now).await;
        // 이전 확인 결과를 보존해 캐시/한도 초과 시에도 확인 시각과 마지막 결과를 잃지 않는다.
        if let Some(prev) = existing {
            let prev_by_id: HashMap<String, AppEntry> =
                prev.apps.into_iter().map(|a| (a.id.clone(), a)).collect();
            let winget_failed = snap.winget_error.is_some();
            for app in &mut snap.apps {
                if let Some(old) = prev_by_id.get(&app.id) {
                    if app.release.is_none() && same_repo(&app.github, &old.github) {
                        app.release = old.release.clone();
                        app.check_meta = old.check_meta.clone();
                    }
                    if app.candidates.is_empty() && !old.candidates.is_empty() && app.github.is_none() {
                        app.candidates = old.candidates.clone();
                    }
                    if app.suggest_checked_at.is_none()
                        && old.suggest_checked_at.is_some()
                        && app.github.is_none()
                    {
                        app.suggest_checked_at = old.suggest_checked_at.clone();
                    }
                    if winget_failed && app.winget.is_none() && old.winget.is_some() {
                        app.winget = old.winget.clone();
                        app.check_meta.error = snap.winget_error.clone();
                    }
                    if let (Some(curr_gh), Some(old_gh)) = (&mut app.github, &old.github)
                        && curr_gh.evidence == old_gh.evidence
                        && (old_gh.owner_changed || old_gh.repo_renamed)
                    {
                        curr_gh.owner = old_gh.owner.clone();
                        curr_gh.repo = old_gh.repo.clone();
                        curr_gh.full_name = old_gh.full_name.clone();
                        curr_gh.html_url = old_gh.html_url.clone();
                        curr_gh.original_full_name = old_gh.original_full_name.clone();
                        curr_gh.owner_changed = old_gh.owner_changed;
                        curr_gh.repo_renamed = old_gh.repo_renamed;
                    }
                }
            }
            if winget_failed {
                let known_ids: HashSet<String> = snap.apps.iter().map(|a| a.id.clone()).collect();
                for (old_id, mut old_app) in prev_by_id {
                    if !known_ids.contains(&old_id) && old_app.winget.is_some() {
                        old_app.check_meta.error = snap.winget_error.clone();
                        snap.apps.push(old_app);
                    }
                }
            }
        }
        (snap, warns)
    } else {
        let mut snap = existing.unwrap();
        // 수동 연결·무시·건너뛰기 등 최신 설정을 즉시 반영한다.
        for app in &mut snap.apps {
            detect::merge::apply_config_overrides(app, config);
        }
        (snap, Vec::new())
    };

    if let Some(target_ids) = only_ids
        && let Some(missing) = target_ids
            .iter()
            .find(|id| !snapshot.apps.iter().any(|a| &a.id == *id))
    {
        return Err(AppKeepError::NotFound(missing.clone()));
    }

    let cache_store = CacheStore::new(paths.cache_path());
    let cache = cache_store.load().unwrap_or_default();
    let client = Arc::new(GitHubClient::new(cache, DEFAULT_CACHE_TTL_SECS)?);
    if let Some(cb) = on_progress {
        if client.has_token() {
            cb("GitHub 인증 토큰을 메모리에서 사용함 (gh auth token)".to_string());
        } else {
            cb("GitHub 비인증 모드로 확인함 (호출 한도가 낮음)".to_string());
        }
    }

    let targets: Vec<usize> = snapshot
        .apps
        .iter()
        .enumerate()
        .filter(|(_, app)| match only_ids {
            Some(ids) => ids.contains(&app.id),
            None => !app.ignored,
        })
        .filter(|(_, app)| {
            app.github.is_some()
                || (!config.unlinked.contains(&app.canonical_key)
                    && app.pending_owner_url().is_some())
        })
        .map(|(idx, _)| idx)
        .collect();

    if let Some(cb) = on_progress {
        cb(format!("GitHub 저장소 {}개를 확인하는 중...", targets.len()));
    }

    let sem = Arc::new(Semaphore::new(GITHUB_CONCURRENCY));
    let mut handles = Vec::with_capacity(targets.len());

    for idx in targets {
        let app = snapshot.apps[idx].clone();
        let client_ref = Arc::clone(&client);
        let sem_ref = Arc::clone(&sem);
        let include_pre = config.include_prerelease;
        handles.push(tokio::spawn(async move {
            let _permit = sem_ref.acquire().await.expect("semaphore closed");
            let outcome = check_single_app(&client_ref, &app, include_pre, force).await;
            (idx, outcome)
        }));
    }

    let mut extra_warnings = scan_warnings;
    let mut rate_limited_seen = false;
    for handle in handles {
        let (idx, outcome) = handle
            .await
            .map_err(|e| AppKeepError::GitHub(format!("비동기 작업 실패: {e}")))?;
        let app = &mut snapshot.apps[idx];
        match outcome {
            SingleCheckResult::Resolved {
                link,
                release_outcome,
            } => {
                app.github = Some(link);
                apply_release_outcome(app, release_outcome, now);
                if app.check_meta.stale_due_to_rate_limit {
                    rate_limited_seen = true;
                }
            }
            SingleCheckResult::NotLinked { error } => {
                if let Some(err) = error {
                    app.check_meta.error = Some(err);
                }
            }
        }
    }

    if rate_limited_seen {
        extra_warnings.push(
            "GitHub API 호출 한도에 도달하여 일부 항목은 마지막 확인 결과를 유지함".to_string(),
        );
    }

    // 사용자가 설정에서 켠 경우에만 미매칭 다운로드 보관함의 최신 릴리스를 조회한다.
    if config.show_download_archives {
        for arch in &mut snapshot.download_archives {
            if let Some((owner, repo)) = split_full_name(&arch.github_full_name) {
                let outcome = client.fetch_repo_and_release(owner, repo, config.include_prerelease, force).await;
                if let Some(rel) = outcome.release {
                    arch.latest_version = Some(rel.display_version.clone());
                    arch.latest_release_url = Some(rel.html_url);
                    arch.has_update = match arch.extracted_version.as_deref() {
                        Some(inst) => matches!(
                            version::compare_versions(inst, &rel.tag_name),
                            version::VersionCompare::Older
                        ),
                        None => false,
                    };
                }
            }
        }
    }

    for app in &mut snapshot.apps {
        status::evaluate_app(app, config.min_release_age_days, now);
    }
    risk::apply_risk_to_apps(&mut snapshot.apps, config);
    sort_apps(&mut snapshot.apps);

    snapshot.checked_at = Some(now.to_rfc3339());
    snapshot.min_release_age_days = config.min_release_age_days;
    snapshot.warnings = dedup_warnings(extra_warnings);

    // 캐시와 인벤토리를 영속화한다(토큰은 절대 포함되지 않음).
    let cache_snapshot = client.export_cache().await;
    cache_store.save(&cache_snapshot)?;
    InventoryStore::new(paths.inventory_path()).save(&snapshot)?;

    let mut summary = status::summarize(&snapshot.apps);
    if snapshot.winget_error.is_some() && summary.partial_failures == 0 {
        summary.partial_failures = 1;
    }
    Ok((snapshot, summary))
}

enum SingleCheckResult {
    Resolved {
        link: RepoLink,
        release_outcome: RepoCheckOutcome,
    },
    NotLinked {
        error: Option<String>,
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
                evidence: LinkEvidence::RegistryOwnerUrl {
                    field,
                    url: owner_url,
                },
            },
            Ok(None) => return SingleCheckResult::NotLinked { error: None },
            Err(e) => return SingleCheckResult::NotLinked { error: Some(e) },
        }
    } else {
        return SingleCheckResult::NotLinked { error: None };
    };

    let release_outcome = client
        .fetch_repo_and_release(&link.owner, &link.repo, include_prerelease, force)
        .await;

    let mut updated_link = link;
    if let Some(resolved_repo) = &release_outcome.resolved_full_name {
        let orig = updated_link
            .original_full_name
            .clone()
            .unwrap_or_else(|| updated_link.full_name.clone());
        if !resolved_repo.eq_ignore_ascii_case(&orig) {
            let (orig_owner, orig_repo) = split_full_name(&orig).unwrap_or(("", ""));
            let (new_owner, new_repo) = split_full_name(resolved_repo).unwrap_or(("", ""));
            updated_link.owner_changed = !orig_owner.eq_ignore_ascii_case(new_owner);
            updated_link.repo_renamed = !orig_repo.eq_ignore_ascii_case(new_repo);
            updated_link.original_full_name = Some(orig);
            updated_link.owner = new_owner.to_string();
            updated_link.repo = new_repo.to_string();
            updated_link.full_name = resolved_repo.clone();
            updated_link.html_url = format!("https://github.com/{resolved_repo}");
        }
    }

    SingleCheckResult::Resolved {
        link: updated_link,
        release_outcome,
    }
}

fn apply_release_outcome(app: &mut AppEntry, outcome: RepoCheckOutcome, now: DateTime<Utc>) {
    app.check_meta.from_cache = outcome.from_cache;
    app.check_meta.stale_due_to_rate_limit = outcome.stale_due_to_rate_limit;
    app.check_meta.rate_limit_reset_at = outcome.rate_limit_reset_at;
    app.check_meta.error = outcome.error;

    if let Some(checked_at) = outcome.checked_at {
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

fn dedup_warnings(warnings: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    warnings
        .into_iter()
        .filter(|w| seen.insert(w.clone()))
        .collect()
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
    pub waiting_secs: Option<u64>,
    pub strong_found: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatchSuggestErrorItem {
    pub app_id: String,
    pub app_name: String,
    pub error: String,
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
        .ok_or_else(|| AppKeepError::InvalidInput("먼저 scan 또는 check를 실행하세요".into()))?;
    let idx = snapshot
        .apps
        .iter()
        .position(|a| a.id == app_id)
        .ok_or_else(|| AppKeepError::NotFound(app_id.to_string()))?;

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
        .map_err(|e| AppKeepError::GitHub(e.to_string()))?;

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
        .ok_or_else(|| AppKeepError::InvalidInput("먼저 scan 또는 check를 실행하세요".into()))?;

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
            cb(BatchSuggestProgress {
                current: pos + 1,
                total,
                app_id: app_id.clone(),
                app_name: app_name.clone(),
                stage: "searching".to_string(),
                message: format!("{}/{} 검색 중: {app_name}", pos + 1, total),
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
                    error: err,
                });
            }
        }
    }

    let now = Utc::now();
    for app in &mut snapshot.apps {
        status::evaluate_app(app, config.min_release_age_days, now);
    }
    risk::apply_risk_to_apps(&mut snapshot.apps, &config);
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
            cb(BatchSuggestProgress {
                current,
                total,
                app_id: app_id.to_string(),
                app_name: app_name.to_string(),
                stage: "rate_limit_wait".to_string(),
                message: format!("검색 한도 초기화 대기 중 ({left}초 남음)"),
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
        return Err(AppKeepError::InvalidInput("연결할 항목이 없음".into()));
    }
    let mut config = load_config(paths)?;
    let inv_store = InventoryStore::new(paths.inventory_path());
    let snap = inv_store
        .load()?
        .ok_or_else(|| AppKeepError::InvalidInput("먼저 scan 또는 check를 실행하세요".into()))?;

    let mut target_ids = HashSet::new();
    for (app_id, repo) in links {
        let Some((owner, name)) = split_full_name(repo) else {
            return Err(AppKeepError::InvalidInput(format!(
                "저장소 형식은 owner/repo여야 함: {repo}"
            )));
        };
        let app = snap
            .apps
            .iter()
            .find(|a| &a.id == app_id)
            .ok_or_else(|| AppKeepError::NotFound(app_id.clone()))?;
        config.unlinked.remove(&app.canonical_key);
        config
            .links
            .insert(app.canonical_key.clone(), format!("{owner}/{name}"));
        target_ids.insert(app.id.clone());
    }

    let refreshed = save_config_and_refresh(paths, &config)?
        .ok_or_else(|| AppKeepError::InvalidInput("인벤토리를 갱신하지 못함".into()))?;

    check_updates_with_filter(
        paths,
        &config,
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

/// 설정 변경 후 저장하고 인벤토리가 있으면 상태를 재평가해 반영한다.
pub fn save_config_and_refresh(
    paths: &AppPaths,
    config: &AppConfig,
) -> Result<Option<InventorySnapshot>> {
    ConfigStore::new(paths.config_path()).save(config)?;
    let inv_store = InventoryStore::new(paths.inventory_path());
    if let Some(mut snap) = inv_store.load()? {
        let now = Utc::now();
        for app in &mut snap.apps {
            detect::merge::apply_config_overrides(app, config);
            status::evaluate_app(app, config.min_release_age_days, now);
        }
        risk::apply_risk_to_apps(&mut snap.apps, config);
        sort_apps(&mut snap.apps);
        inv_store.save(&snap)?;
        return Ok(Some(snap));
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{CheckMeta, ManagementChannel, SourceKind};
    use crate::state::ApiCache;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    fn untracked_entry(id: &str, name: &str, publisher: &str, version: &str) -> AppEntry {
        AppEntry {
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
            suggest_eligible: true,
            disambiguator: None,
            protected: false,
            modified_warning: None,
            update_risk: model::UpdateRiskInfo::default(),
            check_meta: CheckMeta::default(),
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
                    let mut buf = vec![0u8; 4096];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    let req = String::from_utf8_lossy(&buf[..n]).to_string();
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
                    let _ = sock.write_all(resp.as_bytes()).await;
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
            warnings: vec![],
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
}
