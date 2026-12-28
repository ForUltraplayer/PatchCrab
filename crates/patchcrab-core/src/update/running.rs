//! @file running.rs
//! @brief 프로그램 폴더 판정 · 그 폴더에서 실행 중인 프로세스와 PatchCrab이 닫지 않는 이유

use crate::detect::{msi, pe_version, portable, registry, zone};
use crate::model::{AppConfig, AppEntry, InstallerKind, PackageManager, SystemManager};
use crate::risk;
use crate::paths::folder_key;
use crate::state::normalize_exe_path_key;
use crate::status;
use crate::uninstall::{close_protection, protected_folders, split_command};
use crate::update::services::{self, ProgramService, ServiceControl};
use crate::update::sys;
use serde::{Deserialize, Serialize};
use std::collections::{HashSet, VecDeque};
use std::path::{Component, Path, PathBuf};

/// 제거 프로그램이나 설치 캐시만 모아 두는 공용 폴더. 여기에 있는 파일로는 프로그램 폴더를 알 수 없다.
/// 여러 프로그램이 함께 쓰는 Linux 폴더는 [`protected_folders`]에서 막는다.
const SHARED_FOLDER_MARKERS: [&str; 4] = [
    r"\package cache\",
    r"\installshield installation information\",
    r"\common files\",
    r"\windows\",
];
/// 안티치트 모듈의 폴더나 파일 이름에 들어 있는 말
const ANTICHEAT_MARKERS: [&str; 13] = [
    "anticheat",
    "anti-cheat",
    "battleye",
    "gameguard",
    "nprotect",
    "xigncode",
    "mhyprot",
    "hoyokprotect",
    "vanguard",
    "blackcipher",
    "punkbuster",
    "pnkbstr",
    "ace-base",
];
const ANTICHEAT_SEARCH_DEPTH: usize = 3;
const ANTICHEAT_SEARCH_LIMIT: usize = 20_000;

/// PatchCrab이 닫지 않고 사용자가 직접 닫도록 안내하는 이유.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CloseBlock {
    ThisApp,
    /// PatchCrab을 실행한 프로그램(터미널 등). 닫으면 PatchCrab도 함께 끝날 수 있다.
    ParentProgram,
    WindowsComponent,
    Driver,
    Service,
    /// 게임이나 안티치트가 있는 프로그램
    Game,
    /// 다른 프로그램과 작업이 불러 쓰는 실행 환경(Python, Node.js 등)
    SharedRuntime,
    /// 같은 폴더를 쓰거나 그 아래에 따로 설치된 다른 프로그램의 것이거나, 그럴 수 있음
    OtherProgram,
    /// 관리자 권한으로 실행 중이라 요청을 보낼 수 없음
    Elevated,
    /// 서비스나 안티치트인지, 또는 이 프로그램의 파일을 실행한 것인지 확인하지 못함
    Unchecked,
}

/// 닫을 때 다시 대조할 프로세스. ID는 다시 쓰일 수 있어 시작 시각까지 같아야 같은 프로세스로 본다.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunningProcess {
    pub pid: u32,
    /// 100나노초 단위 시작 시각. 화면의 숫자 형식으로는 정확히 담을 수 없어 문자열로 둔다.
    pub started_at: Option<String>,
    pub name: String,
    pub path: String,
    /// 이 프로세스를 실행한 프로그램. 여러 작업이 함께 쓰는 실행 환경일 때만 채운다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub close_block: Option<CloseBlock>,
    /// Windows 서비스의 프로세스. 창을 닫아서는 끝나지 않으며, 자동 시작이면 PC를 다시 시작해도 켜진다.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_service: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service_display_name: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub service_auto_start: bool,
    /// 이 프로세스를 실행한 다른 프로그램. Windows의 구성 요소(바탕 화면 등)가 실행했거나 이미 끝났으면 없다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_pid: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_name: Option<String>,
    /// 닫은 뒤 그 프로그램이 곧바로 다시 실행함. 그 프로그램을 먼저 닫아야 한다.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub respawned: bool,
}

impl RunningProcess {
    pub fn is_same(&self, other: &RunningProcess) -> bool {
        self.pid == other.pid && self.started_at.is_some() && self.started_at == other.started_at
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunningCheck {
    pub processes: Vec<RunningProcess>,
    /// 업데이트하는 동안 멈출 수 있는 서비스. `processes`에는 없다.
    pub services: Vec<ProgramService>,
    /// 프로그램 폴더도 실행 파일도 몰라 실행 중인지 확인하지 못함
    pub unknown: bool,
}

impl RunningCheck {
    /// 시험에서 이름만 정한다.
    pub(crate) fn named(names: &[String]) -> Self {
        let process = |name: &String| RunningProcess { name: name.clone(), ..RunningProcess::default() };
        Self { processes: names.iter().map(process).collect(), ..Self::default() }
    }

    /// 같은 이름은 한 번만 적는다.
    pub fn names(&self) -> Vec<String> {
        distinct(self.processes.iter().map(|p| p.name.clone()))
    }

    pub fn close_block(&self) -> Option<CloseBlock> {
        self.processes.iter().find_map(|p| p.close_block)
    }
}

fn distinct(names: impl Iterator<Item = String>) -> Vec<String> {
    let mut names: Vec<String> = names.collect();
    names.sort();
    names.dedup();
    names
}

/// 이 프로세스들을 실행한 프로그램의 이름. 여러 작업이 함께 쓰는 실행 환경일 때만 있다.
pub fn started_by(processes: &[RunningProcess]) -> Vec<String> {
    distinct(processes.iter().filter_map(|p| p.started_by.clone()))
}

/// 실행 중인지 확인할 프로그램과, 다른 프로그램의 폴더를 넘지 않기 위해 대조할 목록.
#[derive(Clone, Copy)]
pub struct RunningScope<'a> {
    pub app: &'a AppEntry,
    pub apps: &'a [AppEntry],
    pub config: &'a AppConfig,
    /// 업데이트할 때만 넣는다. 있으면 이 프로그램의 서비스를 닫을 프로세스와 구분한다.
    pub services: Option<&'a dyn ServiceControl>,
}

impl RunningScope<'_> {
    /// apt와 flatpak은 실행 중에도 바꿀 수 있어 닫지 않는다. snap은 서비스만 스스로 다시 시작하고 나머지는 닫아야 바꾼다.
    pub fn check(&self) -> RunningCheck {
        match self.app.system_package.as_ref().map(|p| p.manager) {
            None => self.check_any(),
            Some(SystemManager::Apt | SystemManager::Flatpak) => RunningCheck::default(),
            Some(SystemManager::Snap) => {
                let services = sys::service_process_ids().unwrap_or_default();
                let mut check = self.check_any();
                check.processes.retain(|p| !services.contains(&p.pid));
                check
            }
        }
    }

    /// 업데이트를 막지 않는 프로그램까지, 지금 실행 중인 프로세스를 찾는다.
    pub fn check_any(&self) -> RunningCheck {
        self.check_with(registered_uninstaller(self.app).as_deref())
    }

    /// 프로그램이 설치된 폴더. 모르면 `None`이다.
    pub fn program_dir(&self) -> Option<PathBuf> {
        self.dir_with(registered_uninstaller(self.app).as_deref())
    }

    fn dir_with(&self, uninstaller: Option<&Path>) -> Option<PathBuf> {
        program_dir(self, uninstaller, msi::installed_files)
    }

    fn check_with(&self, uninstaller: Option<&Path>) -> RunningCheck {
        let dir = self.dir_with(uninstaller);
        let exe = self
            .app
            .executable_path
            .as_deref()
            .filter(|p| !p.trim().is_empty() && !pe_version::is_helper_exe(Path::new(p)))
            .map(|p| normalize_exe_path_key(&real_path(p)));
        if dir.is_none() && exe.is_none() {
            return RunningCheck { unknown: true, ..RunningCheck::default() };
        }
        let prefix = dir.as_deref().map(|dir| folder_key(&real_path(&dir.to_string_lossy())));
        let is_own = |path: &str| {
            let path = normalize_exe_path_key(path);
            exe.as_deref() == Some(path.as_str()) || prefix.as_deref().is_some_and(|dir| path.starts_with(dir))
        };
        let mut processes = sys::running_processes_where(is_own);
        if let Some(dir) = self.app.install_location.as_deref()
            && self.app.package.as_ref().is_some_and(|p| p.manager == PackageManager::Npm || cfg!(not(windows)))
        {
            // npm 도구는 `node`가 실행하므로 명령줄까지 확인한다. Linux의 uv 도구도 폴더 밖의 `python`이 실행한다.
            let scripts = sys::script_processes_in(dir);
            processes.extend(scripts.into_iter().filter(|s| processes.iter().all(|p| p.pid != s.pid)).collect::<Vec<_>>());
        }
        // 안티치트가 있는 게임이나 여러 작업이 함께 쓰는 실행 환경의 서비스는 건드리지 않는다.
        let services = self.services.zip(dir.as_deref()).map_or_else(Vec::new, |(control, dir)| {
            let others = |path: &str| self.belongs_to_other(path, Some(dir));
            let own = services::stoppable_in(dir, control, &others);
            if own.is_empty() || !matches!(self.whole_app_block(Some(dir)), None | Some(CloseBlock::Driver)) {
                return Vec::new();
            }
            services::set_apart(&mut processes, &own, &sys::parent_ids());
            services::describe(&own)
        });
        let service_ids = sys::service_process_ids();
        if processes.iter().any(|p| service_ids.as_ref().is_some_and(|ids| ids.contains(&p.pid)))
            && let Some(control) = self.services.or_else(|| services::system())
        {
            services::name_processes(&mut processes, &control.list().unwrap_or_default());
        }
        self.mark_blocks(&mut processes, dir.as_deref(), service_ids);
        sys::name_parents(&mut processes);
        RunningCheck { processes, services, unknown: false }
    }

    /// 일반 권한에서는 보이지 않는 이 프로그램의 서비스를 서비스 목록에서 찾아 더한다.
    /// 관리자 권한으로 실행하면 막히는 것을 권한을 요청하기 전에 알려 주는 데 쓴다. 멈출 수 있는 서비스는 `check.services`에 이미 있다.
    pub(crate) fn add_services(&self, check: &mut RunningCheck) {
        let Some(control) = self.services else { return };
        let dir = self.program_dir();
        let own_dir = dir.as_deref().map(inside);
        let own_exe = self.app.executable_path.as_deref().filter(|p| !p.trim().is_empty()).map(normalize_exe_path_key);
        let found = services::running_processes(&control.list().unwrap_or_default(), &|image| {
            own_exe.as_deref() == Some(image)
                || own_dir.as_deref().is_some_and(|dir| image.starts_with(dir)) && !self.belongs_to_other(image, dir.as_deref())
        });
        let known = |p: &RunningProcess| {
            check.processes.iter().any(|other| other.pid == p.pid)
                // 한 프로세스에 서비스가 여럿이면 이름이 이어 적혀 있다.
                || p.service_name.iter().flat_map(|names| names.split(", ")).all(|name| check.services.iter().any(|s| s.name == name))
        };
        let new: Vec<_> = found.into_iter().filter(|p| !known(p)).collect();
        check.processes.extend(new);
    }

    /// 프로그램 전체를 닫지 않는 이유
    fn whole_app_block(&self, dir: Option<&Path>) -> Option<CloseBlock> {
        let shared_runtime = risk::is_shared_runtime(self.app);
        if status::is_driver_entry(self.app) {
            Some(CloseBlock::Driver)
        } else if risk::is_game_or_launcher(self.app) {
            Some(CloseBlock::Game)
        } else if let Some(block) = close_protection(self.app) {
            Some(block)
        } else if shared_runtime || status::is_runtime_entry(self.app) {
            Some(CloseBlock::SharedRuntime)
        } else {
            match dir.map(|d| has_anticheat(d, ANTICHEAT_SEARCH_LIMIT)) {
                Some(Some(true)) => Some(CloseBlock::Game),
                Some(None) => Some(CloseBlock::Unchecked),
                Some(Some(false)) | None => None,
            }
        }
    }

    /// `services`가 `None`이면 서비스인지 알 수 없다는 뜻이다.
    fn mark_blocks(&self, processes: &mut [RunningProcess], dir: Option<&Path>, services: Option<HashSet<u32>>) {
        if processes.is_empty() {
            return;
        }
        let shared_runtime = risk::is_shared_runtime(self.app);
        let whole_app = self.whole_app_block(dir);
        let family = sys::own_process_family();
        let windows = std::env::var("SystemRoot").map(|r| folder_key(&r));
        for process in processes {
            let path = normalize_exe_path_key(&process.path);
            if shared_runtime {
                process.started_by = sys::parent_process_name(process.pid);
            }
            process.close_block = if process.pid == std::process::id() {
                Some(CloseBlock::ThisApp)
            } else if family.contains(&process.pid) {
                Some(CloseBlock::ParentProgram)
            } else if windows.as_ref().is_ok_and(|w| path.starts_with(w)) {
                Some(CloseBlock::WindowsComponent)
            } else if services.as_ref().is_some_and(|ids| ids.contains(&process.pid)) {
                Some(CloseBlock::Service)
            } else if whole_app.is_some() {
                whole_app
            } else if self.belongs_to_other(&path, dir) {
                Some(CloseBlock::OtherProgram)
            } else if process.started_at.is_none() || !sys::can_terminate(process.pid) {
                Some(CloseBlock::Elevated)
            } else if services.is_none() || sys::is_installed_file(process.pid).is_none() {
                Some(CloseBlock::Unchecked)
            } else {
                None
            };
        }
    }

    /// 목록의 다른 프로그램. 32비트와 64비트처럼 등록이 둘로 나뉜 같은 프로그램은 뺀다.
    fn others(&self) -> impl Iterator<Item = &AppEntry> {
        let app = self.app;
        let exe = |a: &AppEntry| {
            a.executable_path
                .as_deref()
                .filter(|p| !pe_version::is_helper_exe(Path::new(p)))
                .map(normalize_exe_path_key)
        };
        let own_exe = exe(app);
        self.apps.iter().filter(move |other| {
            let same_publisher = match (&app.publisher, &other.publisher) {
                (Some(a), Some(b)) => a.trim().eq_ignore_ascii_case(b.trim()),
                _ => true,
            };
            let same_program = (own_exe.is_some() && exe(other) == own_exe)
                || (same_publisher && zone::same_program_name(&app.name, &other.name));
            other.id != app.id && !same_program
        })
    }

    /// 같은 폴더를 쓰거나 그 아래에 따로 설치된 다른 프로그램의 프로세스일 수 있는지 확인한다.
    /// 폴더를 함께 쓰면 등록된 실행 파일이 아닌 보조 프로세스는 어느 쪽의 것인지 알 수 없다.
    fn belongs_to_other(&self, path: &str, dir: Option<&Path>) -> bool {
        let own_exe = self.app.executable_path.as_deref().map(normalize_exe_path_key);
        let Some(own) = dir.map(inside).filter(|_| own_exe.as_deref() != Some(path)) else {
            return false;
        };
        self.others().any(|other| {
            let location = other.install_location.as_deref().map(|l| inside(Path::new(l)));
            let exe = other.executable_path.as_deref().map(normalize_exe_path_key);
            let exe_dir = other
                .executable_path
                .as_deref()
                .and_then(|p| Path::new(p).parent())
                .map(inside);
            exe.as_deref() == Some(path)
                || [location, exe_dir].into_iter().flatten().any(|d| d.starts_with(&own) && path.starts_with(&d))
        })
    }
}

/// Linux는 실행 중인 프로그램을 링크가 아닌 실제 위치로 알려 준다.
fn real_path(path: &str) -> String {
    if cfg!(windows) {
        return path.to_string();
    }
    std::fs::canonicalize(path).map_or_else(|_| path.to_string(), |p| p.to_string_lossy().into_owned())
}

/// 이 폴더 안의 경로가 공통으로 갖는 앞부분
fn inside(dir: &Path) -> String {
    folder_key(&dir.to_string_lossy())
}

fn key(path: &Path) -> String {
    normalize_exe_path_key(&path.to_string_lossy())
}

/// 제거 목록에 등록된 제거 명령의 실행 파일
pub(crate) fn registered_uninstaller(app: &AppEntry) -> Option<PathBuf> {
    let info = registry::read_uninstall_info(app.registry_arp_id.as_deref()?)?;
    let (exe, _) = split_command(info.uninstall_string.as_deref()?)?;
    Some(exe)
}

/// 등록된 위치가 없으면 실행 파일과 제거 프로그램의 위치로 추정한다. 둘 다 없는 MSI 프로그램은 `installed`로 설치된 파일을 찾는다.
/// 여러 프로그램이 함께 쓰는 폴더는 쓰지 않는다. 등록된 위치에 다른 프로그램이 함께 있으면 폴더는 그대로 확인하고,
/// 그 프로그램의 프로세스만 [`RunningScope::belongs_to_other`]에서 가려 낸다.
fn program_dir(
    scope: &RunningScope<'_>,
    uninstaller: Option<&Path>,
    installed: impl Fn(&str) -> Vec<PathBuf>,
) -> Option<PathBuf> {
    let app = scope.app;
    let protected: Vec<String> = protected_folders(scope.config).iter().map(|p| key(p)).collect();
    let usable = |dir: &Path| {
        let own = key(dir);
        dir.is_absolute()
            && !dir.components().any(|c| c == Component::ParentDir)
            && !portable::is_drive_root(dir)
            && !protected.iter().any(|p| *p == own || p.starts_with(&inside(dir)))
            && !SHARED_FOLDER_MARKERS.iter().any(|m| inside(dir).ends_with(m))
    };
    if let Some(dir) = app.install_location.as_deref().map(PathBuf::from).filter(|d| usable(d)) {
        return Some(dir);
    }
    let exe = app.executable_path.as_deref().map(Path::new);
    let program = exe.filter(|p| !pe_version::is_helper_exe(p));
    // MSI의 제거 명령은 `MsiExec.exe`라 프로그램의 위치를 알려 주지 않는다.
    let is_msiexec = |p: &Path| p.file_name().is_some_and(|n| n.eq_ignore_ascii_case("msiexec.exe"));
    let remover_dir = uninstaller
        .filter(|p| p.is_absolute() && !is_msiexec(p))
        .or_else(|| exe.filter(|p| pe_version::is_helper_exe(p)))
        .and_then(Path::parent);
    let guess = match (program, remover_dir) {
        // `App\uninstall.exe`와 `App\bin\app.exe`이면 위쪽 폴더가 프로그램 전체이다.
        (Some(exe), Some(dir)) if key(exe).starts_with(&inside(dir)) => Some(dir.to_path_buf()),
        (Some(exe), _) => exe.parent().map(Path::to_path_buf),
        (None, Some(dir)) => Some(dir.to_path_buf()),
        (None, None) if app.installer_kind == InstallerKind::Msi => app
            .registry_arp_id
            .as_deref()
            .and_then(|arp| arp.rsplit('\\').next())
            .filter(|code| registry::is_pure_guid_subkey(code))
            .and_then(|code| {
                let files = installed(code);
                let exe = files.iter().find(|f| f.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")))?;
                // 시작 메뉴의 바로 가기처럼 다른 곳에 있는 파일은 뺀다. 실행 파일만 보면 하위 폴더 하나를 전체로 잘못 볼 수 있다.
                let together: Vec<&PathBuf> =
                    files.iter().filter(|f| common_folder(&[exe, f]).is_some_and(|dir| usable(&dir))).collect();
                common_folder(&together)
            }),
        (None, None) => None,
    };
    let own_folder = |guess: &PathBuf| {
        let own = inside(guess);
        let holds_other = scope.others().any(|other| {
            [&other.install_location, &other.executable_path]
                .into_iter()
                .flatten()
                .any(|p| inside(Path::new(p)).starts_with(&own))
        });
        let shared = SHARED_FOLDER_MARKERS.iter().any(|m| own.contains(m));
        usable(guess) && !holds_other && !shared
    };
    // 시작 메뉴에서 찾은 폴더는 다른 근거가 없을 때만 쓴다.
    guess.filter(own_folder).or_else(|| app.found_location.as_ref().map(|f| PathBuf::from(&f.path)).filter(own_folder))
}

/// 파일이 모두 들어 있는 가장 아래 폴더
fn common_folder(files: &[&PathBuf]) -> Option<PathBuf> {
    let first = files.first()?.parent()?;
    first.ancestors().find(|dir| files.iter().all(|f| key(f).starts_with(&inside(dir)))).map(Path::to_path_buf)
}

/// 안티치트 파일이 있는지 확인한다. 파일이 너무 많아 끝까지 보지 못하면 `None`이다.
fn has_anticheat(dir: &Path, limit: usize) -> Option<bool> {
    let mut seen = 0usize;
    // 안티치트 폴더는 대개 위쪽에 있으므로 얕은 폴더부터 본다.
    let mut pending = VecDeque::from([(dir.to_path_buf(), 0usize)]);
    while let Some((dir, depth)) = pending.pop_front() {
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            seen += 1;
            if seen > limit {
                return None;
            }
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if ANTICHEAT_MARKERS.iter().any(|m| name.contains(m)) {
                return Some(true);
            }
            if depth + 1 < ANTICHEAT_SEARCH_DEPTH && entry.file_type().is_ok_and(|t| t.is_dir()) {
                pending.push_back((entry.path(), depth + 1));
            }
        }
    }
    Some(false)
}

#[cfg(test)]
mod tests;
