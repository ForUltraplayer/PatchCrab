//! @file drivers.rs
//! @brief 등록된 드라이버 서비스를 읽어 프로그램의 드라이버와 삭제 예약을 찾음

use crate::model::AppEntry;
use crate::status::is_driver_entry;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// 커널에서 실행되는 드라이버의 서비스 등록
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DriverService {
    pub name: String,
    /// 삭제가 예약되어 다시 시작해야 없어짐. 그 전에는 같은 이름으로 다시 설치할 수 없다.
    pub delete_pending: bool,
}

pub type ReadDrivers = Arc<dyn Fn() -> Vec<DriverService> + Send + Sync>;

#[cfg(windows)]
pub fn list() -> Vec<DriverService> {
    use winreg::RegKey;
    use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ};
    const KERNEL_AND_FILE_SYSTEM_DRIVERS: u32 = 0x1 | 0x2;
    let Ok(services) =
        RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey_with_flags(r"SYSTEM\CurrentControlSet\Services", KEY_READ)
    else {
        return Vec::new();
    };
    services
        .enum_keys()
        .flatten()
        .filter_map(|name| {
            let key = services.open_subkey_with_flags(&name, KEY_READ).ok()?;
            let kind: u32 = key.get_value("Type").ok()?;
            (kind & KERNEL_AND_FILE_SYSTEM_DRIVERS != 0).then(|| DriverService {
                delete_pending: key.get_value::<u32, _>("DeleteFlag").is_ok_and(|flag| flag != 0),
                name,
            })
        })
        .collect()
}

#[cfg(not(windows))]
pub fn list() -> Vec<DriverService> {
    Vec::new()
}

/// 다시 시작할 때 Windows가 바꾸거나 지울 파일의 목록. 드라이버를 설치하면 여기에 등록될 때가 있다.
#[cfg(windows)]
pub fn pending_files() -> Vec<String> {
    use winreg::RegKey;
    use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ};
    RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(r"SYSTEM\CurrentControlSet\Control\Session Manager", KEY_READ)
        .and_then(|key| key.get_value::<Vec<String>, _>("PendingFileRenameOperations"))
        .unwrap_or_default()
}

#[cfg(not(windows))]
pub fn pending_files() -> Vec<String> {
    Vec::new()
}

pub type ReadPendingFiles = Arc<dyn Fn() -> Vec<String> + Send + Sync>;

/// 설치하기 전후의 상태. 다시 시작해야 새 드라이버가 적용되는지 비교한다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriverState {
    pub services: Vec<DriverService>,
    pub pending_files: Vec<String>,
}

impl DriverState {
    /// 설치하는 동안 드라이버 파일의 교체나 이 프로그램의 드라이버 삭제가 새로 예약되었으면 참이다.
    pub fn needs_restart(&self, app: &AppEntry, after: &DriverState) -> bool {
        let is_driver_file = |path: &String| {
            let path = path.to_lowercase();
            [".sys", r"\driverstore\", r"\drivers\"].iter().any(|part| path.contains(part))
        };
        let scheduled = after.pending_files.iter().filter(|f| is_driver_file(f)).any(|f| !self.pending_files.contains(f));
        let before = pending_deletion(app, &self.services);
        scheduled || pending_deletion(app, &after.services).iter().any(|name| !before.contains(name))
    }
}

fn normalize(name: &str) -> String {
    name.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// 이름에 드라이버라고 적혀 있거나, 프로그램과 이름이 같은 드라이버 서비스를 등록한 프로그램
pub fn is_driver(app: &AppEntry, services: &[DriverService]) -> bool {
    is_driver_entry(app) || {
        let names = own_names(app);
        services.iter().any(|s| names.contains(&normalize(&s.name)))
    }
}

fn own_names(app: &AppEntry) -> Vec<String> {
    let key = app.registry_arp_id.as_deref().and_then(|id| id.rsplit('\\').next());
    [Some(app.name.as_str()), key].into_iter().flatten().map(normalize).filter(|n| n.len() >= 4).collect()
}

/// 드라이버 이름의 앞부분에 흔한 제조사 이름. 같은 회사의 다른 드라이버와 구분할 수 없어 첫 단어로 비교하지 않는다.
const MAKERS: [&str; 17] = [
    "microsoft", "windows", "intel", "nvidia", "realtek", "qualcomm", "logitech", "broadcom", "mediatek", "samsung",
    "synaptics", "asus", "dell", "lenovo", "gigabyte", "razer", "corsair",
];

/// 이 프로그램의 드라이버 가운데 삭제가 예약된 것.
/// 드라이버 파일은 Windows 폴더에 있어 위치로는 알 수 없으므로, 서비스 이름이 프로그램 이름의 첫 단어로 시작하는지 본다.
pub fn pending_deletion(app: &AppEntry, services: &[DriverService]) -> Vec<String> {
    let names = own_names(app);
    let first = app.name.split(|c: char| !c.is_alphanumeric()).find(|w| !w.is_empty()).map(normalize);
    let first = first.filter(|w| w.chars().count() >= 4 && !MAKERS.contains(&w.as_str()));
    services
        .iter()
        .filter(|s| s.delete_pending)
        .filter(|s| {
            let service = normalize(&s.name);
            names.contains(&service) || first.as_ref().is_some_and(|w| service.starts_with(w))
        })
        .map(|s| s.name.clone())
        .collect()
}
