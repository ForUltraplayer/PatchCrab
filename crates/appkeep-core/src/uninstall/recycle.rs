//! @file recycle.rs
//! @brief 영구 삭제가 되지 않는 조건을 먼저 확인하고 휴지통으로 이동

use crate::message::Message;
#[cfg(windows)]
use crate::update::sys::ComStaGuard;
use std::path::{Path, PathBuf};

pub enum RecycleError {
    Cancelled,
    Failed(i32),
}

/// 휴지통 함수는 `\\\\?\\C:\\...` 표기를 받지 않는다. 드라이브 경로에 붙은 표기만 떼고 네트워크 경로는 그대로 둔다.
pub fn plain_path(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    text.strip_prefix(r"\\?\")
        .filter(|rest| rest.as_bytes().get(1) == Some(&b':'))
        .map_or_else(|| path.to_path_buf(), PathBuf::from)
}

/// Windows는 휴지통을 처음 쓸 때 용량을 기록한다. 기록이 없는 새 사용자 계정에서는 막지 않고,
/// 이동할 때 Windows가 띄우는 영구 삭제 확인(`FOF_WANTNUKEWARNING`)에 맡긴다.
#[cfg(windows)]
pub fn exceeds_capacity(max_mb: Option<u32>, bytes: u64) -> bool {
    max_mb.is_some_and(|mb| bytes > u64::from(mb) * 1024 * 1024)
}

/// `longest_path`는 폴더 안까지 포함한 가장 긴 경로의 길이이다.
/// 휴지통이 없거나 꺼져 있거나 용량을 넘으면 Windows가 바로 지운다. 옮기기 전에 막는다.
#[cfg(windows)]
pub fn check_available(path: &Path, bytes: u64, longest_path: usize) -> Result<(), Message> {
    use std::path::{Component, Prefix};
    use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetVolumeNameForVolumeMountPointW};
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    const DRIVE_FIXED: u32 = 3;

    let letter = path.components().next().and_then(|c| match c {
        Component::Prefix(p) => match p.kind() {
            Prefix::Disk(d) => Some(d as char),
            _ => None,
        },
        _ => None,
    });
    let Some(letter) = letter else {
        return Err(msg!(RecycleNoBin));
    };
    let root: Vec<u16> = format!("{letter}:\\").encode_utf16().chain([0]).collect();
    // USB 메모리와 네트워크 드라이브에는 휴지통이 없다.
    if unsafe { GetDriveTypeW(root.as_ptr()) } != DRIVE_FIXED {
        return Err(msg!(RecycleNoBin));
    }
    const POLICY: &str = r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer";
    let disabled_by_policy = [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE].into_iter().any(|root| {
        RegKey::predef(root)
            .open_subkey(POLICY)
            .and_then(|k| k.get_value::<u32, _>("NoRecycleFiles"))
            .is_ok_and(|v| v != 0)
    });
    let mut volume = [0u16; 64];
    let named = unsafe {
        GetVolumeNameForVolumeMountPointW(root.as_ptr(), volume.as_mut_ptr(), volume.len() as u32)
    };
    let volume = String::from_utf16_lossy(&volume);
    // `\\?\Volume{GUID}\`에서 GUID만 쓴다.
    let guid = volume.find('{').zip(volume.find('}')).map(|(a, b)| volume[a..=b].to_string());
    let settings = guid.filter(|_| named != 0).and_then(|guid| {
        RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey(format!(
                r"Software\Microsoft\Windows\CurrentVersion\Explorer\BitBucket\Volume\{guid}"
            ))
            .ok()
    });
    let value = |name: &str| settings.as_ref().and_then(|k| k.get_value::<u32, _>(name).ok());
    if disabled_by_policy || value("NukeOnDelete").is_some_and(|v| v != 0) {
        return Err(msg!(RecycleTurnedOff));
    }
    if exceeds_capacity(value("MaxCapacity"), bytes) {
        return Err(msg!(RecycleTooLarge));
    }
    // SHFileOperationW는 260자(MAX_PATH) 이상인 경로를 다루지 못한다. 폴더 안의 긴 경로는 이동 중에 실패하거나 영구 삭제 확인으로 바뀔 수 있다.
    if longest_path >= 260 {
        return Err(msg!(RecyclePathTooLong));
    }
    Ok(())
}

/// 위 확인을 통과하고도 영구 삭제가 되는 경우에는 Windows가 확인 창을 띄운다(`FOF_WANTNUKEWARNING`).
#[cfg(windows)]
pub fn move_to_recycle_bin(path: &Path) -> Result<(), RecycleError> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::Shell::{
        FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FOF_WANTNUKEWARNING,
        SHFILEOPSTRUCTW, SHFileOperationW,
    };
    // 셸 함수는 COM을 초기화한 스레드에서만 부른다. 초기화하지 않으면 스레드가 끝날 때 프로그램이 종료될 수 있다.
    let _com = ComStaGuard::new().map_err(RecycleError::Failed)?;
    let from: Vec<u16> = path.as_os_str().encode_wide().chain([0, 0]).collect();
    let mut operation = SHFILEOPSTRUCTW {
        hwnd: std::ptr::null_mut(),
        wFunc: FO_DELETE,
        pFrom: from.as_ptr(),
        pTo: std::ptr::null(),
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_WANTNUKEWARNING | FOF_SILENT | FOF_NOERRORUI) as u16,
        fAnyOperationsAborted: 0,
        hNameMappings: std::ptr::null_mut(),
        lpszProgressTitle: std::ptr::null(),
    };
    let code = unsafe { SHFileOperationW(&mut operation) };
    if operation.fAnyOperationsAborted != 0 {
        Err(RecycleError::Cancelled)
    } else if code != 0 {
        Err(RecycleError::Failed(code))
    } else {
        Ok(())
    }
}

#[cfg(not(windows))]
pub fn check_available(_path: &Path, _bytes: u64, _longest_path: usize) -> Result<(), Message> {
    Err(msg!(RecycleNoBin))
}

#[cfg(not(windows))]
pub fn move_to_recycle_bin(_path: &Path) -> Result<(), RecycleError> {
    Err(RecycleError::Failed(-1))
}
