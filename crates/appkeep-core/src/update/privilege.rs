//! @file privilege.rs
//! @brief 설치 파일의 정보와 지금 권한만으로 관리자 권한이 필요한지 판정함(설치된 프로그램의 정보는 쓰지 않음)

use crate::message::Message;
use crate::model::{ElevationRequirement, InstallScope, InstallerFacts, InstallerFormat};

/// 실행할 설치 파일에서 알 수 있는 값
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InstallerProfile {
    /// 설치 파일이 설치하는 범위. 정보에 없으면 설치할 범위를 넣는다.
    pub scope: InstallScope,
    /// 모르면 `None`. 근거가 없으므로 막지 않는다.
    pub format: Option<InstallerFormat>,
    pub elevation: Option<ElevationRequirement>,
    pub packaged_service: bool,
}

impl InstallerProfile {
    pub fn new(facts: &InstallerFacts, target_scope: InstallScope) -> Self {
        // winget은 MSIX와 무설치의 정보에 적힌 범위를 쓰지 않는다.
        let listed = facts.listed_scope.filter(|_| {
            !matches!(facts.format, Some(InstallerFormat::Msix | InstallerFormat::Portable))
        });
        Self {
            scope: listed.unwrap_or(target_scope),
            format: facts.format,
            elevation: facts.elevation,
            packaged_service: facts.packaged_service,
        }
    }
}

/// 관리자 권한으로 실행해야 하는 이유
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdminNeed {
    /// MSIX에 Windows 서비스가 들어 있음
    PackagedService,
    /// 패키지 정보에 관리자 권한이 필요하다고 적혀 있거나, winget이 이 형식에 관리자 권한을 요구함
    Required,
    /// 모든 사용자용인데 설치 파일이 권한을 요청하는지 알 수 없음.
    /// 요청하지 않는 설치 파일은 이전 버전만 지우고 새 버전을 설치하지 못한 채 끝날 수 있다.
    Undeclared,
}

impl AdminNeed {
    pub fn message(self) -> Message {
        match self {
            AdminNeed::PackagedService => msg!(WingetPackagedServiceNeedsAdmin),
            AdminNeed::Required => msg!(AdminRequiredByPackage),
            AdminNeed::Undeclared => msg!(AdminUndeclared),
        }
    }
}

/// 지금 권한으로 실행하면 안 되는 이유. 그대로 실행해도 되면 `None`이다.
///
/// Windows Installer(`msi` · `wix`)와 WiX의 묶음 설치 파일(`burn`)은 뺀다. winget이 넘기는 `/passive`에서도
/// Windows Installer가 권한을 요청하고, 거절하면 설치 전 상태로 되돌리기 때문이다.
pub fn admin_need(profile: &InstallerProfile, running_as_admin: bool) -> Option<AdminNeed> {
    if running_as_admin {
        return None;
    }
    if profile.packaged_service {
        return Some(AdminNeed::PackagedService);
    }
    match profile.elevation {
        Some(ElevationRequirement::ElevationRequired) => return Some(AdminNeed::Required),
        Some(ElevationRequirement::ElevatesSelf | ElevationRequirement::ElevationProhibited) => return None,
        None => {}
    }
    match profile.format? {
        _ if profile.scope != InstallScope::Machine => None,
        InstallerFormat::WindowsInstaller | InstallerFormat::Burn | InstallerFormat::Msix => None,
        InstallerFormat::Portable => Some(AdminNeed::Required),
        InstallerFormat::Exe | InstallerFormat::Mixed => Some(AdminNeed::Undeclared),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn need(scope: InstallScope, format: InstallerFormat, elevation: Option<ElevationRequirement>, admin: bool) -> Option<AdminNeed> {
        admin_need(&InstallerProfile { scope, format: Some(format), elevation, packaged_service: false }, admin)
    }

    #[test]
    fn stops_only_what_may_fail_halfway_without_admin_rights() {
        use ElevationRequirement::*;
        use InstallScope::{Machine, Unknown, User};
        use InstallerFormat::*;
        assert_eq!(need(Machine, Exe, None, false), Some(AdminNeed::Undeclared));
        assert_eq!(need(Machine, Mixed, None, false), Some(AdminNeed::Undeclared));
        assert_eq!(need(Machine, Portable, None, false), Some(AdminNeed::Required));
        for format in [WindowsInstaller, Burn, Msix] {
            assert_eq!(need(Machine, format, None, false), None, "{format:?}");
        }
        for format in [WindowsInstaller, Burn, Exe, Msix, Portable, Mixed] {
            assert_eq!(need(Machine, format, Some(ElevationRequired), false), Some(AdminNeed::Required), "{format:?}");
            assert_eq!(need(Machine, format, Some(ElevatesSelf), false), None, "{format:?}");
            for scope in [User, Unknown] {
                assert_eq!(need(scope, format, None, false), None, "{format:?}");
            }
            for elevation in [None, Some(ElevationRequired)] {
                assert_eq!(need(Machine, format, elevation, true), None, "{format:?}");
            }
        }
        // 정보를 읽지 못했으면 막을 근거가 없다.
        let unread = InstallerProfile { scope: Machine, format: None, elevation: None, packaged_service: false };
        assert_eq!(admin_need(&unread, false), None);
        assert_eq!(admin_need(&InstallerProfile { packaged_service: true, ..unread }, false), Some(AdminNeed::PackagedService));
    }
}
