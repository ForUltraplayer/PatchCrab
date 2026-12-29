//! @file lib.rs
//! @brief Tauri v2 IPC 명령 · patchcrab-core 연결 · 비활성 검증 창 옵션

mod install;
mod notify;
mod own;

use patchcrab_core::catalog::{self, CatalogView};
use patchcrab_core::detect::zone::{self, GitHubUrlMatch};
use patchcrab_core::diagnostics::bundle::{self, Bundle};
use patchcrab_core::diagnostics::log::{Event, Log, install_panic_hook, log_dir};
use patchcrab_core::diagnostics::run::{Interruption, recover};
use patchcrab_core::message::Message;
use patchcrab_core::model::{
    AppConfig, AppEntry, InventorySnapshot, LanguageSetting, RegisterOutcome, RepoCandidate, ScanSummary,
    UpdateRiskTier, WingetCandidateReport,
};
use patchcrab_core::releases::{ReleaseListing, ReleaseQuery, list_releases as core_list_releases};
use patchcrab_core::state::{AppPaths, InventoryStore};
use patchcrab_core::update::{
    AppConsents, BackupRecord, CLOSE_LIMIT, CloseOutcome, HistoryRecord, HistoryStore, RunControl, RunGuard, RunSlot, RunningProcess,
    UpdatePlan, UpdateRunSummary, close_app as core_close_app,
    force_close_app as core_force_close_app, reopen::{self, ReopenTarget}, execute_update_plan as core_execute_update_plan,
    handoff::ConfirmedPlan,
    VersionRequest, prepare_update_plan as core_prepare_update_plan, prepare_version_plan, refresh_package_index as core_refresh_package_index, rollback_any, sys,
};
#[cfg(windows)]
use patchcrab_core::update::{UpdateRuntime, handoff::{self, Handoff}, prepare_admin_plan as core_prepare_admin_plan};
use patchcrab_core::update::stored_backups::{self, BackupList, RemovedBackups, StoredBackup};
use patchcrab_core::update::system::SystemRunner;
use patchcrab_core::uninstall::{
    UninstallPlan, UninstallResult, execute_uninstall as core_execute_uninstall,
    prepare_uninstall as core_prepare_uninstall, preview_uninstall as core_preview_uninstall,
};
use patchcrab_core::{
    product,
    BatchSuggestOptions, BatchSuggestReport, WingetDescriptionUpdate, check_updates,
    fetch_single_winget_description, hydrate_snapshot_for_view, icons,
    link_repos_batch as core_link_repos_batch, load_config, msg,
    edit_config, register_manual_app as core_register_manual_app, save_config_and_refresh, save_links_and_refresh,
    find_winget_candidates as core_find_winget_candidates, set_link_package as core_set_link_package,
    set_received_shown as core_set_received_shown, set_winget_id as core_set_winget_id,
    set_app_note as core_set_app_note, set_origin_hidden as core_set_origin_hidden,
    pin_app, split_full_name, status, suggest_all_repos, suggest_repos as core_suggest_repos,
    unpin_app, unregister_manual_app as core_unregister_manual_app, version,
};
use patchcrab_i18n::{Lang, tr};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{Emitter, RunEvent, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_dialog::DialogExt;
use url::Url;

#[derive(Default)]
struct BatchSuggestState {
    cancel_flag: Mutex<Option<Arc<AtomicBool>>>,
}

#[derive(Default)]
struct UninstallState {
    stop_waiting: Mutex<Option<Arc<AtomicBool>>>,
}

#[derive(Default)]
struct CloseState {
    /// 닫히기를 기다리는 프로그램 ID와 기다리기를 멈추는 신호
    waiting: Mutex<HashMap<String, Arc<AtomicBool>>>,
    /// 닫은 프로그램을 다시 열 대상. 화면이 보낸 경로가 아니라 여기에 있는 것만 연다.
    reopen: Mutex<HashMap<String, ReopenTarget>>,
}

#[derive(Default)]
struct DiagnosticsState {
    preview: Mutex<DiagnosticsPreview>,
    /// 폴더 열기는 화면이 보낸 경로가 아니라 여기에 있는 파일의 폴더만 연다.
    saved: Mutex<Option<PathBuf>>,
}

#[derive(Default)]
struct DiagnosticsPreview {
    /// 먼저 시작한 조회가 나중에 끝나, 화면에 보이는 것과 다른 내용을 저장하지 않게 하는 번호
    requested: u64,
    bundle: Option<Bundle>,
}

#[derive(Serialize)]
struct InterruptedPayload {
    interruption: Interruption,
    snapshot: Option<InventorySnapshot>,
    summary: Option<ScanSummary>,
}

#[derive(Serialize)]
struct UpdateRunPayload {
    snapshot: InventorySnapshot,
    summary: ScanSummary,
    run: UpdateRunSummary,
}

#[derive(Serialize)]
struct UninstallPayload {
    snapshot: InventorySnapshot,
    summary: ScanSummary,
    result: UninstallResult,
}

#[derive(Serialize)]
struct RollbackPayload {
    snapshot: InventorySnapshot,
    summary: ScanSummary,
    backup: BackupRecord,
    #[serde(skip_serializing_if = "Option::is_none")]
    history_warning: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    history_warning_i18n: Option<Message>,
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
    /// 설정과 시스템 언어로 정한 실제 표시 언어
    language: Lang,
    /// 설정이 "시스템 언어"일 때 쓰는 언어(설정 화면 안내용)
    system_language: Lang,
    running_as_admin: bool,
    other_account: bool,
    /// 저장소를 공개한 뒤에만 제보하기 단추를 보여 준다.
    reports_open: bool,
    log_dir: String,
    is_official_release: bool,
    /// 공식 릴리스가 아닌 빌드의 표시. 공식 릴리스이면 비어 있다.
    build_label: &'static str,
    /// 화면이 Linux 문장과 출처 탭을 고르는 값
    platform: &'static str,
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
fn load_initial_state() -> Result<InitialPayload, Message> {
    let paths = AppPaths::resolve();
    let config = load_config(&paths)?;
    let mut snapshot = InventoryStore::new(paths.inventory_path())
        .load()?;
    if let Some(snap) = snapshot.as_mut() {
        hydrate_snapshot_for_view(&paths, &config, snap);
    }
    let summary = snapshot.as_ref().map(summarize_snapshot);
    Ok(InitialPayload {
        language: Lang::resolve(config.language),
        system_language: Lang::system(),
        running_as_admin: sys::is_process_elevated(),
        other_account: sys::is_other_account(),
        reports_open: bundle::REPORTS_OPEN,
        log_dir: log_dir(&paths).display().to_string(),
        is_official_release: product::IS_OFFICIAL_RELEASE,
        build_label: product::BUILD_LABEL,
        platform: std::env::consts::OS,
        config,
        snapshot,
        summary,
    })
}

/// 목록을 읽지 못해도 도중에 꺼진 실행의 결과는 알린다.
fn interrupted_payload(paths: &AppPaths, interruption: Interruption) -> InterruptedPayload {
    let view = reload_view(paths).ok();
    let (snapshot, summary) = view.map(|v| (v.snapshot, v.summary)).unzip();
    InterruptedPayload { interruption, snapshot, summary }
}

/// 도중에 꺼진 업데이트나 삭제가 있으면 결과를 확인해 알린다. 바뀐 목록도 함께 돌려준다.
#[tauri::command]
async fn recover_interrupted() -> Option<InterruptedPayload> {
    let paths = AppPaths::resolve();
    recover(&paths).await.map(|found| interrupted_payload(&paths, found))
}

/// 새 실행을 시작한다. 그 전에 꺼진 실행이 있었으면, 새 실행의 성공 여부와 관계없이 화면에 알린다.
async fn begin_run<'a>(
    app_handle: &tauri::AppHandle,
    slot: &'a RunSlot,
    paths: &AppPaths,
    control: RunControl,
) -> Result<RunGuard<'a>, Message> {
    let running = slot.begin(paths, control).await?;
    if let Some(found) = running.interrupted() {
        let _ = app_handle.emit("run-interrupted", &interrupted_payload(paths, found.clone()));
    }
    Ok(running)
}

#[tauri::command]
fn report_ui_error(kind: String, message: String, stack: Option<String>) {
    Log::new(&AppPaths::resolve()).write(&Event::UiError {
        kind: &kind,
        message: &message,
        stack: stack.as_deref(),
    });
}

#[tauri::command]
fn problem_text(app_id: String) -> Result<String, Message> {
    bundle::problem_text(&AppPaths::resolve(), &app_id).map_err(Message::from)
}

#[tauri::command]
async fn preview_diagnostics(
    state: tauri::State<'_, DiagnosticsState>,
    app_id: Option<String>,
) -> Result<Bundle, Message> {
    let paths = AppPaths::resolve();
    let requested = {
        let mut preview = state.preview.lock().unwrap_or_else(|e| e.into_inner());
        preview.requested += 1;
        preview.bundle = None;
        preview.requested
    };
    let language = Lang::resolve(load_config(&paths).map(|c| c.language).unwrap_or_default());
    let options = bundle::Options { app_id: app_id.as_deref(), all_apps: false, language: language.code() };
    let made = bundle::build(&paths, &options).await?;
    let mut preview = state.preview.lock().unwrap_or_else(|e| e.into_inner());
    if preview.requested == requested {
        preview.bundle = Some(made.clone());
    }
    Ok(made)
}

/// 화면에 보여 준 내용을 그대로 저장하고 그 폴더를 연다. 저장 창을 여기서 띄워, 화면이 임의의 경로에 쓰지 못하게 한다.
#[tauri::command]
async fn save_diagnostics(
    app_handle: tauri::AppHandle,
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DiagnosticsState>,
) -> Result<Option<String>, Message> {
    let Some(made) = state.preview.lock().unwrap_or_else(|e| e.into_inner()).bundle.clone() else {
        return Ok(None);
    };
    let setting = load_config(&AppPaths::resolve()).map(|c| c.language).unwrap_or_default();
    let (send, chosen) = tokio::sync::oneshot::channel();
    app_handle
        .dialog()
        .file()
        .set_parent(&window)
        .set_file_name(bundle::suggested_name())
        .add_filter(tr!(Lang::resolve(setting), "diagnostics.file_type"), &["zip"])
        .save_file(move |path| {
            let _ = send.send(path);
        });
    let Some(path) = chosen.await.ok().flatten().and_then(|p| p.into_path().ok()) else {
        return Ok(None);
    };
    made.write(&path)?;
    let shown = path.display().to_string();
    // 폴더를 열지 못해도 저장은 끝났다. 화면의 단추로 다시 열 수 있다.
    if let Some(folder) = path.parent() {
        let _ = shell_open(folder.as_os_str(), msg!(DesktopFolderFailed));
    }
    *state.saved.lock().unwrap_or_else(|e| e.into_inner()) = Some(path);
    Ok(Some(shown))
}

#[tauri::command]
fn open_diagnostics_folder(state: tauri::State<'_, DiagnosticsState>) -> Result<(), Message> {
    let saved = state.saved.lock().unwrap_or_else(|e| e.into_inner()).clone();
    match saved.as_deref().and_then(Path::parent) {
        Some(folder) if folder.is_dir() => shell_open(folder.as_os_str(), msg!(DesktopFolderFailed)),
        _ => Err(msg!(DesktopFolderFailed)),
    }
}

/// 열 폴더는 화면이 넘기지 않고 저장된 기록과 프로그램 목록에서 정한다. `leftover`는 삭제된 프로그램이 남긴 폴더이다.
#[tauri::command]
fn open_app_folder(app_id: String, leftover: bool) -> Result<(), Message> {
    let paths = AppPaths::resolve();
    let folder = if leftover {
        HistoryStore::new(paths.history_path()).leftover_folder(&app_id)?
    } else {
        InventoryStore::new(paths.inventory_path())
            .load()?
            .and_then(|s| s.apps.into_iter().find(|a| a.id == app_id))
            .and_then(|a| a.install_location.map(PathBuf::from).or_else(|| Path::new(&a.executable_path?).parent().map(Path::to_path_buf)))
    };
    match folder {
        Some(folder) if folder.is_dir() => shell_open(folder.as_os_str(), msg!(DesktopFolderFailed)),
        _ => Err(msg!(DesktopFolderFailed)),
    }
}

/// 새 이슈 화면만 연다. 주소에는 버전과 오류 코드만 넣는다.
#[tauri::command]
fn open_report_page(code: Option<String>) -> Result<(), Message> {
    match bundle::report_url(code.as_deref()) {
        Some(url) => open_external_url(url),
        None => Err(msg!(DesktopBrowserFailed)),
    }
}

#[tauri::command]
async fn run_check(
    force: bool,
    rescan: bool,
    only_id: Option<String>,
) -> Result<CheckPayload, Message> {
    let paths = AppPaths::resolve();
    let config = load_config(&paths)?;
    let existing = InventoryStore::new(paths.inventory_path())
        .load()?;
    let (snapshot, summary) = check_updates(
        &paths,
        &config,
        existing,
        only_id.as_deref(),
        force,
        rescan,
        None,
    )
    .await?;
    Ok(CheckPayload { snapshot, summary })
}

/// apt 패키지 목록을 새로 받고 프로그램을 다시 확인한다. 관리자 권한을 요청하므로 사용자가 눌렀을 때만 부른다.
#[tauri::command]
async fn refresh_package_index() -> Result<CheckPayload, Message> {
    core_refresh_package_index(&AppPaths::resolve()).await?;
    run_check(false, true, None).await
}

#[tauri::command]
async fn get_app_icons(app_ids: Vec<String>) -> Result<HashMap<String, String>, Message> {
    let paths = AppPaths::resolve();
    let snapshot = InventoryStore::new(paths.inventory_path())
        .load()?;
    let Some(snap) = snapshot else {
        return Ok(HashMap::new());
    };
    let icons_dir = paths.icons_dir();

    tokio::task::spawn_blocking(move || {
        snap.apps
            .into_iter()
            .filter(|a| app_ids.contains(&a.id))
            .filter_map(|a| icons::extract_icon_data_uri(&a, &icons_dir).map(|uri| (a.id, uri)))
            .collect()
    })
    .await
    .map_err(|e| msg!(DesktopIconFailed, detail = e))
}

#[tauri::command]
async fn suggest_repos(app_id: String) -> Result<SuggestPayload, Message> {
    let paths = AppPaths::resolve();
    let (_, candidates) = core_suggest_repos(&paths, &app_id)
        .await?;
    let snapshot = InventoryStore::new(paths.inventory_path())
        .load()?
        .ok_or_else(|| msg!(DesktopInventoryMissing))?;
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
) -> Result<BatchSuggestPayload, Message> {
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut slot = state
            .cancel_flag
            .lock()
            .map_err(|_| msg!(DesktopSearchStateLocked))?;
        if let Some(prev) = slot.replace(Arc::clone(&cancel)) {
            prev.store(true, Ordering::Relaxed);
        }
    }

    let paths = AppPaths::resolve();
    let handle = app_handle.clone();
    let progress = move |p: patchcrab_core::BatchSuggestProgress| {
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

    let (snapshot, summary, report) = result?;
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
async fn link_repos_batch(links: Vec<BatchLinkInput>) -> Result<CheckPayload, Message> {
    let mut normalized = Vec::with_capacity(links.len());
    for item in links {
        normalized.push((item.app_id, parse_repo_input(&item.repo)?));
    }
    let paths = AppPaths::resolve();
    let (snapshot, summary) = core_link_repos_batch(&paths, &normalized)
        .await?;
    Ok(CheckPayload { snapshot, summary })
}

fn parse_repo_input(raw: &str) -> Result<String, Message> {
    let trimmed = raw.trim();
    if let Some((owner, repo)) = split_full_name(trimmed) {
        return Ok(format!("{owner}/{repo}"));
    }
    if let Some(GitHubUrlMatch::Repo { owner, repo, .. }) = zone::extract_github_url(trimmed) {
        return Ok(format!("{owner}/{repo}"));
    }
    Err(msg!(DesktopRepoFormat))
}

#[tauri::command]
async fn link_repo(app_id: String, repo: String) -> Result<CheckPayload, Message> {
    let normalized = parse_repo_input(&repo)?;
    let paths = AppPaths::resolve();
    let mut config = edit_config(&paths, false)?;
    let inv_store = InventoryStore::new(paths.inventory_path());
    let snap = inv_store
        .load()?
        .ok_or_else(|| msg!(ScanRequired))?;
    let app = snap
        .apps
        .iter()
        .find(|a| a.id == app_id)
        .ok_or_else(|| msg!(ErrorNotFound, detail = &app_id))?;

    config.link_repo(&app.canonical_key, normalized, None);
    let refreshed = save_links_and_refresh(&paths, config, std::slice::from_ref(&app.canonical_key))?
        .ok_or_else(|| msg!(DesktopInventoryUpdateFailed))?;

    let (snapshot, summary) =
        check_updates(&paths, &load_config(&paths)?, Some(refreshed), Some(&app_id), true, false, None)
            .await?;
    Ok(CheckPayload { snapshot, summary })
}

#[tauri::command]
fn unlink_repo(app_id: String) -> Result<CheckPayload, Message> {
    let paths = AppPaths::resolve();
    let mut config = edit_config(&paths, false)?;
    let snap = InventoryStore::new(paths.inventory_path())
        .load()?
        .ok_or_else(|| msg!(ScanRequired))?;
    let app = snap
        .apps
        .iter()
        .find(|a| a.id == app_id)
        .ok_or_else(|| msg!(ErrorNotFound, detail = &app_id))?;

    config.unlink_repo(&app.canonical_key);
    let snapshot = save_config_and_refresh(&paths, config)?
        .ok_or_else(|| msg!(DesktopInventoryUpdateFailed))?;
    let summary = summarize_snapshot(&snapshot);
    Ok(CheckPayload { snapshot, summary })
}

fn reload_view(paths: &AppPaths) -> Result<CheckPayload, Message> {
    let mut snapshot = InventoryStore::new(paths.inventory_path())
        .load()?
        .ok_or_else(|| msg!(DesktopInventoryMissing))?;
    hydrate_snapshot_for_view(paths, &load_config(paths)?, &mut snapshot);
    let summary = summarize_snapshot(&snapshot);
    Ok(CheckPayload { snapshot, summary })
}

/// 저장된 목록을 다시 읽는다. `inventory-changed`를 받았을 때 부른다.
#[tauri::command]
fn reload_inventory() -> Result<CheckPayload, Message> {
    reload_view(&AppPaths::resolve())
}

/// 비교할 패키지를 바꾸면 그 패키지의 릴리스를 바로 확인한다.
#[tauri::command]
async fn set_link_package(app_id: String, package: Option<String>) -> Result<CheckPayload, Message> {
    let paths = AppPaths::resolve();
    core_set_link_package(&paths, &app_id, package.as_deref(), false)?;
    let config = load_config(&paths)?;
    let current = InventoryStore::new(paths.inventory_path()).load()?;
    let (snapshot, summary) =
        check_updates(&paths, &config, current, Some(&app_id), true, false, None).await?;
    Ok(CheckPayload { snapshot, summary })
}

#[tauri::command]
async fn find_winget_candidates(app_id: String) -> Result<WingetCandidateReport, Message> {
    let (_, report) = core_find_winget_candidates(&AppPaths::resolve(), &app_id).await?;
    Ok(report)
}

#[tauri::command]
async fn set_winget_id(app_id: String, package_id: Option<String>) -> Result<CheckPayload, Message> {
    let paths = AppPaths::resolve();
    core_set_winget_id(&paths, &app_id, package_id.as_deref(), false).await?;
    reload_view(&paths)
}

#[tauri::command]
fn set_received_shown(app_id: String, shown: bool) -> Result<CheckPayload, Message> {
    let paths = AppPaths::resolve();
    core_set_received_shown(&paths, &app_id, shown, false)?;
    reload_view(&paths)
}

/// 폴더의 파일을 세는 동안 화면이 멈추지 않도록 비동기 명령으로 둔다.
#[tauri::command]
async fn prepare_uninstall(app_id: String) -> Result<UninstallPlan, Message> {
    Ok(core_prepare_uninstall(&AppPaths::resolve(), &app_id)?)
}

#[tauri::command]
async fn preview_uninstall(app_id: String) -> Result<UninstallPlan, Message> {
    Ok(core_preview_uninstall(&AppPaths::resolve(), &app_id)?)
}

#[tauri::command]
async fn execute_uninstall(
    app_handle: tauri::AppHandle,
    slot: tauri::State<'_, RunSlot>,
    state: tauri::State<'_, UninstallState>,
    app_id: String,
    plan_id: String,
) -> Result<UninstallPayload, Message> {
    let paths = AppPaths::resolve();
    let running = begin_run(&app_handle, &slot, &paths, RunControl::default()).await?;
    let stop = Arc::new(AtomicBool::new(false));
    if let Ok(mut slot) = state.stop_waiting.lock() {
        *slot = Some(Arc::clone(&stop));
    }
    let result = core_execute_uninstall(running.lock(), &paths, &app_id, &plan_id, stop).await?;
    let CheckPayload { snapshot, summary } = reload_view(&paths)?;
    Ok(UninstallPayload { snapshot, summary, result })
}

/// 제거 프로그램은 그대로 두고 기다리기만 멈춘다.
#[tauri::command]
fn stop_uninstall_wait(state: tauri::State<'_, UninstallState>) {
    if let Ok(slot) = state.stop_waiting.lock()
        && let Some(flag) = slot.as_ref()
    {
        flag.store(true, Ordering::Relaxed);
    }
}

#[tauri::command]
fn set_ignored(app_id: String, ignored: bool) -> Result<CheckPayload, Message> {
    let paths = AppPaths::resolve();
    let mut config = edit_config(&paths, false)?;
    let snap = InventoryStore::new(paths.inventory_path())
        .load()?
        .ok_or_else(|| msg!(ScanRequired))?;
    let app = snap
        .apps
        .iter()
        .find(|a| a.id == app_id)
        .ok_or_else(|| msg!(ErrorNotFound, detail = &app_id))?;

    if ignored {
        config.ignored.insert(app.canonical_key.clone());
    } else {
        config.ignored.remove(&app.canonical_key);
    }
    let snapshot = save_config_and_refresh(&paths, config)?
        .ok_or_else(|| msg!(DesktopInventoryUpdateFailed))?;
    let summary = summarize_snapshot(&snapshot);
    Ok(CheckPayload { snapshot, summary })
}

#[tauri::command]
fn set_skipped_version(app_id: String, skip_version: Option<String>) -> Result<CheckPayload, Message> {
    let paths = AppPaths::resolve();
    let mut config = edit_config(&paths, false)?;
    let snap = InventoryStore::new(paths.inventory_path())
        .load()?
        .ok_or_else(|| msg!(ScanRequired))?;
    let app = snap
        .apps
        .iter()
        .find(|a| a.id == app_id)
        .ok_or_else(|| msg!(ErrorNotFound, detail = &app_id))?;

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
    let snapshot = save_config_and_refresh(&paths, config)?
        .ok_or_else(|| msg!(DesktopInventoryUpdateFailed))?;
    let summary = summarize_snapshot(&snapshot);
    Ok(CheckPayload { snapshot, summary })
}

/// `pinned`이 거짓이면 고정을 해제한다.
#[tauri::command]
fn set_pinned(app_id: String, pinned: bool, reason: Option<String>) -> Result<CheckPayload, Message> {
    let paths = AppPaths::resolve();
    if pinned {
        pin_app(&paths, &app_id, reason.as_deref().filter(|r| !r.trim().is_empty()), false)?;
    } else {
        unpin_app(&paths, &app_id, false)?;
    }
    reload_view(&paths)
}

/// 찾기 화면을 열거나 사용자가 새로 고칠 때만 부른다.
#[tauri::command]
async fn open_catalog(refresh: bool) -> Result<CatalogView, Message> {
    Ok(catalog::open(&AppPaths::resolve(), refresh).await?)
}

#[tauri::command]
async fn list_releases(target: String, package: Option<String>, include_prerelease: bool, page: u32) -> Result<ReleaseListing, Message> {
    let query = ReleaseQuery { include_prerelease, page, ..ReleaseQuery::default() };
    Ok(core_list_releases(&AppPaths::resolve(), &target, package.as_deref(), query).await?)
}

#[tauri::command]
fn update_settings(
    min_release_age_days: u32,
    include_prerelease: bool,
    portable_dirs: Vec<String>,
    show_download_archives: Option<bool>,
    backup_max_count: Option<usize>,
    backup_max_mb: Option<u64>,
    keep_backups: Option<bool>,
    language: Option<LanguageSetting>,
) -> Result<InitialPayload, Message> {
    let paths = AppPaths::resolve();
    let mut config = edit_config(&paths, false)?;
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
    (config.backup_max_count, config.backup_max_mb) =
        clamp_limits(backup_max_count.unwrap_or(config.backup_max_count), backup_max_mb.unwrap_or(config.backup_max_mb));
    config.keep_backups = keep_backups.unwrap_or(config.keep_backups);
    if let Some(language) = language {
        config.language = language;
    }
    let snapshot = save_config_and_refresh(&paths, config)?;
    let config = load_config(&paths)?;
    let summary = snapshot.as_ref().map(summarize_snapshot);
    Ok(InitialPayload {
        language: Lang::resolve(config.language),
        system_language: Lang::system(),
        running_as_admin: sys::is_process_elevated(),
        other_account: sys::is_other_account(),
        reports_open: bundle::REPORTS_OPEN,
        log_dir: log_dir(&paths).display().to_string(),
        is_official_release: product::IS_OFFICIAL_RELEASE,
        build_label: product::BUILD_LABEL,
        platform: std::env::consts::OS,
        config,
        snapshot,
        summary,
    })
}

#[tauri::command]
async fn prepare_update_plan(
    app_ids: Vec<String>,
    asset_overrides: HashMap<String, String>,
    version: Option<VersionRequest>,
) -> Result<UpdatePlan, Message> {
    let paths = AppPaths::resolve();
    if let Some(version) = version {
        let [app_id] = app_ids.as_slice() else { return Err(msg!(OneAppPerVersion)) };
        return prepare_version_plan(&paths, app_id, &version, &asset_overrides).await.map_err(Message::from);
    }
    core_prepare_update_plan(&paths, &app_ids, &asset_overrides)
        .await
        .map_err(Message::from)
}

#[tauri::command]
async fn execute_update_plan(
    app_handle: tauri::AppHandle,
    state: tauri::State<'_, RunSlot>,
    plan_id: String,
    consents: AppConsents,
) -> Result<UpdateRunPayload, Message> {
    let control = RunControl::default();
    let paths = AppPaths::resolve();
    let running = begin_run(&app_handle, &state, &paths, control.clone()).await?;
    let handle = app_handle.clone();
    let progress = move |ev: patchcrab_core::update::UpdateProgressEvent| {
        let _ = handle.emit("update-progress", &ev);
    };
    let result = core_execute_update_plan(running.lock(), &paths, &plan_id, consents, control, Some(&progress)).await;
    let run = result?;
    let CheckPayload { snapshot, summary } = reload_view(&paths)?;
    Ok(UpdateRunPayload {
        snapshot,
        summary,
        run,
    })
}

/// 관리자 권한으로 이어서 실행할 항목만 모은 계획을 만들고, 화면에 보여 준 그대로 기억해 둔다.
#[cfg(windows)]
#[tauri::command]
async fn prepare_admin_plan(
    state: tauri::State<'_, ConfirmedPlan>,
    app_ids: Vec<String>,
    asset_overrides: HashMap<String, String>,
    version: Option<VersionRequest>,
) -> Result<UpdatePlan, Message> {
    let plan = core_prepare_admin_plan(&AppPaths::resolve(), &app_ids, &asset_overrides, version.as_ref(), None).await?;
    state.set(plan.clone());
    Ok(plan)
}

/// 사용자가 단추를 눌렀을 때만 부른다. 이 앱을 관리자 권한으로 한 번 더 실행해 확인한 계획만 처리한다.
#[cfg(windows)]
#[tauri::command]
async fn execute_admin_plan(
    app_handle: tauri::AppHandle,
    state: tauri::State<'_, RunSlot>,
    confirmed: tauri::State<'_, ConfirmedPlan>,
    plan_id: String,
    consents: AppConsents,
) -> Result<UpdateRunPayload, Message> {
    // 관리자 확인을 거절하거나 다른 실행과 겹쳐 시작하지 못하면 같은 계획으로 다시 누를 수 있게 남겨 둔다.
    let plan = confirmed.get(&plan_id)?;
    let exe = std::env::current_exe().map_err(|e| msg!(AdminRunNotStarted, detail = e.to_string()))?;
    let control = RunControl::default();
    let paths = AppPaths::resolve();
    let running = begin_run(&app_handle, &state, &paths, control.clone()).await?;
    let handoff = Handoff::create(running.lock(), &paths, &plan, &consents)?;
    let _seat = running.hand_over();
    let handle = app_handle.clone();
    let progress = move |ev: patchcrab_core::update::UpdateProgressEvent| {
        let _ = handle.emit("update-progress", &ev);
    };
    let relay = progress.clone();
    let ended = tauri::async_runtime::spawn_blocking(move || {
        handoff.run(&control, &relay, |parameters, on_wait| sys::run_as_admin(&exe, parameters, on_wait))
    })
    .await
    .map_err(|e| msg!(AsyncTaskFailed, detail = e.to_string()))?;
    confirmed.settle(&plan_id, &ended);
    let (result, interrupted) = handoff::finish(&paths, ended.result, &progress).await;
    if let Some(found) = interrupted {
        let _ = app_handle.emit("run-interrupted", &interrupted_payload(&paths, found));
    }
    let run = result?;
    let CheckPayload { snapshot, summary } = reload_view(&paths)?;
    Ok(UpdateRunPayload { snapshot, summary, run })
}

#[tauri::command]
fn cancel_update_run(state: tauri::State<'_, RunSlot>) -> bool {
    state.current().map(|control| control.cancel.store(true, Ordering::Relaxed)).is_some()
}

/// 지금 항목을 끝낸 뒤 멈춘다. 멈추기 전에는 `stop`을 거짓으로 불러 되돌릴 수 있다.
#[tauri::command]
fn stop_after_current(state: tauri::State<'_, RunSlot>, stop: bool) -> bool {
    state.current().map(|control| control.stop_after_current.store(stop, Ordering::Relaxed)).is_some()
}

fn remember_reopen(state: &CloseState, outcome: &CloseOutcome) {
    if outcome.closed
        && let Some(target) = &outcome.reopen
        && let Ok(mut slot) = state.reopen.lock()
    {
        slot.insert(outcome.app_id.clone(), target.clone());
    }
}

/// 사용자가 단추를 눌렀을 때만 부른다. 창에 닫기를 한 번 요청하고 닫힐 때까지 기다린다.
#[tauri::command]
async fn close_running_app(
    app_handle: tauri::AppHandle,
    state: tauri::State<'_, CloseState>,
    app_id: String,
    for_update: bool,
) -> Result<CloseOutcome, Message> {
    let stop = Arc::new(AtomicBool::new(false));
    if let Ok(mut slot) = state.waiting.lock() {
        slot.insert(app_id.clone(), Arc::clone(&stop));
    }
    let id = app_id.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        core_close_app(&AppPaths::resolve(), &id, for_update, CLOSE_LIMIT, &|| stop.load(Ordering::Relaxed), &|progress| {
            let _ = app_handle.emit("close-progress", &progress);
        })
    })
    .await;
    if let Ok(mut slot) = state.waiting.lock() {
        slot.remove(&app_id);
    }
    let outcome = result.map_err(|e| msg!(AsyncTaskFailed, detail = e.to_string()))??;
    remember_reopen(&state, &outcome);
    Ok(outcome)
}

/// 기다리기만 멈춘다. 이미 보낸 닫기 요청은 되돌릴 수 없다.
#[tauri::command]
fn stop_close_wait(state: tauri::State<'_, CloseState>, app_id: String) {
    if let Ok(slot) = state.waiting.lock()
        && let Some(flag) = slot.get(&app_id)
    {
        flag.store(true, Ordering::Relaxed);
    }
}

/// 화면에서 한 번 더 확인한 프로세스만 강제로 끝낸다.
#[tauri::command]
async fn force_close_app(
    state: tauri::State<'_, CloseState>,
    app_id: String,
    for_update: bool,
    confirmed: Vec<RunningProcess>,
) -> Result<CloseOutcome, Message> {
    let result = tauri::async_runtime::spawn_blocking(move || {
        core_force_close_app(&AppPaths::resolve(), &app_id, for_update, &confirmed)
    })
    .await;
    let outcome = result.map_err(|e| msg!(AsyncTaskFailed, detail = e.to_string()))??;
    remember_reopen(&state, &outcome);
    Ok(outcome)
}

/// 업데이트하려고 닫은 프로그램을 사용자가 단추를 눌러 다시 연다.
#[tauri::command]
fn reopen_app(state: tauri::State<'_, CloseState>, app_id: String) -> Result<(), Message> {
    let missing = || msg!(ReopenFailed);
    let saved = state.reopen.lock().ok().and_then(|slot| slot.get(&app_id).cloned()).ok_or_else(missing)?;
    reopen::open(&AppPaths::resolve(), &app_id, &saved)?;
    Ok(())
}

#[tauri::command]
async fn rollback_app(
    app_handle: tauri::AppHandle,
    slot: tauri::State<'_, RunSlot>,
    app_id: String,
    backup_id: Option<String>,
) -> Result<RollbackPayload, Message> {
    let paths = AppPaths::resolve();
    let running = begin_run(&app_handle, &slot, &paths, RunControl::default()).await?;
    let outcome = rollback_any(running.lock(), &paths, &app_id, backup_id.as_deref(), &SystemRunner::default()).await?;
    let snapshot = InventoryStore::new(paths.inventory_path())
        .load()?
        .ok_or_else(|| msg!(DesktopInventoryMissing))?;
    let summary = summarize_snapshot(&snapshot);
    Ok(RollbackPayload {
        snapshot,
        summary,
        backup: outcome.backup,
        history_warning: outcome.history_warning,
        history_warning_i18n: outcome.history_warning_i18n,
    })
}

#[tauri::command]
fn set_protected(app_id: String, protected: bool) -> Result<CheckPayload, Message> {
    let paths = AppPaths::resolve();
    let mut config = edit_config(&paths, false)?;
    let snap = InventoryStore::new(paths.inventory_path())
        .load()?
        .ok_or_else(|| msg!(ScanRequired))?;
    let app = snap
        .apps
        .iter()
        .find(|a| a.id == app_id)
        .ok_or_else(|| msg!(ErrorNotFound, detail = &app_id))?;
    if protected {
        config.protected.insert(app.canonical_key.clone());
    } else {
        config.protected.remove(&app.canonical_key);
    }
    let snapshot = save_config_and_refresh(&paths, config)?
        .ok_or_else(|| msg!(DesktopInventoryUpdateFailed))?;
    let summary = summarize_snapshot(&snapshot);
    Ok(CheckPayload { snapshot, summary })
}

#[tauri::command]
fn set_risk_override(app_id: String, tier: Option<UpdateRiskTier>) -> Result<CheckPayload, Message> {
    let paths = AppPaths::resolve();
    let mut config = edit_config(&paths, false)?;
    let snap = InventoryStore::new(paths.inventory_path())
        .load()?
        .ok_or_else(|| msg!(ScanRequired))?;
    let app = snap
        .apps
        .iter()
        .find(|a| a.id == app_id)
        .ok_or_else(|| msg!(ErrorNotFound, detail = &app_id))?;
    match tier {
        Some(t) => {
            config.risk_overrides.insert(app.canonical_key.clone(), t);
        }
        None => {
            config.risk_overrides.remove(&app.canonical_key);
        }
    }
    let snapshot = save_config_and_refresh(&paths, config)?
        .ok_or_else(|| msg!(DesktopInventoryUpdateFailed))?;
    let summary = summarize_snapshot(&snapshot);
    Ok(CheckPayload { snapshot, summary })
}

#[tauri::command]
fn set_app_note(app_id: String, note: Option<String>) -> Result<CheckPayload, Message> {
    let paths = AppPaths::resolve();
    core_set_app_note(&paths, &app_id, note.as_deref(), false)?;
    let config = load_config(&paths)?;
    let mut snapshot = InventoryStore::new(paths.inventory_path())
        .load()?
        .ok_or_else(|| msg!(DesktopInventoryMissing))?;
    hydrate_snapshot_for_view(&paths, &config, &mut snapshot);
    let summary = summarize_snapshot(&snapshot);
    Ok(CheckPayload { snapshot, summary })
}

#[tauri::command]
fn set_origin_hidden(app_id: String, hidden: bool) -> Result<CheckPayload, Message> {
    let paths = AppPaths::resolve();
    core_set_origin_hidden(&paths, &app_id, hidden, false)?;
    let config = load_config(&paths)?;
    let mut snapshot = InventoryStore::new(paths.inventory_path())
        .load()?
        .ok_or_else(|| msg!(DesktopInventoryMissing))?;
    hydrate_snapshot_for_view(&paths, &config, &mut snapshot);
    let summary = summarize_snapshot(&snapshot);
    Ok(CheckPayload { snapshot, summary })
}

#[tauri::command]
async fn register_manual_app(
    path: String,
    name: Option<String>,
    repo: Option<String>,
) -> Result<RegisterAppPayload, Message> {
    let normalized_repo = match repo.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => Some(parse_repo_input(raw)?),
        None => None,
    };
    let paths = AppPaths::resolve();
    let (outcome, app) = core_register_manual_app(&paths, Path::new(&path), name.as_deref(), false)?;
    if let Some(repo_full) = normalized_repo {
        let _ = link_repo(app.id.clone(), repo_full).await?;
    }
    let config = load_config(&paths)?;
    let mut snapshot = InventoryStore::new(paths.inventory_path())
        .load()?
        .ok_or_else(|| msg!(DesktopInventoryMissing))?;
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
fn unregister_manual_app(app_id: String) -> Result<CheckPayload, Message> {
    let paths = AppPaths::resolve();
    core_unregister_manual_app(&paths, &app_id, false)?;
    let config = load_config(&paths)?;
    let mut snapshot = InventoryStore::new(paths.inventory_path())
        .load()?
        .ok_or_else(|| msg!(DesktopInventoryMissing))?;
    hydrate_snapshot_for_view(&paths, &config, &mut snapshot);
    let summary = summarize_snapshot(&snapshot);
    Ok(CheckPayload { snapshot, summary })
}

#[tauri::command]
async fn fetch_winget_description(
    app_id: String,
) -> Result<Option<WingetDescriptionUpdate>, Message> {
    let paths = AppPaths::resolve();
    fetch_single_winget_description(&paths, &app_id)
        .await
        .map_err(Message::from)
}

#[tauri::command]
fn load_update_history(
    app_id: Option<String>,
    limit: Option<usize>,
) -> Result<HistoryPayload, Message> {
    let paths = AppPaths::resolve();
    let mut entries = HistoryStore::new(paths.history_path())
        .load()?;
    if let Some(id) = &app_id {
        entries.retain(|e| &e.app_id == id);
    }
    if let Some(n) = limit {
        entries.truncate(n);
    }
    stored_backups::drop_missing_rollbacks(&paths, &mut entries);
    Ok(HistoryPayload { entries, backups_by_app: stored_backups::restorable_by_app(&paths) })
}

/// 백업 폴더의 크기를 읽는 동안 화면이 멈추지 않게 따로 실행한다.
#[tauri::command(async)]
fn list_backups() -> Result<BackupList, Message> {
    let paths = AppPaths::resolve();
    Ok(stored_backups::list_stored(&paths, &load_config(&paths)?))
}

#[tauri::command(async)]
fn preview_backup_limits(max_count: usize, max_mb: u64) -> Vec<StoredBackup> {
    let (max_count, max_mb) = clamp_limits(max_count, max_mb);
    stored_backups::preview_limits(&AppPaths::resolve(), max_count, max_mb)
}

#[tauri::command]
async fn remove_backups(
    app_handle: tauri::AppHandle,
    slot: tauri::State<'_, RunSlot>,
    backup_ids: Vec<String>,
) -> Result<RemovedBackups, Message> {
    let paths = AppPaths::resolve();
    let running = begin_run(&app_handle, &slot, &paths, RunControl::default()).await?;
    Ok(stored_backups::remove_stored(running.lock(), &paths, &backup_ids))
}

/// 업데이트 확인 창을 연 뒤에 따로 부른다. 파일이 많으면 오래 걸릴 수 있다.
#[tauri::command(async)]
fn estimate_backup_sizes(app_ids: Vec<String>) -> Result<HashMap<String, u64>, Message> {
    let snapshot = InventoryStore::new(AppPaths::resolve().inventory_path()).load()?;
    let apps = snapshot.into_iter().flat_map(|s| s.apps).filter(|a| app_ids.contains(&a.id));
    Ok(apps.filter_map(|a| Some((a.id.clone(), stored_backups::estimate_backup_bytes(&a)?))).collect())
}

fn clamp_limits(max_count: usize, max_mb: u64) -> (usize, u64) {
    (max_count.clamp(1, 20), max_mb.clamp(64, 51200))
}

#[tauri::command]
fn open_external_url(url: String) -> Result<(), Message> {
    let parsed = Url::parse(url.trim()).map_err(|_| msg!(DesktopUrlInvalid))?;
    if parsed.scheme() != "https" {
        return Err(msg!(DesktopHttpsOnly));
    }
    shell_open(parsed.as_str().as_ref(), msg!(DesktopBrowserFailed))
}

/// Windows가 정한 프로그램으로 주소나 폴더를 연다.
#[cfg(windows)]
fn shell_open(target: &OsStr, failed: Message) -> Result<(), Message> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let op: Vec<u16> = OsStr::new("open").encode_wide().chain([0]).collect();
    let target: Vec<u16> = target.encode_wide().chain([0]).collect();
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
    if (res as isize) <= 32 { Err(failed) } else { Ok(()) }
}

/// 바탕 화면 환경이 정한 프로그램으로 주소나 폴더를 연다. 여는 프로그램이 없으면 `xdg-open`이 오류로 끝난다.
#[cfg(not(windows))]
fn shell_open(target: &OsStr, failed: Message) -> Result<(), Message> {
    let mut command = std::process::Command::new("xdg-open");
    command.arg(target).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    sys::outside_app_image(&mut command);
    let mut child = command.spawn().map_err(|_| failed.clone())?;
    // 브라우저를 처음 여는 동안에는 `xdg-open`이 끝나지 않을 수 있다. 바로 끝난 오류만 알린다.
    for _ in 0..10 {
        match child.try_wait() {
            Ok(Some(status)) => return if status.success() { Ok(()) } else { Err(failed) },
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(50)),
            Err(_) => return Err(failed),
        }
    }
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// Microsoft의 WebView2 다운로드 페이지
#[cfg(windows)]
const WEBVIEW_DOWNLOAD: &str = "https://developer.microsoft.com/microsoft-edge/webview2/";

/// 화면을 그리는 WebView2가 없으면 창을 만들 수 없어 아무 표시 없이 끝난다. 설치 파일은 WebView2를 함께 설치하지만 무설치 판은 하지 못하므로 받을 곳을 알린다.
#[cfg(windows)]
fn explain_missing_webview(paths: &AppPaths) {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::WindowsAndMessaging::{IDYES, MB_ICONWARNING, MB_YESNO, MessageBoxW};
    let lang = Lang::resolve(load_config(paths).map(|c| c.language).unwrap_or_default());
    let wide = |text: &str| OsStr::new(text).encode_wide().chain([0]).collect::<Vec<u16>>();
    let (text, title) = (wide(&tr!(lang, "startup.webview_missing")), wide(&tr!(lang, "app_name")));
    if unsafe { MessageBoxW(std::ptr::null_mut(), text.as_ptr(), title.as_ptr(), MB_YESNO | MB_ICONWARNING) } == IDYES {
        let _ = open_external_url(WEBVIEW_DOWNLOAD.into());
    }
}

pub fn run() {
    let paths = AppPaths::resolve();
    install_panic_hook(paths.clone());
    #[cfg(windows)]
    if let Some(code) = handoff::serve(std::env::args_os().skip(1), UpdateRuntime::default()) {
        std::process::exit(code);
    }
    if std::env::args_os().any(|arg| arg == patchcrab_core::background::ARGUMENT) {
        notify::run(&paths);
        return;
    }
    let log = Log::new(&paths);
    log.write(&Event::AppStarted {
        version: bundle::VERSION,
        commit: bundle::COMMIT,
        arch: std::env::consts::ARCH,
        running_as_admin: sys::is_process_elevated(),
        other_account: sys::is_other_account(),
    });
    #[cfg(windows)]
    if tauri::webview_version().is_err() {
        explain_missing_webview(&paths);
        return;
    }
    tauri::Builder::default()
        .manage(BatchSuggestState::default())
        .manage(RunSlot::default())
        .manage(ConfirmedPlan::default())
        .manage(UninstallState::default())
        .manage(CloseState::default())
        .manage(DiagnosticsState::default())
        .manage(own::Settled::check(&paths))
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let no_activate = std::env::var("PATCHCRAB_NO_ACTIVATE").ok().as_deref() == Some("1");
            let setting = load_config(&AppPaths::resolve()).map(|c| c.language).unwrap_or_default();
            let builder = WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
                .title(tr!(Lang::resolve(setting), "app_name"))
                .inner_size(1200.0, 760.0)
                .min_inner_size(640.0, 520.0)
                // 숨긴 창을 뒤쪽에 띄우는 것은 Windows에서만 하므로 다른 OS에서는 늘 보이게 한다.
                .visible(!no_activate || cfg!(not(windows)))
                .focused(!no_activate);
            let _window = builder.build()?;
            own::watch_inventory(app.handle().clone());

            #[cfg(windows)]
            if no_activate
                && let Ok(hwnd) = _window.hwnd()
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
            recover_interrupted,
            report_ui_error,
            problem_text,
            preview_diagnostics,
            save_diagnostics,
            open_diagnostics_folder,
            open_app_folder,
            open_report_page,
            run_check,
            refresh_package_index,
            get_app_icons,
            suggest_repos,
            run_batch_suggest,
            cancel_batch_suggest,
            link_repos_batch,
            link_repo,
            unlink_repo,
            set_link_package,
            find_winget_candidates,
            set_winget_id,
            set_received_shown,
            preview_uninstall,
            prepare_uninstall,
            execute_uninstall,
            stop_uninstall_wait,
            stop_after_current,
            close_running_app,
            stop_close_wait,
            force_close_app,
            reopen_app,
            set_ignored,
            set_skipped_version,
            set_pinned,
            list_releases,
            open_catalog,
            update_settings,
            prepare_update_plan,
            execute_update_plan,
            #[cfg(windows)]
            prepare_admin_plan,
            #[cfg(windows)]
            execute_admin_plan,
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
            list_backups,
            preview_backup_limits,
            remove_backups,
            estimate_backup_sizes,
            open_external_url,
            reload_inventory,
            install::inspect_repo,
            install::prepare_install_plan,
            install::execute_install_plan,
            install::record_setup_step,
            install::remove_setup_step,
            install::set_install_reason,
            own::prepare_self_update,
            own::execute_self_update,
            own::finish_self_update,
            own::take_settled_self_update,
            own::background_status,
            own::set_background_check,
        ])
        .build(tauri::generate_context!())
        .expect("error while running the desktop application")
        .run(move |_, event| {
            if let RunEvent::Exit = event {
                log.write(&Event::AppStopped);
            }
        });
}
