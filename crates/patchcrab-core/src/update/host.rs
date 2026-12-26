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

/// 경로가 있는 파일 시스템의 시작 위치(`/`, `/home` 등). 아직 없는 폴더는 있는 상위 폴더로 확인한다.
#[cfg(not(windows))]
pub fn volume_root(path: &Path) -> Option<PathBuf> {
    use std::os::unix::fs::MetadataExt;
    let device = |p: &Path| std::fs::metadata(p).ok().map(|m| m.dev());
    let existing = std::fs::canonicalize(path.ancestors().find(|p| p.exists())?).ok()?;
    let own = device(&existing)?;
    existing.ancestors().take_while(|p| device(p) == Some(own)).last().map(Path::to_path_buf)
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
pub fn free_disk_bytes(path: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let existing = path.ancestors().find(|p| p.exists())?;
    let raw = std::ffi::CString::new(existing.as_os_str().as_bytes()).ok()?;
    let mut stats: libc::statvfs = unsafe { std::mem::zeroed() };
    let ok = unsafe { libc::statvfs(raw.as_ptr(), &mut stats) } == 0;
    ok.then(|| stats.f_bavail as u64 * stats.f_frsize as u64)
}

/// Windows가 인터넷에 연결되어 있지 않다고 판단하는지 확인한다. PatchCrab이 따로 접속해 보지는 않는다.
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

/// 밖으로 나가는 기본 경로가 하나도 없는지 확인한다. 읽지 못하면 끊긴 것으로 보지 않는다.
#[cfg(not(windows))]
pub fn internet_lost() -> bool {
    match (std::fs::read_to_string("/proc/net/route"), std::fs::read_to_string("/proc/net/ipv6_route")) {
        (Ok(v4), v6) => !has_default_route(&v4, &v6.unwrap_or_default()),
        _ => false,
    }
}

#[cfg(not(windows))]
fn has_default_route(v4: &str, v6: &str) -> bool {
    let field = |line: &str, at: usize| line.split_whitespace().nth(at).unwrap_or_default().to_string();
    v4.lines().skip(1).any(|line| field(line, 1) == "00000000" && field(line, 7) == "00000000")
        // 연결이 없어도 커널이 `lo`에 도달할 수 없는 기본 경로를 넣어 둔다.
        || v6.lines().any(|line| field(line, 0) == "0".repeat(32) && field(line, 1) == "00" && field(line, 9) != "lo")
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
        let mut reason: Vec<u16> = format!("{} is updating apps", crate::product::NAME).encode_utf16().chain([0]).collect();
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

/// `systemd-inhibit`가 실행한 `cat`의 입력을 쥐고 있는 동안 유지된다. PatchCrab이 비정상으로 끝나도 입력이 닫혀 함께 끝난다.
#[cfg(not(windows))]
pub struct KeepAwake(std::process::Child);

#[cfg(not(windows))]
impl KeepAwake {
    /// 요청하지 못해도 업데이트는 계속할 수 있으므로 `None`만 돌려준다.
    pub fn start() -> Option<Self> {
        use std::process::{Command, Stdio};
        let tool = crate::detect::tool_command::find_on_path("systemd-inhibit")?;
        Command::new(tool)
            .args(["--what=sleep:idle", &format!("--who={}", crate::product::NAME), &format!("--why={} is updating apps", crate::product::NAME), "--mode=block", "cat"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok()
            .map(Self)
    }
}

#[cfg(not(windows))]
impl Drop for KeepAwake {
    fn drop(&mut self) {
        drop(self.0.stdin.take());
        let _ = self.0.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(not(windows))]
    #[test]
    fn finds_a_default_route_only_outside_the_loopback() {
        let head = "Iface\tDestination\tGateway\tFlags\tRefCnt\tUse\tMetric\tMask\n";
        assert!(has_default_route(&format!("{head}eth0\t00000000\t0100A8C0\t0003\t0\t0\t0\t00000000"), ""));
        assert!(!has_default_route(&format!("{head}eth0\t0000A8C0\t00000000\t0001\t0\t0\t0\t00FFFFFF"), ""));
        let zero = "0".repeat(32);
        let v6 = |device: &str| format!("{zero} 00 {zero} 00 {zero} ffffffff 00000001 00000000 00200200 {device}");
        assert!(!has_default_route(head, &v6("lo")) && has_default_route(head, &v6("eth0")));
    }

    #[test]
    fn reads_space_of_a_folder_that_does_not_exist_yet() {
        let dir = tempfile::tempdir().unwrap();
        let later = dir.path().join("a").join("b");
        assert!(free_disk_bytes(&later).is_some_and(|free| free > 0));
        assert_eq!(volume_root(&later), volume_root(dir.path()));
        assert!(volume_root(dir.path()).is_some_and(|root| dir.path().starts_with(&root)));
    }

    #[cfg(windows)]
    #[test]
    fn asks_windows_to_stay_awake_and_lets_go() {
        let first = KeepAwake::start();
        assert!(first.is_some());
        drop(first);
        assert!(KeepAwake::start().is_some());
    }
}
