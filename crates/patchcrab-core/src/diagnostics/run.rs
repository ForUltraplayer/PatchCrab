//! @file run.rs
//! @brief 업데이트 · 삭제 · 되돌리기 한 번의 기록과, 도중에 꺼진 실행의 결과 확인
//!
//! 실행하는 동안 `running.json`에 지금 하는 일을 적어 두고 끝나면 지운다. 다음에 시작할 때 이 파일이 남아 있고
//! 실행 잠금이 풀려 있으면 도중에 꺼진 것이다. 상태만 다시 확인하고 되돌리거나 이어서 실행하지는 않는다.

use super::log::{Event, ItemFinished, Log, RunKind};
use crate::detect::pe_version;
use crate::message::Message;
use crate::model::{AppEntry, PackageOrigin, sentence};
use crate::state::{AppPaths, InventoryStore};
use crate::update::backup::{self, HistoryOutcome, HistoryRecord, HistoryStore};
use crate::update::install_state::{self, InstallState, StateBasis};
use crate::update::run_lock::RunLock;
use crate::update::runner::{OutcomeCounts, UpdateRuntime, winget_reinstall_command};
use crate::update::services::{self, ProgramService, ServiceOutcome};
use crate::update::{staging, stored_backups, sys};
use crate::load_config;
use crate::version;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Instant;

/// 공개된 것을 확인하지 못한 npm · uv 도구는 이름에도 회사나 프로젝트의 정보가 들어 있을 수 있다.
pub(crate) const PRIVATE: &str = "<private>";

pub(crate) fn is_private_tool(app: &AppEntry) -> bool {
    app.package.as_ref().is_some_and(|p| p.origin != PackageOrigin::PublicRegistry)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct MarkedApp {
    id: String,
    name: String,
    method: String,
    from_version: Option<String>,
    to_version: Option<String>,
    /// 로그에 이름을 적지 않을 도구인지. 꺼진 뒤에는 목록에서 없어져 다시 판단하지 못할 수 있다.
    #[serde(default)]
    private: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Marker {
    run_id: String,
    kind: RunKind,
    started_at: String,
    app: Option<MarkedApp>,
    stage: String,
    /// 실행한 설치 · 제거 프로그램의 프로세스 ID와 시작 시각. ID는 다시 쓰일 수 있어 함께 적는다.
    #[serde(default)]
    children: Vec<(u32, u64)>,
    /// 업데이트하느라 멈췄고 아직 되돌리지 못한 서비스
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    services: Vec<ProgramService>,
}

impl Marker {
    fn has_live_child(&self) -> bool {
        self.children.iter().any(|(pid, at)| sys::is_still_running(*pid, *at))
    }
}

fn read_marker(paths: &AppPaths) -> Option<Marker> {
    serde_json::from_slice(&fs::read(marker_path(paths)).ok()?).ok()
}

fn marker_path(paths: &AppPaths) -> PathBuf {
    paths.data_dir.join("running.json")
}

/// 한 번의 실행을 로그와 `running.json`에 남긴다.
pub struct Recorder {
    pub log: Log,
    pub run_id: String,
    kind: RunKind,
    started: Instant,
    path: PathBuf,
    marker: Mutex<Marker>,
    /// 지금 항목이 이름을 적지 않을 도구인지
    private: AtomicBool,
    exit_code: Mutex<Option<i32>>,
}

impl Recorder {
    pub fn start(paths: &AppPaths, kind: RunKind, items: usize, plan_id: Option<&str>) -> Self {
        let now = Utc::now();
        let run_id = format!("{}-{}", now.format("%Y%m%d%H%M%S%3f"), std::process::id());
        let log = Log::new(paths).for_run(&run_id);
        log.write(&Event::RunStarted { kind, items, plan_id, running_as_admin: sys::is_process_elevated() });
        let marker = Marker {
            run_id: run_id.clone(),
            kind,
            started_at: now.to_rfc3339(),
            app: None,
            stage: String::new(),
            children: Vec::new(),
            services: Vec::new(),
        };
        Self {
            log,
            run_id,
            kind,
            started: Instant::now(),
            path: marker_path(paths),
            marker: Mutex::new(marker),
            private: AtomicBool::new(false),
            exit_code: Mutex::new(None),
        }
    }

    fn marker(&self) -> MutexGuard<'_, Marker> {
        self.marker.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// 적지 못해도 실행은 계속한다. 도중에 꺼졌을 때 알려 주지 못할 뿐이다.
    /// 쓰는 도중에 꺼져도 이전 내용이나 새 내용 가운데 하나는 남도록, 다른 파일에 쓴 뒤 한 번에 바꾼다.
    fn save(&self, marker: &Marker) {
        let write = || -> std::io::Result<()> {
            if let Some(parent) = self.path.parent() {
                fs::create_dir_all(parent)?;
            }
            let written = self.path.with_extension("json.new");
            fs::write(&written, serde_json::to_vec(marker)?)?;
            fs::rename(&written, &self.path)
        };
        let _ = write();
    }

    pub fn item(&self, app: &AppEntry, method: &str, to_version: Option<&str>) {
        let private = is_private_tool(app);
        self.private.store(private, Ordering::Relaxed);
        self.log.write(&Event::ItemStarted {
            app_id: if private { PRIVATE } else { &app.id },
            app_name: if private { PRIVATE } else { &app.name },
            method,
            arp_id: app.registry_arp_id.as_deref().filter(|_| !private),
            from_version: app.installed_version_raw.as_deref(),
            to_version,
        });
        let mut marker = self.marker();
        marker.app = Some(MarkedApp {
            id: app.id.clone(),
            name: app.name.clone(),
            method: method.to_string(),
            from_version: app.installed_version_raw.clone(),
            to_version: to_version.map(Into::into),
            private,
        });
        (marker.stage, marker.children) = ("preflight".into(), Vec::new());
        self.save(&marker);
    }

    /// 아직 목록에 없는 프로그램을 설치한다. `id`는 계획의 ID이다.
    pub fn new_item(&self, id: &str, name: &str, method: &str, to_version: Option<&str>) {
        self.log.write(&Event::ItemStarted { app_id: id, app_name: name, method, arp_id: None, from_version: None, to_version });
        let mut marker = self.marker();
        marker.app = Some(MarkedApp {
            id: id.to_string(),
            name: name.to_string(),
            method: method.to_string(),
            from_version: None,
            to_version: to_version.map(Into::into),
            private: false,
        });
        (marker.stage, marker.children) = ("preflight".into(), Vec::new());
        self.save(&marker);
    }

    /// 로그에 적을 프로그램 ID
    pub fn id<'a>(&self, app_id: &'a str) -> &'a str {
        if self.private.load(Ordering::Relaxed) { PRIVATE } else { app_id }
    }

    pub fn stage(&self, app_id: &str, stage: &str) {
        let mut marker = self.marker();
        if marker.stage != stage {
            self.log.write(&Event::Stage { app_id: self.id(app_id), stage });
            marker.stage = stage.to_string();
            self.save(&marker);
        }
    }

    pub fn child(&self, pid: u32, started_at: Option<u64>) {
        let mut marker = self.marker();
        if let Some(started_at) = started_at
            && !marker.children.contains(&(pid, started_at))
        {
            marker.children.push((pid, started_at));
            self.save(&marker);
        }
    }

    /// 서비스를 멈추기 전에 적는다. 되돌리기 전에 꺼지면 다음에 시작할 때 다시 켜거나 알린다.
    pub fn services(&self, stopping: &[ProgramService]) {
        let mut marker = self.marker();
        marker.services = stopping.to_vec();
        self.save(&marker);
    }

    pub fn services_restored(&self, restored: &[ServiceOutcome]) {
        let mut marker = self.marker();
        marker.services.clear();
        self.save(&marker);
        if let Some(app) = &marker.app {
            self.log.write(&Event::Services { app_id: self.id(&app.id), services: restored });
        }
    }

    /// 삭제 명령의 결과. 마지막 종료 코드는 기록에도 남긴다.
    pub fn command(&self, app_id: &str, program: &str, args: &[String], exit_code: Option<i32>, started: Instant) {
        *self.exit_code.lock().unwrap_or_else(PoisonError::into_inner) = exit_code;
        self.log.write(&Event::Command {
            app_id: self.id(app_id),
            program,
            args,
            exit_code,
            elapsed_ms: started.elapsed().as_millis() as u64,
            installer_exit_code: None,
            winget_log: None,
        });
    }

    pub fn exit_code(&self) -> Option<i32> {
        *self.exit_code.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn finish(&self, counts: Option<OutcomeCounts>, not_run: usize) {
        let elapsed_ms = self.started.elapsed().as_millis() as u64;
        self.log.write(&Event::RunFinished { kind: self.kind, elapsed_ms, counts, not_run });
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        // 오류로 끝난 실행은 결과를 이미 알렸다. 패닉으로 끝난 것과 서비스를 되돌리지 못한 것만 다음에 시작할 때 확인한다.
        // 패닉이 난 뒤 다른 스레드가 이 값을 마지막으로 놓을 수 있어, 패닉인지만으로는 정할 수 없다.
        if !std::thread::panicking() && self.marker().services.is_empty() {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// 도중에 꺼진 실행에서 확인한 결과
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Interruption {
    pub kind: RunKind,
    pub run_id: String,
    pub app_id: String,
    pub app_name: String,
    /// 설치 · 제거 프로그램이 아직 실행 중이라 결과를 확인하지 않음. 다음에 시작할 때 다시 확인한다.
    pub still_running: bool,
    pub install_state: Option<InstallState>,
    /// 업데이트하느라 멈춘 뒤 다시 켜지 못한 서비스의 이름
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stopped_services: Vec<String>,
    pub message: String,
    pub message_i18n: Message,
}

/// 도중에 꺼진 실행이 있으면 상태를 확인해 기록에 남기고, 오래된 임시 폴더를 지운다.
/// 다른 창이나 CLI가 실행 중이면 아무것도 하지 않는다.
pub async fn recover(paths: &AppPaths) -> Option<Interruption> {
    settle(&RunLock::hold(paths).ok()?, paths).await
}

/// 잠금을 쥔 채로 확인과 기록, 목록 갱신까지 끝낸다.
pub(crate) async fn settle(lock: &RunLock, paths: &AppPaths) -> Option<Interruption> {
    let found = inspect(lock, paths, &UpdateRuntime::default()).await;
    if found.as_ref().is_none_or(|f| !f.still_running) {
        stored_backups::sweep(lock, paths);
    }
    let found = found?;
    if !found.still_running && found.install_state != Some(InstallState::Kept) {
        // 목록에는 바뀌기 전의 버전이 남아 있다. 읽지 못하면 다음 확인 때 바뀐다.
        let _ = crate::refresh::refresh_inventory(paths, std::slice::from_ref(&found.app_id)).await;
    }
    Some(found)
}

/// 목록은 갱신하지 않는다. 시험에서 가짜 winget과 제거 목록으로 확인할 때 쓴다.
pub async fn recover_with(paths: &AppPaths, runtime: &UpdateRuntime) -> Option<Interruption> {
    inspect(&RunLock::hold(paths).ok()?, paths, runtime).await
}

async fn inspect(_lock: &RunLock, paths: &AppPaths, runtime: &UpdateRuntime) -> Option<Interruption> {
    let path = marker_path(paths);
    if !path.is_file() && !staging::has_leftovers(paths) {
        return None;
    }
    staging::clean_leftovers(paths);
    let Some((marker, marked)) = read_marker(paths).and_then(|m| Some((m.clone(), m.app?))) else {
        // 항목을 시작하기 전에 꺼졌거나 쓰는 도중에 끊긴 파일이다.
        let _ = fs::remove_file(&path);
        return None;
    };
    let still_running = marker.has_live_child();
    let logged_id = if marked.private { PRIVATE } else { &marked.id };
    let log = Log::new(paths).for_run(&marker.run_id);
    log.write(&Event::Interrupted {
        kind: marker.kind,
        interrupted_run_id: &marker.run_id,
        app_id: logged_id,
        stage: &marker.stage,
        still_running,
    });
    let found = |install_state, stopped_services: Vec<String>, message_i18n: Message| Interruption {
        kind: marker.kind,
        run_id: marker.run_id.clone(),
        app_id: marked.id.clone(),
        app_name: marked.name.clone(),
        still_running,
        install_state,
        stopped_services,
        message: message_i18n.to_string(),
        message_i18n,
    };
    if still_running {
        return Some(found(None, Vec::new(), msg!(InterruptedStillRunning)));
    }

    // 다시 켜려면 관리자 권한이 필요하다. 켜지 못한 것은 이름을 알린다.
    let stopped_services: Vec<String> = runtime
        .services()
        .into_iter()
        .flat_map(|control| {
            marker.services.iter().filter(move |s| !services::revive(control, &s.name))
        })
        .map(|s| s.name.clone())
        .collect();

    let snapshot = InventoryStore::new(paths.inventory_path()).load().ok().flatten();
    let app = snapshot.as_ref().and_then(|s| s.apps.iter().find(|a| a.id == marked.id));
    // winget은 PatchCrab이 꺼져도 혼자 계속 받아 설치하므로, 받는 중에 꺼졌어도 설치 상태를 다시 읽는다.
    let winget_download = marked.method == "winget" && marker.stage == "download";
    let applied = winget_download || !matches!(marker.stage.as_str(), "preflight" | "close" | "stop_services" | "download" | "verify" | "backup" | "wait_prompt");
    let (state, basis, version) = match app {
        Some(app) if applied => probe(app, snapshot.as_ref().map_or(&[], |s| s.apps.as_slice()), &marked, runtime).await,
        _ if applied => (InstallState::Unknown, None, None),
        _ => (InstallState::Kept, None, marked.from_version.clone()),
    };
    let reached = matches!(
        (version.as_deref(), marked.to_version.as_deref()),
        (Some(now), Some(target))
            if version::reaches(now, target)
    );
    let (outcome, reason, next) = match marker.kind {
        _ if !applied => (HistoryOutcome::Failed, msg!(InterruptedBeforeApply), None),
        RunKind::Update if reached => (HistoryOutcome::Succeeded, msg!(InterruptedDone), None),
        RunKind::Update if state == InstallState::Removed => {
            (HistoryOutcome::Failed, msg!(InterruptedRemoved), Some(msg!(NextReinstallFromRelease)))
        }
        RunKind::Update => (HistoryOutcome::NeedsVerification, msg!(InterruptedUpdate), Some(msg!(NextCheckInterrupted))),
        RunKind::Uninstall if state == InstallState::Removed => {
            (HistoryOutcome::Uninstalled, msg!(InterruptedUninstalled), None)
        }
        RunKind::Uninstall => {
            (HistoryOutcome::NeedsVerification, msg!(InterruptedUninstall), Some(msg!(NextUninstallAgain)))
        }
        RunKind::Rollback => (HistoryOutcome::NeedsVerification, msg!(InterruptedRollback), Some(msg!(NextCheckInterrupted))),
        RunKind::Install => (HistoryOutcome::NeedsVerification, msg!(InterruptedInstall), Some(msg!(NextCheckInstalledYourself))),
    };
    let reinstall_command = app
        .filter(|_| marker.kind == RunKind::Update && state == InstallState::Removed && marked.method == "winget")
        .and_then(|a| Some(winget_reinstall_command(&a.winget.as_ref()?.package_id, a)));
    let next = if reinstall_command.is_some() { Some(msg!(NextReinstallCommand)) } else { next };
    // 파일을 바꾸는 도중에 꺼졌으면 그 실행에서 만든 백업으로 되돌릴 수 있다.
    let mut made = backup::list_active_backups_for_app(&paths.backups_dir(), &marked.id)
        .into_iter()
        .next()
        .filter(|b| marker.kind == RunKind::Update && applied && b.created_at >= marker.started_at);
    // 일부 파일만 바뀌었을 수 있다. 실행 파일의 버전만 보고 하나뿐인 백업을 지우지 않게, 보관하지 않는 설정이어도 남긴다.
    if let Some(backup) = made.as_mut().filter(|b| marker.stage == "apply" && b.delete_after.is_some()) {
        backup.delete_after = None;
        let _ = backup::save_backup_meta(backup);
    }
    let backup_id = made.filter(|_| load_config(paths).unwrap_or_default().keep_backups).map(|b| b.backup_id);
    log.write(&Event::ItemFinished(ItemFinished {
        app_id: logged_id,
        method: None,
        outcome,
        block_code: None,
        install_state: Some(state),
        state_basis: basis,
        exit_code: None,
        version_after: version.as_deref(),
        winget_log: None,
        reason: Some(&reason),
    }));
    let now = Utc::now();
    let (next_action, next_action_i18n) = sentence(next);
    // 기록에 남기지 못해도 화면에는 알린다. 표시 파일을 지우지 않으면 시작할 때마다 같은 알림이 나온다.
    let _ = HistoryStore::new(paths.history_path()).append(HistoryRecord {
        history_id: format!("hist-{}", now.timestamp_millis()),
        app_id: marked.id.clone(),
        app_name: marked.name.clone(),
        timestamp: now.to_rfc3339(),
        method: marked.method.clone(),
        from_version: marked.from_version.clone(),
        to_version: version.clone().filter(|_| reached).or(marked.to_version.clone()),
        artifact_name: None,
        sha256: None,
        outcome,
        message: reason.to_string(),
        message_i18n: Some(reason.clone()),
        next_action,
        next_action_i18n,
        can_rollback: backup_id.is_some(),
        backup_id,
        install_state: Some(state),
        state_basis: basis,
        exit_code: None,
        installer_exit_code: None,
        reinstall_command,
        run_id: Some(marker.run_id.clone()),
        version_after: version,
        target_version: marked.to_version.clone(),
        winget_log: None,
        separate_install: None,
        install_sign: None,
        failure: None,
    });
    let _ = fs::remove_file(&path);
    let message = match stopped_services.is_empty() {
        true => reason,
        false => msg!(InterruptedServicesStopped, reason = reason, services = stopped_services.join(", ")),
    };
    Some(found(Some(state), stopped_services, message))
}

async fn probe(
    app: &AppEntry,
    apps: &[AppEntry],
    marked: &MarkedApp,
    runtime: &UpdateRuntime,
) -> (InstallState, Option<StateBasis>, Option<String>) {
    let known: HashSet<String> =
        apps.iter().filter_map(|a| a.registry_arp_id.as_deref()).map(str::to_ascii_lowercase).collect();
    if app.package.is_some() {
        let read = crate::update::tool::read_installed(app).await;
        let version = match read {
            Err(_) => return (InstallState::Unknown, None, None),
            Ok(entry) => entry.and_then(|e| e.version),
        };
        let state = match &version {
            None => InstallState::Removed,
            Some(v) if Some(v) == marked.from_version.as_ref() => InstallState::Kept,
            Some(_) => InstallState::Changed,
        };
        return (state, Some(StateBasis::ToolList), version);
    }
    if let Some(package) = &app.system_package {
        let Ok(list) = crate::detect::system::read_installed(&runtime.system().tools, package.manager).await else {
            return (InstallState::Unknown, None, None);
        };
        let now = list.into_iter().find(|i| i.is(package));
        let state = match &now {
            None => InstallState::Removed,
            Some(i) if i.unfinished => InstallState::Unknown,
            Some(i) if i.version == marked.from_version && i.revision == package.revision => InstallState::Kept,
            Some(_) => InstallState::Changed,
        };
        return (state, Some(StateBasis::SystemPackageList), now.and_then(|i| i.version));
    }
    let found_before = app.winget.as_ref().and_then(|w| w.found_by_id);
    let (probe, basis) =
        install_state::probe(app, &known, found_before, || runtime.registry(), &runtime.winget_exe()).await;
    // 등록 정보에 버전이 없는 프로그램은 실행 파일의 버전을 쓴다.
    let version = probe.version().map(str::to_string).or_else(|| {
        let exe = app.executable_path.as_deref().map(std::path::Path::new)?;
        pe_version::read_pe_metadata(exe)?.best_version()
    });
    (probe.state(marked.from_version.as_deref()), Some(basis), version)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    /// 설치 프로세스를 지켜보는 스레드가 기록을 마지막으로 놓으면, 패닉이 난 실행의 표시까지 지워졌다.
    #[test]
    fn keeps_the_marker_while_a_service_is_stopped() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(dir.path().join("data"));
        let service = || ProgramService { name: "Sample".into(), display_name: "Sample".into(), process: "sample.exe".into() };
        for (restored, kept) in [(false, true), (true, false)] {
            let rec = Arc::new(Recorder::start(&paths, RunKind::Update, 1, None));
            let (watcher, service) = (rec.clone(), service());
            let run = std::thread::spawn(move || {
                rec.services(&[service]);
                if restored {
                    rec.services_restored(&[]);
                }
                panic!("시험용 패닉");
            });
            assert!(run.join().is_err());
            drop(watcher);
            assert_eq!(marker_path(&paths).exists(), kept);
        }
    }
}
