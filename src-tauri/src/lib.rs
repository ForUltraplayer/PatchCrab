//! @file lib.rs
//! @brief Tauri v2 IPC 명령 · appkeep-core 연결 · 비활성 검증 창 옵션

use appkeep_core::detect::zone::{self, GitHubUrlMatch};
use appkeep_core::model::{
    AppConfig, AppEntry, InventorySnapshot, RegisterOutcome, RepoCandidate, ScanSummary,
    UpdateRiskTier,
};
use appkeep_core::state::{AppPaths, InventoryStore};
use appkeep_core::update::{
    BackupRecord, HistoryRecord, HistoryStore, UpdateExecuteOptions, UpdatePlan, UpdateRunSummary,
    backup as update_backup, execute_update_plan as core_execute_update_plan,
    prepare_update_plan as core_prepare_update_plan, rollback_app as core_rollback_app,
};
use appkeep_core::{
    BatchSuggestOptions, BatchSuggestReport, WingetDescriptionUpdate, check_updates,
    fetch_single_winget_description, hydrate_snapshot_for_view, icons,
    link_repos_batch as core_link_repos_batch, load_config,
    register_manual_app as core_register_manual_app, save_config_and_refresh,
    set_app_note as core_set_app_note, set_origin_hidden as core_set_origin_hidden,
    split_full_name, status, suggest_all_repos, suggest_repos as core_suggest_repos,
    unregister_manual_app as core_unregister_manual_app, version,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{Emitter, WebviewUrl, WebviewWindowBuilder};
use url::Url;

#[derive(Default)]
struct BatchSuggestState {
    cancel_flag: Mutex<Option<Arc<AtomicBool>>>,
}

#[derive(Default)]
struct UpdateRunState {
    cancel_flag: Mutex<Option<Arc<AtomicBool>>>,
}

#[derive(Serialize)]
struct UpdateRunPayload {
    snapshot: InventorySnapshot,
    summary: ScanSummary,
    run: UpdateRunSummary,
}

#[derive(Serialize)]
struct RollbackPayload {
    snapshot: InventorySnapshot,
    summary: ScanSummary,
    backup: BackupRecord,
    #[serde(skip_serializing_if = "Option::is_none")]
    history_warning: Option<String>,
}

#[derive(Serialize)]
struct HistoryPayload {
    entries: Vec<HistoryRecord>,
    backups_by_app: HashMap<String, Vec<BackupRecord>>,
}

#[derive(Deserialize)]
struct BatchLinkInput {
    app_id: String,
    repo: String,
}

#[derive(Serialize)]
struct BatchSuggestPayload {
    snapshot: InventorySnapshot,
    summary: ScanSummary,
    report: BatchSuggestReport,
}

#[derive(Serialize)]
struct InitialPayload {
    config: AppConfig,
    snapshot: Option<InventorySnapshot>,
    summary: Option<ScanSummary>,
}

#[derive(Serialize)]
struct CheckPayload {
    snapshot: InventorySnapshot,
    summary: ScanSummary,
}

#[derive(Serialize)]
struct SuggestPayload {
    snapshot: InventorySnapshot,
    summary: ScanSummary,
    candidates: Vec<RepoCandidate>,
}

#[derive(Serialize)]
struct RegisterAppPayload {
    outcome: RegisterOutcome,
    app: AppEntry,
    snapshot: InventorySnapshot,
    summary: ScanSummary,
}

fn summarize_snapshot(snapshot: &InventorySnapshot) -> ScanSummary {
    let mut s = status::summarize(&snapshot.apps);
    if snapshot.winget_error.is_some() && s.partial_failures == 0 {
        s.partial_failures = 1;
    }
    s
}

#[tauri::command]
fn load_initial_state() -> Result<InitialPayload, String> {
    let paths = AppPaths::resolve();
    let config = load_config(&paths).map_err(|e| e.to_string())?;
    let mut snapshot = InventoryStore::new(paths.inventory_path())
        .load()
        .map_err(|e| e.to_string())?;
    if let Some(snap) = snapshot.as_mut() {
        hydrate_snapshot_for_view(&paths, &config, snap);
    }
    let summary = snapshot.as_ref().map(summarize_snapshot);
    Ok(InitialPayload {
        config,
        snapshot,
        summary,
    })
}

#[tauri::command]
async fn run_check(
    force: bool,
    rescan: bool,
    only_id: Option<String>,
) -> Result<CheckPayload, String> {
    let paths = AppPaths::resolve();
    let config = load_config(&paths).map_err(|e| e.to_string())?;
    let existing = InventoryStore::new(paths.inventory_path())
        .load()
        .map_err(|e| e.to_string())?;
    let (snapshot, summary) = check_updates(
        &paths,
        &config,
        existing,
        only_id.as_deref(),
        force,
        rescan,
        None,
    )
    .await
    .map_err(|e| e.to_string())?;
    Ok(CheckPayload { snapshot, summary })
}

#[tauri::command]
async fn get_app_icons(app_ids: Vec<String>) -> Result<HashMap<String, String>, String> {
    let paths = AppPaths::resolve();
    let snapshot = InventoryStore::new(paths.inventory_path())
        .load()
        .map_err(|e| e.to_string())?;
    let Some(snap) = snapshot else {
        return Ok(HashMap::new());
    };
    let targets: Vec<(String, Option<String>, Option<String>)> = snap
        .apps
        .into_iter()
        .filter(|a| app_ids.iter().any(|id| id == &a.id))
        .map(|a| (a.id, a.display_icon, a.executable_path))
        .collect();
    let icons_dir = paths.icons_dir();

    tokio::task::spawn_blocking(move || {
        let mut out = HashMap::new();
        for (id, disp, exe) in targets {
            if let Some(uri) =
                icons::extract_icon_data_uri(&id, disp.as_deref(), exe.as_deref(), &icons_dir)
            {
                out.insert(id, uri);
            }
        }
        out
    })
    .await
    .map_err(|e| format!("아이콘 로드 작업 실패: {e}"))
}

#[tauri::command]
async fn suggest_repos(app_id: String) -> Result<SuggestPayload, String> {
    let paths = AppPaths::resolve();
    let (_, candidates) = core_suggest_repos(&paths, &app_id)
        .await
        .map_err(|e| e.to_string())?;
    let snapshot = InventoryStore::new(paths.inventory_path())
        .load()
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "인벤토리를 불러오지 못했습니다.".to_string())?;
    let summary = summarize_snapshot(&snapshot);
    Ok(SuggestPayload {
        snapshot,
        summary,
        candidates,
    })
}

#[tauri::command]
async fn run_batch_suggest(
    app_handle: tauri::AppHandle,
    state: tauri::State<'_, BatchSuggestState>,
    force: bool,
) -> Result<BatchSuggestPayload, String> {
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut slot = state
            .cancel_flag
            .lock()
            .map_err(|_| "검색 상태 잠금 실패".to_string())?;
        if let Some(prev) = slot.replace(Arc::clone(&cancel)) {
            prev.store(true, Ordering::Relaxed);
        }
    }

    let paths = AppPaths::resolve();
    let handle = app_handle.clone();
    let progress = move |p: appkeep_core::BatchSuggestProgress| {
        let _ = handle.emit("batch-suggest-progress", &p);
    };
    let result = suggest_all_repos(
        &paths,
        BatchSuggestOptions {
            limit: None,
            force,
            max_rate_limit_wait_secs: 65,
        },
        cancel,
        Some(&progress),
    )
    .await;

    if let Ok(mut slot) = state.cancel_flag.lock() {
        *slot = None;
    }

    let (snapshot, summary, report) = result.map_err(|e| e.to_string())?;
    Ok(BatchSuggestPayload {
        snapshot,
        summary,
        report,
    })
}

#[tauri::command]
fn cancel_batch_suggest(state: tauri::State<'_, BatchSuggestState>) -> bool {
    if let Ok(slot) = state.cancel_flag.lock()
        && let Some(flag) = slot.as_ref()
    {
        flag.store(true, Ordering::Relaxed);
        return true;
    }
    false
}

#[tauri::command]
async fn link_repos_batch(links: Vec<BatchLinkInput>) -> Result<CheckPayload, String> {
    let mut normalized = Vec::with_capacity(links.len());
    for item in links {
        normalized.push((item.app_id, parse_repo_input(&item.repo)?));
    }
    let paths = AppPaths::resolve();
    let (snapshot, summary) = core_link_repos_batch(&paths, &normalized)
        .await
        .map_err(|e| e.to_string())?;
    Ok(CheckPayload { snapshot, summary })
}

fn parse_repo_input(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if let Some((owner, repo)) = split_full_name(trimmed) {
        return Ok(format!("{owner}/{repo}"));
    }
    if let Some(GitHubUrlMatch::Repo { owner, repo, .. }) = zone::extract_github_url(trimmed) {
        return Ok(format!("{owner}/{repo}"));
    }
    Err("저장소 형식은 owner/repo 또는 https://github.com/owner/repo여야 합니다.".to_string())
}

#[tauri::command]
async fn link_repo(app_id: String, repo: String) -> Result<CheckPayload, String> {
    let normalized = parse_repo_input(&repo)?;
    let paths = AppPaths::resolve();
    let mut config = load_config(&paths).map_err(|e| e.to_string())?;
    let inv_store = InventoryStore::new(paths.inventory_path());
    let snap = inv_store
        .load()
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "먼저 새로 확인을 실행하세요.".to_string())?;
    let app = snap
        .apps
        .iter()
        .find(|a| a.id == app_id)
        .ok_or_else(|| format!("프로그램 ID를 찾지 못함: {app_id}"))?;

    config.unlinked.remove(&app.canonical_key);
    config.links.insert(app.canonical_key.clone(), normalized);
    let refreshed = save_config_and_refresh(&paths, &config)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "인벤토리를 갱신하지 못했습니다.".to_string())?;

    let (snapshot, summary) =
        check_updates(&paths, &config, Some(refreshed), Some(&app_id), true, false, None)
            .await
            .map_err(|e| e.to_string())?;
    Ok(CheckPayload { snapshot, summary })
}

#[tauri::command]
fn unlink_repo(app_id: String) -> Result<CheckPayload, String> {
    let paths = AppPaths::resolve();
    let mut config = load_config(&paths).map_err(|e| e.to_string())?;
    let snap = InventoryStore::new(paths.inventory_path())
        .load()
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "먼저 새로 확인을 실행하세요.".to_string())?;
    let app = snap
        .apps
        .iter()
        .find(|a| a.id == app_id)
        .ok_or_else(|| format!("프로그램 ID를 찾지 못함: {app_id}"))?;

    config.links.remove(&app.canonical_key);
    config.unlinked.insert(app.canonical_key.clone());
    let snapshot = save_config_and_refresh(&paths, &config)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "인벤토리를 갱신하지 못했습니다.".to_string())?;
    let summary = summarize_snapshot(&snapshot);
    Ok(CheckPayload { snapshot, summary })
}

#[tauri::command]
fn set_ignored(app_id: String, ignored: bool) -> Result<CheckPayload, String> {
    let paths = AppPaths::resolve();
    let mut config = load_config(&paths).map_err(|e| e.to_string())?;
    let snap = InventoryStore::new(paths.inventory_path())
        .load()
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "먼저 새로 확인을 실행하세요.".to_string())?;
    let app = snap
        .apps
        .iter()
        .find(|a| a.id == app_id)
        .ok_or_else(|| format!("프로그램 ID를 찾지 못함: {app_id}"))?;

    if ignored {
        config.ignored.insert(app.canonical_key.clone());
    } else {
        config.ignored.remove(&app.canonical_key);
    }
    let snapshot = save_config_and_refresh(&paths, &config)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "인벤토리를 갱신하지 못했습니다.".to_string())?;
    let summary = summarize_snapshot(&snapshot);
    Ok(CheckPayload { snapshot, summary })
}

#[tauri::command]
fn set_skipped_version(app_id: String, skip_version: Option<String>) -> Result<CheckPayload, String> {
    let paths = AppPaths::resolve();
    let mut config = load_config(&paths).map_err(|e| e.to_string())?;
    let snap = InventoryStore::new(paths.inventory_path())
        .load()
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "먼저 새로 확인을 실행하세요.".to_string())?;
    let app = snap
        .apps
        .iter()
        .find(|a| a.id == app_id)
        .ok_or_else(|| format!("프로그램 ID를 찾지 못함: {app_id}"))?;

    match skip_version {
        Some(v) if !v.trim().is_empty() => {
            config
                .skipped_versions
                .insert(app.canonical_key.clone(), version::display_version(&v));
        }
        _ => {
            config.skipped_versions.remove(&app.canonical_key);
        }
    }
    let snapshot = save_config_and_refresh(&paths, &config)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "인벤토리를 갱신하지 못했습니다.".to_string())?;
    let summary = summarize_snapshot(&snapshot);
    Ok(CheckPayload { snapshot, summary })
}

#[tauri::command]
fn update_settings(
    min_release_age_days: u32,
    include_prerelease: bool,
    portable_dirs: Vec<String>,
    show_download_archives: Option<bool>,
    backup_max_count: Option<usize>,
    backup_max_mb: Option<u64>,
) -> Result<InitialPayload, String> {
    let paths = AppPaths::resolve();
    let mut config = load_config(&paths).map_err(|e| e.to_string())?;
    config.min_release_age_days = min_release_age_days.min(90);
    config.include_prerelease = include_prerelease;
    config.portable_dirs = portable_dirs
        .into_iter()
        .map(|d| d.trim().trim_matches('"').to_string())
        .filter(|d| !d.is_empty())
        .collect();
    if let Some(show) = show_download_archives {
        config.show_download_archives = show;
    }
    if let Some(max_cnt) = backup_max_count {
        config.backup_max_count = max_cnt.clamp(1, 20);
    }
    if let Some(max_mb) = backup_max_mb {
        config.backup_max_mb = max_mb.clamp(64, 51200);
    }
    let snapshot = save_config_and_refresh(&paths, &config).map_err(|e| e.to_string())?;
    let summary = snapshot.as_ref().map(summarize_snapshot);
    Ok(InitialPayload {
        config,
        snapshot,
        summary,
    })
}

#[tauri::command]
async fn prepare_update_plan(
    app_ids: Vec<String>,
    asset_overrides: HashMap<String, String>,
) -> Result<UpdatePlan, String> {
    let paths = AppPaths::resolve();
    core_prepare_update_plan(&paths, &app_ids, &asset_overrides)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn execute_update_plan(
    app_handle: tauri::AppHandle,
    state: tauri::State<'_, UpdateRunState>,
    plan_id: String,
    options: UpdateExecuteOptions,
) -> Result<UpdateRunPayload, String> {
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut slot = state
            .cancel_flag
            .lock()
            .map_err(|_| "실행 상태 잠금 실패".to_string())?;
        if let Some(prev) = slot.replace(Arc::clone(&cancel)) {
            prev.store(true, Ordering::Relaxed);
        }
    }

    let paths = AppPaths::resolve();
    let handle = app_handle.clone();
    let progress = move |ev: appkeep_core::update::UpdateProgressEvent| {
        let _ = handle.emit("update-progress", &ev);
    };
    let result = core_execute_update_plan(&paths, &plan_id, &options, cancel, Some(&progress)).await;
    if let Ok(mut slot) = state.cancel_flag.lock() {
        *slot = None;
    }

    let run = result.map_err(|e| e.to_string())?;
    let snapshot = InventoryStore::new(paths.inventory_path())
        .load()
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "인벤토리를 불러오지 못했습니다.".to_string())?;
    let summary = summarize_snapshot(&snapshot);
    Ok(UpdateRunPayload {
        snapshot,
        summary,
        run,
    })
}

#[tauri::command]
fn cancel_update_run(state: tauri::State<'_, UpdateRunState>) -> bool {
    if let Ok(slot) = state.cancel_flag.lock()
        && let Some(flag) = slot.as_ref()
    {
        flag.store(true, Ordering::Relaxed);
        return true;
    }
    false
}

#[tauri::command]
fn rollback_app(app_id: String, backup_id: Option<String>) -> Result<RollbackPayload, String> {
    let paths = AppPaths::resolve();
    let outcome = core_rollback_app(&paths, &app_id, backup_id.as_deref())
        .map_err(|e| e.to_string())?;
    let snapshot = InventoryStore::new(paths.inventory_path())
        .load()
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "인벤토리를 불러오지 못했습니다.".to_string())?;
    let summary = summarize_snapshot(&snapshot);
    Ok(RollbackPayload {
        snapshot,
        summary,
        backup: outcome.backup,
        history_warning: outcome.history_warning,
    })
}

#[tauri::command]
fn set_protected(app_id: String, protected: bool) -> Result<CheckPayload, String> {
    let paths = AppPaths::resolve();
    let mut config = load_config(&paths).map_err(|e| e.to_string())?;
    let snap = InventoryStore::new(paths.inventory_path())
        .load()
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "먼저 새로 확인을 실행하세요.".to_string())?;
    let app = snap
        .apps
        .iter()
        .find(|a| a.id == app_id)
        .ok_or_else(|| format!("프로그램 ID를 찾지 못함: {app_id}"))?;
    if protected {
        config.protected.insert(app.canonical_key.clone());
    } else {
        config.protected.remove(&app.canonical_key);
    }
    let snapshot = save_config_and_refresh(&paths, &config)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "인벤토리를 갱신하지 못했습니다.".to_string())?;
    let summary = summarize_snapshot(&snapshot);
    Ok(CheckPayload { snapshot, summary })
}

#[tauri::command]
fn set_risk_override(app_id: String, tier: Option<UpdateRiskTier>) -> Result<CheckPayload, String> {
    let paths = AppPaths::resolve();
    let mut config = load_config(&paths).map_err(|e| e.to_string())?;
    let snap = InventoryStore::new(paths.inventory_path())
        .load()
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "먼저 새로 확인을 실행하세요.".to_string())?;
    let app = snap
        .apps
        .iter()
        .find(|a| a.id == app_id)
        .ok_or_else(|| format!("프로그램 ID를 찾지 못함: {app_id}"))?;
    match tier {
        Some(t) => {
            config.risk_overrides.insert(app.canonical_key.clone(), t);
        }
        None => {
            config.risk_overrides.remove(&app.canonical_key);
        }
    }
    let snapshot = save_config_and_refresh(&paths, &config)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "인벤토리를 갱신하지 못했습니다.".to_string())?;
    let summary = summarize_snapshot(&snapshot);
    Ok(CheckPayload { snapshot, summary })
}

#[tauri::command]
fn set_app_note(app_id: String, note: Option<String>) -> Result<CheckPayload, String> {
    let paths = AppPaths::resolve();
    core_set_app_note(&paths, &app_id, note.as_deref(), false).map_err(|e| e.to_string())?;
    let config = load_config(&paths).map_err(|e| e.to_string())?;
    let mut snapshot = InventoryStore::new(paths.inventory_path())
        .load()
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "인벤토리를 불러오지 못했습니다.".to_string())?;
    hydrate_snapshot_for_view(&paths, &config, &mut snapshot);
    let summary = summarize_snapshot(&snapshot);
    Ok(CheckPayload { snapshot, summary })
}

#[tauri::command]
fn set_origin_hidden(app_id: String, hidden: bool) -> Result<CheckPayload, String> {
    let paths = AppPaths::resolve();
    core_set_origin_hidden(&paths, &app_id, hidden, false).map_err(|e| e.to_string())?;
    let config = load_config(&paths).map_err(|e| e.to_string())?;
    let mut snapshot = InventoryStore::new(paths.inventory_path())
        .load()
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "인벤토리를 불러오지 못했습니다.".to_string())?;
    hydrate_snapshot_for_view(&paths, &config, &mut snapshot);
    let summary = summarize_snapshot(&snapshot);
    Ok(CheckPayload { snapshot, summary })
}

#[tauri::command]
async fn register_manual_app(
    path: String,
    name: Option<String>,
    repo: Option<String>,
) -> Result<RegisterAppPayload, String> {
    let normalized_repo = match repo.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => Some(parse_repo_input(raw)?),
        None => None,
    };
    let paths = AppPaths::resolve();
    let (outcome, app) = core_register_manual_app(&paths, Path::new(&path), name.as_deref(), false)
        .map_err(|e| e.to_string())?;
    if let Some(repo_full) = normalized_repo {
        let _ = link_repo(app.id.clone(), repo_full).await?;
    }
    let config = load_config(&paths).map_err(|e| e.to_string())?;
    let mut snapshot = InventoryStore::new(paths.inventory_path())
        .load()
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "인벤토리를 불러오지 못했습니다.".to_string())?;
    hydrate_snapshot_for_view(&paths, &config, &mut snapshot);
    let updated_app = snapshot
        .apps
        .iter()
        .find(|a| a.id == app.id)
        .cloned()
        .unwrap_or(app);
    let summary = summarize_snapshot(&snapshot);
    Ok(RegisterAppPayload {
        outcome,
        app: updated_app,
        snapshot,
        summary,
    })
}

#[tauri::command]
fn unregister_manual_app(app_id: String) -> Result<CheckPayload, String> {
    let paths = AppPaths::resolve();
    core_unregister_manual_app(&paths, &app_id, false).map_err(|e| e.to_string())?;
    let config = load_config(&paths).map_err(|e| e.to_string())?;
    let mut snapshot = InventoryStore::new(paths.inventory_path())
        .load()
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "인벤토리를 불러오지 못했습니다.".to_string())?;
    hydrate_snapshot_for_view(&paths, &config, &mut snapshot);
    let summary = summarize_snapshot(&snapshot);
    Ok(CheckPayload { snapshot, summary })
}

#[tauri::command]
async fn fetch_winget_description(
    app_id: String,
) -> Result<Option<WingetDescriptionUpdate>, String> {
    let paths = AppPaths::resolve();
    fetch_single_winget_description(&paths, &app_id)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn load_update_history(
    app_id: Option<String>,
    limit: Option<usize>,
) -> Result<HistoryPayload, String> {
    let paths = AppPaths::resolve();
    let mut entries = HistoryStore::new(paths.history_path())
        .load()
        .map_err(|e| e.to_string())?;
    if let Some(id) = &app_id {
        entries.retain(|e| &e.app_id == id);
    }
    if let Some(n) = limit {
        entries.truncate(n);
    }
    let mut backups_by_app: HashMap<String, Vec<BackupRecord>> = HashMap::new();
    if let Ok(Some(snap)) = InventoryStore::new(paths.inventory_path()).load() {
        for app in snap.apps {
            let bks = update_backup::list_active_backups_for_app(&paths.backups_dir(), &app.id);
            if !bks.is_empty() {
                backups_by_app.insert(app.id, bks);
            }
        }
    }
    Ok(HistoryPayload {
        entries,
        backups_by_app,
    })
}

#[tauri::command]
fn open_external_url(url: String) -> Result<(), String> {
    let parsed = Url::parse(url.trim()).map_err(|_| "올바르지 않은 주소입니다.".to_string())?;
    if parsed.scheme() != "https" {
        return Err("보안상 https 주소만 열 수 있습니다.".to_string());
    }
    #[cfg(windows)]
    {
        use std::ffi::OsStr;
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::UI::Shell::ShellExecuteW;
        use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

        let op: Vec<u16> = OsStr::new("open").encode_wide().chain([0]).collect();
        let target: Vec<u16> = OsStr::new(parsed.as_str())
            .encode_wide()
            .chain([0])
            .collect();
        let res = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                op.as_ptr(),
                target.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            )
        };
        if (res as isize) <= 32 {
            return Err("기본 브라우저로 주소를 열지 못했습니다.".to_string());
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = parsed;
        Err("Windows에서만 지원되는 동작입니다.".to_string())
    }
}

pub fn run() {
    tauri::Builder::default()
        .manage(BatchSuggestState::default())
        .manage(UpdateRunState::default())
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let no_activate = std::env::var("APPKEEP_NO_ACTIVATE").ok().as_deref() == Some("1");
            let builder = WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
                .title("AppKeep")
                .inner_size(1200.0, 760.0)
                .min_inner_size(640.0, 520.0)
                .visible(!no_activate)
                .focused(!no_activate);
            let window = builder.build()?;

            #[cfg(windows)]
            if no_activate
                && let Ok(hwnd) = window.hwnd()
            {
                use windows_sys::Win32::UI::WindowsAndMessaging::{
                    HWND_BOTTOM, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
                    SetWindowPos, ShowWindow,
                };
                let raw = hwnd.0 as _;
                unsafe {
                    ShowWindow(raw, SW_SHOWNOACTIVATE);
                    SetWindowPos(
                        raw,
                        HWND_BOTTOM,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
                    );
                }
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            load_initial_state,
            run_check,
            get_app_icons,
            suggest_repos,
            run_batch_suggest,
            cancel_batch_suggest,
            link_repos_batch,
            link_repo,
            unlink_repo,
            set_ignored,
            set_skipped_version,
            update_settings,
            prepare_update_plan,
            execute_update_plan,
            cancel_update_run,
            rollback_app,
            set_protected,
            set_risk_override,
            set_app_note,
            set_origin_hidden,
            register_manual_app,
            unregister_manual_app,
            fetch_winget_description,
            load_update_history,
            open_external_url,
        ])
        .run(tauri::generate_context!())
        .expect("error while running AppKeep desktop application");
}
