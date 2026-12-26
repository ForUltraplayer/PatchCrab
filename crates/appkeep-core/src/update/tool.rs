//! @file tool.rs
//! @brief npm · uv 전역 도구를 정확한 버전으로 설치 · 재확인 · 이전 버전 재설치

use crate::diagnostics::run::Recorder;
use crate::detect::tool_command::{self, ToolRawEntry, ToolScan};
use crate::detect::{npm, uv};
use crate::message::Message;
use crate::model::{AppEntry, PackageInfo, PackageManager};
use crate::state::normalize_exe_path_key;
use crate::update::sys;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::process::Stdio;
use std::time::Instant;
use tokio::process::Command;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// 결과 안내에 붙이는 오류 원문의 최대 글자 수
const ERROR_TAIL_CHARS: usize = 400;

/// 되돌릴 때 다시 설치할 버전. 파일을 복사하지 않으므로 백업 폴더에는 이 기록만 남는다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolReinstall {
    pub manager: PackageManager,
    pub name: String,
    pub version: String,
    /// 되돌리기 직전에 설치되어 있어야 하는 버전
    pub updated_to: String,
}

/// 설치 명령을 실행한 뒤 폴더에서 다시 읽은 결과.
pub struct ToolInstallOutcome {
    /// 도구를 다시 찾지 못하면 `None`
    pub installed_version: Option<String>,
    pub exit_code: Option<i32>,
    pub error_detail: String,
}

pub fn is_npm_itself(app: &AppEntry) -> bool {
    app.package
        .as_ref()
        .is_some_and(|p| p.manager == PackageManager::Npm && p.name == "npm")
}

/// 목록을 만든 뒤 바뀐 것이 있을 수 있으므로 설치 폴더에서 같은 도구를 다시 읽는다.
pub async fn read_installed(app: &AppEntry) -> Result<Option<ToolRawEntry>, Message> {
    let (Some(pkg), Some(path)) = (&app.package, &app.install_location) else {
        return Ok(None);
    };
    let ToolScan { entries, error } = match pkg.manager {
        PackageManager::Npm => npm::scan_npm().await,
        PackageManager::Uv => uv::scan_uv().await,
    };
    if error.is_some() {
        return Err(msg!(ToolListFailed, manager = manager_name(pkg.manager)));
    }
    let path = normalize_exe_path_key(path);
    Ok(entries
        .into_iter()
        .find(|e| e.info.name == pkg.name && normalize_exe_path_key(&e.install_path.to_string_lossy()) == path))
}

/// 표시한 명령과 같은 인자로 실행하고, 종료 코드와 관계없이 실제 설치 버전을 다시 읽는다.
pub async fn install_version(
    app: &AppEntry,
    pkg: &PackageInfo,
    version: &str,
    rec: &Recorder,
) -> Result<ToolInstallOutcome, Message> {
    let manager = manager_name(pkg.manager);
    let args = tool_command::install_args(pkg, version).ok_or_else(|| msg!(ToolUpdateUnavailable, name = &pkg.name))?;
    let found = match (pkg.manager, app.install_location.as_deref()) {
        (PackageManager::Npm, Some(path)) => npm::owner_of(Path::new(path)).await,
        _ => tool_command::managers(pkg.manager).into_iter().next(),
    };
    let exe = found.ok_or_else(|| msg!(ToolManagerMissing, manager = manager))?;
    let mut cmd = Command::new(&exe);
    cmd.args(&args)
        .env("NPM_CONFIG_UPDATE_NOTIFIER", "false")
        .env("NO_COLOR", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // 현재 폴더의 프로젝트 설정(.npmrc, uv.toml)이 섞이지 않게 한다.
    if let Some(dir) = exe.parent() {
        cmd.current_dir(dir);
    }
    if let Some(path) = tool_command::path_with(&exe) {
        cmd.env("PATH", path);
    }
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    super::sys::outside_app_image(cmd.as_std_mut());
    let launch_failed = |e: std::io::Error| msg!(ToolLaunchFailed, manager = manager, detail = e);
    let started = Instant::now();
    let child = cmd.spawn().map_err(launch_failed)?;
    if let Some(pid) = child.id() {
        rec.child(pid, sys::process_started_at(pid));
    }
    let output = child.wait_with_output().await.map_err(launch_failed)?;
    rec.command(&app.id, manager, &args, output.status.code(), started);
    Ok(ToolInstallOutcome {
        installed_version: read_installed(app).await?.and_then(|e| e.version),
        exit_code: output.status.code(),
        error_detail: error_tail(&String::from_utf8_lossy(&output.stderr)),
    })
}

pub fn manager_name(manager: PackageManager) -> &'static str {
    match manager {
        PackageManager::Npm => "npm",
        PackageManager::Uv => "uv",
    }
}

/// 원인은 대개 끝에 있다. 주소에 섞인 계정 정보는 지운다.
fn error_tail(stderr: &str) -> String {
    let text = stderr
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(|line| {
            line.split(' ')
                .map(|word| match (word.find("://"), word.rfind('@')) {
                    (Some(scheme), Some(at)) if at > scheme => format!("{}{}", &word[..scheme + 3], &word[at + 1..]),
                    _ => word.to_string(),
                })
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect::<Vec<_>>()
        .join(" / ");
    let skip = text.chars().count().saturating_sub(ERROR_TAIL_CHARS);
    text.chars().skip(skip).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_tail_keeps_the_end_and_drops_credentials() {
        let text = format!("{}\nnpm error 401 https://user:secret@npm.example.test/x failed\n", "a".repeat(900));
        let tail = error_tail(&text);
        assert_eq!(tail.chars().count(), ERROR_TAIL_CHARS);
        assert!(tail.ends_with("npm error 401 https://npm.example.test/x failed"));
        assert!(!tail.contains("secret"));
    }
}
