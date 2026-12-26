//! @file portable_entry.rs
//! @brief 제거 목록의 등록에서 winget 무설치 패키지의 파일 해시와 MSI의 설치 언어를 읽음(읽기만 함)

use crate::update::verify;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// winget이 무설치 패키지를 설치할 때 등록해 둔 실행 파일과 그때의 해시
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortableRecord {
    pub target: PathBuf,
    pub sha256: String,
}

/// 등록 하나에서 업데이트하기 전에 알아야 하는 값
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EntryDetails {
    /// winget은 업데이트할 때 이 해시와 다르면 0x8A150057로 멈춘다.
    pub portable: Option<PortableRecord>,
    /// MSI로 설치한 언어(`ko-KR`)
    pub language: Option<String>,
}

pub type ReadDetails = Arc<dyn Fn(&str) -> EntryDetails + Send + Sync>;

/// 설치한 뒤 실행 파일이 바뀐 무설치 프로그램. 스스로 업데이트하는 프로그램이 이렇게 된다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModifiedPortable {
    pub file: String,
    /// 지금 파일의 버전. 읽지 못하면 없다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

impl EntryDetails {
    /// 파일이 없거나 읽지 못하면 바뀌었다고 하지 않는다. 등록이 폴더를 가리키는 패키지는 winget도 파일마다 따로 확인한다.
    pub fn modified(&self) -> Option<ModifiedPortable> {
        let record = self.portable.as_ref()?;
        let actual = record.target.is_file().then(|| verify::compute_file_sha256(&record.target).ok()).flatten()?;
        (!actual.eq_ignore_ascii_case(&record.sha256)).then(|| ModifiedPortable {
            file: record.target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            version: super::pe_version::read_pe_metadata(Path::new(&record.target)).and_then(|m| m.best_version()),
        })
    }
}

/// 설치된 언어와 맞는 설치 파일이 새 버전에 없는지 확인한다. 언어가 적히지 않은 설치 파일은 어느 언어에나 맞는다.
/// winget은 언어가 같으면(`en-US`와 `en-GB`) 지역이 달라도 맞는 것으로 본다. 맞지 않으면 새 설치 파일의 언어를 돌려준다.
pub fn other_language(installed: Option<&str>, offered: &[String]) -> Option<String> {
    let language = |tag: &str| tag.split('-').next().unwrap_or_default().to_ascii_lowercase();
    let installed = language(installed?);
    let first = offered.first()?;
    (!installed.is_empty() && offered.iter().all(|tag| !tag.is_empty() && language(tag) != installed)).then(|| first.clone())
}

#[cfg(windows)]
pub fn read(arp_id: &str) -> EntryDetails {
    use super::registry::{open_uninstall_key, read_reg_str};
    let Some(key) = open_uninstall_key(arp_id) else {
        return EntryDetails::default();
    };
    let is_portable = read_reg_str(&key, "WinGetInstallerType").is_some_and(|t| t.eq_ignore_ascii_case("portable"));
    let portable = is_portable.then(|| read_reg_str(&key, "TargetFullPath").zip(read_reg_str(&key, "SHA256"))).flatten();
    EntryDetails {
        portable: portable.map(|(target, sha256)| PortableRecord { target: target.into(), sha256 }),
        language: key.get_value::<u32, _>("Language").ok().and_then(locale_name),
    }
}

#[cfg(windows)]
fn locale_name(id: u32) -> Option<String> {
    use windows_sys::Win32::Globalization::LCIDToLocaleName;
    let mut buffer = [0u16; 85];
    let length = unsafe { LCIDToLocaleName(id, buffer.as_mut_ptr(), buffer.len() as i32, 0) };
    // 0은 언어를 정하지 않은 설치 파일이다. 이때 돌려주는 사용자 기본 언어를 설치 언어로 보면 안 된다.
    (id != 0 && length > 1).then(|| String::from_utf16_lossy(&buffer[..length as usize - 1]))
}

#[cfg(not(windows))]
pub fn read(_arp_id: &str) -> EntryDetails {
    EntryDetails::default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_different_region_is_the_same_language_and_an_unnamed_installer_fits_all() {
        let offered = |tags: &[&str]| tags.iter().map(|t| t.to_string()).collect::<Vec<_>>();
        assert_eq!(other_language(Some("ko-KR"), &offered(&["en-US"])).as_deref(), Some("en-US"));
        assert_eq!(other_language(Some("en-GB"), &offered(&["en-US"])), None);
        assert_eq!(other_language(Some("ko-KR"), &offered(&["en-US", "ko-KR"])), None);
        assert_eq!(other_language(Some("ko-KR"), &offered(&["en-US", ""])), None);
        assert_eq!(other_language(Some("ko-KR"), &[]), None);
        assert_eq!(other_language(None, &offered(&["en-US"])), None);
    }

    #[cfg(windows)]
    #[test]
    fn reads_the_language_of_an_msi() {
        assert_eq!(locale_name(1042).as_deref(), Some("ko-KR"));
        assert_eq!((locale_name(0), locale_name(0xFFFF_FFFF)), (None, None));
    }
}
