//! @file uninstall.rs
//! @brief 프로그램 하나의 삭제 계획 · 실행 · 실제로 없어졌는지 확인

use crate::diagnostics::log::{Event, ItemFinished, RunKind};
use crate::diagnostics::run::Recorder;
use crate::detect::{pe_version, portable, registry, tool_command, winget};
use crate::message::Message;
use crate::model::{
    AppConfig, AppEntry, InventorySnapshot, PackageManager, SCHEMA_VERSION, SourceKind, SystemManager, SystemPackage, sentence,
};
use crate::paths::folder_key;
use crate::product;
use crate::state::{AppPaths, ConfigStore, InventoryStore, normalize_exe_path_key, write_json_atomic};
use crate::update::running::{CloseBlock, RunningCheck, RunningProcess, RunningScope};
use crate::update::sys::{self, ShellExecOutcome};
use crate::update::system::{self, NoRoot, SystemRunner};
use crate::update::{HistoryOutcome, HistoryRecord, HistoryStore, RunLock};
use crate::{PatchCrabError, Result, detect, load_config, status};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

mod autostart;
mod recycle;

pub use autostart::{AutostartEntry, AutostartKind};
#[cfg(windows)]
pub(crate) use autostart::{StartCommand, start_commands};

/// 계획 화면에 이름을 적는 파일 수. 개수와 용량은 전체를 센다.
const FILE_LIST_LIMIT: usize = 200;
/// 제거 프로그램이 끝난 뒤 등록 정보가 지워지기를 기다리는 시간
const REMOVAL_GRACE: Duration = Duration::from_secs(5);
/// 복사본을 다시 실행하는 제거 프로그램은 이 시간 동안 기다린다. 넘으면 결과를 확인하지 못한 것으로 알린다.
const CHILD_WAIT_LIMIT: Duration = Duration::from_secs(10 * 60);
/// winget과 화면 표시가 의존하는 구성 요소. 이름과 게시자만으로는 구분되지 않는다.
const PROTECTED_WINGET_IDS: [&str; 8] = [
    "Microsoft.AppInstaller",
    "Microsoft.Edge",
    "Microsoft.EdgeWebView2Runtime",
    "Microsoft.UI.Xaml",
    "Microsoft.VCLibs",
    "Microsoft.WindowsAppRuntime",
    "Microsoft.WindowsStore",
    "Microsoft.WSL",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UninstallMethod {
    /// 제거 목록에 등록된 제거 프로그램
    Registered,
    Msi,
    Winget,
    RecycleBin,
    /// PatchCrab이 실행하지 않고 명령만 보여 주는 npm · uv 도구
    ToolCommand,
    Apt,
    Flatpak,
    Snap,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UninstallBlock {
    ThisApp,
    Driver,
    Runtime,
    WindowsComponent,
    /// 제거 목록에 제거 금지로 표시됨
    NoRemove,
    ToolCommandOnly,
    ReceivedFile,
    NoUninstaller,
    ProtectedFolder,
    SharedFolder,
    RecycleUnavailable,
    FileMissing,
    /// 지우면 배포판이 동작하지 않을 수 있는 패키지
    EssentialPackage,
    /// 배포판의 관리자가 지울 수 없다고 판단함
    SystemConflict,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UninstallPlan {
    pub schema_version: String,
    pub plan_id: String,
    pub created_at: String,
    pub app_id: String,
    pub app_name: String,
    pub version: Option<String>,
    pub location: Option<String>,
    pub method: Option<UninstallMethod>,
    /// 실행하거나 복사할 명령. 휴지통 이동이면 없다.
    pub command: Option<String>,
    /// 휴지통으로 옮길 파일 또는 폴더
    pub target_path: Option<String>,
    /// 옮길 파일 목록(최대 200개). 폴더 기준 상대 경로이다.
    #[serde(default)]
    pub files: Vec<String>,
    #[serde(default)]
    pub file_count: usize,
    #[serde(default)]
    pub total_bytes: u64,
    /// 옮길 폴더 바로 아래에 있는, 제품 이름이 다른 실행 파일. 함께 쓰는 프로그램일 수 있어 알려 준다.
    #[serde(default)]
    pub other_programs: Vec<String>,
    /// 이 프로그램이 있어야 동작하여 함께 지워지는 배포판 패키지
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub also_removed: Vec<String>,
    /// 휴지통에서 되돌릴 수 있음
    pub can_restore: bool,
    pub requires_admin: bool,
    #[serde(default)]
    pub running_processes: Vec<String>,
    /// 닫기를 요청할 때 대조할 프로세스
    #[serde(default)]
    pub running: Vec<RunningProcess>,
    /// 프로그램 폴더를 몰라 실행 중인지 확인하지 못함
    #[serde(default)]
    pub running_unknown: bool,
    /// PatchCrab이 닫지 않는 이유
    #[serde(default)]
    pub close_block: Option<CloseBlock>,
    #[serde(default)]
    pub autostart: Vec<AutostartEntry>,
    pub block_code: Option<UninstallBlock>,
    pub blocked_reason: Option<String>,
    pub blocked_reason_i18n: Option<Message>,
    pub fingerprint: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UninstallResult {
    pub schema_version: String,
    pub plan_id: String,
    pub app_id: String,
    pub app_name: String,
    pub method: UninstallMethod,
    pub outcome: HistoryOutcome,
    pub reason: String,
    pub reason_i18n: Option<Message>,
    pub next_action: Option<String>,
    pub next_action_i18n: Option<Message>,
    /// 삭제한 뒤에도 남아 있는 자동 시작 등록
    #[serde(default)]
    pub remaining_autostart: Vec<AutostartEntry>,
    pub history_warning: Option<String>,
    pub history_warning_i18n: Option<Message>,
}

/// 실행할 대상. 계획 파일에는 저장하지 않고 실행 직전에 다시 구한다.
enum Target {
    Program { exe: PathBuf, params: String },
    Winget { package_id: String },
    Recycle { path: PathBuf },
    System { package: SystemPackage },
}

type ReadUninstallInfo = Arc<dyn Fn(&str) -> Option<registry::UninstallInfo> + Send + Sync>;

/// 시험에서 창을 띄우거나 실제 제거 목록을 바꾸지 않도록 바꿔 끼우는 값.
#[derive(Clone)]
pub struct UninstallRuntime {
    pub read_info: ReadUninstallInfo,
    pub running_processes: Option<Vec<String>>,
    pub hide_window: bool,
    /// 제거 프로그램이 먼저 끝난 뒤 남은 하위 프로세스를 기다리는 상한
    pub child_wait_limit: Duration,
    /// 사용자가 기다리기를 멈춤. 실행 중인 제거 프로그램은 끝내지 않는다.
    pub stop_waiting: Arc<AtomicBool>,
    pub system: SystemRunner,
}

impl Default for UninstallRuntime {
    fn default() -> Self {
        Self {
            read_info: Arc::new(registry::read_uninstall_info),
            running_processes: None,
            hide_window: false,
            child_wait_limit: CHILD_WAIT_LIMIT,
            stop_waiting: Arc::default(),
            system: SystemRunner::default(),
        }
    }
}

/// 삭제 계획을 만들어 저장한다. 아무것도 지우지 않는다.
pub fn prepare_uninstall(paths: &AppPaths, app_id: &str) -> Result<UninstallPlan> {
    prepare_uninstall_with(paths, app_id, &UninstallRuntime::default())
}

pub fn prepare_uninstall_with(paths: &AppPaths, app_id: &str, runtime: &UninstallRuntime) -> Result<UninstallPlan> {
    let (snapshot, app) = load_target(paths, app_id)?;
    let (plan, _) = build_plan(&app, &snapshot, &load_config(paths)?, runtime);
    write_json_atomic(&plan_path(paths, &plan.plan_id), &plan)?;
    Ok(plan)
}

/// 삭제할 수 있는지와 막는 이유만 확인한다. 계획을 저장하지 않으므로 이 결과로는 실행할 수 없다.
pub fn preview_uninstall(paths: &AppPaths, app_id: &str) -> Result<UninstallPlan> {
    let (snapshot, app) = load_target(paths, app_id)?;
    Ok(build_plan(&app, &snapshot, &load_config(paths)?, &UninstallRuntime::default()).0)
}

/// 저장한 계획이 지금 상태와 같을 때만 삭제하고, 실제로 없어졌는지 다시 읽어 확인한다.
/// `stop_waiting`이 참이 되면 제거 프로그램은 그대로 두고 기다리기만 멈춘다.
/// 다른 창이나 CLI의 실행과 겹치지 않도록 잠금을 쥐고 부른다.
pub async fn execute_uninstall(
    _lock: &RunLock,
    paths: &AppPaths,
    app_id: &str,
    plan_id: &str,
    stop_waiting: Arc<AtomicBool>,
) -> Result<UninstallResult> {
    let runtime = UninstallRuntime { stop_waiting, ..UninstallRuntime::default() };
    execute_uninstall_with(paths, app_id, plan_id, runtime).await
}

pub async fn execute_uninstall_with(
    paths: &AppPaths,
    app_id: &str,
    plan_id: &str,
    runtime: UninstallRuntime,
) -> Result<UninstallResult> {
    let path = plan_path(paths, plan_id);
    if !path.is_file() {
        return Err(PatchCrabError::NotFound(msg!(PlanNotFound, plan_id = plan_id)));
    }
    let saved: UninstallPlan = serde_json::from_str(&fs::read_to_string(path)?)?;
    if saved.app_id != app_id {
        return Err(PatchCrabError::InvalidInput(msg!(CliPlanMismatch, plan_id = plan_id)));
    }
    let (snapshot, app) = load_target(paths, app_id)?;
    let (plan, target) = build_plan(&app, &snapshot, &load_config(paths)?, &runtime);
    if let Some(reason) = plan.blocked_reason_i18n {
        return Err(PatchCrabError::InvalidInput(reason));
    }
    if plan.fingerprint != saved.fingerprint {
        return Err(PatchCrabError::InvalidInput(msg!(UninstallPlanDrifted)));
    }
    if !plan.running_processes.is_empty() {
        return Err(PatchCrabError::InvalidInput(msg!(
            UninstallAppRunning,
            processes = plan.running_processes.join(", ")
        )));
    }
    let (Some(target), Some(method)) = (target, plan.method) else {
        return Err(PatchCrabError::InvalidInput(msg!(UninstallNoMethod)));
    };

    let rec = Arc::new(Recorder::start(paths, RunKind::Uninstall, 1, Some(plan_id)));
    rec.item(&app, method_name(method), None);
    rec.stage(&app.id, "apply");
    let (outcome, reason, next) = match target {
        Target::System { package } => Box::pin(run_system(&app, &package, &runtime.system, &rec)).await,
        Target::Program { exe, params } => run_registered(&app, exe, params, runtime, &rec).await?,
        Target::Winget { package_id } => run_winget(&app, &package_id, &rec).await,
        Target::Recycle { path } => {
            let moved = path.clone();
            let result = tokio::task::spawn_blocking(move || recycle::move_to_recycle_bin(&moved))
                .await
                .map_err(|e| PatchCrabError::Command(msg!(AsyncTaskFailed, detail = e)))?;
            recycle_outcome(&path, result)
        }
    };

    let removed = outcome == HistoryOutcome::Uninstalled;
    let remaining_autostart = if removed { find_autostart(&app) } else { Vec::new() };
    if removed {
        forget_app(paths, &app)?;
    }
    rec.log.write(&Event::ItemFinished(ItemFinished {
        app_id: rec.id(&app.id),
        method: None,
        outcome,
        block_code: None,
        install_state: None,
        state_basis: None,
        exit_code: rec.exit_code(),
        version_after: None,
        winget_log: None,
        reason: Some(&reason),
    }));
    let history_warning = record_history(paths, &app, method, outcome, &reason, next.as_ref(), &rec);
    rec.finish(None, 0);
    let (next_action, next_action_i18n) = sentence(next);
    let (history_warning, history_warning_i18n) = sentence(history_warning);
    Ok(UninstallResult {
        schema_version: SCHEMA_VERSION.to_string(),
        plan_id: saved.plan_id,
        app_id: app.id,
        app_name: app.name,
        method,
        outcome,
        reason: reason.to_string(),
        reason_i18n: Some(reason),
        next_action,
        next_action_i18n,
        remaining_autostart,
        history_warning,
        history_warning_i18n,
    })
}

fn load_target(paths: &AppPaths, app_id: &str) -> Result<(InventorySnapshot, AppEntry)> {
    let snapshot = InventoryStore::new(paths.inventory_path())
        .load()?
        .ok_or_else(|| PatchCrabError::InvalidInput(msg!(ScanRequired)))?;
    let app = snapshot
        .apps
        .iter()
        .find(|a| a.id == app_id)
        .cloned()
        .ok_or_else(|| PatchCrabError::NotFound(Message::external(app_id)))?;
    Ok((snapshot, app))
}

fn plan_path(paths: &AppPaths, plan_id: &str) -> PathBuf {
    let safe: String = plan_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
        .collect();
    paths.plans_dir().join(format!("{safe}.json"))
}

fn build_plan(
    app: &AppEntry,
    snapshot: &InventorySnapshot,
    config: &AppConfig,
    runtime: &UninstallRuntime,
) -> (UninstallPlan, Option<Target>) {
    let now = Utc::now();
    let running = match &runtime.running_processes {
        Some(names) => RunningCheck::named(names),
        None => RunningScope { app, apps: &snapshot.apps, config, services: None }.check(),
    };
    let mut plan = UninstallPlan {
        schema_version: SCHEMA_VERSION.to_string(),
        plan_id: String::new(),
        created_at: now.to_rfc3339(),
        app_id: app.id.clone(),
        app_name: app.name.clone(),
        version: app.installed_version_display.clone(),
        location: app.install_location.clone().or_else(|| app.executable_path.clone()),
        method: None,
        command: None,
        target_path: None,
        files: Vec::new(),
        file_count: 0,
        total_bytes: 0,
        other_programs: Vec::new(),
        also_removed: Vec::new(),
        can_restore: false,
        requires_admin: false,
        running_processes: running.names(),
        running_unknown: running.unknown,
        close_block: running.close_block(),
        running: running.processes,
        autostart: find_autostart(app),
        block_code: None,
        blocked_reason: None,
        blocked_reason_i18n: None,
        fingerprint: String::new(),
    };
    let target = match protected_kind(app) {
        Some(block) => Err(block),
        None => find_target(app, snapshot, config, runtime, &mut plan),
    };
    let target = match target {
        Ok(target) => Some(target),
        Err((code, reason)) => {
            plan.block_code = Some(code);
            plan.blocked_reason = Some(reason.to_string());
            plan.blocked_reason_i18n = Some(reason);
            None
        }
    };
    let mut hasher = Sha256::new();
    hasher.update(format!(
        "{}|{:?}|{:?}|{:?}|{:?}|{}|{}|{:?}",
        plan.app_id,
        plan.version,
        plan.method,
        plan.command,
        plan.target_path,
        plan.file_count,
        plan.total_bytes,
        plan.files
    ));
    if !plan.also_removed.is_empty() {
        hasher.update(format!("|{:?}", plan.also_removed));
    }
    plan.fingerprint = hex::encode(hasher.finalize());
    plan.plan_id = format!("uninstall-{}-{}", now.format("%Y%m%d%H%M%S"), &plan.fingerprint[..12]);
    (plan, target)
}

type Blocked = (UninstallBlock, Message);

/// 지우면 다른 프로그램이나 Windows가 동작하지 않을 수 있는 종류.
fn protected_kind(app: &AppEntry) -> Option<Blocked> {
    let winget_id = app.winget.as_ref().map_or("", |w| w.package_id.as_str());
    let protected_id = PROTECTED_WINGET_IDS
        .iter()
        .any(|id| winget_id.eq_ignore_ascii_case(id) || winget_id.starts_with(&format!("{id}.")));
    // 이 프로그램이 든 폴더를 옮기거나 지우지 않게, 업데이트할 때보다 넓게 본다.
    let is_own = product::is_itself(app)
        || product::OWN_EXE.as_ref().is_some_and(|own| {
            let own = normalize_exe_path_key(&own.to_string_lossy());
            [&app.executable_path, &app.install_location]
                .into_iter()
                .flatten()
                .map(|p| normalize_exe_path_key(p))
                .any(|p| own == p || own.starts_with(&folder_key(&p)))
        });
    if is_own {
        Some((UninstallBlock::ThisApp, msg!(UninstallBlockedSelf)))
    } else if app.received_file.is_some() {
        Some((UninstallBlock::ReceivedFile, msg!(UninstallBlockedReceived)))
    } else if app.package.is_some() && app.sources.iter().all(|s| matches!(s, SourceKind::Npm | SourceKind::Uv)) {
        // 명령은 find_target에서 채운다.
        None
    } else if app.system_package.is_some() {
        // 필요한 패키지인지는 이름이 아니라 배포판이 정한 등급으로 find_target에서 확인한다.
        None
    } else if status::is_driver_entry(app) {
        Some((UninstallBlock::Driver, msg!(UninstallBlockedDriver)))
    } else if status::is_runtime_entry(app) {
        Some((UninstallBlock::Runtime, msg!(UninstallBlockedRuntime)))
    } else if protected_id || status::is_windows_component_entry(app) {
        Some((UninstallBlock::WindowsComponent, msg!(UninstallBlockedWindows)))
    } else {
        None
    }
}

/// 닫으면 Windows나 PatchCrab이 멈출 수 있는 항목이면 그 이유
pub(crate) fn close_protection(app: &AppEntry) -> Option<CloseBlock> {
    match protected_kind(app)?.0 {
        UninstallBlock::WindowsComponent => Some(CloseBlock::WindowsComponent),
        UninstallBlock::ThisApp => Some(CloseBlock::ThisApp),
        _ => None,
    }
}

fn find_target(
    app: &AppEntry,
    snapshot: &InventorySnapshot,
    config: &AppConfig,
    runtime: &UninstallRuntime,
    plan: &mut UninstallPlan,
) -> std::result::Result<Target, Blocked> {
    if let Some(package) = &app.system_package {
        return system_target(package, &runtime.system, plan);
    }
    if app.sources.contains(&SourceKind::Registry) {
        let missing = || (UninstallBlock::NoUninstaller, msg!(UninstallNoUninstaller));
        let arp_id = app.registry_arp_id.as_deref().ok_or_else(missing)?;
        let info = (runtime.read_info)(arp_id)
            .ok_or_else(|| (UninstallBlock::FileMissing, msg!(UninstallAlreadyGone)))?;
        if info.no_remove {
            return Err((UninstallBlock::NoRemove, msg!(UninstallBlockedNoRemove)));
        }
        plan.requires_admin = !sys::is_process_elevated() && sys::requires_admin_for_app(app);
        if let Some(code) = info.msi_product_code() {
            plan.method = Some(UninstallMethod::Msi);
            let params = format!("/x {code}");
            plan.command = Some(format!("msiexec {params}"));
            return Ok(Target::Program { exe: system32("msiexec.exe"), params });
        }
        let raw = info.uninstall_string.ok_or_else(missing)?;
        // winget으로 설치한 무설치 패키지는 제거 명령이 `winget uninstall --product-code ...`로 등록된다.
        if raw.to_ascii_lowercase().starts_with("winget ") {
            return winget_target(app, plan);
        }
        plan.method = Some(UninstallMethod::Registered);
        plan.command = Some(raw.clone());
        let (exe, params) = split_command(&raw)
            .ok_or_else(|| (UninstallBlock::NoUninstaller, msg!(UninstallUninstallerMissing)))?;
        return Ok(Target::Program { exe, params });
    }
    if let Some(pkg) = app.package.as_ref().filter(|_| !app.sources.contains(&SourceKind::Portable)) {
        plan.method = Some(UninstallMethod::ToolCommand);
        plan.command = tool_command::build_uninstall_command(pkg);
        let manager = match pkg.manager {
            PackageManager::Npm => "npm",
            PackageManager::Uv => "uv",
        };
        return Err((UninstallBlock::ToolCommandOnly, msg!(UninstallToolCommand, manager = manager)));
    }
    if app.sources == [SourceKind::Portable] {
        plan.method = Some(UninstallMethod::RecycleBin);
        let path = portable_target(app, snapshot, config)?;
        let FileList { files, count, bytes, longest_path } = list_files(&path);
        plan.other_programs = other_programs(&path, app.executable_path.as_deref());
        plan.target_path = Some(path.to_string_lossy().into_owned());
        (plan.files, plan.file_count, plan.total_bytes) = (files, count, bytes);
        recycle::check_available(&path, bytes, longest_path)
            .map_err(|reason| (UninstallBlock::RecycleUnavailable, reason))?;
        plan.can_restore = true;
        return Ok(Target::Recycle { path });
    }
    winget_target(app, plan)
}

fn system_target(package: &SystemPackage, runner: &SystemRunner, plan: &mut UninstallPlan) -> std::result::Result<Target, Blocked> {
    let conflict = |reason| (UninstallBlock::SystemConflict, reason);
    plan.method = Some(match package.manager {
        SystemManager::Apt => UninstallMethod::Apt,
        SystemManager::Flatpak => UninstallMethod::Flatpak,
        SystemManager::Snap => UninstallMethod::Snap,
    });
    plan.command = system::remove_command_text(package);
    plan.requires_admin = !sys::is_process_elevated() && !package.user_install;
    if package.is_runtimes() {
        return Err((UninstallBlock::EssentialPackage, msg!(UninstallRuntimes)));
    }
    if package.essential {
        return Err((UninstallBlock::EssentialPackage, msg!(UninstallEssential)));
    }
    if package.manager == SystemManager::Apt {
        let simulation = runner.simulate(&system::apt_remove_action(package).map_err(conflict)?);
        if let Some(detail) = simulation.error {
            return Err(conflict(msg!(UninstallSimulationFailed, detail = detail)));
        }
        let essential = detect::system::apt::essential_packages(&runner.tools)
            .ok_or_else(|| conflict(msg!(SystemListFailed, manager = "apt")))?;
        plan.also_removed = simulation.others(&[&package.name]).into_iter().filter(|c| c.to.is_none()).map(|c| c.name).collect();
        if simulation.removes_essential || simulation.changes.iter().any(|c| c.to.is_none() && essential.contains(&c.name)) {
            return Err((UninstallBlock::EssentialPackage, msg!(UninstallEssential)));
        }
    }
    Ok(Target::System { package: package.clone() })
}

fn winget_target(app: &AppEntry, plan: &mut UninstallPlan) -> std::result::Result<Target, Blocked> {
    let package_id = app
        .winget
        .as_ref()
        .map(|w| w.package_id.clone())
        .or_else(|| app.unlinked_winget_id.clone())
        // 옵션으로 읽히거나 와일드카드가 되는 값은 넘기지 않는다.
        .filter(|id| winget::is_catalog_package_id(id) && id.starts_with(char::is_alphanumeric))
        .ok_or_else(|| (UninstallBlock::NoUninstaller, msg!(UninstallNoUninstaller)))?;
    plan.method = Some(UninstallMethod::Winget);
    plan.command = Some(format!("winget uninstall --id {package_id} --exact"));
    Ok(Target::Winget { package_id })
}

fn system32(file: &str) -> PathBuf {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    Path::new(&root).join("System32").join(file)
}

/// 등록된 명령을 실행 파일과 인자로 나눈다. 따옴표 없이 공백이 든 경로는 실제로 있는 파일까지를 경로로 본다.
pub(crate) fn split_command(raw: &str) -> Option<(PathBuf, String)> {
    let raw = expand_env(raw.trim());
    if let Some(rest) = raw.strip_prefix('"') {
        let (path, params) = rest.split_once('"')?;
        return resolve_program(path).map(|p| (p, params.trim().to_string()));
    }
    raw.char_indices()
        .filter(|(_, c)| *c == ' ')
        .map(|(i, _)| i)
        .chain([raw.len()])
        .find_map(|end| resolve_program(&raw[..end]).map(|p| (p, raw[end..].trim().to_string())))
}

fn resolve_program(raw: &str) -> Option<PathBuf> {
    let path = PathBuf::from(raw.trim());
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    if !["exe", "com", "bat", "cmd"].contains(&ext.as_str()) {
        return None;
    }
    if path.is_absolute() {
        return path.is_file().then_some(path);
    }
    // `rundll32.exe`처럼 이름만 적힌 것은 System32에서만 찾는다.
    let named = system32(path.file_name()?.to_str()?);
    (path.components().count() == 1 && named.is_file()).then_some(named)
}

/// `%ProgramFiles%\...`처럼 확장되지 않은 환경 변수를 바꾼다. 없는 변수는 그대로 둔다.
pub(crate) fn expand_env(raw: &str) -> String {
    let mut out = String::new();
    let mut rest = raw;
    while let Some((before, after)) = rest.split_once('%') {
        out.push_str(before);
        match after.split_once('%') {
            Some((name, tail)) => match std::env::var(name) {
                Ok(value) if !name.is_empty() => {
                    out.push_str(&value);
                    rest = tail;
                }
                _ => {
                    out.push('%');
                    rest = after;
                }
            },
            None => {
                out.push('%');
                rest = after;
            }
        }
    }
    out + rest
}

/// 휴지통으로 옮길 파일 또는 폴더를 정한다. 다른 것까지 옮길 수 있으면 막는다.
fn portable_target(
    app: &AppEntry,
    snapshot: &InventorySnapshot,
    config: &AppConfig,
) -> std::result::Result<PathBuf, Blocked> {
    let gone = || (UninstallBlock::FileMissing, msg!(UninstallAlreadyGone));
    let exe = app.executable_path.as_deref().map(PathBuf::from).ok_or_else(gone)?;
    let path = recycle::plain_path(&app.install_location.as_deref().map_or_else(|| exe.clone(), PathBuf::from));
    let exe = recycle::plain_path(&exe);
    let meta = fs::symlink_metadata(&path).map_err(|_| gone())?;
    let key = |p: &Path| normalize_exe_path_key(&p.to_string_lossy());
    let own = key(&path);
    let protected = || (UninstallBlock::ProtectedFolder, msg!(UninstallBlockedFolder, path = path.display()));
    if cfg!(not(windows)) && meta.file_type().is_symlink() {
        let real = fs::canonicalize(&path).map_err(|_| gone())?;
        return Err((UninstallBlock::ProtectedFolder, msg!(UninstallBlockedLink, path = real.display())));
    }
    if !path.is_absolute() || meta.file_type().is_symlink() || path.components().any(|c| c.as_os_str() == "..") {
        return Err(protected());
    }
    if meta.is_file() {
        return Ok(path);
    }
    // 실행 파일이 폴더 밖에 있으면 폴더가 이 프로그램의 것인지 알 수 없다.
    if !key(&exe).starts_with(&folder_key(&own)) {
        return Err(protected());
    }
    let holds_protected = protected_folders(config)
        .iter()
        .map(|p| key(p))
        .any(|p| p == own || p.starts_with(&folder_key(&own)));
    if portable::is_drive_root(&path) || holds_protected {
        return Err(protected());
    }
    let shares = snapshot.apps.iter().filter(|other| other.id != app.id).find(|other| {
        [&other.executable_path, &other.install_location]
            .into_iter()
            .flatten()
            .any(|p| {
                let other = normalize_exe_path_key(p);
                other == own || other.starts_with(&folder_key(&own))
            })
    });
    match shares {
        Some(other) => Err((UninstallBlock::SharedFolder, msg!(UninstallSharedFolder, name = &other.name))),
        None => Ok(path),
    }
}

/// 이 폴더 자체와 이 폴더를 포함하는 상위 폴더는 옮기지 않는다.
pub(crate) fn protected_folders(config: &AppConfig) -> Vec<PathBuf> {
    let from_env = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    let mut dirs: Vec<PathBuf> = portable::effective_portable_dirs(&config.portable_dirs)
        .into_iter()
        .map(|(dir, _)| dir)
        .chain(config.portable_dirs.iter().map(PathBuf::from))
        .collect();
    dirs.extend(
        ["SystemRoot", "ProgramFiles", "ProgramFiles(x86)", "ProgramData", "PUBLIC", "APPDATA", "LOCALAPPDATA", "TEMP"]
            .into_iter()
            .filter_map(from_env),
    );
    if let Some(profile) = from_env("USERPROFILE") {
        dirs.extend(
            ["Desktop", "Documents", "Downloads", "Pictures", "Music", "Videos", "OneDrive", "AppData"]
                .iter()
                .map(|d| profile.join(d)),
        );
        dirs.push(profile);
    }
    #[cfg(not(windows))]
    {
        dirs.extend(
            [
                "/home", "/root", "/opt", "/usr", "/usr/bin", "/usr/sbin", "/usr/lib", "/usr/share", "/usr/games", "/usr/local", "/usr/local/bin",
                "/usr/local/lib", "/usr/local/share", "/bin", "/sbin", "/lib", "/etc", "/var", "/var/lib", "/srv", "/mnt", "/media", "/snap", "/boot",
                "/tmp",
            ]
            .map(PathBuf::from),
        );
        if let Some(home) = from_env("HOME") {
            dirs.extend(
                [
                    ".local", ".local/bin", ".local/share", ".local/state", ".local/lib", ".config", ".cache", "bin", "Applications", "Desktop",
                    "Documents", "Downloads", "Pictures", "Music", "Videos", "snap", ".var",
                ]
                .map(|d| home.join(d)),
            );
            // `~/다운로드`처럼 언어에 따라 이름이 다른 폴더도 사용자가 정한 이름으로 막는다.
            dirs.extend(detect::zone::user_dirs());
            dirs.push(home);
        }
    }
    dirs
}

fn other_programs(dir: &Path, main_exe: Option<&str>) -> Vec<String> {
    let product = |path: &Path| {
        pe_version::read_pe_metadata(path)
            .and_then(|m| m.product_name)
            .map(|n| n.trim().to_lowercase())
            .filter(|n| !n.is_empty())
    };
    let own = main_exe.and_then(|exe| product(Path::new(exe)));
    let mut names: Vec<String> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| detect::program::is_program_file(p))
        .filter(|p| product(p).is_some_and(|name| Some(&name) != own.as_ref()))
        .filter_map(|p| Some(p.file_name()?.to_string_lossy().into_owned()))
        .collect();
    names.sort();
    names
}

#[derive(Default)]
struct FileList {
    files: Vec<String>,
    count: usize,
    bytes: u64,
    /// 옮길 파일과 폴더 가운데 가장 긴 전체 경로의 UTF-16 길이
    longest_path: usize,
}

/// 링크를 따라가지 않고 파일을 센다.
fn list_files(path: &Path) -> FileList {
    let length = |p: &Path| p.to_string_lossy().encode_utf16().count();
    if path.is_file() {
        return FileList {
            files: path.file_name().map(|n| n.to_string_lossy().into_owned()).into_iter().collect(),
            count: 1,
            bytes: fs::metadata(path).map_or(0, |m| m.len()),
            longest_path: length(path),
        };
    }
    let mut longest_path = length(path);
    let mut files = Vec::new();
    let (mut count, mut bytes) = (0usize, 0u64);
    let mut pending = vec![path.to_path_buf()];
    while let Some(dir) = pending.pop() {
        let mut entries: Vec<_> = fs::read_dir(&dir).into_iter().flatten().flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            longest_path = longest_path.max(length(&entry.path()));
            let Ok(meta) = entry.metadata() else { continue };
            if meta.is_dir() && !meta.file_type().is_symlink() {
                pending.push(entry.path());
                continue;
            }
            count += 1;
            bytes += meta.len();
            if files.len() < FILE_LIST_LIMIT {
                let relative = entry.path();
                files.push(relative.strip_prefix(path).unwrap_or(&relative).to_string_lossy().into_owned());
            }
        }
    }
    FileList { files, count, bytes, longest_path }
}

fn find_autostart(app: &AppEntry) -> Vec<AutostartEntry> {
    autostart::find(app.install_location.as_deref(), app.executable_path.as_deref())
}

type Outcome = (HistoryOutcome, Message, Option<Message>);

/// 제거 프로그램을 화면이 보이게 실행하고, 끝난 뒤 제거 목록에서 없어졌는지 확인한다.
async fn run_registered(
    app: &AppEntry,
    exe: PathBuf,
    params: String,
    runtime: UninstallRuntime,
    rec: &Arc<Recorder>,
) -> Result<Outcome> {
    let arp_id = app.registry_arp_id.clone().unwrap_or_default();
    let read_info = Arc::clone(&runtime.read_info);
    let is_gone = move || read_info(&arp_id).is_none();
    let check = is_gone.clone();
    let params = (!params.is_empty()).then_some(params);
    let program = exe.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let args: Vec<String> = params.iter().cloned().collect();
    let (started, children) = (Instant::now(), rec.clone());
    let run = tokio::task::spawn_blocking(move || {
        let (hidden, limit) = (runtime.hide_window, runtime.child_wait_limit);
        let on_root = |pid, started_at| children.child(pid, started_at);
        sys::run_uninstaller(&exe, params.as_deref(), hidden, limit, &runtime.stop_waiting, check, on_root)
    })
    .await
    .map_err(|e| PatchCrabError::Command(msg!(AsyncTaskFailed, detail = e)))?;
    let exit_code = match &run.outcome {
        ShellExecOutcome::Exited(code) if !run.still_running => Some(*code),
        _ => None,
    };
    rec.command(&app.id, &program, &args, exit_code, started);
    if run.still_running && !is_gone() {
        return Ok((
            HistoryOutcome::NeedsVerification,
            msg!(UninstallStillRunning),
            Some(msg!(NextFinishUninstaller)),
        ));
    }
    let run = run.outcome;
    let cancelled = match &run {
        ShellExecOutcome::Exited(code) => sys::is_user_cancelled_code(*code),
        _ => true,
    };
    let deadline = tokio::time::Instant::now() + REMOVAL_GRACE;
    while !cancelled && !is_gone() && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    Ok(classify_registered(run, is_gone()))
}

/// 종료 코드가 0이어도 제거 목록에 남아 있으면 삭제된 것으로 보지 않는다.
fn classify_registered(run: ShellExecOutcome, gone: bool) -> Outcome {
    match run {
        ShellExecOutcome::Exited(code) if gone && sys::is_reboot_required_code(code) => {
            (HistoryOutcome::Uninstalled, msg!(UninstallDoneReboot), Some(msg!(NextRestartPc)))
        }
        _ if gone => (HistoryOutcome::Uninstalled, msg!(UninstallDone), None),
        ShellExecOutcome::UserCancelled => (HistoryOutcome::UserCancelled, msg!(UninstallCancelled), None),
        ShellExecOutcome::Exited(code) if sys::is_user_cancelled_code(code) => {
            (HistoryOutcome::UserCancelled, msg!(UninstallCancelled), None)
        }
        ShellExecOutcome::Exited(code) if sys::is_reboot_required_code(code) => (
            HistoryOutcome::RebootRequired,
            msg!(UninstallRebootToFinish),
            Some(msg!(NextRestartPc)),
        ),
        ShellExecOutcome::Exited(code) => (
            HistoryOutcome::NeedsVerification,
            msg!(UninstallStillListed, exit_code = code),
            Some(msg!(NextUninstallAgain)),
        ),
        ShellExecOutcome::Failed(reason) => (HistoryOutcome::Failed, reason, Some(msg!(NextUninstallAgain))),
    }
}

/// 배포판의 관리자로 지우고, 목록에서 없어졌는지 다시 읽어 확인한다.
async fn run_system(app: &AppEntry, package: &SystemPackage, runner: &SystemRunner, rec: &Recorder) -> Outcome {
    let read = || detect::system::read_installed(&runner.tools, package.manager);
    let before = read().await.unwrap_or_default();
    let done = match runner.remove(package, &app.id, rec).await {
        Ok(done) => done,
        Err(e) => return (HistoryOutcome::Failed, e, Some(msg!(NextUninstallAgain))),
    };
    let after = match read().await {
        Ok(after) => after,
        _ if done.no_root == Some(NoRoot::Declined) => return (HistoryOutcome::UserCancelled, msg!(UninstallCancelled), None),
        Err(_) => {
            let reason = msg!(SystemListFailed, manager = package.manager.name());
            return (HistoryOutcome::NeedsVerification, reason, Some(msg!(NextRefreshList)));
        }
    };
    let problem = system::explain(package.manager, &done);
    let (outcome, reason, next) = match after.iter().find(|i| i.is(package)) {
        None if !done.succeeded() => {
            // 이 프로그램은 지워졌지만 함께 처리한 다른 패키지에서 멈췄을 수 있다.
            let stopped = after.iter().any(|i| i.unfinished);
            let reason = msg!(
                UninstallDoneWithError,
                manager = package.manager.name(),
                exit_code = system::exit_text(&done),
                detail = done.detail()
            );
            (HistoryOutcome::Uninstalled, reason, Some(if stopped { msg!(NextDpkgConfigure) } else { problem.next }))
        }
        None if package.manager == SystemManager::Apt => (HistoryOutcome::Uninstalled, msg!(UninstallDoneAptConfig), None),
        None => (HistoryOutcome::Uninstalled, msg!(UninstallDone), None),
        Some(_) if done.no_root == Some(NoRoot::Declined) => (HistoryOutcome::UserCancelled, msg!(UninstallCancelled), None),
        Some(left) if left.unfinished => {
            let reason = msg!(UninstallUnfinished, detail = done.detail());
            (HistoryOutcome::NeedsVerification, reason, Some(msg!(NextDpkgConfigure)))
        }
        Some(_) => (HistoryOutcome::Failed, problem.reason, Some(problem.next)),
    };
    let others: Vec<&str> = before
        .iter()
        .filter(|b| package.manager == SystemManager::Apt && b.name != package.name && !after.iter().any(|a| a.name == b.name))
        .map(|b| b.name.as_str())
        .collect();
    let reason = if others.is_empty() { reason } else { msg!(SystemAlsoRemoved, summary = reason, names = others.join(", ")) };
    (outcome, reason, next)
}

async fn run_winget(app: &AppEntry, package_id: &str, rec: &Recorder) -> Outcome {
    let started = Instant::now();
    let code = match winget::uninstall_id(package_id).await {
        Ok(code) => code,
        Err(e) => return (HistoryOutcome::Failed, e, Some(msg!(NextCheckWinget))),
    };
    let args = ["uninstall", "--id", package_id, "--exact"].map(String::from);
    rec.command(&app.id, "winget", &args, code, started);
    let remaining = winget::query_installed_id(package_id, None).await;
    classify_winget(code, remaining.map(|entries| entries.is_empty()))
}

fn classify_winget(code: Option<i32>, gone: std::result::Result<bool, Message>) -> Outcome {
    let shown = code.map_or("-".to_string(), |c| format!("0x{:08X}", c as u32));
    match (gone, code.map(sys::classify_winget_exit_code)) {
        (Ok(true), _) => (HistoryOutcome::Uninstalled, msg!(UninstallDone), None),
        (_, Some(sys::WingetExitKind::UserCancelled)) => {
            (HistoryOutcome::UserCancelled, msg!(UninstallCancelled), None)
        }
        (Ok(false), Some(sys::WingetExitKind::Success)) => (
            HistoryOutcome::NeedsVerification,
            msg!(UninstallStillListed, exit_code = 0),
            Some(msg!(NextUninstallAgain)),
        ),
        (Err(detail), Some(sys::WingetExitKind::Success)) => (
            HistoryOutcome::NeedsVerification,
            msg!(UninstallNotVerified, detail = detail),
            Some(msg!(NextRefreshList)),
        ),
        _ => (
            HistoryOutcome::Failed,
            msg!(UninstallStillListed, exit_code = shown),
            Some(msg!(NextUninstallAgain)),
        ),
    }
}

fn recycle_outcome(path: &Path, result: std::result::Result<(), recycle::RecycleError>) -> Outcome {
    match (path.exists(), result) {
        (false, _) => (HistoryOutcome::Uninstalled, msg!(UninstallMovedToRecycleBin), None),
        (true, Err(recycle::RecycleError::Cancelled)) => {
            (HistoryOutcome::UserCancelled, msg!(UninstallCancelled), None)
        }
        (true, Err(recycle::RecycleError::Failed(code))) => (
            HistoryOutcome::Failed,
            msg!(UninstallRecycleFailed, path = path.display(), code = format!("0x{code:X}")),
            Some(msg!(NextCloseApp)),
        ),
        (true, Ok(())) => (
            HistoryOutcome::NeedsVerification,
            msg!(UninstallPartlyMoved, path = path.display()),
            Some(msg!(NextCheckLocation)),
        ),
    }
}

/// 없어진 것을 확인한 항목만 목록에서 뺀다. 저장소 연결 등 설정은 다시 설치할 때를 위해 남긴다.
fn forget_app(paths: &AppPaths, app: &AppEntry) -> Result<()> {
    let mut config = load_config(paths)?;
    let manual_before = config.manual_apps.len();
    config
        .manual_apps
        .retain(|m| app.canonical_key != format!("portable:{}", normalize_exe_path_key(&m.executable_path)));
    if config.manual_apps.len() != manual_before {
        ConfigStore::new(paths.config_path()).save(&config)?;
    }
    let store = InventoryStore::new(paths.inventory_path());
    if let Some(mut snapshot) = store.load()? {
        snapshot.apps.retain(|a| a.id != app.id);
        detect::merge::assign_disambiguators(&mut snapshot.apps);
        detect::received::apply(&mut snapshot.apps, &config);
        store.save(&snapshot)?;
    }
    Ok(())
}

fn method_name(method: UninstallMethod) -> &'static str {
    match method {
        UninstallMethod::Registered => "uninstall_registered",
        UninstallMethod::Msi => "uninstall_msi",
        UninstallMethod::Winget => "uninstall_winget",
        UninstallMethod::Apt => "uninstall_apt",
        UninstallMethod::Flatpak => "uninstall_flatpak",
        UninstallMethod::Snap => "uninstall_snap",
        UninstallMethod::RecycleBin | UninstallMethod::ToolCommand => "uninstall_recycle_bin",
    }
}

fn record_history(
    paths: &AppPaths,
    app: &AppEntry,
    method: UninstallMethod,
    outcome: HistoryOutcome,
    reason: &Message,
    next: Option<&Message>,
    rec: &Recorder,
) -> Option<Message> {
    let now = Utc::now();
    let saved = HistoryStore::new(paths.history_path()).append(HistoryRecord {
        history_id: format!("hist-{}", now.timestamp_millis()),
        app_id: app.id.clone(),
        app_name: app.name.clone(),
        timestamp: now.to_rfc3339(),
        method: method_name(method).into(),
        from_version: app.installed_version_raw.clone(),
        to_version: None,
        artifact_name: None,
        sha256: None,
        outcome,
        message: reason.to_string(),
        message_i18n: Some(reason.clone()),
        next_action: next.map(Message::to_string),
        next_action_i18n: next.cloned(),
        backup_id: None,
        can_rollback: false,
        install_state: None,
        state_basis: None,
        exit_code: rec.exit_code(),
        installer_exit_code: None,
        reinstall_command: None,
        run_id: Some(rec.run_id.clone()),
        version_after: None,
        target_version: None,
        winget_log: None,
        separate_install: None,
        install_sign: None,
        failure: None,
    });
    match saved {
        Ok(Some(path)) => Some(msg!(HistoryCorruptPreserved, path = path)),
        Ok(None) => None,
        Err(e) => Some(msg!(HistorySaveFailed, detail = e)),
    }
}

#[cfg(test)]
mod tests;
