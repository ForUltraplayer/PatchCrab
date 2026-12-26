//! @file close.rs
//! @brief 실행 중인 프로그램에 닫기 요청 · 대답 대기 · 사용자가 확인한 강제 종료
//!
//! Windows에서는 창에 `WM_CLOSE`를, Linux에서는 프로세스에 `SIGTERM`을 한 번만 보내고 기다린다. 닫히지 않아도 강제 종료로 넘어가지 않는다.
//! Windows의 창이 없는 트레이 프로그램에는 요청할 표준 방법이 없어 보내지 않고, 트레이에서 끝내도록 안내한다.

use crate::diagnostics::log::{Event, Log};
use crate::detect::pe_version::is_helper_exe;
use crate::detect::program;
use crate::message::Message;
use crate::state::{AppPaths, InventoryStore};
use crate::update::sys;
use crate::update::running::{CloseBlock, RunningCheck, RunningProcess, RunningScope};
use crate::update::services;
use crate::{AppKeepError, Result, load_config};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const POLL: Duration = Duration::from_millis(200);
/// 닫기를 요청한 뒤 기다리는 시간. 저장 확인처럼 사용자의 대답을 기다리는 동안은 세지 않는다.
pub const CLOSE_LIMIT: Duration = Duration::from_secs(15);
/// 창이 모두 없어진 뒤에도 프로세스가 이만큼 더 남아 있으면 트레이나 백그라운드로 옮겨 간 것으로 본다.
const TRAY_GRACE: Duration = Duration::from_secs(3);
/// 명령줄에서 닫기를 요청한 뒤 기다리는 시간. 창을 보며 다시 누를 수 없으므로 더 길게 둔다.
const CLI_CLOSE_LIMIT: Duration = Duration::from_secs(30);
/// 명령줄에서 대답을 기다리는 시간까지 합친 상한. 지켜보는 사람이 없는 실행이 끝나지 않는 것을 막는다.
pub(crate) const CLI_TOTAL_LIMIT: Duration = Duration::from_secs(5 * 60);
const FORCE_LIMIT_MS: u32 = 5000;

/// 아직 닫히지 않은 프로그램의 상태.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClosePhase {
    Waiting,
    /// 저장 확인 창 등이 열려 있어 사용자의 대답을 기다림
    WaitingAnswer,
    NotResponding,
    /// 창이 없음(트레이 · 백그라운드)
    NoWindow,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloseProgress {
    pub app_id: String,
    pub app_name: String,
    pub phase: ClosePhase,
    pub processes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloseOutcome {
    pub app_id: String,
    pub app_name: String,
    pub closed: bool,
    /// 닫지 않은 이유. 있으면 아무 요청도 보내지 않았다.
    pub close_block: Option<CloseBlock>,
    /// 닫히지 않았을 때의 마지막 상태
    pub phase: Option<ClosePhase>,
    pub remaining: Vec<RunningProcess>,
    /// 닫기 전에 창이 있던 실행 파일. "다시 열기"에 쓴다.
    pub reopen_path: Option<String>,
}

impl CloseOutcome {
    /// 로그에는 프로세스의 이름만 적는다.
    pub fn log_event(&self, forced: bool) -> Event<'_> {
        Event::Close {
            app_id: &self.app_id,
            forced,
            closed: self.closed,
            close_block: self.close_block,
            remaining: self.remaining.iter().map(|p| p.name.as_str()).collect(),
        }
    }
}

/// 프로그램 하나에 닫기를 요청하고 닫힐 때까지 기다린다. `stop`이 참이 되면 기다리기만 멈춘다.
/// `for_update`이면 업데이트할 때 따로 멈추는 서비스는 그대로 두고 나머지만 닫는다.
pub fn close_app(
    paths: &AppPaths,
    app_id: &str,
    for_update: bool,
    limit: Duration,
    stop: &dyn Fn() -> bool,
    on_progress: &dyn Fn(CloseProgress),
) -> Result<CloseOutcome> {
    logged(paths, false, with_scope(paths, app_id, for_update, |scope| request_close(scope, limit, stop, on_progress)))
}

/// 명령줄의 삭제용. 닫히지 않으면 `force`일 때만 강제로 끝낸다. 멈추라고 했거나 전체 상한이 지났으면 강제로 끝내지 않는다.
pub fn close_app_or_force(
    paths: &AppPaths,
    app_id: &str,
    force: bool,
    stop: &dyn Fn() -> bool,
    on_progress: &dyn Fn(CloseProgress),
) -> Result<CloseOutcome> {
    logged(paths, force, with_scope(paths, app_id, false, |scope| request_or_force(scope, force, CLI_TOTAL_LIMIT, stop, on_progress)))
}

pub(crate) fn request_or_force(
    scope: &RunningScope<'_>,
    force: bool,
    total: Duration,
    stop: &dyn Fn() -> bool,
    on_progress: &dyn Fn(CloseProgress),
) -> CloseOutcome {
    let started = Instant::now();
    let give_up = || stop() || started.elapsed() >= total;
    let outcome = request_close(scope, CLI_CLOSE_LIMIT, &give_up, on_progress);
    // 대답을 기다리다 상한이 지났으면 저장하지 않은 내용이 있다는 뜻이므로 강제로 끝내지 않는다.
    if outcome.closed || outcome.close_block.is_some() || !force || give_up() {
        return outcome;
    }
    force_close(scope, &outcome.remaining)
}

/// 사용자가 확인한 프로세스만 강제로 끝낸다. 그사이 바뀐 프로세스는 건드리지 않는다.
pub fn force_close_app(
    paths: &AppPaths,
    app_id: &str,
    for_update: bool,
    confirmed: &[RunningProcess],
) -> Result<CloseOutcome> {
    logged(paths, true, with_scope(paths, app_id, for_update, |scope| force_close(scope, confirmed)))
}

fn logged(paths: &AppPaths, forced: bool, outcome: Result<CloseOutcome>) -> Result<CloseOutcome> {
    if let Ok(outcome) = &outcome {
        Log::new(paths).write(&outcome.log_event(forced));
    }
    outcome
}

/// 닫았던 프로그램을 연다. 업데이트로 실행 파일의 위치가 바뀌었으면 다시 읽은 목록의 위치를 쓴다.
/// Windows에서는 `explorer.exe`로 열어 AppKeep이 관리자 권한이어도 프로그램은 일반 권한으로 실행되게 한다.
/// Linux에는 그런 방법이 없어, AppKeep을 관리자 권한으로 실행했으면 열지 않는다.
pub fn reopen_program(paths: &AppPaths, app_id: &str, saved: &Path) -> Result<()> {
    let runnable = |path: &Path| program::is_program_file(path) && (cfg!(windows) || !sys::is_process_elevated());
    let moved = || {
        let apps = InventoryStore::new(paths.inventory_path()).load().ok()??.apps;
        let path = PathBuf::from(apps.into_iter().find(|a| a.id == app_id)?.executable_path?);
        (!is_helper_exe(&path)).then_some(path)
    };
    let program = Some(saved.to_path_buf())
        .filter(|p| runnable(p))
        .or_else(|| moved().filter(|p| runnable(p)))
        .ok_or_else(|| AppKeepError::InvalidInput(msg!(ReopenFailed)))?;
    #[cfg(windows)]
    {
        let explorer = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_default().join("explorer.exe");
        let mut command = std::process::Command::new(explorer);
        // 경로에 쉼표가 있으면 나누어 읽으므로 항상 따옴표로 묶는다.
        std::os::windows::process::CommandExt::raw_arg(&mut command, format!("\"{}\"", program.display()));
        command.spawn()?;
    }
    #[cfg(not(windows))]
    {
        use std::process::Stdio;
        let mut command = std::process::Command::new(&program);
        command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        super::sys::outside_app_image(&mut command);
        // AppKeep을 닫아도 함께 끝나지 않게 한다.
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        let mut child = command.spawn()?;
        std::thread::spawn(move || child.wait());
    }
    Ok(())
}

fn with_scope<T>(
    paths: &AppPaths,
    app_id: &str,
    for_update: bool,
    run: impl FnOnce(&RunningScope<'_>) -> T,
) -> Result<T> {
    let snapshot = InventoryStore::new(paths.inventory_path())
        .load()?
        .ok_or_else(|| AppKeepError::InvalidInput(msg!(ScanRequired)))?;
    let app = snapshot
        .apps
        .iter()
        .find(|a| a.id == app_id)
        .ok_or_else(|| AppKeepError::NotFound(Message::external(app_id)))?;
    let services = services::system().filter(|_| for_update);
    Ok(run(&RunningScope { app, apps: &snapshot.apps, config: &load_config(paths)?, services }))
}

fn outcome(scope: &RunningScope<'_>, check: RunningCheck) -> CloseOutcome {
    CloseOutcome {
        app_id: scope.app.id.clone(),
        app_name: scope.app.name.clone(),
        closed: check.processes.is_empty(),
        close_block: check.close_block(),
        phase: None,
        remaining: check.processes,
        reopen_path: None,
    }
}

pub fn request_close(
    scope: &RunningScope<'_>,
    limit: Duration,
    stop: &dyn Fn() -> bool,
    on_progress: &dyn Fn(CloseProgress),
) -> CloseOutcome {
    let first = scope.check();
    if first.processes.is_empty() || first.close_block().is_some() {
        return outcome(scope, first);
    }
    let before = windows::visible(&first.processes);
    if before.is_empty() {
        return CloseOutcome { phase: Some(ClosePhase::NoWindow), ..outcome(scope, first) };
    }
    let reopen_path = first
        .processes
        .iter()
        .find(|p| before.iter().any(|w| w.pid == p.pid) && can_reopen(p))
        .map(|p| p.path.clone());
    before.iter().for_each(windows::request_close);

    let mut waited = Duration::ZERO;
    let mut last = Instant::now();
    let mut windowless = Duration::ZERO;
    loop {
        std::thread::sleep(POLL);
        let now = scope.check();
        if now.processes.is_empty() {
            return CloseOutcome { reopen_path, ..outcome(scope, now) };
        }
        let phase = windows::phase(&now.processes, &before);
        on_progress(CloseProgress {
            app_id: scope.app.id.clone(),
            app_name: scope.app.name.clone(),
            phase,
            processes: now.names(),
        });
        let elapsed = last.elapsed();
        last = Instant::now();
        if phase != ClosePhase::WaitingAnswer {
            waited += elapsed;
        }
        windowless = if phase == ClosePhase::NoWindow { windowless + elapsed } else { Duration::ZERO };
        if waited >= limit || windowless >= TRAY_GRACE || stop() {
            return CloseOutcome { phase: Some(phase), reopen_path, ..outcome(scope, now) };
        }
    }
}

/// 창이 있는 프로그램만 다시 열 수 있다. Windows에서는 이미 창으로 가려냈다.
fn can_reopen(process: &RunningProcess) -> bool {
    #[cfg(windows)]
    let shown = process.pid != 0;
    #[cfg(not(windows))]
    let shown = sys::has_window_environment(process.pid);
    shown
}

pub fn force_close(scope: &RunningScope<'_>, confirmed: &[RunningProcess]) -> CloseOutcome {
    let first = scope.check();
    if first.close_block().is_some() {
        return outcome(scope, first);
    }
    let reopen_path = first
        .processes
        .iter()
        .find(|p| windows::visible(std::slice::from_ref(p)).iter().any(|w| w.pid == p.pid) && can_reopen(p))
        .map(|p| p.path.clone());
    first
        .processes
        .iter()
        .filter(|p| confirmed.iter().any(|c| c.is_same(p)))
        .for_each(windows::terminate);
    let now = scope.check();
    let phase = (!now.processes.is_empty()).then_some(ClosePhase::Waiting);
    CloseOutcome { phase, reopen_path, ..outcome(scope, now) }
}

#[cfg(windows)]
mod windows {
    use super::{ClosePhase, FORCE_LIMIT_MS, RunningProcess};
    use crate::state::normalize_exe_path_key;
    use crate::update::sys;
    use windows_sys::Win32::Foundation::{CloseHandle, HWND, LPARAM};
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, TerminateProcess,
        WaitForSingleObject,
    };
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GW_OWNER, GWL_EXSTYLE, GetWindow, GetWindowLongW, GetWindowThreadProcessId, IsHungAppWindow,
        IsWindowVisible, PostMessageW, WM_CLOSE, WS_EX_NOACTIVATE, WS_EX_TRANSPARENT,
    };

    pub struct Window {
        pub pid: u32,
        handle: HWND,
        owned: bool,
    }

    /// 입력을 받지 않는 창의 확장 스타일. 한국어 입력 표시나 화면 위에 겹쳐 그리는 도구의 창이며, 저장 여부를 묻는 창일 수 없다.
    const PASSIVE_STYLES: u32 = WS_EX_NOACTIVATE | WS_EX_TRANSPARENT;

    /// 보이는 최상위 창. 다른 창에 딸린 창(대화 상자 등)은 `owned`로 구분한다.
    pub fn visible(processes: &[RunningProcess]) -> Vec<Window> {
        unsafe extern "system" fn collect(handle: HWND, found: LPARAM) -> i32 {
            let found = unsafe { &mut *(found as *mut Vec<Window>) };
            unsafe {
                let passive = GetWindowLongW(handle, GWL_EXSTYLE) as u32 & PASSIVE_STYLES != 0;
                if IsWindowVisible(handle) != 0 && !passive {
                    let mut pid = 0u32;
                    GetWindowThreadProcessId(handle, &mut pid);
                    found.push(Window { pid, handle, owned: !GetWindow(handle, GW_OWNER).is_null() });
                }
            }
            1
        }
        let mut found: Vec<Window> = Vec::new();
        unsafe { EnumWindows(Some(collect), &mut found as *mut Vec<Window> as LPARAM) };
        found.retain(|w| processes.iter().any(|p| p.pid == w.pid));
        found
    }

    /// 이미 저장 여부를 묻는 창이 떠 있으면 원래 창은 쓸 수 없는 상태이므로 다시 보내지 않는다.
    pub fn request_close(window: &Window) {
        if !window.owned && unsafe { IsWindowEnabled(window.handle) } != 0 {
            unsafe { PostMessageW(window.handle, WM_CLOSE, 0, 0) };
        }
    }

    /// 요청한 뒤 새 창이 뜨거나 원래 창을 쓸 수 없게 되면 사용자에게 묻는 중인 것으로 본다.
    pub fn phase(processes: &[RunningProcess], before: &[Window]) -> ClosePhase {
        let now = visible(processes);
        if now.is_empty() {
            return ClosePhase::NoWindow;
        }
        if now.iter().any(|w| unsafe { IsHungAppWindow(w.handle) } != 0) {
            return ClosePhase::NotResponding;
        }
        let asks = |w: &Window| {
            let known = before.iter().any(|b| b.handle == w.handle);
            !known || (!w.owned && unsafe { IsWindowEnabled(w.handle) } == 0)
        };
        if now.iter().any(asks) { ClosePhase::WaitingAnswer } else { ClosePhase::Waiting }
    }

    /// 연 핸들로 시작 시각과 경로를 다시 대조한 뒤 그 핸들로 끝낸다. 그사이 ID가 다시 쓰여도 다른 프로그램을 끝내지 않는다.
    pub fn terminate(process: &RunningProcess) {
        unsafe {
            let access = PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE;
            let handle = OpenProcess(access, 0, process.pid);
            if handle.is_null() {
                return;
            }
            let same = sys::started_at_of(handle).map(|at| at.to_string()) == process.started_at
                && process.started_at.is_some()
                && sys::image_path_of(handle)
                    .is_some_and(|p| normalize_exe_path_key(&p) == normalize_exe_path_key(&process.path));
            if same && TerminateProcess(handle, 1) != 0 {
                WaitForSingleObject(handle, FORCE_LIMIT_MS);
            }
            CloseHandle(handle);
        }
    }
}

#[cfg(not(windows))]
#[path = "close/linux.rs"]
mod windows;

#[cfg(all(test, windows))]
mod tests;
