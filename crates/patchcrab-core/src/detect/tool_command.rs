//! @file tool_command.rs
//! @brief npm · uv 명령 위치 확인과 창 없는 읽기 전용 실행

use crate::model::{PackageInfo, PackageManager, ToolScanErrorCode};
use std::ffi::{OsStr, OsString};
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

/// 도구를 삭제하는 명령. PatchCrab은 실행하지 않는다.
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

fn manager_file(manager: PackageManager) -> &'static str {
    match (manager, cfg!(windows)) {
        (PackageManager::Npm, true) => "npm.cmd",
        (PackageManager::Npm, false) => "npm",
        (PackageManager::Uv, true) => "uv.exe",
        (PackageManager::Uv, false) => "uv",
    }
}

/// 이 PC에 있는 npm이나 uv. 앞의 것이 터미널에서 실행되는 것이다.
#[cfg(windows)]
pub fn managers(manager: PackageManager) -> Vec<PathBuf> {
    find_on_path(manager_file(manager)).into_iter().collect()
}

/// 이 PC에 있는 npm이나 uv. 앞의 것이 터미널에서 실행되는 것이다.
///
/// 화면에서 실행한 PatchCrab의 PATH에는 셸 설정 파일이 넣는 폴더가 없다. nvm, fnm, volta는 셸 설정으로 PATH를 바꾸므로
/// PATH에 없으면 정해진 폴더에서 찾는다. 사용자 폴더의 것이 시스템의 것보다 먼저 실행되므로 앞에 둔다.
#[cfg(not(windows))]
pub fn managers(manager: PackageManager) -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from).filter(|h| h.is_absolute());
    managers_in(manager, &std::env::var_os("PATH").unwrap_or_default(), home.as_deref(), |name| std::env::var_os(name).map(PathBuf::from))
}

#[cfg(not(windows))]
fn managers_in(
    manager: PackageManager,
    path: &OsStr,
    home: Option<&Path>,
    env: impl Fn(&str) -> Option<PathBuf>,
) -> Vec<PathBuf> {
    let on_path = split_path_list(path).into_iter().filter(|dir| dir.is_absolute());
    let own = home.into_iter().flat_map(|home| match manager {
        PackageManager::Npm => [
            nvm_default(&env("NVM_DIR").unwrap_or_else(|| home.join(".nvm"))),
            Some(env("FNM_DIR").unwrap_or_else(|| home.join(".local/share/fnm")).join("aliases/default/bin")),
            Some(env("VOLTA_HOME").unwrap_or_else(|| home.join(".volta")).join("bin")),
        ],
        PackageManager::Uv => [Some(home.join(".local/bin")), Some(home.join(".cargo/bin")), None],
    });
    let mut dirs: Vec<PathBuf> = on_path.chain(own.flatten()).collect();
    dirs.sort_by_key(|dir| !home.is_some_and(|home| dir.starts_with(home)));
    // `/bin`은 `/usr/bin`을 가리키므로 실제 위치가 같은 폴더는 한 번만 본다.
    let mut seen = std::collections::HashSet::new();
    let mut found: Vec<PathBuf> = dirs
        .into_iter()
        .filter(|dir| dir.join(manager_file(manager)).is_file())
        .filter(|dir| seen.insert(std::fs::canonicalize(dir).unwrap_or_else(|_| dir.clone())))
        .map(|dir| dir.join(manager_file(manager)))
        .collect();
    if manager == PackageManager::Uv {
        // uv는 어느 것으로 실행해도 도구 폴더가 같다.
        found.truncate(1);
    }
    found
}

/// nvm이 새 터미널에서 고르는 Node.js. 별칭은 다른 별칭이나 버전의 앞부분을 가리킬 수 있다.
#[cfg(not(windows))]
fn nvm_default(nvm: &Path) -> Option<PathBuf> {
    let versions = nvm.join("versions/node");
    let number = |name: &str| -> Option<Vec<u64>> { name.trim_start_matches('v').split('.').map(|n| n.parse().ok()).collect() };
    let mut installed: Vec<(Vec<u64>, String)> = std::fs::read_dir(&versions)
        .ok()?
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            Some((number(&name)?, name))
        })
        .collect();
    installed.sort();
    let mut alias = "default".to_string();
    for _ in 0..5 {
        if alias.split('/').any(|part| part == "..") {
            return None;
        }
        match std::fs::read_to_string(nvm.join("alias").join(&alias)) {
            Ok(next) => alias = next.trim().to_string(),
            Err(_) => break,
        }
    }
    let wanted = number(&alias);
    installed
        .iter()
        .rev()
        .find(|(version, _)| matches!(alias.as_str(), "node" | "stable") || wanted.as_ref().is_some_and(|w| version.starts_with(w)))
        .map(|(_, name)| versions.join(name).join("bin"))
}

/// npm은 PATH에서 `node`를 찾아 실행한다. 같은 폴더의 `node`가 먼저 실행되도록 그 폴더를 앞에 둔다.
pub fn path_with(exe: &Path) -> Option<OsString> {
    let own = exe.parent().filter(|_| cfg!(not(windows)))?.to_path_buf();
    std::env::join_paths(std::iter::once(own).chain(std::env::split_paths(&std::env::var_os("PATH")?))).ok()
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
    if let Some(path) = path_with(exe) {
        cmd.env("PATH", path);
    }
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    crate::update::sys::outside_app_image(cmd.as_std_mut());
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

    #[cfg(not(windows))]
    #[test]
    fn finds_the_node_a_terminal_would_use_before_the_system_one() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let tool = |dir: &Path, name: &str| {
            std::fs::create_dir_all(dir).unwrap();
            std::fs::write(dir.join(name), "").unwrap();
            dir.join(name)
        };
        let system = tool(&tmp.path().join("usr/bin"), "npm");
        std::os::unix::fs::symlink(tmp.path().join("usr/bin"), tmp.path().join("bin")).unwrap();
        let path = std::env::join_paths([tmp.path().join("usr/bin"), tmp.path().join("bin"), PathBuf::from("relative")]).unwrap();
        let find = |manager| managers_in(manager, &path, Some(&home), |_| None);
        assert_eq!(find(PackageManager::Npm), [system.clone()]);

        let nvm = home.join(".nvm");
        let node = |version: &str| tool(&nvm.join("versions/node").join(version).join("bin"), "npm");
        let (v9, v22, v24) = (node("v9.11.2"), node("v22.4.0"), node("v24.1.0"));
        std::fs::create_dir_all(nvm.join("alias/lts")).unwrap();
        let alias = |name: &str, value: &str| std::fs::write(nvm.join("alias").join(name), format!("{value}\n")).unwrap();
        alias("lts/jod", "v22.4.0");
        alias("lts/*", "lts/jod");
        for (default, expected) in [("node", &v24), ("lts/*", &v22), ("22", &v22), ("v9.11.2", &v9)] {
            alias("default", default);
            assert_eq!(find(PackageManager::Npm), [expected.clone(), system.clone()], "{default}");
        }
        alias("default", "../../elsewhere");
        assert_eq!(find(PackageManager::Npm), [system.clone()]);

        let volta = tool(&home.join(".volta/bin"), "npm");
        assert_eq!(find(PackageManager::Npm), [volta, system]);
        assert_eq!(find(PackageManager::Uv), Vec::<PathBuf>::new());
        let uv = tool(&home.join(".local/bin"), "uv");
        assert_eq!(find(PackageManager::Uv), [uv]);
    }

    #[cfg(windows)]
    #[test]
    fn unbalanced_quote_in_path_does_not_hide_later_folders() {
        let dirs = split_path_list(OsStr::new(r#"C:\A;"C:\B C";C:\D";C:\E"#));
        assert_eq!(dirs, [r"C:\A", r"C:\B C", r"C:\D", r"C:\E"].map(PathBuf::from));
    }
}
