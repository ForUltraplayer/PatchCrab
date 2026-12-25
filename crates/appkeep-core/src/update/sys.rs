//! @file sys.rs
//! @brief Windows 실행 중 프로세스 점검 · 전체 화면 감지 · 관리자 권한 추정 · 종료 코드 판별

use crate::message::Message;
use crate::model::AppEntry;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// 실행한 프로세스가 끝났는지 확인하는 간격
const PROCESS_POLL: Duration = Duration::from_millis(200);

pub fn is_reboot_required_code(code: i32) -> bool {
    matches!(code, 3010 | 1641)
}

pub fn is_user_cancelled_code(code: i32) -> bool {
    matches!(code, 1602 | 1223)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WingetExitKind {
    Success,
    UserCancelled,
    RebootRequiredToFinish,
    RebootRequiredForInstall,
    InUse,
    InstallInProgress,
    AdminContextProhibited,
    InstallerTypeMismatch,
    Other(i32),
}

/// 공식 Microsoft winget-cli `returnCodes.md` 기준으로 종료 코드를 분류한다.
pub fn classify_winget_exit_code(code: i32) -> WingetExitKind {
    match code as u32 {
        0 => WingetExitKind::Success,
        // 0x800704C7은 `ERROR_CANCELLED`(1223)의 HRESULT로, winget이 연 프로그램의 권한 요청을 거절했을 때 나온다.
        0x8A15_010C | 0x8007_04C7 | 1223 | 1602 => WingetExitKind::UserCancelled,
        0x8A15_0109 | 0x8A15_010B | 3010 | 1641 => WingetExitKind::RebootRequiredToFinish,
        0x8A15_010A => WingetExitKind::RebootRequiredForInstall,
        0x8A15_0101 | 0x8A15_0103 | 0x8A15_0111 => WingetExitKind::InUse,
        0x8A15_0102 => WingetExitKind::InstallInProgress,
        0x8A15_007D | 0x8A15_0056 => WingetExitKind::AdminContextProhibited,
        0x8A15_008E => WingetExitKind::InstallerTypeMismatch,
        _ => WingetExitKind::Other(code),
    }
}

/// 현재 프로세스가 Windows 관리자 권한(상승된 토큰)으로 실행 중인지 확인한다.
#[cfg(windows)]
pub fn is_process_elevated() -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::Security::{
        GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    let mut token: HANDLE = std::ptr::null_mut();
    let opened = unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) };
    if opened == 0 || token.is_null() {
        return false;
    }
    let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
    let mut ret_len: u32 = 0;
    let ok = unsafe {
        GetTokenInformation(
            token,
            TokenElevation,
            (&mut elevation as *mut TOKEN_ELEVATION).cast(),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut ret_len,
        )
    };
    unsafe { CloseHandle(token) };
    ok != 0 && elevation.TokenIsElevated != 0
}

#[cfg(not(windows))]
pub fn is_process_elevated() -> bool {
    false
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShellExecOutcome {
    Exited(i32),
    UserCancelled,
    Failed(Message),
}

/// 현재 스레드의 STA COM 초기화. 값이 사라질 때 짝을 맞춰 해제한다.
#[cfg(windows)]
pub(crate) struct ComStaGuard(bool);

#[cfg(windows)]
impl ComStaGuard {
    /// 실패하면 `HRESULT`를 돌려준다. 다른 방식으로 이미 초기화된 스레드는 그대로 쓴다.
    pub(crate) fn new() -> Result<Self, i32> {
        use windows_sys::Win32::Foundation::{RPC_E_CHANGED_MODE, S_FALSE, S_OK};
        use windows_sys::Win32::System::Com::{
            COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx,
        };
        let mode = (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32;
        match unsafe { CoInitializeEx(std::ptr::null(), mode) } {
            S_OK | S_FALSE => Ok(Self(true)),
            RPC_E_CHANGED_MODE => Ok(Self(false)),
            hr => Err(hr),
        }
    }
}

#[cfg(windows)]
impl Drop for ComStaGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe { windows_sys::Win32::System::Com::CoUninitialize() };
        }
    }
}

/// 설치 파일을 `ShellExecuteExW`(`open`, `SEE_MASK_NOCLOSEPROCESS`)로 실행해 UAC 상승과 종료 코드를 지원한다.
pub fn run_installer_via_shell_execute(
    file_path: &Path,
    parameters: Option<&str>,
) -> ShellExecOutcome {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        run_installer_via_shell_execute_with_show(file_path, parameters, SW_SHOWNORMAL)
    }
    #[cfg(not(windows))]
    {
        let _ = (file_path, parameters);
        ShellExecOutcome::Failed(msg!(InstallerWindowsOnly))
    }
}

#[cfg(windows)]
pub fn run_installer_via_shell_execute_with_show(
    file_path: &Path,
    parameters: Option<&str>,
    n_show: i32,
) -> ShellExecOutcome {
    run_via_shell_execute(file_path, parameters, n_show, |_| true)
        .expect("기다리기를 멈추지 않음")
}

/// 실행 중에는 `keep_waiting`을 0.2초마다 프로세스 ID와 함께 부른다. 거짓을 돌려주면 프로세스는 두고 `None`을 돌려준다.
#[cfg(windows)]
fn run_via_shell_execute(
    file_path: &Path,
    parameters: Option<&str>,
    n_show: i32,
    mut keep_waiting: impl FnMut(u32) -> bool,
) -> Option<ShellExecOutcome> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{CloseHandle, ERROR_CANCELLED, GetLastError, WAIT_TIMEOUT};
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, GetProcessId, WaitForSingleObject,
    };
    use windows_sys::Win32::UI::Shell::{
        SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
        ShellExecuteExW,
    };

    // Microsoft 문서 권장에 따라 ShellExecuteExW 호출 스레드에서 STA COM을 초기화하고 짝을 맞춰 해제한다.
    let _com_guard = match ComStaGuard::new() {
        Ok(guard) => guard,
        Err(hr) => return Some(ShellExecOutcome::Failed(msg!(ComInitFailed, code = format!("{:08X}", hr as u32)))),
    };

    let verb: Vec<u16> = OsStr::new("open").encode_wide().chain([0]).collect();
    let file_w: Vec<u16> = file_path.as_os_str().encode_wide().chain([0]).collect();
    let params_w: Option<Vec<u16>> =
        parameters.map(|p| OsStr::new(p).encode_wide().chain([0]).collect());
    let dir_w: Option<Vec<u16>> = file_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(|p| p.as_os_str().encode_wide().chain([0]).collect());

    let mut sei = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC,
        lpVerb: verb.as_ptr(),
        lpFile: file_w.as_ptr(),
        lpParameters: params_w
            .as_ref()
            .map_or(std::ptr::null(), |v| v.as_ptr()),
        lpDirectory: dir_w.as_ref().map_or(std::ptr::null(), |v| v.as_ptr()),
        nShow: n_show,
        ..Default::default()
    };

    let ok = unsafe { ShellExecuteExW(&mut sei) };
    if ok == 0 {
        let err = unsafe { GetLastError() };
        if err == ERROR_CANCELLED {
            return Some(ShellExecOutcome::UserCancelled);
        }
        return Some(ShellExecOutcome::Failed(msg!(InstallerLaunchFailedCode, code = err)));
    }

    if sei.hProcess.is_null() {
        return Some(ShellExecOutcome::Failed(msg!(InstallerHandleMissing)));
    }

    let pid = unsafe { GetProcessId(sei.hProcess) };
    let wait_res = loop {
        if !keep_waiting(pid) {
            unsafe { CloseHandle(sei.hProcess) };
            return None;
        }
        let waited = unsafe { WaitForSingleObject(sei.hProcess, PROCESS_POLL.as_millis() as u32) };
        if waited != WAIT_TIMEOUT {
            break waited;
        }
    };
    let mut exit_code: u32 = 0;
    let got_code = unsafe { GetExitCodeProcess(sei.hProcess, &mut exit_code) };
    unsafe { CloseHandle(sei.hProcess) };

    if wait_res != 0 {
        return Some(ShellExecOutcome::Failed(msg!(InstallerWaitFailed, code = wait_res)));
    }
    if got_code == 0 {
        let err = unsafe { GetLastError() };
        return Some(ShellExecOutcome::Failed(msg!(InstallerExitCodeFailed, code = err)));
    }
    Some(ShellExecOutcome::Exited(exit_code as i32))
}

/// 제거 프로그램을 기다린 결과.
pub struct UninstallerRun {
    pub outcome: ShellExecOutcome,
    /// 제거 창이나 하위 프로세스가 아직 실행 중인데 기다리기를 멈춤. 실행 중인 프로세스는 끝내지 않는다.
    pub still_running: bool,
}

/// 제거 프로그램을 실행하고 끝날 때까지 기다린다.
///
/// 제거 프로그램은 대개 자신을 임시 폴더에 복사해 다시 실행하고 먼저 끝나므로, 그 프로세스가 실행한 하위 프로세스까지 기다린다.
/// 삭제가 끝난 뒤 설문 페이지를 여는 브라우저를 기다리지 않도록 `is_gone`이 참이면 바로 돌아온다.
/// 취소한 뒤에도 안내 브라우저나 오류 보고 프로그램이 남을 수 있어, 첫 프로세스가 끝난 다음에는 `child_limit`까지만 기다린다.
/// 첫 프로세스(제거 창)를 기다리는 시간에는 상한이 없고, `stop`이 참이 되면 언제든 멈춘다.
#[cfg(windows)]
pub fn run_uninstaller(
    file_path: &Path,
    parameters: Option<&str>,
    hidden: bool,
    child_limit: Duration,
    stop: &AtomicBool,
    is_gone: impl Fn() -> bool,
) -> UninstallerRun {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SW_HIDE, SW_SHOWNORMAL};
    let existing: HashSet<u32> = process_ids().into_iter().map(|(pid, _)| pid).collect();
    let mut family = ProcessFamily::default();
    let refresh = |family: &mut ProcessFamily| {
        let running: Vec<_> = process_ids().into_iter().filter(|(pid, _)| !existing.contains(pid)).collect();
        family.update(&running, process_started_at);
    };
    let show = if hidden { SW_HIDE } else { SW_SHOWNORMAL };
    let outcome = run_via_shell_execute(file_path, parameters, show, |root| {
        family.add_root(root, process_started_at(root));
        refresh(&mut family);
        !stop.load(Ordering::Relaxed)
    });
    let Some(outcome) = outcome else {
        return UninstallerRun {
            outcome: ShellExecOutcome::Exited(0),
            still_running: true,
        };
    };
    if !matches!(outcome, ShellExecOutcome::Exited(_)) {
        return UninstallerRun { outcome, still_running: false };
    }
    let deadline = Instant::now() + child_limit;
    loop {
        refresh(&mut family);
        if is_gone() || family.is_empty() {
            return UninstallerRun { outcome, still_running: false };
        }
        if stop.load(Ordering::Relaxed) || Instant::now() >= deadline {
            return UninstallerRun { outcome, still_running: true };
        }
        std::thread::sleep(PROCESS_POLL);
    }
}

#[cfg(not(windows))]
pub fn run_uninstaller(
    _file_path: &Path,
    _parameters: Option<&str>,
    _hidden: bool,
    _child_limit: Duration,
    _stop: &AtomicBool,
    _is_gone: impl Fn() -> bool,
) -> UninstallerRun {
    UninstallerRun {
        outcome: ShellExecOutcome::Failed(msg!(InstallerWindowsOnly)),
        still_running: false,
    }
}

/// 제거 프로그램이 실행한 프로세스 가운데 살아 있는 것. 값은 시작 시각이다.
/// 끝난 프로세스의 ID는 다른 프로그램이 다시 쓸 수 있으므로 시작 시각까지 같아야 같은 프로세스로 본다.
#[cfg(windows)]
#[derive(Default)]
struct ProcessFamily(HashMap<u32, Option<u64>>);

#[cfg(windows)]
impl ProcessFamily {
    fn add_root(&mut self, pid: u32, started_at: Option<u64>) {
        self.0.entry(pid).or_insert(started_at);
    }

    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// 방금 끝난 부모가 실행한 프로세스를 놓치지 않도록, 하위 프로세스를 더한 뒤에 끝난 프로세스를 뺀다.
    fn update(&mut self, running: &[(u32, u32)], started_at: impl Fn(u32) -> Option<u64>) {
        let alive: HashSet<u32> = running.iter().map(|(pid, _)| *pid).collect();
        // ID를 다른 프로그램이 다시 썼으면 그 프로그램의 하위 프로세스를 넣지 않도록 먼저 뺀다.
        self.0
            .retain(|pid, started| !alive.contains(pid) || started.is_none() || started_at(*pid) == *started);
        loop {
            let children: Vec<_> = running
                .iter()
                .filter(|(pid, _)| !self.0.contains_key(pid))
                .filter_map(|(pid, parent)| Some((*pid, *self.0.get(parent)?)))
                .map(|(pid, parent_started)| (pid, parent_started, started_at(pid)))
                // 부모보다 먼저 시작했으면 부모 ID가 다시 쓰인 것이다.
                .filter(|(_, parent, child)| parent.zip(*child).is_none_or(|(p, c)| p <= c))
                .collect();
            if children.is_empty() {
                break;
            }
            self.0.extend(children.into_iter().map(|(pid, _, started)| (pid, started)));
        }
        self.0.retain(|pid, _| alive.contains(pid));
    }
}

/// 프로세스를 시작한 시각(100나노초 단위). 권한이 없으면 `None`이다.
#[cfg(windows)]
fn process_started_at(pid: u32) -> Option<u64> {
    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME};
    use windows_sys::Win32::System::Threading::{
        GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return None;
        }
        let mut times = [FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 }; 4];
        let [created, exited, kernel, user] = &mut times;
        let ok = GetProcessTimes(handle, created, exited, kernel, user);
        CloseHandle(handle);
        (ok != 0).then(|| u64::from(times[0].dwHighDateTime) << 32 | u64::from(times[0].dwLowDateTime))
    }
}

pub fn requires_admin_for_app(app: &AppEntry) -> bool {
    if let Some(arp) = app.registry_arp_id.as_deref() {
        let lower = arp.to_ascii_lowercase();
        if lower.starts_with(r"arp\machine\") {
            return true;
        }
    }
    for raw in [app.install_location.as_deref(), app.executable_path.as_deref()]
        .into_iter()
        .flatten()
    {
        let lower = raw.replace('/', "\\").to_ascii_lowercase();
        if lower.starts_with(r"c:\program files\")
            || lower.starts_with(r"c:\program files (x86)\")
            || lower.starts_with(r"c:\programdata\")
            || lower.starts_with(r"c:\windows\")
        {
            return true;
        }
    }
    false
}

/// 대상 프로그램의 설치 폴더 또는 실행 파일 경로와 일치하는 실행 중 프로세스를 반환한다(종료하지 않음).
#[cfg(windows)]
pub fn find_running_processes_for_app(
    install_location: Option<&str>,
    executable_path: Option<&str>,
) -> Vec<String> {
    let target_dir = install_location
        .map(normalize_win_path)
        .filter(|s| !s.is_empty());
    let target_exe = executable_path
        .map(normalize_win_path)
        .filter(|s| !s.is_empty());
    if target_dir.is_none() && target_exe.is_none() {
        return Vec::new();
    }
    matching_process_names(|process| {
        let norm = normalize_win_path(&process.image_path);
        target_exe.as_deref().is_some_and(|e| norm == e)
            || target_dir.as_deref().is_some_and(|d| norm.starts_with(&format!("{d}\\")))
    })
}

/// 설치 폴더 안의 스크립트를 실행 중인 `node.exe` 등을 찾는다. 실행 파일이 폴더 밖에 있어 명령줄로 확인한다.
#[cfg(windows)]
pub fn find_script_processes_in(dir: &str) -> Vec<String> {
    let dir = format!("{}\\", normalize_win_path(dir));
    matching_process_names(|process| {
        let name = file_name_of(&process.image_path).to_ascii_lowercase();
        matches!(name.as_str(), "node.exe" | "bun.exe" | "deno.exe")
            && process_command_line(process.pid)
                .is_some_and(|line| line.replace('/', "\\").to_ascii_lowercase().contains(&dir))
    })
}

#[cfg(not(windows))]
pub fn find_script_processes_in(_dir: &str) -> Vec<String> {
    Vec::new()
}

#[cfg(windows)]
struct ProcessImage {
    pid: u32,
    image_path: String,
}

#[cfg(windows)]
fn file_name_of(image_path: &str) -> &str {
    Path::new(image_path).file_name().and_then(|n| n.to_str()).unwrap_or(image_path)
}

/// 같은 실행 파일은 한 번만 적는다.
#[cfg(windows)]
fn matching_process_names(matches: impl Fn(&ProcessImage) -> bool) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut names: Vec<String> = running_images()
        .iter()
        .filter(|p| matches(p) && seen.insert(normalize_win_path(&p.image_path)))
        .map(|p| file_name_of(&p.image_path).to_string())
        .collect();
    names.sort();
    names
}

/// (프로세스 ID, 부모 프로세스 ID) 목록.
#[cfg(windows)]
fn process_ids() -> Vec<(u32, u32)> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    let mut ids = Vec::new();
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return ids;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(snapshot, &mut entry) != 0;
        while more {
            ids.push((entry.th32ProcessID, entry.th32ParentProcessID));
            more = Process32NextW(snapshot, &mut entry) != 0;
        }
        CloseHandle(snapshot);
    }
    ids
}

#[cfg(windows)]
fn running_images() -> Vec<ProcessImage> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    };
    process_ids()
        .into_iter()
        .filter(|(pid, _)| *pid > 4)
        .filter_map(|(pid, _)| unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle.is_null() {
                return None;
            }
            let mut buf = vec![0u16; 1024];
            let mut size = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut size);
            CloseHandle(handle);
            (ok != 0).then(|| ProcessImage {
                pid,
                image_path: String::from_utf16_lossy(&buf[..size as usize]),
            })
        })
        .collect()
}

/// 다른 프로세스의 명령줄. 권한이 없으면 `None`이다.
#[cfg(windows)]
fn process_command_line(pid: u32) -> Option<String> {
    use windows_sys::Wdk::System::Threading::{NtQueryInformationProcess, ProcessCommandLineInformation};
    use windows_sys::Win32::Foundation::{CloseHandle, UNICODE_STRING};
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return None;
        }
        // 명령줄은 최대 32,767자이다. `UNICODE_STRING` 뒤에 글자가 이어진다.
        let mut buf = vec![0u64; (32_768 * 2 + 64) / 8];
        let mut len = 0u32;
        let status = NtQueryInformationProcess(
            handle,
            ProcessCommandLineInformation,
            buf.as_mut_ptr().cast(),
            (buf.len() * 8) as u32,
            &mut len,
        );
        CloseHandle(handle);
        if status != 0 {
            return None;
        }
        let text = &*buf.as_ptr().cast::<UNICODE_STRING>();
        (!text.Buffer.is_null()).then(|| {
            String::from_utf16_lossy(std::slice::from_raw_parts(text.Buffer, text.Length as usize / 2))
        })
    }
}

#[cfg(not(windows))]
pub fn find_running_processes_for_app(
    _install_location: Option<&str>,
    _executable_path: Option<&str>,
) -> Vec<String> {
    Vec::new()
}

/// 전체 화면 게임/발표 모드가 실행 중인지 확인한다.
#[cfg(windows)]
pub fn is_fullscreen_app_active() -> bool {
    use windows_sys::Win32::UI::Shell::{
        QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN,
        SHQueryUserNotificationState,
    };
    let mut state = 0i32;
    let hr = unsafe { SHQueryUserNotificationState(&mut state) };
    if hr != 0 {
        return false;
    }
    matches!(
        state,
        QUNS_BUSY | QUNS_RUNNING_D3D_FULL_SCREEN | QUNS_PRESENTATION_MODE
    )
}

#[cfg(not(windows))]
pub fn is_fullscreen_app_active() -> bool {
    false
}

pub fn resolve_winget_exe() -> String {
    #[cfg(windows)]
    {
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            let candidate = std::path::PathBuf::from(local)
                .join("Microsoft")
                .join("WindowsApps")
                .join("winget.exe");
            if candidate.exists() {
                return candidate.to_string_lossy().to_string();
            }
        }
        "winget.exe".to_string()
    }
    #[cfg(not(windows))]
    {
        "winget".to_string()
    }
}

fn normalize_win_path(raw: &str) -> String {
    raw.trim()
        .trim_matches('"')
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_official_winget_return_codes() {
        assert_eq!(classify_winget_exit_code(0), WingetExitKind::Success);
        assert_eq!(
            classify_winget_exit_code(0x8A15_010Cu32 as i32),
            WingetExitKind::UserCancelled
        );
        assert_eq!(
            classify_winget_exit_code(0x8A15_0109u32 as i32),
            WingetExitKind::RebootRequiredToFinish
        );
        assert_eq!(
            classify_winget_exit_code(0x8A15_010Bu32 as i32),
            WingetExitKind::RebootRequiredToFinish
        );
        assert_eq!(
            classify_winget_exit_code(0x8A15_010Au32 as i32),
            WingetExitKind::RebootRequiredForInstall
        );
        assert_eq!(
            classify_winget_exit_code(0x8A15_0101u32 as i32),
            WingetExitKind::InUse
        );
        assert_eq!(
            classify_winget_exit_code(0x8A15_0103u32 as i32),
            WingetExitKind::InUse
        );
        assert_eq!(
            classify_winget_exit_code(0x8A15_0111u32 as i32),
            WingetExitKind::InUse
        );
        assert_eq!(
            classify_winget_exit_code(0x8A15_0102u32 as i32),
            WingetExitKind::InstallInProgress
        );
        assert_eq!(
            classify_winget_exit_code(0x8A15_007Du32 as i32),
            WingetExitKind::AdminContextProhibited
        );
        assert_eq!(
            classify_winget_exit_code(0x8A15_0056u32 as i32),
            WingetExitKind::AdminContextProhibited
        );
        assert_eq!(
            classify_winget_exit_code(0x8A15_008Eu32 as i32),
            WingetExitKind::InstallerTypeMismatch
        );
        assert_eq!(
            classify_winget_exit_code(42),
            WingetExitKind::Other(42)
        );
        let _ = is_process_elevated();
    }

    #[cfg(windows)]
    #[test]
    fn shell_execute_reads_exit_codes_without_showing_window() {
        use windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE;
        let cmd_exe = Path::new(r"C:\Windows\System32\cmd.exe");
        assert_eq!(
            run_installer_via_shell_execute_with_show(cmd_exe, Some("/c exit 0"), SW_HIDE),
            ShellExecOutcome::Exited(0)
        );
        assert_eq!(
            run_installer_via_shell_execute_with_show(cmd_exe, Some("/c exit 3010"), SW_HIDE),
            ShellExecOutcome::Exited(3010)
        );
        assert_eq!(
            run_installer_via_shell_execute_with_show(cmd_exe, Some("/c exit 1223"), SW_HIDE),
            ShellExecOutcome::Exited(1223)
        );
        assert_eq!(
            run_installer_via_shell_execute_with_show(cmd_exe, Some("/c exit 7"), SW_HIDE),
            ShellExecOutcome::Exited(7)
        );
        let missing = Path::new(r"C:\Windows\System32\definitely_missing_appkeep_test.exe");
        assert!(matches!(
            run_installer_via_shell_execute_with_show(missing, None, SW_HIDE),
            ShellExecOutcome::Failed(_)
        ));

        // 새 작업 스레드에서 STA COM 초기화·해제 짝을 맞춰 연속 호출해도 정상 동작해야 함
        let handle = std::thread::spawn(|| {
            let r1 = run_installer_via_shell_execute_with_show(
                Path::new(r"C:\Windows\System32\cmd.exe"),
                Some("/c exit 0"),
                SW_HIDE,
            );
            let r2 = run_installer_via_shell_execute_with_show(
                Path::new(r"C:\Windows\System32\cmd.exe"),
                Some("/c exit 9"),
                SW_HIDE,
            );
            (r1, r2)
        });
        assert_eq!(
            handle.join().unwrap(),
            (ShellExecOutcome::Exited(0), ShellExecOutcome::Exited(9))
        );
    }

    #[cfg(windows)]
    #[test]
    fn process_family_drops_finished_and_reused_ids() {
        // (ID, 시작 시각). 10이 11을, 11이 12를 실행했다.
        let started = |times: &'static [(u32, u64)]| {
            move |pid: u32| times.iter().find(|(id, _)| *id == pid).map(|(_, at)| *at)
        };
        let mut family = ProcessFamily::default();
        family.add_root(10, Some(100));
        family.update(&[(10, 1), (11, 10), (12, 11), (50, 1)], started(&[(10, 100), (11, 110), (12, 120), (50, 90)]));
        assert_eq!(family.0.len(), 3);
        // 10과 11이 끝나고 11의 ID를 관계없는 프로그램이 다시 썼다. 그 하위 프로세스도 넣지 않는다.
        let times = started(&[(11, 500), (12, 120), (60, 510)]);
        family.update(&[(11, 1), (12, 11), (60, 11)], &times);
        assert_eq!(family.0.keys().copied().collect::<Vec<_>>(), [12]);
        family.update(&[(11, 1), (60, 11)], &times);
        assert!(family.is_empty());
        // 방금 끝난 부모가 실행한 프로세스는 놓치지 않는다.
        let mut handoff = ProcessFamily::default();
        handoff.add_root(20, Some(100));
        handoff.update(&[(21, 20)], started(&[(21, 130)]));
        assert_eq!(handoff.0.len(), 1);
    }
}
