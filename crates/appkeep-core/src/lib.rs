//! @file lib.rs
//! @brief AppKeep 핵심 라이브러리 진입점 · 공통 스캔/확인/상태 변경 오케스트레이션

pub mod detect;
pub mod github;
pub mod icons;
pub mod model;
pub mod state;
pub mod status;
pub mod version;

use chrono::{DateTime, Utc};
use github::{GitHubClient, RepoCheckOutcome};
use model::{
    AppConfig, AppEntry, AppStatus, InventorySnapshot, LinkEvidence, RepoLink, ScanSummary,
    SCHEMA_VERSION,
};
use state::{AppPaths, CacheStore, ConfigStore, InventoryStore};
use std::collections::{HashMap, HashSet};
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
    let mut warnings = Vec::new();
    let downloads_map = detect::zone::scan_downloads_zone_map();

    let registry_apps = detect::registry::scan_registry();
    let (winget_apps, winget_error) = detect::winget::scan_winget().await;
    if let Some(err) = &winget_error {
        warnings.push(err.clone());
    }

    let portable_dirs = detect::portable::effective_portable_dirs(&config.portable_dirs);
    let portable_apps = detect::portable::scan_portable_dirs(&portable_dirs, &downloads_map);

    let mut apps = detect::merge::merge_sources(
        registry_apps,
        winget_apps,
        portable_apps,
        &downloads_map,
        config,
    );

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
    sort_apps(&mut apps);

    let snapshot = InventorySnapshot {
        schema_version: SCHEMA_VERSION.to_string(),
        scanned_at: now.to_rfc3339(),
        checked_at: None,
        min_release_age_days: config.min_release_age_days,
        winget_error,
        warnings: warnings.clone(),
        apps,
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
    let now = Utc::now();
    let (mut snapshot, scan_warnings) = if rescan || existing.is_none() {
        if let Some(cb) = on_progress {
            cb("설치된 프로그램 목록을 검색하는 중...".to_string());
        }
        let (mut snap, warns) = scan_inventory(config, now).await;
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

    if let Some(target_id) = only_id
        && !snapshot.apps.iter().any(|a| a.id == target_id)
    {
        return Err(AppKeepError::NotFound(target_id.to_string()));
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
        .filter(|(_, app)| match only_id {
            Some(id) => app.id == id,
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

    for app in &mut snapshot.apps {
        status::evaluate_app(app, config.min_release_age_days, now);
    }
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
        AppStatus::Ignored => 4,
    }
}

fn dedup_warnings(warnings: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    warnings
        .into_iter()
        .filter(|w| seen.insert(w.clone()))
        .collect()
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
    let candidates = client
        .search_candidates(&app.name, app.publisher.as_deref())
        .await
        .map_err(AppKeepError::GitHub)?;

    snapshot.apps[idx].candidates = candidates.clone();
    inv_store.save(&snapshot)?;
    cache_store.save(&client.export_cache().await)?;
    Ok((snapshot.apps[idx].clone(), candidates))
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
        sort_apps(&mut snap.apps);
        inv_store.save(&snap)?;
        return Ok(Some(snap));
    }
    Ok(None)
}
