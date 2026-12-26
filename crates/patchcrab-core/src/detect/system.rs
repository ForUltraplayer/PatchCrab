//! @file system.rs
//! @brief 배포판 패키지(apt · flatpak · snap) 목록과 새 버전을 관리자 권한 없이 읽음

use crate::model::{AppEntry, SystemManager, SystemPackage, SystemScanError, ToolScanErrorCode};
use crate::update::sys;
use chrono::{DateTime, Utc};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;

pub mod apt;
pub mod flatpak;
pub mod snap;

const COMMAND_TIMEOUT: Duration = Duration::from_secs(60);

/// 배포판이 설치한 명령과 기록의 위치. 사용자 폴더에 같은 이름으로 둔 파일을 실행하지 않도록 PATH에서 찾지 않는다.
#[derive(Debug, Clone)]
pub struct Tools {
    pub bin: PathBuf,
    pub root: PathBuf,
}

impl Default for Tools {
    fn default() -> Self {
        Self { bin: "/usr/bin".into(), root: "/".into() }
    }
}

impl Tools {
    pub fn path(&self, tool: &str) -> PathBuf {
        self.bin.join(tool)
    }

    pub fn has(&self, tool: &str) -> bool {
        cfg!(not(windows)) && self.path(tool).is_file()
    }

    pub fn file(&self, path: &str) -> PathBuf {
        self.root.join(path.trim_start_matches('/'))
    }

    /// 출력이 화면 언어에 따라 바뀌지 않게 하여 읽는다.
    pub async fn read(&self, tool: &str, args: &[impl AsRef<std::ffi::OsStr>]) -> Result<String, ToolScanErrorCode> {
        let (ok, text) = self.read_any(tool, args).await?;
        if ok { Ok(text) } else { Err(ToolScanErrorCode::CommandFailed) }
    }

    /// 종료 코드가 0이 아니어도 읽은 출력을 돌려준다.
    pub async fn read_any(
        &self,
        tool: &str,
        args: &[impl AsRef<std::ffi::OsStr>],
    ) -> Result<(bool, String), ToolScanErrorCode> {
        let mut cmd = Command::new(self.path(tool));
        cmd.args(args).env("LC_ALL", "C.UTF-8").stdin(Stdio::null()).kill_on_drop(true).current_dir("/");
        sys::outside_app_image(cmd.as_std_mut());
        let output = tokio::time::timeout(COMMAND_TIMEOUT, cmd.output())
            .await
            .map_err(|_| ToolScanErrorCode::Timeout)?
            .map_err(|_| ToolScanErrorCode::CommandFailed)?;
        let text = String::from_utf8(output.stdout).map_err(|_| ToolScanErrorCode::InvalidOutput)?;
        Ok((output.status.success(), text))
    }
}

/// 배포판 패키지 하나의 탐지 결과
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemRawEntry {
    pub info: SystemPackage,
    pub version: Option<String>,
    /// 화면에 보일 이름. 없으면 패키지 이름을 쓴다.
    pub title: Option<String>,
    pub publisher: Option<String>,
    pub description: Option<String>,
    pub homepage: Option<String>,
    pub install_location: Option<String>,
    pub executable_path: Option<String>,
    /// desktop 파일에 적힌 아이콘의 이름이나 경로
    pub icon: Option<String>,
}

#[derive(Debug, Default)]
pub struct SystemScan {
    pub entries: Vec<SystemRawEntry>,
    pub errors: Vec<SystemScanError>,
}

/// 새 정보를 채우지 않은 패키지
fn new_package(manager: SystemManager, name: &str) -> SystemPackage {
    SystemPackage {
        manager,
        name: name.to_string(),
        branch: None,
        arch: None,
        user_install: false,
        origin: None,
        available_version: None,
        revision: None,
        available_revision: None,
        held: false,
        phased: false,
        auto_update: false,
        waiting_for_close: false,
        essential: false,
        local: false,
        index_time: None,
        checked_at: None,
        lookup_error: None,
        unfinished: false,
        runtimes: Vec::new(),
    }
}

/// 설치되지 않은 관리자는 오류로 보지 않고 넘어간다.
pub async fn scan(tools: &Tools) -> SystemScan {
    let (apt, flatpak, snap) = tokio::join!(apt::scan(tools), flatpak::scan(tools), snap::scan(tools));
    let mut scan = SystemScan::default();
    for (manager, result) in [(SystemManager::Apt, apt), (SystemManager::Flatpak, flatpak), (SystemManager::Snap, snap)] {
        match result {
            Ok(entries) => scan.entries.extend(entries),
            Err(code) => scan.errors.push(SystemScanError { manager, code }),
        }
    }
    scan
}

/// 명령을 실행하기 전이나 뒤에 설치된 버전과 리비전을 다시 읽는다.
pub async fn read_installed(tools: &Tools, manager: SystemManager) -> Result<Vec<Installed>, ToolScanErrorCode> {
    match manager {
        SystemManager::Apt => apt::installed_versions(tools).await,
        SystemManager::Flatpak => Ok(flatpak::scan(tools).await?.into_iter().map(Installed::from).collect()),
        SystemManager::Snap => Ok(snap::scan_all(tools).await?.into_iter().map(Installed::from).collect()),
    }
}

/// 다시 읽은 패키지 하나
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    pub name: String,
    pub branch: Option<String>,
    pub user_install: bool,
    pub version: Option<String>,
    pub revision: Option<String>,
    /// 설치나 삭제가 중간에 멈춤(apt)
    pub unfinished: bool,
}

impl Installed {
    pub fn is(&self, package: &SystemPackage) -> bool {
        self.name == package.name && self.branch == package.branch && self.user_install == package.user_install
    }
}

impl From<SystemRawEntry> for Installed {
    fn from(entry: SystemRawEntry) -> Self {
        let SystemPackage { name, branch, user_install, revision, unfinished, .. } = entry.info;
        Self { name, branch, user_install, version: entry.version, revision, unfinished }
    }
}

/// flatpak과 snap의 저장소에 새 버전이 있는지 물어본다. apt는 이 PC의 패키지 목록과 이미 비교했다.
pub async fn check_updates(tools: &Tools, apps: &mut [AppEntry], only_ids: Option<&HashSet<String>>, now: DateTime<Utc>) {
    let targets: Vec<&mut SystemPackage> = apps
        .iter_mut()
        .filter(|app| only_ids.map_or(!app.ignored, |ids| ids.contains(&app.id)))
        .filter_map(|app| app.system_package.as_mut())
        .filter(|p| p.manager != SystemManager::Apt)
        .collect();
    let has = |manager, user| targets.iter().any(|p| p.manager == manager && p.user_install == user);
    let (system, user, snaps) = tokio::join!(
        async { if has(SystemManager::Flatpak, false) { flatpak::updates(tools, false).await } else { Ok(Vec::new()) } },
        async { if has(SystemManager::Flatpak, true) { flatpak::updates(tools, true).await } else { Ok(Vec::new()) } },
        async { if has(SystemManager::Snap, false) { snap::updates(tools).await } else { Ok(Vec::new()) } },
    );
    for package in targets {
        let found = match (package.manager, package.user_install) {
            (SystemManager::Snap, _) => &snaps,
            (_, true) => &user,
            (_, false) => &system,
        };
        match found {
            Ok(updates) if package.is_runtimes() => {
                package.runtimes = flatpak::runtime_updates(updates);
                package.available_revision = flatpak::describe_runtimes(&package.runtimes);
                package.checked_at = Some(now.to_rfc3339());
                package.lookup_error = None;
            }
            Ok(updates) => {
                let update = updates.iter().find(|u| u.runtime.is_none() && u.name == package.name && u.branch == package.branch);
                package.available_version = update.and_then(|u| u.version.clone());
                package.available_revision = update.and_then(|u| u.revision.clone());
                package.checked_at = Some(now.to_rfc3339());
                package.lookup_error = None;
            }
            Err(code) => package.lookup_error = Some(*code),
        }
    }
}

/// 저장소가 알려 준 새 버전
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Update {
    pub name: String,
    pub branch: Option<String>,
    pub version: Option<String>,
    pub revision: Option<String>,
    /// 런타임의 새 버전이면 `이름/CPU/가지`
    pub runtime: Option<String>,
}

/// 배포판 패키지가 설치한 파일. 무설치 프로그램이나 npm 도구로 한 번 더 보이지 않게 하는 데 쓴다.
pub async fn owned_files(tools: &Tools, paths: &[&Path]) -> HashSet<PathBuf> {
    if paths.is_empty() || !tools.has("dpkg-query") {
        return HashSet::new();
    }
    // `*`, `?`, `[`는 여러 파일을 찾는 글자이고 `\`는 그 글자를 그대로 찾게 하는 글자라 이름에 있으면 앞에 `\`를 붙인다.
    let escape = |path: &Path| {
        path.to_string_lossy().chars().flat_map(|c| "*?[\\".contains(c).then_some('\\').into_iter().chain([c])).collect::<String>()
    };
    let args: Vec<String> = ["-S".into(), "--".into()].into_iter().chain(paths.iter().map(|p| escape(p))).collect();
    // 하나라도 패키지에 없으면 종료 코드가 1이다.
    let Ok((_, text)) = tools.read_any("dpkg-query", &args).await else {
        return HashSet::new();
    };
    text.lines()
        .filter(|line| !line.starts_with("diversion "))
        .filter_map(|line| line.split_once(": /"))
        .map(|(_, path)| PathBuf::from(format!("/{path}")))
        .collect()
}
