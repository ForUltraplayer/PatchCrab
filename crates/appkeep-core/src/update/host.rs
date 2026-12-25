//! @file host.rs
//! @brief 업데이트하는 동안 필요한 PC 상태(여유 공간 · 네트워크 연결 · 절전 방지)

use std::path::{Path, PathBuf};

/// 경로가 있는 볼륨의 시작 위치(`C:\`). 다른 폴더에 연결된 드라이브도 그 위치로 구분한다.
#[cfg(windows)]
pub fn volume_root(path: &Path) -> Option<PathBuf> {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use windows_sys::Win32::Storage::FileSystem::GetVolumePathNameW;
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut root = vec![0u16; wide.len().max(260)];
    let ok = unsafe { GetVolumePathNameW(wide.as_ptr(), root.as_mut_ptr(), root.len() as u32) };
    let len = root.iter().position(|c| *c == 0)?;
    (ok != 0 && len > 0).then(|| PathBuf::from(std::ffi::OsString::from_wide(&root[..len])))
}

#[cfg(not(windows))]
pub fn volume_root(_path: &Path) -> Option<PathBuf> {
    None
}

/// 이 사용자가 쓸 수 있는 여유 공간. 아직 없는 폴더는 있는 상위 폴더로 확인한다.
#[cfg(windows)]
pub fn free_disk_bytes(path: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let existing = path.ancestors().find(|p| p.exists())?;
    let wide: Vec<u16> = existing.as_os_str().encode_wide().chain([0]).collect();
    let mut free = 0u64;
    let ok = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut()) };
    (ok != 0).then_some(free)
}

#[cfg(not(windows))]
pub fn free_disk_bytes(_path: &Path) -> Option<u64> {
    None
}

/// Windows가 인터넷에 연결되어 있지 않다고 판단하는지 확인한다. AppKeep이 따로 접속해 보지는 않는다.
/// 회사망처럼 Windows의 확인만 막힌 곳에서도 "연결 안 됨"이 나올 수 있어, 다운로드가 실제로 실패한 뒤에만 쓴다.
#[cfg(windows)]
pub fn internet_lost() -> bool {
    use windows_sys::Win32::NetworkManagement::IpHelper::GetNetworkConnectivityHint;
    use windows_sys::Win32::Networking::WinSock::{
        NL_NETWORK_CONNECTIVITY_HINT, NetworkConnectivityLevelHintLocalAccess, NetworkConnectivityLevelHintNone,
    };
    let mut hint: NL_NETWORK_CONNECTIVITY_HINT = unsafe { std::mem::zeroed() };
    let read = unsafe { GetNetworkConnectivityHint(&mut hint) } == 0;
    read && [NetworkConnectivityLevelHintNone, NetworkConnectivityLevelHintLocalAccess].contains(&hint.ConnectivityLevel)
}

#[cfg(not(windows))]
pub fn internet_lost() -> bool {
    false
}

/// 값이 있는 동안 PC가 스스로 절전 상태로 들어가지 않게 한다. 화면이 꺼지는 것은 막지 않는다.
/// 요청은 핸들에 걸리므로 어느 스레드에서 실행되든 유지되고, 프로세스가 비정상으로 끝나도 남지 않는다.
#[cfg(windows)]
pub struct KeepAwake(windows_sys::Win32::Foundation::HANDLE);

// 핸들 값만 들고 있으며, 전원 요청 함수는 어느 스레드에서 불러도 된다.
#[cfg(windows)]
unsafe impl Send for KeepAwake {}
#[cfg(windows)]
unsafe impl Sync for KeepAwake {}

#[cfg(windows)]
impl KeepAwake {
    /// 요청하지 못해도 업데이트는 계속할 수 있으므로 `None`만 돌려준다.
    pub fn start() -> Option<Self> {
        use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
        use windows_sys::Win32::System::Power::{PowerCreateRequest, PowerRequestSystemRequired, PowerSetRequest};
        use windows_sys::Win32::System::SystemServices::POWER_REQUEST_CONTEXT_VERSION;
        use windows_sys::Win32::System::Threading::{
            POWER_REQUEST_CONTEXT_SIMPLE_STRING, REASON_CONTEXT, REASON_CONTEXT_0,
        };
        // `powercfg /requests`에 나오는 이유
        let mut reason: Vec<u16> = "AppKeep is updating apps".encode_utf16().chain([0]).collect();
        let context = REASON_CONTEXT {
            Version: POWER_REQUEST_CONTEXT_VERSION,
            Flags: POWER_REQUEST_CONTEXT_SIMPLE_STRING,
            Reason: REASON_CONTEXT_0 { SimpleReasonString: reason.as_mut_ptr() },
        };
        unsafe {
            let handle = PowerCreateRequest(&context);
            if handle.is_null() || handle == INVALID_HANDLE_VALUE {
                return None;
            }
            if PowerSetRequest(handle, PowerRequestSystemRequired) == 0 {
                CloseHandle(handle);
                return None;
            }
            Some(Self(handle))
        }
    }
}

#[cfg(windows)]
impl Drop for KeepAwake {
    fn drop(&mut self) {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Power::{PowerClearRequest, PowerRequestSystemRequired};
        unsafe {
            PowerClearRequest(self.0, PowerRequestSystemRequired);
            CloseHandle(self.0);
        }
    }
}

#[cfg(not(windows))]
pub struct KeepAwake;

#[cfg(not(windows))]
impl KeepAwake {
    pub fn start() -> Option<Self> {
        None
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn reads_space_of_a_folder_that_does_not_exist_yet() {
        let dir = tempfile::tempdir().unwrap();
        let later = dir.path().join("a").join("b");
        assert!(free_disk_bytes(&later).is_some_and(|free| free > 0));
        assert_eq!(volume_root(&later), volume_root(dir.path()));
        assert!(volume_root(dir.path()).is_some_and(|root| dir.path().starts_with(&root)));
    }

    #[test]
    fn asks_windows_to_stay_awake_and_lets_go() {
        let first = KeepAwake::start();
        assert!(first.is_some());
        drop(first);
        assert!(KeepAwake::start().is_some());
    }
}
