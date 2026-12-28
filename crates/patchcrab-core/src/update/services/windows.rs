//! @file windows.rs
//! @brief 서비스 제어 관리자로 서비스의 목록 · 상태를 읽고 멈추거나 켬

use super::{ServiceControl, ServiceInfo, ServiceState, System};
use std::path::PathBuf;
use windows_sys::Win32::Foundation::{ERROR_MORE_DATA, ERROR_SERVICE_DOES_NOT_EXIST, GetLastError};
use windows_sys::Win32::System::Services::{
    CloseServiceHandle, ControlService, ENUM_SERVICE_STATUS_PROCESSW, EnumDependentServicesW, EnumServicesStatusExW,
    OpenSCManagerW, OpenServiceW, QUERY_SERVICE_CONFIGW, QueryServiceConfigW, QueryServiceStatus, SC_ENUM_PROCESS_INFO,
    SC_HANDLE, SC_MANAGER_CONNECT, SC_MANAGER_ENUMERATE_SERVICE, SERVICE_ACCEPT_STOP, SERVICE_AUTO_START, SERVICE_CONTROL_STOP,
    SERVICE_ENUMERATE_DEPENDENTS, SERVICE_QUERY_CONFIG, SERVICE_QUERY_STATUS, SERVICE_RUNNING, SERVICE_START,
    SERVICE_STATE_ALL, SERVICE_STATUS, SERVICE_STOP, SERVICE_STOPPED, SERVICE_WIN32, StartServiceW,
};

/// 핸들은 범위를 벗어나면 닫는다.
struct Handle(SC_HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { CloseServiceHandle(self.0) };
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// 널로 끝나는 문자열을 읽는다. `text`는 Windows가 채운 버퍼 안을 가리킨다.
unsafe fn read(text: *const u16) -> String {
    if text.is_null() {
        return String::new();
    }
    let length = (0..).take_while(|i| unsafe { *text.add(*i) } != 0).count();
    String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(text, length) })
}

fn manager(access: u32) -> Result<Handle, u32> {
    let handle = unsafe { OpenSCManagerW(std::ptr::null(), std::ptr::null(), access) };
    if handle.is_null() { Err(unsafe { GetLastError() }) } else { Ok(Handle(handle)) }
}

fn open(name: &str, access: u32) -> Result<Handle, u32> {
    let manager = manager(SC_MANAGER_CONNECT)?;
    let handle = unsafe { OpenServiceW(manager.0, wide(name).as_ptr(), access) };
    if handle.is_null() { Err(unsafe { GetLastError() }) } else { Ok(Handle(handle)) }
}

fn state_of(raw: u32) -> ServiceState {
    match raw {
        SERVICE_RUNNING => ServiceState::Running,
        SERVICE_STOPPED => ServiceState::Stopped,
        _ => ServiceState::Changing,
    }
}

/// `"C:\Sample\svc.exe" -k run`에서 실행 파일만 읽는다. 권한이 없어 파일을 확인할 수 없는 위치도 있으므로 글자로만 나눈다.
pub(super) fn image_of(command: &str) -> Option<PathBuf> {
    let command = command.trim();
    let path = match command.strip_prefix('"') {
        Some(quoted) => quoted.split_once('"')?.0,
        None => {
            let end = command.to_ascii_lowercase().find(".exe")? + 4;
            &command[..end]
        }
    };
    let path = path.strip_prefix(r"\??\").unwrap_or(path);
    Some(PathBuf::from(crate::uninstall::expand_env(path))).filter(|p| p.is_absolute())
}

/// 등록된 실행 파일과, 저절로 켜지는지
fn config(service: &Handle) -> Option<(Option<PathBuf>, bool)> {
    let mut needed = 0u32;
    unsafe { QueryServiceConfigW(service.0, std::ptr::null_mut(), 0, &mut needed) };
    let mut buf = vec![0u64; (needed as usize).div_ceil(8)];
    let config = buf.as_mut_ptr().cast::<QUERY_SERVICE_CONFIGW>();
    let ok = unsafe { QueryServiceConfigW(service.0, config, (buf.len() * 8) as u32, &mut needed) };
    if buf.is_empty() || ok == 0 {
        return None;
    }
    let (command, start_type) = unsafe { (read((*config).lpBinaryPathName), (*config).dwStartType) };
    Some((image_of(&command), start_type == SERVICE_AUTO_START))
}

impl ServiceControl for System {
    fn list(&self) -> Option<Vec<ServiceInfo>> {
        let manager = manager(SC_MANAGER_CONNECT | SC_MANAGER_ENUMERATE_SERVICE).ok()?;
        let (mut needed, mut count) = (0u32, 0u32);
        let mut buf: Vec<u64> = Vec::new();
        // 처음에는 필요한 크기만 묻는다. 그사이 서비스가 늘면 다시 묻는다.
        let read_all = (0..5).any(|_| {
            let mut resume = 0u32;
            let ok = unsafe {
                EnumServicesStatusExW(
                    manager.0,
                    SC_ENUM_PROCESS_INFO,
                    SERVICE_WIN32,
                    SERVICE_STATE_ALL,
                    buf.as_mut_ptr().cast(),
                    (buf.len() * 8) as u32,
                    &mut needed,
                    &mut count,
                    &mut resume,
                    std::ptr::null(),
                )
            };
            if ok == 0 {
                buf = vec![0u64; buf.len() + (needed as usize).div_ceil(8) + 512];
            }
            ok != 0
        });
        if !read_all {
            return None;
        }
        let entries = buf.as_ptr().cast::<ENUM_SERVICE_STATUS_PROCESSW>();
        let services = (0..count as usize).map(|i| {
            let (name, display_name, status) = unsafe {
                let entry = &*entries.add(i);
                (read(entry.lpServiceName), read(entry.lpDisplayName), entry.ServiceStatusProcess)
            };
            let (image, auto_start) = open(&name, SERVICE_QUERY_CONFIG).ok().and_then(|service| config(&service)).unwrap_or_default();
            ServiceInfo {
                name,
                display_name,
                image,
                state: state_of(status.dwCurrentState),
                pid: status.dwProcessId,
                accepts_stop: status.dwControlsAccepted & SERVICE_ACCEPT_STOP != 0,
                auto_start,
            }
        });
        Some(services.collect())
    }

    fn has_dependents(&self, name: &str) -> Option<bool> {
        let service = open(name, SERVICE_ENUMERATE_DEPENDENTS).ok()?;
        let (mut needed, mut count) = (0u32, 0u32);
        let ok = unsafe {
            EnumDependentServicesW(service.0, SERVICE_STATE_ALL, std::ptr::null_mut(), 0, &mut needed, &mut count)
        };
        if ok != 0 {
            return Some(false);
        }
        // 버퍼를 넘기지 않았으므로 하나라도 있으면 크기가 모자란다는 오류가 난다.
        (unsafe { GetLastError() } == ERROR_MORE_DATA).then_some(true)
    }

    fn state(&self, name: &str) -> Option<ServiceState> {
        let service = match open(name, SERVICE_QUERY_STATUS) {
            Ok(service) => service,
            Err(ERROR_SERVICE_DOES_NOT_EXIST) => return None,
            // 읽지 못한 것을 없는 것으로 보지 않는다.
            Err(_) => return Some(ServiceState::Changing),
        };
        let mut status = SERVICE_STATUS::default();
        let read = unsafe { QueryServiceStatus(service.0, &mut status) } != 0;
        Some(if read { state_of(status.dwCurrentState) } else { ServiceState::Changing })
    }

    fn stop(&self, name: &str) -> Result<(), u32> {
        let service = open(name, SERVICE_STOP)?;
        let mut status = SERVICE_STATUS::default();
        match unsafe { ControlService(service.0, SERVICE_CONTROL_STOP, &mut status) } {
            0 => Err(unsafe { GetLastError() }),
            _ => Ok(()),
        }
    }

    fn start(&self, name: &str) -> Result<(), u32> {
        let service = open(name, SERVICE_START)?;
        match unsafe { StartServiceW(service.0, 0, std::ptr::null()) } {
            0 => Err(unsafe { GetLastError() }),
            _ => Ok(()),
        }
    }
}
