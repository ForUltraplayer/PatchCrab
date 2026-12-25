//! @file sys.rs
//! @brief Windows 실행 중 프로세스 점검 · 전체 화면 감지 · 관리자 권한 추정 · 종료 코드 판별

use crate::model::AppEntry;
use std::collections::HashSet;
use std::path::Path;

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
        0x8A15_010C | 1223 | 1602 => WingetExitKind::UserCancelled,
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
    Failed(String),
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
        ShellExecOutcome::Failed("Windows에서만 설치 파일 실행을 지원함".into())
    }
}

#[cfg(windows)]
pub fn run_installer_via_shell_execute_with_show(
    file_path: &Path,
    parameters: Option<&str>,
    n_show: i32,
) -> ShellExecOutcome {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_CANCELLED, GetLastError, RPC_E_CHANGED_MODE, S_FALSE, S_OK,
    };
    use windows_sys::Win32::System::Com::{
        COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
    };
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, INFINITE, WaitForSingleObject,
    };
    use windows_sys::Win32::UI::Shell::{
        SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
        ShellExecuteExW,
    };

    struct ComStaGuard(bool);
    impl Drop for ComStaGuard {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }

    // Microsoft 문서 권장에 따라 ShellExecuteExW 호출 스레드에서 STA COM을 초기화하고 짝을 맞춰 해제한다.
    let hr = unsafe {
        CoInitializeEx(
            std::ptr::null(),
            (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
        )
    };
    let _com_guard = if hr == S_OK || hr == S_FALSE {
        ComStaGuard(true)
    } else if hr == RPC_E_CHANGED_MODE {
        ComStaGuard(false)
    } else {
        return ShellExecOutcome::Failed(format!(
            "COM 초기화 실패 (HRESULT 0x{:08X})",
            hr as u32
        ));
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
            return ShellExecOutcome::UserCancelled;
        }
        return ShellExecOutcome::Failed(format!("설치 파일 실행 실패 (Windows 오류 코드 {err})"));
    }

    if sei.hProcess.is_null() {
        return ShellExecOutcome::Failed(
            "설치 프로세스 핸들을 받지 못해 종료 코드를 확인할 수 없습니다.".into(),
        );
    }

    let wait_res = unsafe { WaitForSingleObject(sei.hProcess, INFINITE) };
    let mut exit_code: u32 = 0;
    let got_code = unsafe { GetExitCodeProcess(sei.hProcess, &mut exit_code) };
    unsafe { CloseHandle(sei.hProcess) };

    if wait_res != 0 {
        return ShellExecOutcome::Failed(format!("설치 프로세스 대기 실패 (코드 {wait_res})"));
    }
    if got_code == 0 {
        let err = unsafe { GetLastError() };
        return ShellExecOutcome::Failed(format!("설치 종료 코드 조회 실패 (오류 코드 {err})"));
    }
    ShellExecOutcome::Exited(exit_code as i32)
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
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    };

    let target_dir = install_location
        .map(normalize_win_path)
        .filter(|s| !s.is_empty());
    let target_exe = executable_path
        .map(normalize_win_path)
        .filter(|s| !s.is_empty());
    if target_dir.is_none() && target_exe.is_none() {
        return Vec::new();
    }

    let mut matched = Vec::new();
    let mut seen = HashSet::new();

    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return Vec::new();
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        if Process32FirstW(snapshot, &mut entry) != 0 {
            loop {
                let pid = entry.th32ProcessID;
                if pid > 4 {
                    let proc_handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
                    if !proc_handle.is_null() {
                        let mut buf = vec![0u16; 1024];
                        let mut size = buf.len() as u32;
                        if QueryFullProcessImageNameW(proc_handle, 0, buf.as_mut_ptr(), &mut size)
                            != 0
                        {
                            let image_path = String::from_utf16_lossy(&buf[..size as usize]);
                            let norm = normalize_win_path(&image_path);
                            let exe_hit = target_exe.as_deref().is_some_and(|e| norm == e);
                            let dir_hit = target_dir.as_deref().is_some_and(|d| {
                                norm.starts_with(&format!("{d}\\"))
                            });
                            if (exe_hit || dir_hit) && seen.insert(norm) {
                                let name = Path::new(&image_path)
                                    .file_name()
                                    .and_then(|n| n.to_str())
                                    .unwrap_or(&image_path)
                                    .to_string();
                                matched.push(name);
                            }
                        }
                        CloseHandle(proc_handle);
                    }
                }
                if Process32NextW(snapshot, &mut entry) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snapshot);
    }

    matched.sort();
    matched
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
}
