//! @file msi.rs
//! @brief 설치 위치가 등록되지 않은 Windows Installer(MSI) 프로그램의 파일 위치 읽기
//!
//! Windows Installer는 설치 위치를 등록하지 않아도 구성 요소마다 실제 파일 경로를 알고 있다. 설치 파일 사본의 구성 요소 목록을 읽어 하나씩 묻는다.

use std::path::PathBuf;

/// 구성 요소의 기준이 되는 설치된 파일의 경로. 제품을 찾지 못하거나 설치 파일 사본을 읽지 못하면 비어 있다.
#[cfg(windows)]
pub fn installed_files(product_code: &str) -> Vec<PathBuf> {
    let Some(package) = product_info(product_code, "LocalPackage") else {
        return Vec::new();
    };
    component_ids(&package)
        .iter()
        .filter_map(|id| component_path(product_code, id))
        // 레지스트리 값이 구성 요소의 기준이면 `22:\SOFTWARE\...` 형식으로 온다.
        .filter(|path| path.is_absolute() && path.is_file())
        .collect()
}

#[cfg(not(windows))]
pub fn installed_files(_product_code: &str) -> Vec<PathBuf> {
    Vec::new()
}

#[cfg(windows)]
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

#[cfg(windows)]
fn product_info(product_code: &str, property: &str) -> Option<String> {
    use windows_sys::Win32::System::ApplicationInstallationAndServicing::MsiGetProductInfoW;
    let mut buffer = [0u16; 1024];
    let mut len = buffer.len() as u32;
    let code = unsafe {
        MsiGetProductInfoW(wide(product_code).as_ptr(), wide(property).as_ptr(), buffer.as_mut_ptr(), &mut len)
    };
    (code == 0 && len > 0).then(|| String::from_utf16_lossy(&buffer[..len as usize]))
}

#[cfg(windows)]
fn component_ids(package: &str) -> Vec<String> {
    use windows_sys::Win32::System::ApplicationInstallationAndServicing::{
        MSIHANDLE, MsiCloseHandle, MsiDatabaseOpenViewW, MsiOpenDatabaseW, MsiRecordGetStringW, MsiViewExecute,
        MsiViewFetch,
    };
    let mut ids = Vec::new();
    // 세 번째 값 0은 `MSIDBOPEN_READONLY`이다.
    unsafe {
        let mut database: MSIHANDLE = 0;
        if MsiOpenDatabaseW(wide(package).as_ptr(), std::ptr::null(), &mut database) != 0 {
            return ids;
        }
        let mut view: MSIHANDLE = 0;
        let query = wide("SELECT `ComponentId` FROM `Component`");
        if MsiDatabaseOpenViewW(database, query.as_ptr(), &mut view) == 0 {
            if MsiViewExecute(view, 0) == 0 {
                let mut record: MSIHANDLE = 0;
                while MsiViewFetch(view, &mut record) == 0 {
                    let mut buffer = [0u16; 64];
                    let mut len = buffer.len() as u32;
                    if MsiRecordGetStringW(record, 1, buffer.as_mut_ptr(), &mut len) == 0 && len > 0 {
                        ids.push(String::from_utf16_lossy(&buffer[..len as usize]));
                    }
                    MsiCloseHandle(record);
                }
            }
            MsiCloseHandle(view);
        }
        MsiCloseHandle(database);
    }
    ids
}

#[cfg(windows)]
fn component_path(product_code: &str, component: &str) -> Option<PathBuf> {
    use windows_sys::Win32::System::ApplicationInstallationAndServicing::{INSTALLSTATE_LOCAL, MsiGetComponentPathW};
    let mut buffer = [0u16; 1024];
    let mut len = buffer.len() as u32;
    let state = unsafe {
        MsiGetComponentPathW(wide(product_code).as_ptr(), wide(component).as_ptr(), buffer.as_mut_ptr(), &mut len)
    };
    (state == INSTALLSTATE_LOCAL && len > 0).then(|| PathBuf::from(String::from_utf16_lossy(&buffer[..len as usize])))
}
