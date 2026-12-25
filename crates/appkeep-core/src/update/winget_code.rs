//! @file winget_code.rs
//! @brief winget 종료 코드와 HRESULT의 뜻 · 다음 행동
//!
//! 뜻은 winget-cli `returnCodes.md`(v1.30.320)와 Windows SDK `winerror.h`의 설명을 따른다. 표에 없는 코드는 추측하지 않는다.

use crate::message::Message;

/// 코드의 뜻과 다음 행동. 표에 없으면 `None`이다.
pub fn explain(code: i32) -> Option<(Message, Message)> {
    Some(match code as u32 {
        0x8A15_0006 => (msg!(WingetInstallerFailed), msg!(NextRetryOrInstallYourself)),
        0x8A15_0008 => (msg!(WingetDownloadFailed), msg!(NextCheckNetwork)),
        0x8A15_0010 => (msg!(WingetNoApplicableInstaller), msg!(NextUseOwnUpdater)),
        0x8A15_0011 => (msg!(WingetHashMismatch), msg!(NextWaitForCatalog)),
        0x8A15_0014 => (msg!(WingetPackageNotFound), msg!(NextUseOwnUpdater)),
        0x8A15_0019 => (msg!(WingetAdminRequired), msg!(NextRunAsAdminOrOwnUpdater)),
        0x8A15_002B => (msg!(WingetUpdateNotApplicable), msg!(NextRefreshList)),
        0x8A15_002D => (msg!(WingetSecurityCheckFailed), msg!(NextMaybeTampered)),
        0x8A15_002E => (msg!(WingetDownloadSizeMismatch), msg!(NextCheckNetwork)),
        0x8A15_0030 => (msg!(WingetUninstallFailed), msg!(NextRetryOrInstallYourself)),
        0x8A15_003A | 0x8A15_010F => (msg!(WingetBlockedByPolicy), msg!(NextAskPcAdmin)),
        0x8A15_0045 | 0x8A15_004B => (msg!(WingetSourceOpenFailed), msg!(NextCheckNetwork)),
        0x8A15_0049 => (msg!(WingetMsiFailed), msg!(NextRetryOrInstallYourself)),
        0x8A15_004F => (msg!(WingetNotNewer), msg!(NextRefreshList)),
        0x8A15_0050 => (msg!(WingetInstalledVersionUnknown), msg!(NextUseOwnUpdater)),
        0x8A15_0052 => (msg!(WingetPortableInstallFailed), msg!(NextCheckPermission)),
        0x8A15_0057 => (msg!(WingetPortableUninstallFailed), msg!(NextUseOwnUpdater)),
        0x8A15_0068 => (msg!(WingetPinned), msg!(NextRemovePin)),
        0x8A15_006D => (msg!(WingetServiceUnavailable), msg!(NextTryLater)),
        0x8A15_0104 | 0x8A15_0110 => (msg!(WingetDependencyMissing), msg!(NextCheckRequirements)),
        0x8A15_0105 | 0x8007_0070 => (msg!(WingetDiskFull), msg!(NextCheckDisk)),
        0x8A15_0106 => (msg!(WingetOutOfMemory), msg!(NextCloseAllAndRetry)),
        // 0x80072EE2 · 0x80072EE7 · 0x80072EFD는 응답 시간 초과 · 주소를 찾지 못함 · 연결하지 못함
        0x8A15_0107 | 0x8007_2EE2 | 0x8007_2EE7 | 0x8007_2EFD => (msg!(WingetNoNetwork), msg!(NextCheckNetwork)),
        0x8A15_0108 => (msg!(WingetContactSupport), msg!(NextUseOwnUpdater)),
        0x8A15_010D => (msg!(WingetOtherVersionInstalled), msg!(NextUpdateManually)),
        0x8A15_010E | 0x8007_3D06 => (msg!(WingetHigherVersionInstalled), msg!(NextRefreshList)),
        0x8A15_0113 => (msg!(WingetSystemNotSupported), msg!(NextCheckRequirements)),
        0x8A15_0114 => (msg!(WingetUpgradeDenied), msg!(NextUseOwnUpdater)),
        0x8A15_0115 => (msg!(WingetInstallerCustomError), msg!(NextRetryOrInstallYourself)),
        // 여기부터 Windows 오류(HRESULT)
        0x8007_0005 => (msg!(WingetAccessDenied), msg!(NextRunAsAdminOrOwnUpdater)),
        0x8007_3CF3 => (msg!(WingetPackageConflict), msg!(NextUseOwnUpdater)),
        0x8007_3CF6 => (msg!(WingetPackageNotRegistered), msg!(NextRebootAndRetry)),
        0x8007_3D28 => (msg!(WingetPackagedServiceNeedsAdmin), msg!(NextRunAsAdminOrOwnUpdater)),
        _ => return None,
    })
}

/// 설치 파일이나 패키지 목록을 받지 못한 코드. 네트워크가 실제로 끊겼는지는 따로 확인한다.
pub fn is_network_failure(code: i32) -> bool {
    matches!(
        code as u32,
        0x8A15_0008 | 0x8A15_0045 | 0x8A15_004B | 0x8A15_0107 | 0x8007_2EE2 | 0x8007_2EE7 | 0x8007_2EFD
    )
}

/// `--output-locale en-US` 출력에서 설치 파일이나 제거 프로그램이 돌려준 종료 코드를 읽는다.
pub fn installer_exit_code(output: &str) -> Option<String> {
    output.lines().rev().find_map(|line| {
        let (_, tail) = line.split_once("failed with exit code:")?;
        let code = tail.trim();
        (!code.is_empty() && code.chars().all(|c| c.is_ascii_hexdigit() || matches!(c, '-' | 'x'))).then(|| code.to_string())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::message::MessageCode;

    #[test]
    fn explains_the_codes_seen_on_a_real_pc_and_never_guesses() {
        let meaning = |code: u32| explain(code as i32).map(|(reason, next)| (reason.code, next.code));
        assert_eq!(
            meaning(0x8A15_0006),
            Some((MessageCode::WingetInstallerFailed, MessageCode::NextRetryOrInstallYourself))
        );
        assert_eq!(meaning(0x8A15_0114), Some((MessageCode::WingetUpgradeDenied, MessageCode::NextUseOwnUpdater)));
        assert_eq!(
            meaning(0x8007_3D28),
            Some((MessageCode::WingetPackagedServiceNeedsAdmin, MessageCode::NextRunAsAdminOrOwnUpdater))
        );
        assert_eq!(meaning(0x8A15_0014).map(|m| m.0), Some(MessageCode::WingetPackageNotFound));
        assert_eq!(meaning(0x8A15_0057).map(|m| m.0), Some(MessageCode::WingetPortableUninstallFailed));
        for unknown in [42, 0x8A15_0001, 0x8A15_FFFF, 0x8007_FFFF] {
            assert_eq!(meaning(unknown), None, "{unknown:08X}");
        }
    }

    #[test]
    fn reads_the_installer_exit_code_from_english_output() {
        let output = "Successfully verified installer hash\r\nStarting package install...\r\nInstaller failed with exit code: 2\r\n";
        assert_eq!(installer_exit_code(output).as_deref(), Some("2"));
        assert_eq!(installer_exit_code("Uninstall failed with exit code: -1073741510").as_deref(), Some("-1073741510"));
        assert_eq!(installer_exit_code("설치 프로그램이 실패했습니다: 2"), None);
        assert_eq!(installer_exit_code("Installer failed with exit code: see log"), None);
    }
}
