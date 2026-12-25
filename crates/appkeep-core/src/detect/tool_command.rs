//! @file tool_command.rs
//! @brief npm · uv 명령 위치 확인과 창 없는 읽기 전용 실행

use crate::model::{PackageInfo, PackageManager, ToolScanErrorCode};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::process::Command;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const COMMAND_TIMEOUT: Duration = Duration::from_secs(15);

/// 전역 도구 한 개의 탐지 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolRawEntry {
    pub info: PackageInfo,
    pub version: Option<String>,
    pub install_path: PathBuf,
}

/// 관리 도구 하나의 탐지 결과. 도구가 설치되지 않았으면 빈 목록이고 오류도 없다.
#[derive(Debug, Default)]
pub struct ToolScan {
    pub entries: Vec<ToolRawEntry>,
    pub error: Option<ToolScanErrorCode>,
}

impl ToolScan {
    pub fn failed(code: ToolScanErrorCode) -> Self {
        Self {
            entries: Vec::new(),
            error: Some(code),
        }
    }
}

pub fn new_info(manager: PackageManager, name: String, origin: crate::model::PackageOrigin) -> PackageInfo {
    PackageInfo {
        manager,
        name,
        origin,
        latest_version: None,
        published_at: None,
        age_days: None,
        checked_at: None,
        lookup_error: None,
        update_command: None,
        command_unavailable: None,
        command_parts: None,
    }
}

/// 정확한 버전을 설치하는 인자. 이름 · 버전 · 옵션은 정해진 글자만 허용하며 셸을 거치지 않고 나누어 전달한다.
///
/// 형식은 격리 폴더에서 npm 12.1.0과 uv 0.10.9로 실행해 확인했다.
pub fn install_args(pkg: &PackageInfo, version: &str) -> Option<Vec<String>> {
    let safe_version = version.starts_with(|c: char| c.is_ascii_digit())
        && version.chars().all(|c| c.is_ascii_alphanumeric() || ".+_-".contains(c));
    if !safe_version {
        return None;
    }
    let owned = |items: &[&str]| items.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    match pkg.manager {
        PackageManager::Npm => super::npm::is_safe_package_name(&pkg.name)
            .then(|| owned(&["install", "-g", &format!("{}@{version}", pkg.name)])),
        PackageManager::Uv => {
            if !super::uv::is_safe_package_name(&pkg.name) {
                return None;
            }
            let parts = pkg.command_parts.as_ref()?;
            let extras = if parts.extras.is_empty() {
                String::new()
            } else {
                format!("[{}]", parts.extras.join(","))
            };
            let mut args = owned(&["tool", "install", &format!("{}{extras}=={version}", pkg.name)]);
            args.extend(parts.with.iter().flat_map(|w| owned(&["--with", w])));
            args.extend(parts.python.iter().flat_map(|p| owned(&["--python", p])));
            Some(args)
        }
    }
}

/// 화면과 CLI에 보여 주고 터미널에 붙여 넣을 수 있는 명령.
pub fn build_update_command(pkg: &PackageInfo, version: &str) -> Option<String> {
    let args = install_args(pkg, version)?;
    let program = match pkg.manager {
        PackageManager::Npm => "npm",
        PackageManager::Uv => "uv",
    };
    Some(display_command(program, &args))
}

/// 터미널이 특별하게 읽는 글자가 든 인자만 따옴표로 묶는다.
fn display_command(program: &str, args: &[String]) -> String {
    let quoted = args.iter().map(|a| {
        if a.contains(['[', ']', '<', '>', '!', '~', '*', ',', ' ']) {
            format!("\"{a}\"")
        } else {
            a.clone()
        }
    });
    std::iter::once(program.to_string()).chain(quoted).collect::<Vec<_>>().join(" ")
}

/// 도구를 삭제하는 명령. AppKeep은 실행하지 않는다.
pub fn build_uninstall_command(pkg: &PackageInfo) -> Option<String> {
    match pkg.manager {
        PackageManager::Npm => super::npm::is_safe_package_name(&pkg.name).then(|| format!("npm uninstall -g {}", pkg.name)),
        PackageManager::Uv => super::uv::is_safe_package_name(&pkg.name).then(|| format!("uv tool uninstall {}", pkg.name)),
    }
}

/// `std::env::split_paths`는 짝이 맞지 않는 따옴표가 하나라도 있으면 그 뒤의 항목을 하나로 묶는다.
/// Windows에서는 세미콜론으로만 나누고 따옴표를 뺀다.
fn split_path_list(path: &OsStr) -> Vec<PathBuf> {
    if cfg!(windows) {
        path.to_string_lossy()
            .split(';')
            .map(|item| PathBuf::from(item.replace('"', "").trim()))
            .collect()
    } else {
        std::env::split_paths(path).collect()
    }
}

/// PATH에서 실행 파일을 찾는다. 상대 경로 항목은 현재 폴더의 파일을 실행할 수 있어 건너뛴다.
pub fn find_on_path(file_name: &str) -> Option<PathBuf> {
    find_in(&std::env::var_os("PATH")?, file_name)
}

/// 짝이 맞지 않는 따옴표가 있는 PATH에서도 찾는다.
pub fn find_in(path: &OsStr, file_name: &str) -> Option<PathBuf> {
    split_path_list(path)
        .into_iter()
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(file_name))
        .find(|candidate| candidate.is_file())
}

/// 명령의 표준 출력을 읽는다. 현재 폴더의 프로젝트 설정이 섞이지 않도록 도구가 있는 폴더에서 실행한다.
pub async fn run(exe: &Path, args: &[&str]) -> Result<String, ToolScanErrorCode> {
    let mut cmd = Command::new(exe);
    cmd.args(args)
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true);
    if let Some(dir) = exe.parent() {
        cmd.current_dir(dir);
    }
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    let output = tokio::time::timeout(COMMAND_TIMEOUT, cmd.output())
        .await
        .map_err(|_| ToolScanErrorCode::Timeout)?
        .map_err(|_| ToolScanErrorCode::CommandFailed)?;
    if !output.status.success() {
        return Err(ToolScanErrorCode::CommandFailed);
    }
    String::from_utf8(output.stdout).map_err(|_| ToolScanErrorCode::InvalidOutput)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn unbalanced_quote_in_path_does_not_hide_later_folders() {
        let dirs = split_path_list(OsStr::new(r#"C:\A;"C:\B C";C:\D";C:\E"#));
        assert_eq!(dirs, [r"C:\A", r"C:\B C", r"C:\D", r"C:\E"].map(PathBuf::from));
    }
}
