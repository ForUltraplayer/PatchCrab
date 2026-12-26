//! @file system.rs
//! @brief 배포판 패키지(apt · flatpak · snap)의 모의 실행 · 업데이트 · 삭제 · 되돌리기 명령

use crate::detect::system::apt::{self, Simulated};
use crate::detect::system::{Tools, flatpak};
use crate::diagnostics::log::RunKind;
use crate::diagnostics::run::Recorder;
use crate::message::Message;
use crate::model::{AppEntry, SystemManager, SystemPackage};
use crate::state::AppPaths;
use crate::update::run_lock::RunLock;
use crate::update::runner::BlockCode;
use crate::update::sys;
use crate::PatchCrabError;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::ffi::OsString;
use std::fs;
use std::path::Path;
use std::process::Stdio;
use std::sync::OnceLock;
use std::time::{Instant, SystemTime};
use tokio::process::Command;

/// 결과 안내에 붙이는 오류 원문의 최대 글자 수
const ERROR_TAIL_CHARS: usize = 400;
/// 다른 프로그램이 apt를 쓰고 있을 때 기다리는 시간(초)
const APT_LOCK_WAIT_SECS: u64 = 60;

/// 관리자 권한이 필요한 명령 하나를 실행하는 방법. PatchCrab 자신은 계속 일반 권한으로 실행한다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Elevation {
    /// 바탕 화면의 인증 창
    Pkexec,
    /// 터미널의 비밀번호 입력
    Sudo,
    /// 이미 관리자 권한으로 실행 중임
    AlreadyRoot,
}

static ELEVATION: OnceLock<Elevation> = OnceLock::new();

/// CLI는 터미널에서 비밀번호를 물을 수 있는 `sudo`를 쓴다. 정하지 않으면 `pkexec`를 쓴다.
pub fn use_sudo() {
    let _ = ELEVATION.set(Elevation::Sudo);
}

/// 시험에서는 가짜 명령이 있는 폴더와 권한 상승 없는 실행으로 바꿔 끼운다.
#[derive(Debug, Clone)]
pub struct SystemRunner {
    pub tools: Tools,
    pub elevation: Elevation,
}

impl Default for SystemRunner {
    fn default() -> Self {
        let elevation = if sys::is_process_elevated() {
            Elevation::AlreadyRoot
        } else {
            ELEVATION.get().copied().unwrap_or(Elevation::Pkexec)
        };
        Self { tools: Tools::default(), elevation }
    }
}

/// 관리자 권한을 얻지 못한 이유
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoRoot {
    /// 인증 창을 닫거나 비밀번호를 맞게 입력하지 않음
    Declined,
    /// 인증 창 프로그램이나 터미널이 없거나, 관리자 권한을 쓸 수 없는 계정임
    Unavailable,
}

/// 실행을 마친 명령
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Done {
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub no_root: Option<NoRoot>,
}

impl Done {
    pub fn succeeded(&self) -> bool {
        self.exit_code == Some(0)
    }

    pub fn detail(&self) -> String {
        error_tail(if self.stderr.trim().is_empty() { &self.stdout } else { &self.stderr })
    }
}

/// 이전 버전으로 되돌릴 때 쓸 값. 파일은 복사하지 않으며 flatpak과 snap만 이전 커밋이나 리비전으로 되돌릴 수 있다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SystemRevert {
    pub package: SystemPackage,
    pub version: Option<String>,
    pub revision: String,
    /// 되돌리기 직전에 설치되어 있어야 하는 리비전
    pub updated_to: String,
}

/// 모의 실행 결과
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Simulation {
    pub changes: Vec<Simulated>,
    /// 배포판이 동작하는 데 필요한 패키지가 지워짐
    pub removes_essential: bool,
    pub error: Option<String>,
}

impl Simulation {
    /// 고르지 않았는데 함께 바뀌는 패키지
    pub fn others(&self, chosen: &[&str]) -> Vec<Simulated> {
        self.changes.iter().filter(|c| !chosen.contains(&c.name.as_str())).cloned().collect()
    }
}

impl SystemRunner {
    /// 인자를 나누어 전달하고 셸을 거치지 않는다. `root`이면 이 명령만 관리자 권한으로 실행한다.
    pub async fn run(
        &self,
        tool: &str,
        args: &[String],
        root: bool,
        app_id: &str,
        rec: &Recorder,
    ) -> Result<Done, Message> {
        let path = self.tools.path(tool);
        let launch_failed = |e: std::io::Error| msg!(SystemLaunchFailed, command = tool, detail = e);
        let elevation = if root { self.elevation } else { Elevation::AlreadyRoot };
        // `sudo`와 `pkexec`는 `LC_ALL`을 남기고 `DEBIAN_FRONTEND`는 지운다. 그 값이 없으면 apt가 보이지 않는 화면에 질문을 띄우고 기다린다.
        // `pkexec`는 인증 창에 첫 명령을 보여 주므로 `env` 대신 `apt-get`이 보이게 하고, 질문할 화면을 아래에서 없앤다.
        let mut line: Vec<OsString> = Vec::new();
        if tool == "apt-get" && elevation != Elevation::Pkexec {
            line.extend(["/usr/bin/env", "DEBIAN_FRONTEND=noninteractive"].map(OsString::from));
        }
        line.push(path.into_os_string());
        line.extend(args.iter().map(OsString::from));
        match elevation {
            Elevation::Pkexec => line.insert(0, "/usr/bin/pkexec".into()),
            Elevation::Sudo => {
                line.splice(0..0, ["/usr/bin/sudo", "--"].map(OsString::from));
            }
            Elevation::AlreadyRoot => {}
        }
        let started = Instant::now();
        let mut command = Command::new(&line[0]);
        command
            .args(&line[1..])
            .env("LC_ALL", "C.UTF-8")
            .current_dir("/")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if elevation == Elevation::Pkexec {
            sys::without_terminal(command.as_std_mut());
        }
        sys::outside_app_image(command.as_std_mut());
        let child = command.spawn().map_err(launch_failed)?;
        if let Some(pid) = child.id() {
            rec.child(pid, sys::process_started_at(pid));
        }
        let output = child.wait_with_output().await.map_err(launch_failed)?;
        rec.command(app_id, tool, args, output.status.code(), started);
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        let no_root = root_refused(elevation, output.status.code(), &stdout, &stderr);
        Ok(Done { exit_code: output.status.code(), stdout, stderr, no_root })
    }

    /// 아무것도 바꾸지 않고 함께 바뀌거나 지워지는 패키지를 확인한다. 관리자 권한이 필요 없다.
    pub fn simulate(&self, action: &[String]) -> Simulation {
        let mut command = std::process::Command::new(self.tools.path("apt-get"));
        command
            .args(["-s", "-o", "Debug::NoLocking=1"])
            .args(action)
            .env("LC_ALL", "C.UTF-8")
            .current_dir("/")
            .stdin(Stdio::null());
        sys::outside_app_image(&mut command);
        let output = match command.output() {
            Ok(output) => output,
            Err(e) => return Simulation { error: Some(e.to_string()), ..Simulation::default() },
        };
        let (stdout, stderr) = (String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
        Simulation {
            changes: apt::parse_simulation(&stdout),
            removes_essential: stdout.contains("essential packages will be removed"),
            error: (!output.status.success()).then(|| {
                // 어떤 패키지가 서로 맞지 않는지는 표준 출력에 적힌다.
                let reasons = stdout.split_once("unmet dependencies:").map_or("", |(_, rest)| rest);
                error_tail(&format!("{reasons}\n{stderr}"))
            }),
        }
    }

    /// 업데이트 명령. flatpak의 현재 사용자용 앱만 관리자 권한 없이 실행한다.
    pub async fn update(
        &self,
        packages: &[&SystemPackage],
        no_remove: bool,
        app_id: &str,
        rec: &Recorder,
    ) -> Result<Done, Message> {
        let Some(first) = packages.first() else {
            return Err(msg!(SelectAtLeastOne));
        };
        let (tool, args) = match first.manager {
            SystemManager::Apt => ("apt-get", apt_command(no_remove, &apt_update_action(packages)?)),
            SystemManager::Flatpak => {
                let refs = packages.iter().map(|p| flatpak_update_refs(p)).collect::<Result<Vec<_>, _>>()?.concat();
                ("flatpak", [flatpak_args("update", first), refs].concat())
            }
            SystemManager::Snap => {
                let names = packages.iter().map(|p| checked(p).map(|p| p.name.clone())).collect::<Result<Vec<_>, _>>()?;
                ("snap", [vec!["refresh".to_string()], names].concat())
            }
        };
        self.run(tool, &args, needs_root(first), app_id, rec).await
    }

    pub async fn revert(&self, revert: &SystemRevert, app_id: &str, rec: &Recorder) -> Result<Done, Message> {
        let package = checked(&revert.package)?;
        let safe_revision = !revert.revision.is_empty() && revert.revision.chars().all(|c| c.is_ascii_alphanumeric());
        let invalid = || msg!(SystemNameInvalid, name = &package.name);
        if !safe_revision {
            return Err(invalid());
        }
        let (tool, args) = match package.manager {
            SystemManager::Flatpak => {
                let commit = format!("--commit={}", revert.revision);
                ("flatpak", [flatpak_args("update", package), vec![commit, flatpak::reference(package)]].concat())
            }
            SystemManager::Snap => {
                ("snap", ["revert", &package.name, "--revision", &revert.revision].map(String::from).to_vec())
            }
            SystemManager::Apt => return Err(invalid()),
        };
        self.run(tool, &args, needs_root(package), app_id, rec).await
    }

    /// 설정 파일과 사용자 자료는 남긴다. 함께 설치됐던 다른 패키지도 정리하지 않는다.
    pub async fn remove(&self, package: &SystemPackage, app_id: &str, rec: &Recorder) -> Result<Done, Message> {
        let (tool, args) = remove_command(package)?;
        self.run(tool, &args, needs_root(package), app_id, rec).await
    }
}

/// 형식이 맞는 이름만 명령에 넣는다. `-`로 시작하면 옵션으로 읽힌다.
fn checked(package: &SystemPackage) -> Result<&SystemPackage, Message> {
    let allowed = |text: &str, extra: &str| {
        text.starts_with(|c: char| c.is_ascii_alphanumeric())
            && text.len() <= 255
            && text.chars().all(|c| c.is_ascii_alphanumeric() || extra.contains(c))
    };
    let valid = match package.manager {
        SystemManager::Apt => {
            let (name, arch) = package.name.split_once(':').unwrap_or((&package.name, "all"));
            allowed(name, "+.-") && allowed(arch, "-")
        }
        SystemManager::Flatpak => {
            let part = |text: &Option<String>| text.as_deref().is_some_and(|t| allowed(t, "._-"));
            allowed(&package.name, "._-") && part(&package.branch) && part(&package.arch)
        }
        SystemManager::Snap => allowed(&package.name, "-_"),
    };
    if valid { Ok(package) } else { Err(msg!(SystemNameInvalid, name = &package.name)) }
}

/// 앱은 그 앱 하나를, 런타임을 묶은 항목은 새 버전이 있는 런타임을 모두 가리킨다.
fn flatpak_update_refs(package: &SystemPackage) -> Result<Vec<String>, Message> {
    if !package.is_runtimes() {
        return Ok(vec![flatpak::reference(checked(package)?)]);
    }
    let valid = |part: &str| {
        part.starts_with(|c: char| c.is_ascii_alphanumeric()) && part.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
    };
    package
        .runtimes
        .iter()
        .map(|runtime| {
            let parts: Vec<&str> = runtime.reference.split('/').collect();
            let reference = (parts.len() == 3 && parts.iter().all(|p| valid(p))).then(|| format!("runtime/{}", runtime.reference));
            reference.ok_or_else(|| msg!(SystemNameInvalid, name = &runtime.reference))
        })
        .collect()
}

fn needs_root(package: &SystemPackage) -> bool {
    !(package.manager == SystemManager::Flatpak && package.user_install)
}

pub fn requires_root(app: &AppEntry) -> bool {
    app.system_package.as_ref().is_some_and(needs_root)
}

/// 계획에 표시한 버전을 고정해, 그사이 패키지 목록이 바뀌어도 다른 버전을 설치하지 않는다.
pub fn apt_update_action(packages: &[&SystemPackage]) -> Result<Vec<String>, Message> {
    let targets = packages
        .iter()
        .map(|p| {
            let version = p.available_version.as_deref().filter(|v| {
                v.starts_with(|c: char| c.is_ascii_alphanumeric())
                    && v.chars().all(|c| c.is_ascii_alphanumeric() || ".+:~-".contains(c))
            });
            let version = version.ok_or_else(|| msg!(SystemNameInvalid, name = &p.name))?;
            Ok(format!("{}={version}", checked(p)?.name))
        })
        .collect::<Result<Vec<_>, Message>>()?;
    Ok([vec!["install".to_string(), "--only-upgrade".to_string()], targets].concat())
}

pub fn apt_file_action(file: &Path) -> Vec<String> {
    vec!["install".into(), file.to_string_lossy().into_owned()]
}

/// 사용자가 고친 설정 파일은 묻지 않고 그대로 둔다. 새 기본 파일은 `.dpkg-dist`로 남는다.
/// 인증 창은 긴 명령의 가운데를 줄이므로, 할 일을 맨 앞에 두고 패키지를 맨 뒤에 둔다.
pub fn apt_command(no_remove: bool, action: &[String]) -> Vec<String> {
    let lock = format!("DPkg::Lock::Timeout={APT_LOCK_WAIT_SECS}");
    let options = [
        "-y", "-o", "Dpkg::Options::=--force-confdef", "-o", "Dpkg::Options::=--force-confold", "-o", "Dpkg::Use-Pty=0", "-o", &lock,
    ];
    let (verb, targets) = action.split_at(1.min(action.len()));
    let options = options.iter().copied().chain(no_remove.then_some("--no-remove")).map(String::from);
    verb.iter().cloned().chain(options).chain(targets.iter().cloned()).collect()
}

fn flatpak_args(action: &str, package: &SystemPackage) -> Vec<String> {
    let scope = if package.user_install { "--user" } else { "--system" };
    [action, scope, "-y", "--noninteractive"].map(String::from).to_vec()
}

/// 삭제할 때 바뀌는 패키지를 모의 실행으로 확인할 인자
pub fn apt_remove_action(package: &SystemPackage) -> Result<Vec<String>, Message> {
    Ok(vec!["remove".into(), checked(package)?.name.clone()])
}

fn remove_command(package: &SystemPackage) -> Result<(&'static str, Vec<String>), Message> {
    let name = &checked(package)?.name;
    Ok(match package.manager {
        SystemManager::Apt => ("apt-get", apt_command(false, &apt_remove_action(package)?)),
        SystemManager::Flatpak => {
            ("flatpak", [flatpak_args("uninstall", package), vec!["--app".to_string(), flatpak::reference(package)]].concat())
        }
        SystemManager::Snap => ("snap", vec!["remove".to_string(), name.clone()]),
    })
}

/// 계획에 보여 줄 명령. 같은 관리자의 항목은 실행할 때 한 명령으로 묶는다.
pub fn update_command_text(package: &SystemPackage) -> Option<String> {
    Some(match package.manager {
        SystemManager::Apt => format!("apt-get {}", apt_update_action(&[package]).ok()?.join(" ")),
        SystemManager::Flatpak => {
            let scope = if package.user_install { "--user" } else { "--system" };
            format!("flatpak update {scope} {}", flatpak_update_refs(package).ok()?.join(" "))
        }
        SystemManager::Snap => format!("snap refresh {}", checked(package).ok()?.name),
    })
}

/// 삭제 화면에 보여 줄 명령
pub fn remove_command_text(package: &SystemPackage) -> Option<String> {
    let name = checked(package).ok()?;
    Some(match package.manager {
        SystemManager::Apt => format!("apt-get remove {}", name.name),
        SystemManager::Flatpak => {
            format!("flatpak uninstall {} {}", if package.user_install { "--user" } else { "--system" }, flatpak::reference(name))
        }
        SystemManager::Snap => format!("snap remove {}", name.name),
    })
}

/// 권한을 얻지 못해 명령이 시작되지 않았는지 확인한다. 명령이 시작되면 apt · flatpak · snap은 표준 출력에 무엇이든 적는다.
fn root_refused(elevation: Elevation, code: Option<i32>, stdout: &str, stderr: &str) -> Option<NoRoot> {
    if !stdout.trim().is_empty() {
        return None;
    }
    match (elevation, code) {
        (Elevation::Pkexec, Some(126)) => Some(NoRoot::Declined),
        // 취소를 126이 아니라 거절로 돌려주는 인증 창도 있다. 인증 창이 없으면 다른 문장이 나온다.
        (Elevation::Pkexec, Some(127)) if stderr.contains("Not authorized") => Some(NoRoot::Declined),
        (Elevation::Pkexec, Some(127)) => Some(NoRoot::Unavailable),
        (Elevation::Sudo, Some(1)) => {
            let has = |text: &str| stderr.contains(text);
            if ["a terminal is required", "not in the sudoers", "is not allowed to", "may not run sudo"].iter().any(|t| has(t)) {
                Some(NoRoot::Unavailable)
            } else {
                stderr.lines().any(|l| l.starts_with("sudo:")).then_some(NoRoot::Declined)
            }
        }
        _ => None,
    }
}

/// 명령이 실패한 이유와 다음 행동
#[derive(Debug, Clone)]
pub struct Problem {
    pub code: Option<BlockCode>,
    pub reason: Message,
    pub next: Message,
    pub network: bool,
}

pub fn explain(manager: SystemManager, done: &Done) -> Problem {
    let manager = manager.name();
    let problem = |code, reason, next| Problem { code, reason, next, network: false };
    let text = format!("{}\n{}", done.stdout, done.stderr);
    let has = |words: &[&str]| words.iter().any(|w| text.contains(w));
    match done.no_root {
        Some(NoRoot::Declined) => {
            return problem(Some(BlockCode::ElevationDeclined), msg!(ResultElevationDeclined), msg!(NextApproveAdmin));
        }
        Some(NoRoot::Unavailable) => {
            return problem(
                Some(BlockCode::ElevationMissing),
                msg!(ResultRootUnavailable, detail = done.detail()),
                msg!(NextRootUnavailable),
            );
        }
        None => {}
    }
    if has(&["Could not get lock", "Unable to acquire the dpkg frontend lock", "Unable to lock directory"]) {
        return problem(Some(BlockCode::SystemLocked), msg!(ResultAptLocked), msg!(NextWaitApt));
    }
    if has(&["dpkg was interrupted"]) {
        return problem(None, msg!(ResultDpkgInterrupted), msg!(NextDpkgConfigure));
    }
    if has(&["has running apps", "have running apps"]) {
        return problem(Some(BlockCode::RunningProcess), msg!(ResultSnapRunning), msg!(NextCloseApp));
    }
    if has(&["enough free space", "No space left on device", "not enough disk space", "Not enough disk space", "insufficient space"]) {
        return problem(
            Some(BlockCode::DiskSpaceLow),
            msg!(ResultSystemFailed, manager = manager, exit_code = exit_text(done), detail = done.detail()),
            msg!(NextCheckDisk),
        );
    }
    let network = has(&[
        "Failed to fetch", "Could not resolve", "Temporary failure resolving", "Could not connect", "Couldn't connect", "no such host",
        "network is unreachable", "Network is unreachable", "persistent network error", "Unable to connect", "dial tcp",
    ]);
    Problem {
        code: None,
        reason: msg!(ResultSystemFailed, manager = manager, exit_code = exit_text(done), detail = done.detail()),
        next: if network { msg!(NextCheckNetwork) } else { msg!(NextSystemRetry, manager = manager) },
        network,
    }
}

pub fn exit_text(done: &Done) -> String {
    done.exit_code.map_or("-".into(), |c| c.to_string())
}

/// 원인은 대개 끝에 있다. `W:`로 시작하는 경고보다 오류를 남긴다.
fn error_tail(text: &str) -> String {
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with("W:")).collect();
    let errors: Vec<&str> = lines.iter().copied().filter(|l| l.starts_with("E:") || l.starts_with("error:")).collect();
    let text = if errors.is_empty() { lines } else { errors }.join(" / ");
    let skip = text.chars().count().saturating_sub(ERROR_TAIL_CHARS);
    text.chars().skip(skip).collect()
}

/// 고친 설정 파일을 그대로 둔 패키지의 파일 목록
pub fn kept_config_files(output: &str) -> Vec<String> {
    let mut kept = Vec::new();
    let mut current = None;
    for line in output.lines() {
        if let Some(path) = line.strip_prefix("Configuration file '") {
            current = path.split('\'').next().map(str::to_string);
        } else if line.contains("Keeping old config file") || line.contains("keeping your currently-installed version") {
            kept.extend(current.take());
        } else if line.contains("Installing new version of config file") {
            current = None;
        }
    }
    kept
}

/// 그 패키지에 속한 설정 파일인지 확인한다.
pub fn owns_config(tools: &Tools, package: &SystemPackage, path: &str) -> bool {
    let (name, arch) = (package.bare_name(), package.arch.as_deref().unwrap_or_default());
    let info = tools.file("/var/lib/dpkg/info");
    [format!("{name}.conffiles"), format!("{name}:{arch}.conffiles")]
        .iter()
        .filter_map(|file| fs::read_to_string(info.join(file)).ok())
        .any(|text| text.lines().any(|line| line.split_whitespace().next() == Some(path)))
}

/// 다시 시작해야 업데이트가 끝난다는 배포판의 표시
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RebootMark {
    /// 표시를 남긴 패키지. 다른 CPU용은 `:CPU`가 붙어 있을 수 있다.
    pub packages: Vec<String>,
    /// 이미 표시가 있을 때 다시 업데이트하면 내용은 그대로이고 시각만 바뀐다.
    pub changed_at: Option<SystemTime>,
}

impl RebootMark {
    /// 이 패키지 때문에 남은 표시인지 확인한다. 함께 업데이트한 패키지 중에 없으면 모두에 알린다.
    pub fn is_for(&self, package: &SystemPackage, updated: &[&SystemPackage]) -> bool {
        let listed = |package: &SystemPackage| self.packages.iter().any(|name| name.split(':').next() == Some(package.bare_name()));
        listed(package) || !updated.iter().any(|p| listed(p))
    }
}

/// 다시 시작할 필요가 없으면 `None`이다.
pub fn reboot_mark(tools: &Tools) -> Option<RebootMark> {
    let changed_at = fs::metadata(tools.file("/var/run/reboot-required")).ok()?.modified().ok();
    let packages = fs::read_to_string(tools.file("/var/run/reboot-required.pkgs")).unwrap_or_default();
    Some(RebootMark { packages: packages.lines().map(|l| l.trim().to_string()).collect(), changed_at })
}

/// `.deb` 파일에 적힌 정보
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DebFile {
    pub name: String,
    pub version: String,
    pub arch: String,
}

pub async fn read_deb(tools: &Tools, file: &Path) -> Option<DebFile> {
    let format = "--showformat=${Package}\\n${Version}\\n${Architecture}\\n";
    let text = tools.read("dpkg-deb", &["--show".as_ref(), format.as_ref(), file.as_os_str()]).await.ok()?;
    let mut lines = text.lines().map(str::to_string);
    Some(DebFile { name: lines.next()?, version: lines.next()?, arch: lines.next()? })
}

/// 받은 `.deb`가 설치된 패키지의 새 버전이 아니면 그 이유를 돌려준다. `native`는 이 PC의 CPU이다.
pub fn deb_mismatch(deb: &DebFile, package: &SystemPackage, installed: &str, native: &str) -> Option<Message> {
    let arch = package.arch.as_deref().unwrap_or(native);
    if deb.name != package.bare_name() {
        Some(msg!(ResultDebOtherPackage, found = &deb.name, installed = package.bare_name()))
    } else if deb.arch != "all" && deb.arch != if arch == "all" { native } else { arch } {
        Some(msg!(ResultDebOtherArch, found = &deb.arch, installed = arch))
    } else if apt::compare_versions(installed, &deb.version) != Ordering::Less {
        Some(msg!(ResultDebNotNewer, found = &deb.version, installed = installed))
    } else {
        None
    }
}

/// 다른 프로그램이 패키지 목록을 받는 동안 기다린다. 이 잠금에는 apt의 대기 시간이 적용되지 않는다.
/// 끝까지 풀리지 않으면 그대로 실행하여 apt가 그 사실을 알리게 한다.
#[cfg(not(windows))]
async fn wait_for_index_lock(tools: &Tools) {
    let started = Instant::now();
    while is_index_locked(tools) && started.elapsed() < std::time::Duration::from_secs(APT_LOCK_WAIT_SECS) {
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    }
}

/// 잠금 파일은 그사이 새로 만들어질 수 있어 볼 때마다 정보를 다시 읽는다.
/// btrfs처럼 파일 정보의 장치 번호가 커널이 적는 것과 다른 곳에서는 잠기지 않은 것으로 보여 기다리지 않는다.
#[cfg(not(windows))]
fn is_index_locked(tools: &Tools) -> bool {
    use std::os::unix::fs::MetadataExt;
    let Ok(lock) = fs::metadata(tools.file("/var/lib/apt/lists/lock")) else { return false };
    // `1: POSIX ADVISORY WRITE 프로세스 장치:장치:파일 번호 0 EOF`. 장치 번호만 16진수이다.
    let file = format!("{:02x}:{:02x}:{}", libc::major(lock.dev()), libc::minor(lock.dev()), lock.ino());
    let locks = fs::read_to_string(tools.file("/proc/locks")).unwrap_or_default();
    locks.lines().any(|line| line.split_whitespace().nth(5) == Some(file.as_str()))
}

/// apt가 저장소의 패키지 목록을 새로 받게 한다. 관리자 권한이 필요하므로 사용자가 요청했을 때만 실행한다.
/// 다른 업데이트나 삭제와 겹치지 않게 실행 잠금을 쥔다.
pub async fn refresh_package_index(paths: &AppPaths) -> crate::Result<()> {
    let (_lock, _) = RunLock::acquire(paths).await?;
    let runner = SystemRunner::default();
    if !runner.tools.has("apt-get") {
        return Err(PatchCrabError::Command(msg!(AptMissing)));
    }
    #[cfg(not(windows))]
    wait_for_index_lock(&runner.tools).await;
    // 기다리는 동안 앱이 꺼져도 업데이트가 중단된 것으로 남지 않게 기다린 뒤에 기록을 시작한다.
    let rec = Recorder::start(paths, RunKind::Update, 0, None);
    // 한 저장소라도 받지 못하면 실패로 알린다. 기본값은 경고만 하고 0으로 끝난다.
    let args = ["-o", "APT::Update::Error-Mode=any", "update"].map(String::from);
    let done = runner.run("apt-get", &args, true, "apt", &rec).await;
    rec.finish(None, 0);
    let done = done.map_err(PatchCrabError::Command)?;
    if done.succeeded() { Ok(()) } else { Err(PatchCrabError::Command(explain(SystemManager::Apt, &done).reason)) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn package(manager: SystemManager, name: &str) -> SystemPackage {
        serde_json::from_value(serde_json::json!({
            "manager": manager, "name": name, "branch": "stable", "arch": "x86_64", "available_version": "1:2.0~rc1-1"
        }))
        .unwrap()
    }

    fn done(code: i32, stdout: &str, stderr: &str) -> Done {
        Done { exit_code: Some(code), stdout: stdout.into(), stderr: stderr.into(), no_root: None }
    }

    #[test]
    fn names_that_could_be_options_or_other_commands_are_refused() {
        use SystemManager::{Apt, Flatpak, Snap};
        for (manager, name) in [(Apt, "libfoo-dev"), (Apt, "g++"), (Apt, "wine:i386"), (Flatpak, "org.example.App"), (Snap, "app_two")] {
            assert!(checked(&package(manager, name)).is_ok(), "{name}");
        }
        for (manager, name) in [
            (Apt, "-oDPkg::Pre-Invoke=x"), (Apt, "a b"), (Apt, "a;b"), (Apt, "./x.deb"), (Apt, "a/b"), (Apt, ""), (Apt, "a*"),
            (Flatpak, "--user"), (Flatpak, "org/x"), (Snap, "--devmode"), (Snap, "한글"),
        ] {
            assert!(checked(&package(manager, name)).is_err(), "{name}");
        }
        let mut odd = package(Apt, "demo");
        assert_eq!(apt_update_action(&[&odd]).unwrap(), ["install", "--only-upgrade", "demo=1:2.0~rc1-1"]);
        odd.available_version = Some("1.0 -o x".into());
        assert!(apt_update_action(&[&odd]).is_err());
    }

    #[test]
    fn refusals_are_told_apart_from_failed_commands() {
        use Elevation::{AlreadyRoot, Pkexec, Sudo};
        let wrong = "sudo: 3 incorrect password attempts\n";
        assert_eq!(root_refused(Pkexec, Some(126), "", ""), Some(NoRoot::Declined));
        assert_eq!(root_refused(Pkexec, Some(127), "", "No authentication agent found."), Some(NoRoot::Unavailable));
        let refused = "Error executing command as another user: Not authorized\n\nThis incident has been reported.\n";
        assert_eq!(root_refused(Pkexec, Some(127), "", refused), Some(NoRoot::Declined));
        assert_eq!(root_refused(Sudo, Some(1), "", wrong), Some(NoRoot::Declined));
        assert_eq!(root_refused(Sudo, Some(1), "", "demo is not in the sudoers file.\n"), Some(NoRoot::Unavailable));
        assert_eq!(root_refused(Sudo, Some(1), "", "sudo: a terminal is required to read the password\n"), Some(NoRoot::Unavailable));
        assert_eq!(root_refused(Sudo, Some(1), "Reading package lists...", wrong), None);
        assert_eq!(root_refused(Sudo, Some(1), "", "error: snap \"x\" not found\n"), None);
        // 명령이 시작된 뒤의 126과 127은 그 명령의 종료 코드이다.
        assert_eq!([126, 127].map(|code| root_refused(Pkexec, Some(code), "Reading package lists...", "")), [None, None]);
        assert_eq!(root_refused(AlreadyRoot, Some(126), "", ""), None);
    }

    #[cfg(not(windows))]
    #[test]
    fn the_index_lock_is_matched_by_device_and_file() {
        use std::os::unix::fs::MetadataExt;
        let tmp = tempfile::tempdir().unwrap();
        let tools = Tools { bin: tmp.path().join("bin"), root: tmp.path().to_path_buf() };
        let lock = tmp.path().join("var/lib/apt/lists/lock");
        fs::create_dir_all(lock.parent().unwrap()).unwrap();
        fs::create_dir(tmp.path().join("proc")).unwrap();
        fs::write(&lock, "").unwrap();
        let file = fs::metadata(&lock).unwrap();
        let (major, minor, inode) = (libc::major(file.dev()), libc::minor(file.dev()), file.ino());
        let locked = |major: u32, minor: u32, inode: u64| {
            let line = format!("1: POSIX  ADVISORY  WRITE 812 {major:02x}:{minor:02x}:{inode} 0 EOF\n");
            fs::write(tmp.path().join("proc/locks"), line).unwrap();
            is_index_locked(&tools)
        };
        assert!(locked(major, minor, inode));
        assert!(!locked(major, minor + 1, inode), "다른 장치");
        assert!(!locked(major, minor, inode + 1), "다른 파일");
        assert!(locked(major, minor, inode));
        fs::remove_file(&lock).unwrap();
        assert!(!is_index_locked(&tools), "잠금 파일이 없어짐");
    }

    #[test]
    fn known_failures_name_the_cause() {
        let apt = |stderr: &str| explain(SystemManager::Apt, &done(100, "Reading package lists...\n", stderr));
        let locked = "E: Could not get lock /var/lib/dpkg/lock-frontend. It is held by process 812 (apt-get)\n";
        assert_eq!(apt(locked).code, Some(BlockCode::SystemLocked));
        assert!(apt("E: Failed to fetch http://x  Temporary failure resolving 'x'\n").network);
        let full = apt("W: something\nE: You don't have enough free space in /var/cache/apt/archives/.\n");
        assert_eq!(full.code, Some(BlockCode::DiskSpaceLow));
        assert!(full.reason.to_string().contains("enough free space") && !full.reason.to_string().contains("something"));
        let snap = explain(SystemManager::Snap, &done(1, "", "error: cannot refresh \"x\": snap \"x\" has running apps (x), pids: 7\n"));
        assert_eq!(snap.code, Some(BlockCode::RunningProcess));
    }

    #[test]
    fn kept_config_files_are_read_from_dpkg_output() {
        let text = "Setting up akdemo (2.0) ...\n\nConfiguration file '/etc/akdemo.conf'\n ==> Modified (by you or by a script) since installation.\n ==> Package distributor has shipped an updated version.\n ==> Keeping old config file as default.\nConfiguration file '/etc/other.conf'\n ==> Using new config file as default.\nInstalling new version of config file /etc/third.conf ...\nKeeping old config file as default.\n";
        assert_eq!(kept_config_files(text), ["/etc/akdemo.conf"]);
    }

    #[test]
    fn a_deb_must_be_a_newer_version_of_the_same_package() {
        let deb = |name: &str, version: &str, arch: &str| DebFile { name: name.into(), version: version.into(), arch: arch.into() };
        let of = |arch: &str| SystemPackage { arch: Some(arch.into()), ..package(SystemManager::Apt, "demo") };
        let accepted = |deb: DebFile, arch: &str| deb_mismatch(&deb, &of(arch), "1.0-1", "amd64").is_none();
        assert!(accepted(deb("demo", "1.0-2", "amd64"), "amd64") && accepted(deb("demo", "1.1", "all"), "amd64"));
        assert!(accepted(deb("demo", "1.1", "amd64"), "all"), "all이던 패키지가 이 PC의 CPU용으로 바뀜");
        assert!(!accepted(deb("demo", "1.0-1", "amd64"), "amd64") && !accepted(deb("demo", "1.0~rc1", "amd64"), "amd64"));
        assert!(!accepted(deb("demo", "1.1", "amd64"), "i386") && !accepted(deb("demo", "1.1", "arm64"), "all"));
        assert!(!accepted(deb("demo-cli", "1.1", "amd64"), "amd64"));
    }

    #[test]
    fn a_restart_mark_names_packages_without_the_cpu() {
        let mark = RebootMark { packages: vec!["libdemo".into()], changed_at: None };
        let (mine, other) = (package(SystemManager::Apt, "libdemo:i386"), package(SystemManager::Apt, "tool"));
        assert!(mark.is_for(&mine, &[&mine, &other]) && !mark.is_for(&other, &[&mine, &other]));
        assert!(mark.is_for(&other, &[&other]), "고르지 않은 패키지 때문이면 모두에 알린다");
        let foreign = RebootMark { packages: vec!["libdemo:i386".into()], changed_at: None };
        assert!(foreign.is_for(&mine, &[&mine, &other]) && !foreign.is_for(&other, &[&mine, &other]));
    }

    #[test]
    fn apt_never_removes_or_purges_beyond_the_request() {
        let removing = remove_command(&package(SystemManager::Apt, "demo")).unwrap().1;
        assert_eq!((removing[0].as_str(), removing.last().unwrap().as_str()), ("remove", "demo"));
        for args in [removing, apt_command(true, &apt_update_action(&[&package(SystemManager::Apt, "demo")]).unwrap())] {
            for word in ["--purge", "purge", "autoremove", "--auto-remove", "--allow-remove-essential", "--allow-change-held-packages", "--force-yes"] {
                assert!(!args.iter().any(|a| a == word), "{word}");
            }
        }
    }
}
