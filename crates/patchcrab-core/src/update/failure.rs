//! @file failure.rs
//! @brief 설치 파일의 종료 코드와 로그에서 설치하지 못한 이유를 찾는다
//!
//! 표에 있는 코드와 설치 파일이 스스로 적은 문장만 쓴다. 로그에는 성공한 조건도 적히므로, 같은 줄에 "필요하다"는
//! 말이 있을 때만 이유로 본다. 찾지 못하면 종료 코드만 알리고 추측하지 않는다.

use crate::diagnostics::redact::Redactor;
use crate::message::Message;
use crate::update::{HistoryOutcome, InstallState};
use crate::update::runner::UpdateItemResult;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;
use std::sync::LazyLock;
use std::time::SystemTime;

const MAX_LOG_BYTES: u64 = 16 * 1024 * 1024;
const MAX_DETAIL: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureCode {
    /// 런타임처럼 먼저 설치해야 하는 구성 요소가 없음
    MissingComponent,
    DiskFull,
    AccessDenied,
    /// 다른 설치 작업이 진행 중임
    InstallerBusy,
    OtherVersionInstalled,
    BlockedByPolicy,
    /// Windows 버전이나 프로세서가 맞지 않음
    SystemNotSupported,
    DamagedInstaller,
    /// 위의 어느 것도 아니지만 설치 파일이 이유를 문장으로 남김
    StatedByInstaller,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureSource {
    ExitCode,
    InstallerLog,
}

/// 설치하지 못한 이유
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstallFailure {
    pub code: FailureCode,
    /// 먼저 설치해야 하는 구성 요소의 이름. 예: `.NET 11 Desktop Runtime (x64)`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub component: Option<String>,
    /// 구성 요소를 받는 공식 페이지. 로그에 적힌 주소는 쓰지 않는다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub component_url: Option<String>,
    /// 근거로 삼은 로그의 한 줄. 외부 프로그램이 쓴 글이며, 사용자 이름과 경로는 가린다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    pub source: FailureSource,
    pub message: String,
    pub message_i18n: Message,
    pub next_action: String,
    pub next_action_i18n: Message,
}

impl InstallFailure {
    fn new(code: FailureCode, source: FailureSource, message: Message, next: Message) -> Self {
        Self {
            code,
            component: None,
            component_url: None,
            detail: None,
            source,
            message: message.to_string(),
            message_i18n: message,
            next_action: next.to_string(),
            next_action_i18n: next,
        }
    }

    fn of(code: FailureCode, source: FailureSource) -> Self {
        let (message, next) = match code {
            FailureCode::DiskFull => (msg!(FailureInstallerDiskFull), msg!(NextFreeSpaceRetry)),
            FailureCode::AccessDenied => (msg!(FailureInstallerAccessDenied), msg!(NextCheckPermission)),
            FailureCode::InstallerBusy => (msg!(FailureInstallerBusy), msg!(NextWaitInstall)),
            FailureCode::OtherVersionInstalled => (msg!(FailureInstallerOtherVersion), msg!(NextUpdateManually)),
            FailureCode::BlockedByPolicy => (msg!(FailureInstallerPolicy), msg!(NextAskPcAdminInstall)),
            FailureCode::SystemNotSupported => (msg!(FailureInstallerUnsupported), msg!(NextCheckRequirements)),
            FailureCode::DamagedInstaller => (msg!(FailureInstallerDamaged), msg!(NextRetryInstall)),
            FailureCode::MissingComponent | FailureCode::StatedByInstaller => {
                unreachable!("이름이나 문장이 있어야 하는 이유")
            }
        };
        Self::new(code, source, message, next)
    }

    fn component(name: String, url: Option<&str>, source: FailureSource) -> Self {
        Self {
            component_url: url.map(Into::into),
            ..Self::new(
                FailureCode::MissingComponent,
                source,
                msg!(FailureNeedsComponent, component = &name),
                msg!(NextInstallComponent, component = &name),
            )
        }
        .named(name)
    }

    fn named(mut self, name: String) -> Self {
        self.component = Some(name);
        self
    }

    fn with_detail(mut self, line: &str, redactor: &Redactor) -> Self {
        self.detail = Some(shorten(&redactor.apply(line).text));
        self
    }
}

fn shorten(text: &str) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() <= MAX_DETAIL { text } else { text.chars().take(MAX_DETAIL).chain(['…']).collect() }
}

const DOTNET_URL: &str = "https://dotnet.microsoft.com/download/dotnet";
const VC_REDIST_URL: &str = "https://learn.microsoft.com/cpp/windows/latest-supported-vc-redist";
const WEBVIEW2_URL: &str = "https://developer.microsoft.com/microsoft-edge/webview2/";

/// 뜻이 하나로 정해진 종료 코드만 다룬다. 1603과 1은 "실패"라는 뜻뿐이라 로그를 봐야 한다.
/// Windows Installer 코드는 Microsoft의 `error-codes`, .NET 코드는 dotnet/runtime `error_codes.h`를 따른다.
/// 5는 "접근 거부"이지만 Inno Setup에서는 사용자가 취소했다는 뜻이라 넣지 않는다.
pub fn from_exit_code(code: i32) -> Option<InstallFailure> {
    let found = |code| Some(InstallFailure::of(code, FailureSource::ExitCode));
    match code as u32 {
        112 | 0x8007_0070 => found(FailureCode::DiskFull),
        0x8007_0005 => found(FailureCode::AccessDenied),
        1618 | 0x8007_0652 => found(FailureCode::InstallerBusy),
        1638 | 0x8007_0666 => found(FailureCode::OtherVersionInstalled),
        1625 | 1643 | 0x8007_0659 => found(FailureCode::BlockedByPolicy),
        1633 | 216 | 0x8007_0661 => found(FailureCode::SystemNotSupported),
        1619 | 1620 | 0x8007_0653 | 0x8007_0654 => found(FailureCode::DamagedInstaller),
        // CoreHostLibMissingFailure · FrameworkMissingFailure. 버전은 코드로 알 수 없다.
        0x8000_8083 | 0x8000_8096 => {
            Some(InstallFailure::component(".NET Runtime".into(), Some(DOTNET_URL), FailureSource::ExitCode))
        }
        // STATUS_DLL_NOT_FOUND. 어느 파일이 없는지 알 수 없어 이름을 정하지 않는다.
        _ => None,
    }
}

/// 조건을 갖추지 못했다는 말. "found"나 "detected"처럼 갖추었다는 말에는 맞지 않는다.
static DEMAND: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)\b(requires?|required|needs?|(must|should) (first )?(be )?install(ed)?|(is|are|was|were) (missing|not (installed|found|present|detected))|",
        r"not installed|could not find|cannot find|install the (missing|required)|please (first )?(download|install))\b|필요|설치되어 있지 않|必要|インストールされていません"
    ))
    .unwrap()
});
/// 조건을 갖추었거나 이유가 아닌 줄
static NOT_A_REASON: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)(reboot|restart)( is)? (not )?required|requires? (a )?(reboot|restart|elevation)|no longer (required|needed)|not required|",
        r"(is|are) already (installed|present)|evaluates to true|detected package|return value [012]\b|property\(|^\s*property |skipping"
    ))
    .unwrap()
});
static DOTNET_FRAMEWORK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\.net framework\s*(?:version )?v?(\d(?:\.\d+){0,2})?").unwrap());
static DOTNET: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)(?:microsoft )?(?:\.net(?: core)?|asp\.net core|windowsdesktop)\s*(?:v|version )?(\d+(?:\.\d+){0,2})?",
        r"[^.;\r\n]{0,24}?(desktop|asp\.net|hosting)?\s*(?:runtime|sdk|hosting bundle)(?:[ ,]*(?:v|version )?(\d+(?:\.\d+){0,2}))?"
    ))
    .unwrap()
});
static VC_REDIST: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(visual c\+\+|vc\+\+|vcredist|vc_redist|vcruntime\d+(_\d)?\.dll|msvcp\d+\.dll)").unwrap());
static WEBVIEW2: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)webview ?2").unwrap());
static ARCH: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\b(x64|x86|arm64)\b").unwrap());
static SYSTEM: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\bwindows (7|8|8\.1|10|11|server|version|build)\b|64-bit (version of )?(windows|operating system)|operating system").unwrap()
});
static DISK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(not enough|insufficient|out of) (free )?(disk )?space|disk (is )?full|there is not enough space on the disk").unwrap()
});
static DENIED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)error 0x80070005|\b(error|failed)\b.{0,80}\baccess (is )?denied\b|insufficient privileges|does not have sufficient (access )?privileges").unwrap()
});
static NEWER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)a (newer|later|higher) version .{0,80}(already )?(installed|found|detected)").unwrap());
/// 로그의 줄 앞에 붙는 시각과 프로세스 번호: Burn `[1A2C:0B10][2026-12-26T12:00:00]e000: `, MSI `MSI (s) (9C:48) [12:00:00:123]: `, Inno `2026-12-26 12:00:00.123   `
static PREFIX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"^\s*(\[[0-9A-F]+:[0-9A-F]+\]\[[^\]]+\][a-z]\d{3}: |MSI \([a-z]\) \([^)]*\) \[[^\]]*\]: |\d{4}-\d\d-\d\d \d\d:\d\d:\d\d(\.\d+)?\s+)",
        r"?(Product: .{1,120}? -- )?((Error|Fatal|Warning) (0x[0-9a-f]+|\d+)?[.:]\s*)*(Message(Box)?[^:]{0,40}:\s*)?"
    ))
    .unwrap()
});

fn runtime_name(line: &str) -> Option<(String, &'static str)> {
    let arch = ARCH.find(line).map(|m| format!(" ({})", m.as_str().to_ascii_lowercase())).unwrap_or_default();
    if let Some(found) = DOTNET_FRAMEWORK.captures(line) {
        let version = found.get(1).map(|v| format!(" {}", v.as_str())).unwrap_or_default();
        return Some((format!(".NET Framework{version}"), "https://dotnet.microsoft.com/download/dotnet-framework"));
    }
    if let Some(found) = DOTNET.captures(line) {
        let version = found.get(1).or(found.get(3)).map(|v| format!(" {}", v.as_str())).unwrap_or_default();
        let lower = line.to_ascii_lowercase();
        let kind = match () {
            _ if lower.contains("desktop") => "Desktop Runtime",
            _ if lower.contains("asp") => "ASP.NET Core Runtime",
            _ if lower.contains("sdk") => "SDK",
            _ => "Runtime",
        };
        return Some((format!(".NET{version} {kind}{arch}"), DOTNET_URL));
    }
    if VC_REDIST.is_match(line) {
        return Some((format!("Microsoft Visual C++ Redistributable{arch}"), VC_REDIST_URL));
    }
    WEBVIEW2.is_match(line).then(|| ("Microsoft Edge WebView2 Runtime".into(), WEBVIEW2_URL))
}

/// 로그에서 이유를 찾는다. 끝에 가까운 줄이 실제로 멈춘 이유에 가까우므로 뒤에서부터 본다.
pub fn from_log(text: &str, redactor: &Redactor) -> Option<InstallFailure> {
    let clean = |line: &str| PREFIX.replace(line, "").trim().trim_matches(['\'', '"']).to_string();
    let lines: Vec<String> = text.lines().filter(|line| line.len() <= 2000).map(clean).filter(|line| !line.is_empty()).collect();
    let demands = || lines.iter().rev().filter(|line| DEMAND.is_match(line) && !NOT_A_REASON.is_match(line));
    let source = FailureSource::InstallerLog;
    let known = |pattern: &Regex, code| {
        // 오류 번호는 앞부분을 떼기 전의 줄에 있다.
        let line = text.lines().rev().find(|line| line.len() <= 2000 && pattern.is_match(line))?;
        Some(InstallFailure::of(code, source).with_detail(&clean(line), redactor))
    };
    demands()
        .find_map(|line| {
            let (name, url) = runtime_name(line)?;
            Some(InstallFailure::component(name, Some(url), source).with_detail(line, redactor))
        })
        .or_else(|| known(&DISK, FailureCode::DiskFull))
        .or_else(|| known(&NEWER, FailureCode::OtherVersionInstalled))
        .or_else(|| {
            let line = demands().find(|line| SYSTEM.is_match(line))?;
            Some(InstallFailure::of(FailureCode::SystemNotSupported, source).with_detail(line, redactor))
        })
        .or_else(|| known(&DENIED, FailureCode::AccessDenied))
        .or_else(|| stated(text, redactor))
}

/// Windows Installer가 `제품: 이름 -- 문장`으로 남긴 글. 설치 파일이 화면에 띄우려던 문장이라 그대로 알린다.
fn stated(text: &str, redactor: &Redactor) -> Option<InstallFailure> {
    static PRODUCT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"Product: .{1,120}? -- (.+)$").unwrap());
    let ignored = ["Installation failed", "Installation operation failed", "Configuration failed", "Removal", "Installation completed", "Configuration completed"];
    let line = text.lines().rev().find_map(|line| {
        let said = PRODUCT.captures(line)?.get(1)?.as_str().trim();
        (said.len() > 12 && !ignored.iter().any(|skip| said.starts_with(skip))).then_some(said)
    })?;
    let detail = shorten(&redactor.apply(line).text);
    let failure = InstallFailure::new(
        FailureCode::StatedByInstaller,
        FailureSource::InstallerLog,
        msg!(FailureInstallerStated, detail = &detail),
        msg!(NextFollowInstaller),
    );
    Some(InstallFailure { detail: Some(detail), ..failure })
}

/// Windows Installer의 `/L*V` 로그는 UTF-16이고, 다른 설치 파일은 UTF-8이나 PC의 글자표를 쓴다.
pub(crate) fn read_log(path: &Path) -> Option<String> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_LOG_BYTES {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    Some(match bytes.strip_prefix(&[0xFF, 0xFE]) {
        Some(wide) => {
            let units: Vec<u16> = wide.as_chunks::<2>().0.iter().map(|unit| u16::from_le_bytes(*unit)).collect();
            String::from_utf16_lossy(&units)
        }
        None => String::from_utf8_lossy(&bytes).into_owned(),
    })
}

/// 설치하는 동안 임시 폴더에 새로 생긴 로그 가운데 이 설치 파일의 것. 다른 프로그램의 로그와 섞이지 않게 파일 이름이 적힌 것만 고른다.
/// Burn으로 만든 설치 파일은 따로 요청하지 않아도 이곳에 로그를 남기고, 함께 설치하는 MSI의 로그는 이름 뒤에 `_000_`을 붙인다.
pub(crate) fn temp_logs(dir: &Path, began: SystemTime, installer: &str) -> Vec<String> {
    const MAX_FILES: usize = 50;
    let installer = installer.to_lowercase();
    let recent: Vec<(String, String)> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|ext| ext.eq_ignore_ascii_case("log")))
        .filter(|e| e.metadata().and_then(|m| m.modified()).is_ok_and(|at| at >= began))
        .take(MAX_FILES)
        .filter_map(|e| Some((e.path().file_stem()?.to_string_lossy().into_owned(), read_log(&e.path())?)))
        .collect();
    let mine: Vec<&String> =
        recent.iter().filter(|(_, text)| text.to_lowercase().contains(&installer)).map(|(stem, _)| stem).collect();
    recent.iter().filter(|(stem, _)| mine.iter().any(|own| stem.starts_with(own.as_str()))).map(|(_, text)| text.clone()).collect()
}

/// 로그에 적힌 이유가 종료 코드보다 자세하므로 먼저 본다.
pub fn explain(exit_code: Option<i32>, logs: &[String], redactor: &Redactor) -> Option<InstallFailure> {
    logs.iter().find_map(|text| from_log(text, redactor)).or_else(|| from_exit_code(exit_code?))
}

/// 종료 코드만 알리던 결과를 찾은 이유로 바꾼다. 취소, 권한, 백신처럼 이미 이유가 정해진 결과는 그대로 둔다.
/// 다음 할 일은 찾은 이유의 것으로 바꾼다. 다만 이전 버전이 삭제된 결과는 남은 파일을 먼저 옮기라는 안내가 앞서므로 바꾸지 않는다.
pub(crate) fn apply(result: UpdateItemResult, failure: Option<InstallFailure>) -> UpdateItemResult {
    use crate::message::MessageCode as Code;
    let Some(failure) = failure.filter(|_| result.outcome == HistoryOutcome::Failed && result.block_code.is_none()) else {
        return result;
    };
    if result.install_state == Some(InstallState::Removed) {
        return UpdateItemResult { failure: Some(failure), ..result };
    }
    let generic = result.reason_i18n.as_ref().is_some_and(|reason| {
        [
            Code::ResultInstallNotFinished,
            Code::ResultVersionNotConfirmed,
            Code::ResultWingetFailed,
            Code::ResultWingetExplained,
            Code::ResultWingetExplainedInstaller,
        ]
        .contains(&reason.code)
    });
    let result = match generic {
        true => UpdateItemResult { reason: failure.message.clone(), reason_i18n: Some(failure.message_i18n.clone()), ..result },
        false => result,
    };
    UpdateItemResult {
        next_action: Some(failure.next_action.clone()),
        next_action_i18n: Some(failure.next_action_i18n.clone()),
        // 이유를 없애기 전에는 다시 해도 같은 곳에서 멈춘다.
        retry_recommended: failure.code == FailureCode::InstallerBusy,
        failure: Some(failure),
        ..result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(log: &str) -> Option<(FailureCode, Option<String>)> {
        from_log(log, &Redactor::default()).map(|f| (f.code, f.component))
    }

    fn needs(name: &str) -> Option<(FailureCode, Option<String>)> {
        Some((FailureCode::MissingComponent, Some(name.into())))
    }

    #[test]
    fn names_the_runtime_an_installer_asked_for() {
        // 실제로 1603으로 끝난 설치의 문장
        let msi = "MSI (s) (9C:48) [12:00:00:123]: Product: CapFrameX -- CapFrameX requires the .NET 11 Desktop Runtime (x64). Please install it first.\r\n\
                   MSI (s) (9C:48) [12:00:00:125]: Product: CapFrameX -- Installation failed.\r\n\
                   MSI (s) (9C:48) [12:00:00:126]: Windows Installer installed the product. Installation success or error status: 1603.";
        assert_eq!(read(msi), needs(".NET 11 Desktop Runtime (x64)"));
        let failure = from_log(msi, &Redactor::default()).unwrap();
        assert_eq!(failure.component_url.as_deref(), Some(DOTNET_URL));
        assert_eq!(failure.detail.as_deref(), Some("CapFrameX requires the .NET 11 Desktop Runtime (x64). Please install it first."));

        for (line, name) in [
            ("[1A2C:0B10][2026-12-26T12:00:00]e000: Error 0x81f40001: Microsoft .NET Runtime 9.0.4 (x86) must be installed", ".NET 9.0.4 Runtime (x86)"),
            ("This application requires .NET Framework 4.8 or later.", ".NET Framework 4.8"),
            ("2026-12-26 12:00:00.123   Message box (OK): Microsoft Visual C++ 2015-2022 Redistributable (x64) is not installed", "Microsoft Visual C++ Redistributable (x64)"),
            ("The program can't start: VCRUNTIME140_1.dll was not found", "Microsoft Visual C++ Redistributable"),
            ("WebView2 Runtime is required to run this application", "Microsoft Edge WebView2 Runtime"),
            ("You must install .NET Desktop Runtime 8.0.11 to run this application.", ".NET 8.0.11 Desktop Runtime"),
        ] {
            assert_eq!(read(line), needs(name), "{line}");
        }
    }

    #[test]
    fn a_met_condition_is_not_a_reason() {
        for line in [
            "Detected package: DotNetDesktopRuntime11, state: Present",
            ".NET 11 Desktop Runtime (x64) is already installed",
            "Checking for .NET 11 Desktop Runtime",
            "Condition '.NET 8 Desktop Runtime required' evaluates to true",
            "Property(S): WIX_IS_NETFRAMEWORK_48_REQUIRED = 1",
            "Reboot required: no",
            "",
        ] {
            assert_eq!(read(line), None, "{line}");
        }
    }

    #[test]
    fn reads_other_reasons_and_hides_the_user_name() {
        for (line, code) in [
            ("Error 1601. Out of disk space -- Volume: 'C:'; required space: 100 KB", FailureCode::DiskFull),
            ("A newer version of Sample is already installed.", FailureCode::OtherVersionInstalled),
            ("Sample requires Windows 11 version 24H2 or newer", FailureCode::SystemNotSupported),
            ("Error 0x80070005: Failed to create folder", FailureCode::AccessDenied),
            ("MSI (s) (01:02) [1:2:3]: Product: Sample -- The license file could not be verified by the vendor.", FailureCode::StatedByInstaller),
        ] {
            assert_eq!(read(line).map(|f| f.0), Some(code), "{line}");
        }
        let line = r"Error 0x80070005: Failed to open C:\Users\someone\AppData\x.dll, access denied";
        let detail = from_log(line, &Redactor::default()).unwrap().detail.unwrap();
        assert!(!detail.contains("someone"), "{detail}");
    }

    #[test]
    fn explains_only_exit_codes_with_one_meaning() {
        let code = |n: u32| from_exit_code(n as i32).map(|f| f.code);
        assert_eq!(code(1618), Some(FailureCode::InstallerBusy));
        assert_eq!(code(0x8000_8096), Some(FailureCode::MissingComponent));
        assert_eq!(code(0x8007_0070), Some(FailureCode::DiskFull));
        for unclear in [0, 1, 2, 5, 1603, 3010, 0xC000_0135] {
            assert_eq!(code(unclear), None, "{unclear}");
        }
        // 로그의 이유가 종료 코드보다 먼저다.
        let logs = ["Sample requires .NET 10 Runtime".to_string()];
        assert_eq!(explain(Some(1618), &logs, &Redactor::default()).unwrap().component.as_deref(), Some(".NET 10 Runtime"));
    }

    #[test]
    fn reads_only_the_logs_this_installer_wrote() {
        let dir = tempfile::tempdir().unwrap();
        let put = |name: &str, text: &str| fs::write(dir.path().join(name), text).unwrap();
        let began = SystemTime::now() - std::time::Duration::from_secs(1);
        put("Sample_20261226.log", r"path: C:\temp\Sample-Setup.exe");
        put("Sample_20261226_000_Main.log", "Sample requires .NET 10 Runtime");
        put("Other_20261226.log", "Other requires .NET 9 Runtime");
        let logs = temp_logs(dir.path(), began, "sample-setup.exe");
        assert_eq!(logs.len(), 2);
        assert_eq!(explain(Some(1603), &logs, &Redactor::default()).unwrap().component.as_deref(), Some(".NET 10 Runtime"));
        assert!(temp_logs(dir.path(), SystemTime::now() + std::time::Duration::from_secs(60), "sample-setup.exe").is_empty());
    }

    #[test]
    fn reads_the_wide_text_of_windows_installer() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("msi.log");
        let wide: Vec<u8> = [0xFF, 0xFE].into_iter().chain("요구 사항 requires".encode_utf16().flat_map(u16::to_le_bytes)).collect();
        fs::write(&path, wide).unwrap();
        assert_eq!(read_log(&path).as_deref(), Some("요구 사항 requires"));
        assert_eq!(read_log(&dir.path().join("none.log")), None);
    }
}
