//! @file sys.rs
//! @brief 실행 중 프로세스 점검 · 전체 화면 감지 · 관리자 권한 추정 · 종료 코드 판별

use crate::detect::pe_version::is_helper_exe;
#[cfg(windows)]
use crate::detect::scope::KnownFolders;
use crate::message::Message;
use crate::model::AppEntry;
#[cfg(windows)]
use crate::model::InstallScope;
use crate::paths::{HOST, folder_key, key};
use crate::update::running::RunningProcess;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::AtomicBool;
#[cfg(windows)]
use std::sync::atomic::Ordering;
use std::time::Duration;
#[cfg(windows)]
use std::time::Instant;

#[cfg(not(windows))]
mod linux;
#[cfg(not(windows))]
pub use linux::{can_terminate, has_window_environment, is_installed_file, is_other_account, is_own_process, is_process_elevated, outside_app_image, service_process_ids, without_terminal, SignalTarget};

/// Windows의 배포 형식은 환경 변수를 바꾸지 않는다.
#[cfg(windows)]
pub fn outside_app_image(_command: &mut std::process::Command) {}

#[cfg(windows)]
pub fn without_terminal(_command: &mut std::process::Command) {}

#[cfg(not(windows))]
use linux::{process_command_line, runs_script_in};
#[cfg(not(windows))]
pub(crate) use linux::{process_ids, process_image_path, process_started_at};

/// 실행한 프로세스가 끝났는지 확인하는 간격
#[cfg(windows)]
const PROCESS_POLL: Duration = Duration::from_millis(200);

pub fn is_reboot_required_code(code: i32) -> bool {
    matches!(code, 3010 | 1641)
}

pub fn is_user_cancelled_code(code: i32) -> bool {
    matches!(code, 1602 | 1223)
}

/// Windows가 권한 요청이나 실행 확인을 거절당했을 때의 오류 번호(`ERROR_CANCELLED`)
pub const ELEVATION_DECLINED: i32 = 1223;

/// 설치 파일이 관리자 권한이 없어 끝낸 코드. 740은 Windows, 1730과 1925는 Windows Installer가 정한 값이다.
/// 5는 "접근 거부"지만 Inno Setup에서는 설치를 취소했다는 뜻이라 넣지 않는다.
pub fn is_elevation_missing_code(code: i32) -> bool {
    matches!(code, 740 | 1730 | 1925)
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
        0x8A15_010C | 0x8A15_0005 | 0x8007_04C7 | 1223 | 1602 => WingetExitKind::UserCancelled,
        0x8A15_0109 | 0x8A15_010B | 3010 | 1641 => WingetExitKind::RebootRequiredToFinish,
        0x8A15_010A => WingetExitKind::RebootRequiredForInstall,
        // 0x80070020은 다른 프로세스가 파일을 쓰는 중, 0x80073D02는 MSIX 패키지가 실행 중일 때이다.
        0x8A15_0101 | 0x8A15_0103 | 0x8A15_0111 | 0x8007_0020 | 0x8007_3D02 => WingetExitKind::InUse,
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

/// 로그인한 사용자와 다른 계정으로 실행 중인지 확인한다. 이때 제거 목록과 사용자 폴더는 로그인한 사용자의 것이 아니다.
/// 비교할 바탕 화면이 없으면(원격 명령 등) 다르다고 하지 않는다. 이름이 같은 계정이 있을 수 있어 SID로 비교한다.
#[cfg(windows)]
pub fn is_other_account() -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetShellWindow, GetWindowThreadProcessId};
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(GetShellWindow(), &mut pid);
        let shell = if pid == 0 { return false } else { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if shell.is_null() {
            return false;
        }
        let signed_in = process_user_sid(shell);
        CloseHandle(shell);
        matches!((signed_in, process_user_sid(GetCurrentProcess())), (Some(a), Some(b)) if a != b)
    }
}

/// 지금 프로세스를 실행한 계정의 SID(`S-1-5-21-…`)
#[cfg(windows)]
pub(crate) fn current_user_sid() -> Option<String> {
    let raw = unsafe { process_user_sid(windows_sys::Win32::System::Threading::GetCurrentProcess()) }?;
    // 판, 하위 권한의 수, 6바이트의 발급 기관(큰 끝 우선), 4바이트씩의 하위 권한(작은 끝 우선)
    let (head, rest) = raw.split_at_checked(8)?;
    let authority = head[2..].iter().fold(0u64, |value, byte| value << 8 | u64::from(*byte));
    let parts = rest.chunks_exact(4).map(|part| u32::from_le_bytes([part[0], part[1], part[2], part[3]]).to_string());
    Some([format!("S-{}-{authority}", head[0])].into_iter().chain(parts).collect::<Vec<_>>().join("-"))
}

/// 프로세스를 실행한 계정의 SID 원본
#[cfg(windows)]
unsafe fn process_user_sid(process: windows_sys::Win32::Foundation::HANDLE) -> Option<Vec<u8>> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::Security::{GetLengthSid, GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
    use windows_sys::Win32::System::Threading::OpenProcessToken;
    unsafe {
        let mut token = std::ptr::null_mut();
        if OpenProcessToken(process, TOKEN_QUERY, &mut token) == 0 {
            return None;
        }
        // TOKEN_USER는 포인터 정렬이 필요하다.
        let mut buffer = [0u64; 32];
        let mut len = 0;
        let size = std::mem::size_of_val(&buffer) as u32;
        let ok = GetTokenInformation(token, TokenUser, buffer.as_mut_ptr().cast(), size, &mut len);
        CloseHandle(token);
        (ok != 0).then(|| {
            let sid = (*buffer.as_ptr().cast::<TOKEN_USER>()).User.Sid;
            std::slice::from_raw_parts(sid.cast::<u8>(), GetLengthSid(sid) as usize).to_vec()
        })
    }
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
    run_via_shell_execute("open", file_path, parameters, n_show, |_| true)
        .expect("기다리기를 멈추지 않음")
}

/// 설치 파일이 실행한 하위 프로세스를 추적하면서 끝나기를 기다린다. `hidden`은 시험에서 창을 띄우지 않을 때 쓴다.
/// Windows의 확인 창에 답하기 전에는 프로세스가 생기지 않는다. 생기면 `launched`로 한 번 알린다.
#[cfg(windows)]
pub fn run_installer_watched(
    file_path: &Path,
    parameters: Option<&str>,
    hidden: bool,
    watch: &mut ProcessWatch,
    launched: tokio::sync::oneshot::Sender<()>,
) -> ShellExecOutcome {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SW_HIDE, SW_SHOWNORMAL};
    let show = if hidden { SW_HIDE } else { SW_SHOWNORMAL };
    let mut launched = Some(launched);
    run_via_shell_execute("open", file_path, parameters, show, |pid| {
        if let Some(launched) = launched.take() {
            let _ = launched.send(());
        }
        watch.add_root(pid);
        watch.refresh();
        true
    })
    .expect("기다리기를 멈추지 않음")
}

#[cfg(not(windows))]
pub fn run_installer_watched(
    _file_path: &Path,
    _parameters: Option<&str>,
    _hidden: bool,
    _watch: &mut ProcessWatch,
    _launched: tokio::sync::oneshot::Sender<()>,
) -> ShellExecOutcome {
    ShellExecOutcome::Failed(msg!(InstallerWindowsOnly))
}

/// 관리자 권한을 요청해 실행하고 끝날 때까지 기다린다. 기다리는 동안 `on_wait`을 되풀이해 부른다.
/// 이 PC의 설정에 따라 Windows가 묻지 않고 바로 실행할 수 있으므로, 사용자가 단추로 확인한 뒤에만 부른다.
#[cfg(windows)]
pub fn run_as_admin(file_path: &Path, parameters: &str, on_wait: &mut dyn FnMut()) -> ShellExecOutcome {
    run_self("runas", file_path, parameters, on_wait)
}

/// 이 앱을 창 없이 한 번 더 실행하고 기다린다. `run_as_admin`에서 권한 요청만 다르게 할 수 있어 시험에서도 쓴다.
///
/// 숨김(`SW_HIDE`)으로 실행하면 안 된다. 그 프로세스가 처음 보이는 창은 이 값을 따르므로, 받은 파일을 실행할 때
/// Windows가 띄우는 보안 경고가 보이지 않은 채 답을 기다린다. 앱은 이때 스스로 창을 만들지 않는다.
#[cfg(windows)]
pub fn run_self(verb: &str, file_path: &Path, parameters: &str, on_wait: &mut dyn FnMut()) -> ShellExecOutcome {
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    run_via_shell_execute(verb, file_path, Some(parameters), SW_SHOWNORMAL, |_| {
        on_wait();
        true
    })
    .expect("기다리기를 멈추지 않음")
}

/// 인자까지 넘겨 일반 권한으로 실행한다. PatchCrab이 관리자 권한이면 바탕 화면을 띄운 `explorer.exe`의 권한을 빌린다.
/// 실행하지 못하면 거짓이다.
#[cfg(windows)]
pub fn spawn_without_admin(program: &Path, args: &str) -> bool {
    use std::os::windows::process::CommandExt;
    let folder = program.parent().unwrap_or(Path::new("."));
    if !is_process_elevated() {
        return std::process::Command::new(program).raw_arg(args).current_dir(folder).spawn().is_ok();
    }
    spawn_as_shell(program, args, folder)
}

#[cfg(windows)]
fn spawn_as_shell(program: &Path, args: &str, folder: &Path) -> bool {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::Security::{
        DuplicateTokenEx, SecurityImpersonation, TOKEN_ADJUST_DEFAULT, TOKEN_ADJUST_SESSIONID, TOKEN_ASSIGN_PRIMARY,
        TOKEN_DUPLICATE, TOKEN_QUERY, TokenPrimary,
    };
    use windows_sys::Win32::System::Threading::{
        CreateProcessWithTokenW, OpenProcess, OpenProcessToken, PROCESS_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION,
        STARTUPINFOW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetShellWindow, GetWindowThreadProcessId};
    let wide = |text: &OsStr| text.encode_wide().chain([0]).collect::<Vec<u16>>();
    let (application, folder) = (wide(program.as_os_str()), wide(folder.as_os_str()));
    let mut command = wide(OsStr::new(&format!("\"{}\" {args}", program.display())));
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(GetShellWindow(), &mut pid);
        let shell = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if pid == 0 || shell.is_null() {
            return false;
        }
        let (mut token, mut primary): (HANDLE, HANDLE) = (std::ptr::null_mut(), std::ptr::null_mut());
        let opened = OpenProcessToken(shell, TOKEN_DUPLICATE, &mut token) != 0;
        CloseHandle(shell);
        if !opened {
            return false;
        }
        let access = TOKEN_QUERY | TOKEN_ASSIGN_PRIMARY | TOKEN_DUPLICATE | TOKEN_ADJUST_DEFAULT | TOKEN_ADJUST_SESSIONID;
        let duplicated =
            DuplicateTokenEx(token, access, std::ptr::null(), SecurityImpersonation, TokenPrimary, &mut primary) != 0;
        CloseHandle(token);
        if !duplicated {
            return false;
        }
        let startup = STARTUPINFOW { cb: std::mem::size_of::<STARTUPINFOW>() as u32, ..Default::default() };
        let mut process = PROCESS_INFORMATION::default();
        // 환경 블록이 NULL이면 이 프로세스가 아니라 토큰 사용자의 프로필로 만든 환경을 쓴다(공식 문서의 `lpEnvironment`).
        let started = CreateProcessWithTokenW(
            primary,
            0,
            application.as_ptr(),
            command.as_mut_ptr(),
            0,
            std::ptr::null(),
            folder.as_ptr(),
            &startup,
            &mut process,
        ) != 0;
        CloseHandle(primary);
        if started {
            CloseHandle(process.hThread);
            CloseHandle(process.hProcess);
        }
        started
    }
}

/// 창이 있는 프로그램만 다시 열 수 있다. Windows에서는 창으로 이미 가려냈다.
#[cfg(windows)]
pub(crate) fn can_reopen(pid: u32) -> bool {
    pid != 0
}

#[cfg(not(windows))]
pub(crate) fn can_reopen(pid: u32) -> bool {
    has_window_environment(pid)
}

#[cfg(not(windows))]
pub fn run_as_admin(_file_path: &Path, _parameters: &str, _on_wait: &mut dyn FnMut()) -> ShellExecOutcome {
    ShellExecOutcome::Failed(msg!(InstallerWindowsOnly))
}

/// 실행 중에는 `keep_waiting`을 0.2초마다 프로세스 ID와 함께 부른다. 거짓을 돌려주면 프로세스는 두고 `None`을 돌려준다.
#[cfg(windows)]
fn run_via_shell_execute(
    verb: &str,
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

    let verb: Vec<u16> = OsStr::new(verb).encode_wide().chain([0]).collect();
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
    on_root: impl Fn(u32, Option<u64>),
) -> UninstallerRun {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SW_HIDE, SW_SHOWNORMAL};
    let existing: HashSet<u32> = process_ids().into_iter().map(|(pid, _)| pid).collect();
    let mut family = ProcessFamily::default();
    let refresh = |family: &mut ProcessFamily| {
        let running: Vec<_> = process_ids().into_iter().filter(|(pid, _)| !existing.contains(pid)).collect();
        family.update(&running, process_started_at);
    };
    let show = if hidden { SW_HIDE } else { SW_SHOWNORMAL };
    let outcome = run_via_shell_execute("open", file_path, parameters, show, |root| {
        let started_at = process_started_at(root);
        on_root(root, started_at);
        family.add_root(root, started_at);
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
    _on_root: impl Fn(u32, Option<u64>),
) -> UninstallerRun {
    UninstallerRun {
        outcome: ShellExecOutcome::Failed(msg!(InstallerWindowsOnly)),
        still_running: false,
    }
}

/// 제거 프로그램이 실행한 프로세스 가운데 살아 있는 것. 값은 시작 시각이다.
/// 끝난 프로세스의 ID는 다른 프로그램이 다시 쓸 수 있으므로 시작 시각까지 같아야 같은 프로세스로 본다.
#[derive(Default)]
struct ProcessFamily(HashMap<u32, Option<u64>>);

impl ProcessFamily {
    fn add_root(&mut self, pid: u32, started_at: Option<u64>) {
        self.0.entry(pid).or_insert(started_at);
    }

    #[cfg(any(windows, test))]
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

/// 업데이트가 실행한 제거 · 설치 프로그램 가운데 아직 끝나지 않은 것을 추적한다.
///
/// 제거 프로그램은 대개 임시 폴더에 복사본을 실행하고 먼저 끝난다. 업데이트 명령이 끝났다고 제거가 끝난 것은 아니므로 복사본까지 따라간다.
/// 부모가 확인 간격보다 빨리 끝나면 이어진 관계를 알 수 없어, 명령줄에 프로그램 폴더가 적힌 새 프로세스도 넣는다.
pub struct ProcessWatch {
    existing: HashSet<u32>,
    family: ProcessFamily,
    /// 프로그램 폴더의 [`folder_key`]
    dir: Option<String>,
    /// 도중에 꺼졌을 때 아직 실행 중인지 확인할 수 있게 알린다.
    on_root: Option<OnRoot>,
}

/// 새로 추적하는 프로세스의 ID와 시작 시각을 받는 함수
pub type OnRoot = std::sync::Arc<dyn Fn(u32, Option<u64>) + Send + Sync>;

impl ProcessWatch {
    pub fn start(program_dir: Option<&Path>) -> Self {
        Self {
            existing: process_ids().into_iter().map(|(pid, _)| pid).collect(),
            family: ProcessFamily::default(),
            dir: program_dir.map(|d| folder_key(&d.to_string_lossy())),
            on_root: None,
        }
    }

    pub fn with_on_root(self, on_root: OnRoot) -> Self {
        Self { on_root: Some(on_root), ..self }
    }

    pub fn add_root(&mut self, pid: u32) {
        let started_at = process_started_at(pid);
        if let Some(tell) = &self.on_root {
            tell(pid, started_at);
        }
        self.family.add_root(pid, started_at);
    }

    pub fn refresh(&mut self) {
        let all = process_ids();
        let alive: HashSet<u32> = all.iter().map(|(pid, _)| *pid).collect();
        let new: Vec<_> = all.into_iter().filter(|(pid, _)| !self.existing.contains(pid)).collect();
        if let Some(dir) = &self.dir {
            let orphans = new
                .iter()
                .filter(|(pid, parent)| !alive.contains(parent) && !self.family.0.contains_key(pid))
                .filter(|(pid, _)| {
                    let mentions = |text: String| HOST.text(&text).contains(dir.as_str());
                    // 설치가 끝난 뒤 실행된 프로그램 자신은 기다리지 않는다.
                    process_image_path(*pid).is_some_and(|image| !mentions(image))
                        && process_command_line(*pid).is_some_and(mentions)
                })
                .map(|(pid, _)| *pid)
                .collect::<Vec<_>>();
            for pid in orphans {
                self.add_root(pid);
            }
        }
        self.family.update(&new, process_started_at);
    }

    /// 지금까지 추적한 프로세스를 모두 끝낸다. 설치가 시작되기 전에만 부른다.
    pub(crate) fn terminate(&self) {
        #[cfg(windows)]
        for (pid, started_at) in &self.family.0 {
            use windows_sys::Win32::Foundation::CloseHandle;
            use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE, TerminateProcess};
            unsafe {
                let handle = OpenProcess(PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION, 0, *pid);
                if handle.is_null() {
                    continue;
                }
                // 그사이 ID가 다시 쓰였으면 다른 프로그램이다.
                if started_at.is_some() && started_at_of(handle) == *started_at {
                    TerminateProcess(handle, 1);
                }
                CloseHandle(handle);
            }
        }
    }

    /// 제거 · 설치 프로그램이 아직 실행 중인지 확인한다. 설치가 끝난 뒤 실행된 프로그램 자신은 세지 않는다.
    pub fn is_busy(&self) -> bool {
        self.is_busy_in(self.dir.as_deref())
    }

    /// 설치하기 전에는 폴더를 몰랐던 프로그램. 등록된 뒤에 그 폴더를 넘긴다.
    pub fn is_busy_outside(&self, program_dir: Option<&Path>) -> bool {
        self.is_busy_in(program_dir.map(|dir| folder_key(&dir.to_string_lossy())).as_deref())
    }

    fn is_busy_in(&self, dir: Option<&str>) -> bool {
        self.family.0.keys().any(|pid| {
            let Some(image) = process_image_path(*pid) else {
                return true;
            };
            let in_program_dir = dir.is_some_and(|dir| key(&image).starts_with(dir));
            !in_program_dir || is_helper_exe(Path::new(&image))
        })
    }
}

/// 그때 시작한 프로세스가 지금도 실행 중인지 확인한다.
/// 끝난 프로세스도 누가 핸들을 쥐고 있으면 시작 시각을 읽을 수 있어, 실행 중인 목록에도 있어야 한다.
pub(crate) fn is_still_running(pid: u32, started_at: u64) -> bool {
    process_ids().iter().any(|(id, _)| *id == pid) && process_started_at(pid) == Some(started_at)
}

/// 프로세스를 시작한 시각(100나노초 단위). 권한이 없으면 `None`이다.
#[cfg(windows)]
pub(crate) fn process_started_at(pid: u32) -> Option<u64> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return None;
        }
        let started = started_at_of(handle);
        CloseHandle(handle);
        started
    }
}

#[cfg(windows)]
pub(crate) unsafe fn started_at_of(handle: windows_sys::Win32::Foundation::HANDLE) -> Option<u64> {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::GetProcessTimes;
    unsafe {
        let mut times = [FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 }; 4];
        let [created, exited, kernel, user] = &mut times;
        let ok = GetProcessTimes(handle, created, exited, kernel, user);
        (ok != 0).then(|| u64::from(times[0].dwHighDateTime) << 32 | u64::from(times[0].dwLowDateTime))
    }
}

pub fn requires_admin_for_app(app: &AppEntry) -> bool {
    #[cfg(not(windows))]
    return linux::needs_root(app);
    #[cfg(windows)]
    {
    if let Some(arp) = app.registry_arp_id.as_deref() {
        let lower = arp.to_ascii_lowercase();
        if lower.starts_with(r"arp\machine\") {
            return true;
        }
    }
    [app.install_location.as_deref(), app.executable_path.as_deref()]
        .into_iter()
        .flatten()
        .any(|path| KnownFolders::system().of(path) == Some(InstallScope::Machine))
    }
}

/// 대상 프로그램의 설치 폴더 또는 실행 파일 경로와 일치하는 실행 중 프로세스의 이름을 반환한다(종료하지 않음).
pub fn find_running_processes_for_app(install_location: Option<&str>, executable_path: Option<&str>) -> Vec<String> {
    let target = |raw: Option<&str>| raw.map(key).filter(|s| !s.is_empty());
    let (dir, exe) = (target(install_location), target(executable_path));
    if dir.is_none() && exe.is_none() {
        return Vec::new();
    }
    let mut names: Vec<String> = running_processes_where(|path| {
        let path = key(path);
        exe.as_deref() == Some(path.as_str()) || dir.as_deref().is_some_and(|d| path.starts_with(&folder_key(d)))
    })
    .into_iter()
    .map(|p| p.name)
    .collect();
    names.sort();
    names.dedup();
    names
}

/// 실행 파일 경로가 조건에 맞는 프로세스.
pub fn running_processes_where(matches: impl Fn(&str) -> bool) -> Vec<RunningProcess> {
    running_images()
        .into_iter()
        .filter(|image| matches(&image.image_path))
        .map(describe_process)
        .collect()
}

/// 설치 폴더 안의 스크립트를 실행 중인 `node` 등을 찾는다. 실행 파일이 폴더 밖에 있어 명령줄로 확인한다.
pub fn script_processes_in(dir: &str) -> Vec<RunningProcess> {
    running_images().into_iter().filter(|image| runs_script_in(image, dir)).map(describe_process).collect()
}

#[cfg(windows)]
fn runs_script_in(image: &ProcessImage, dir: &str) -> bool {
    let name = file_name_of(&image.image_path).to_ascii_lowercase();
    matches!(name.as_str(), "node.exe" | "bun.exe" | "deno.exe")
        && process_command_line(image.pid).is_some_and(|line| HOST.text(&line).contains(&folder_key(dir)))
}

struct ProcessImage {
    pid: u32,
    image_path: String,
}

fn describe_process(image: ProcessImage) -> RunningProcess {
    RunningProcess {
        pid: image.pid,
        started_at: process_started_at(image.pid).map(|at| at.to_string()),
        name: file_name_of(&image.image_path).to_string(),
        path: image.image_path,
        ..RunningProcess::default()
    }
}

fn file_name_of(image_path: &str) -> &str {
    Path::new(image_path).file_name().and_then(|n| n.to_str()).unwrap_or(image_path)
}

/// 이 프로세스를 실행한 상위 프로세스들의 ID. 부모보다 먼저 시작한 것은 ID가 다시 쓰인 것이므로 뺀다.
pub fn own_process_family() -> HashSet<u32> {
    let parents = parent_ids();
    let mut family = HashSet::new();
    let mut child = std::process::id();
    while let Some(&parent) = parents.get(&child) {
        let in_order = process_started_at(parent)
            .zip(process_started_at(child))
            .is_none_or(|(p, c)| p <= c);
        if parent == 0 || !in_order || !family.insert(parent) {
            break;
        }
        child = parent;
    }
    family
}

/// 프로세스마다 그것을 실행한 프로세스
pub(crate) fn parent_ids() -> HashMap<u32, u32> {
    process_ids().into_iter().collect()
}

/// 이 프로세스를 실행한 프로그램의 파일 이름. 이미 끝났으면 `None`이다.
pub fn parent_process_name(pid: u32) -> Option<String> {
    let parent = process_ids().into_iter().find(|(id, _)| *id == pid)?.1;
    // 부모가 끝난 뒤 그 ID를 다른 프로그램이 다시 썼으면 더 늦게 시작했다.
    let in_order = process_started_at(parent)? <= process_started_at(pid)?;
    let path = process_image_path(parent).filter(|_| in_order)?;
    Some(file_name_of(&path).to_string())
}

/// 이 프로세스들을 실행한 다른 프로그램을 적는다. 브라우저 확장의 보조 프로그램은 `cmd.exe`를 거쳐 실행되므로 그 위를 본다.
/// 바탕 화면처럼 Windows가 실행한 것은 먼저 닫을 프로그램이 없으므로 적지 않는다.
pub(crate) fn name_parents(processes: &mut [RunningProcess]) {
    if !cfg!(windows) || processes.is_empty() {
        return;
    }
    let own: HashSet<u32> = processes.iter().map(|p| p.pid).collect();
    let windows = std::env::var("SystemRoot").map(|root| folder_key(&root)).unwrap_or_default();
    let parents = parent_ids();
    for process in processes {
        let found = find_parent(process.pid, &own, &parents, &windows, &process_started_at, &process_image_path);
        (process.parent_pid, process.parent_name) = found.unzip();
    }
}

fn find_parent(
    pid: u32,
    own: &HashSet<u32>,
    parents: &HashMap<u32, u32>,
    windows: &str,
    started_at: &dyn Fn(u32) -> Option<u64>,
    image_of: &dyn Fn(u32) -> Option<String>,
) -> Option<(u32, String)> {
    let mut child = pid;
    // 부모가 끝난 뒤 그 ID를 다른 프로그램이 다시 썼으면 더 늦게 시작했다. 이때는 고리가 생길 수 있어 횟수도 제한한다.
    for _ in 0..16 {
        let parent = *parents.get(&child).filter(|parent| parents.contains_key(parent))?;
        if started_at(parent)? > started_at(child)? {
            return None;
        }
        let image = image_of(parent)?;
        let name = file_name_of(&image).to_string();
        if !own.contains(&parent) && !name.eq_ignore_ascii_case("cmd.exe") {
            return (!key(&image).starts_with(windows)).then_some((parent, name));
        }
        child = parent;
    }
    None
}

/// 실행 중인 Windows 서비스의 프로세스 ID. 목록을 읽지 못하면 `None`이다.
#[cfg(windows)]
pub fn service_process_ids() -> Option<HashSet<u32>> {
    use windows_sys::Win32::System::Services::{
        CloseServiceHandle, ENUM_SERVICE_STATUS_PROCESSW, EnumServicesStatusExW, OpenSCManagerW, SC_ENUM_PROCESS_INFO,
        SC_MANAGER_ENUMERATE_SERVICE, SERVICE_ACTIVE, SERVICE_WIN32,
    };
    let mut ids = HashSet::new();
    unsafe {
        let manager = OpenSCManagerW(std::ptr::null(), std::ptr::null(), SC_MANAGER_ENUMERATE_SERVICE);
        if manager.is_null() {
            return None;
        }
        let mut read = false;
        let (mut needed, mut count, mut resume) = (0u32, 0u32, 0u32);
        // 처음에는 필요한 크기만 묻고, 그만큼 받는 일을 네 번까지 한다. 그사이 서비스가 늘면 크기가 모자라 다시 물어야 한다.
        let mut buf: Vec<u64> = Vec::new();
        for _ in 0..5 {
            resume = 0;
            let ok = EnumServicesStatusExW(
                manager,
                SC_ENUM_PROCESS_INFO,
                SERVICE_WIN32,
                SERVICE_ACTIVE,
                buf.as_mut_ptr().cast(),
                (buf.len() * 8) as u32,
                &mut needed,
                &mut count,
                &mut resume,
                std::ptr::null(),
            );
            if ok != 0 {
                read = true;
                break;
            }
            buf = vec![0u64; ((buf.len() * 8) + needed as usize).div_ceil(8) + 512];
            count = 0;
        }
        let _ = resume;
        let entries = buf.as_ptr().cast::<ENUM_SERVICE_STATUS_PROCESSW>();
        ids.extend((0..count as usize).map(|i| (*entries.add(i)).ServiceStatusProcess.dwProcessId));
        CloseServiceHandle(manager);
        if !read {
            return None;
        }
    }
    ids.remove(&0);
    Some(ids)
}

/// 이 권한으로 끝낼 수 있는 프로세스인지 확인한다. 관리자 권한으로 실행 중이면 창에 닫기 요청도 보낼 수 없다.
#[cfg(windows)]
pub fn can_terminate(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_TERMINATE};
    unsafe {
        let handle = OpenProcess(PROCESS_TERMINATE, 0, pid);
        if handle.is_null() {
            return false;
        }
        CloseHandle(handle);
    }
    true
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

/// Windows에는 경로가 같은 다른 파일을 실행하는 컨테이너가 없다.
#[cfg(windows)]
pub fn is_installed_file(_pid: u32) -> Option<bool> {
    Some(true)
}

fn running_images() -> Vec<ProcessImage> {
    process_ids()
        .into_iter()
        .filter(|(pid, _)| *pid > 4)
        .filter_map(|(pid, _)| process_image_path(pid).map(|image_path| ProcessImage { pid, image_path }))
        // 확인하지 못한 프로세스도 실행 중인 것으로 표시한다. 닫지는 않는다.
        .filter(|image| is_installed_file(image.pid) != Some(false))
        .collect()
}

/// 실행 파일의 전체 경로. 권한이 없으면 `None`이다.
#[cfg(windows)]
fn process_image_path(pid: u32) -> Option<String> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return None;
        }
        let path = image_path_of(handle);
        CloseHandle(handle);
        path
    }
}

#[cfg(windows)]
pub(crate) unsafe fn image_path_of(handle: windows_sys::Win32::Foundation::HANDLE) -> Option<String> {
    use windows_sys::Win32::System::Threading::QueryFullProcessImageNameW;
    let mut buf = vec![0u16; 1024];
    let mut size = buf.len() as u32;
    let ok = unsafe { QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut size) };
    (ok != 0).then(|| String::from_utf16_lossy(&buf[..size as usize]))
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
        let missing = Path::new(r"C:\Windows\System32\definitely_missing_patchcrab_test.exe");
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
    fn finds_the_program_that_started_a_helper() {
        let (chrome, helper) = (r"C:\Program Files\Google\Chrome\Application\chrome.exe", r"C:\ChatGPT\extension-host.exe");
        // (프로세스, 부모, 시작한 순서, 실행 파일)
        let all = [
            (4, 0, 1, r"C:\Windows\explorer.exe"),
            (10, 4, 2, chrome),
            (11, 10, 3, r"C:\Windows\System32\cmd.exe"),
            (12, 11, 4, helper),
            (13, 12, 5, helper),
            (20, 4, 6, helper),
            (30, 40, 7, helper),
            (40, 4, 8, chrome),
            (50, 60, 9, helper),
        ];
        let parents = all.iter().map(|(pid, parent, ..)| (*pid, *parent)).collect();
        let row = |pid: u32| all.iter().find(|(id, ..)| *id == pid);
        let found = |pid: u32| {
            let own = HashSet::from([12, 13, 20, 30, 50]);
            let started = |pid| row(pid).map(|r| r.2);
            find_parent(pid, &own, &parents, &folder_key(r"C:\Windows"), &started, &|pid| row(pid).map(|r| r.3.to_string()))
        };
        assert_eq!(found(12), Some((10, "chrome.exe".into())));
        assert_eq!(found(13), Some((10, "chrome.exe".into())));
        // 바탕 화면에서 연 것, ID가 다시 쓰인 부모, 이미 끝난 부모
        assert_eq!([found(20), found(30), found(50)], [None, None, None]);
    }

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
