//! @file services.rs
//! @brief 프로그램에 딸린 Windows 서비스를 가려내고, 업데이트하는 동안 멈췄다가 원래 상태로 되돌림
//!
//! 서비스는 창이 없어 닫기를 요청할 수 없다. 멈추고 켜려면 관리자 권한이 필요하다.
//! 어느 프로그램의 서비스인지는 이름이 아니라 실행 파일의 위치로 정한다. 확실하지 않으면 멈추지 않는다.

use crate::message::Message;
use crate::model::sentence;
use crate::paths::folder_key;
use crate::state::normalize_exe_path_key;
use crate::update::running::{CloseBlock, RunningProcess};
use crate::update::sys;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const POLL: Duration = Duration::from_millis(200);
/// 멈추거나 켜라고 한 뒤 기다리는 시간. Windows가 서비스에 주는 기본 시간과 같다.
const CHANGE_LIMIT: Duration = Duration::from_secs(30);
/// 멈춘 뒤 스스로 다시 켜지는지 지켜보는 시간
const RESTART_WATCH: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceState {
    Running,
    Stopped,
    /// 켜거나 멈추는 중이거나 일시 중지됨
    Changing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceInfo {
    pub name: String,
    pub display_name: String,
    /// 등록된 실행 파일. 읽지 못했으면 `None`이다.
    pub image: Option<PathBuf>,
    pub state: ServiceState,
    pub pid: u32,
    pub accepts_stop: bool,
    /// Windows를 시작할 때 저절로 켜짐
    pub auto_start: bool,
}

/// 서비스를 읽고 바꾸는 방법. 시험에서는 실제 서비스 대신 가짜를 쓴다. 오류는 Windows 오류 코드이다.
pub trait ServiceControl: Send + Sync {
    /// 켜져 있지 않은 서비스까지 모두 읽는다. 읽지 못하면 `None`이다.
    fn list(&self) -> Option<Vec<ServiceInfo>>;
    /// 이 서비스가 있어야 실행되는 다른 서비스가 있는지. 읽지 못하면 `None`이다.
    fn has_dependents(&self, name: &str) -> Option<bool>;
    /// 하나의 상태만 읽는다. 등록이 없으면 `None`이다.
    fn state(&self, name: &str) -> Option<ServiceState>;
    fn stop(&self, name: &str) -> Result<(), u32>;
    fn start(&self, name: &str) -> Result<(), u32>;
}

/// 업데이트하는 동안 멈출 수 있는, 지금 켜져 있는 서비스
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProgramService {
    pub name: String,
    pub display_name: String,
    /// 실행 파일의 이름. 업데이트로 서비스 이름이 바뀌었을 때 새 서비스를 찾는 데 쓴다.
    pub process: String,
}

/// 그 폴더에 있는 파일인지. MSIX는 폴더 이름에 버전이 들어 있어, 같은 패키지의 다른 버전 폴더도 같은 곳으로 본다.
fn holds(dir: &Path, image: &Path) -> bool {
    let package = |path: &Path| {
        let mut parts = path.components().map(|c| c.as_os_str().to_string_lossy().to_lowercase());
        parts.find(|p| p == "windowsapps")?;
        let folder = parts.next()?;
        Some((folder.split('_').next()?.to_string(), folder.rsplit('_').next()?.to_string()))
    };
    normalize_exe_path_key(&image.to_string_lossy()).starts_with(&folder_key(&dir.to_string_lossy()))
        || package(dir).is_some_and(|own| package(image) == Some(own))
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// 이 폴더에 있는 프로그램의 서비스 가운데 지금 켜져 있고 멈춰도 되는 것. 등록된 실행 파일의 위치로 정한다.
/// 서비스의 프로세스는 다른 계정으로 실행되어 일반 권한으로는 보이지 않을 수 있으므로 프로세스 목록에 기대지 않는다.
/// `others`는 그 경로가 같은 폴더에 있는 다른 프로그램의 것인지 확인한다.
pub(crate) fn stoppable_in(dir: &Path, control: &dyn ServiceControl, others: &dyn Fn(&str) -> bool) -> Vec<ServiceInfo> {
    let own = folder_key(&dir.to_string_lossy());
    let all = control.list().unwrap_or_default();
    let belongs = |s: &ServiceInfo| {
        s.image.as_deref().map(image_key).is_some_and(|image| image.starts_with(&own) && !others(&image))
    };
    let stoppable = |s: &ServiceInfo| {
        s.state == ServiceState::Running
            && s.accepts_stop
            && s.pid != 0
            && belongs(s)
            && control.has_dependents(&s.name) == Some(false)
    };
    // 한 프로세스에 서비스가 여럿이면 모두 멈출 수 있을 때만 멈춘다.
    all.iter()
        .filter(|s| belongs(s) && stoppable(s))
        .filter(|s| all.iter().filter(|other| other.pid == s.pid).all(stoppable))
        .cloned()
        .collect()
}

/// 프로세스에 서비스의 이름을 적는다. 한 프로세스에 서비스가 여럿이면 이름을 이어 적는다.
pub(crate) fn name_processes(processes: &mut [RunningProcess], all: &[ServiceInfo]) {
    for process in processes {
        let own: Vec<&ServiceInfo> = all.iter().filter(|s| s.pid != 0 && s.pid == process.pid && s.state != ServiceState::Stopped).collect();
        let join = |name: fn(&ServiceInfo) -> &str| own.iter().map(|s| name(s)).collect::<Vec<_>>().join(", ");
        process.is_service = !own.is_empty();
        process.service_name = process.is_service.then(|| join(|s| &s.name));
        process.service_display_name = process.is_service.then(|| join(|s| if s.display_name.is_empty() { &s.name } else { &s.display_name }));
        process.service_auto_start = own.iter().any(|s| s.auto_start);
    }
}

/// 등록된 실행 파일이 `is_own`인, 켜져 있는 서비스의 프로세스. 프로세스를 열 권한이 없어도 찾을 수 있다.
pub(crate) fn running_processes(all: &[ServiceInfo], is_own: &dyn Fn(&str) -> bool) -> Vec<RunningProcess> {
    let mut found: Vec<RunningProcess> = Vec::new();
    for service in all.iter().filter(|s| s.state != ServiceState::Stopped && s.pid != 0) {
        let Some(image) = service.image.as_deref().filter(|image| is_own(&image_key(image))) else { continue };
        if found.iter().all(|p| p.pid != service.pid) {
            found.push(RunningProcess {
                pid: service.pid,
                started_at: sys::process_started_at(service.pid).map(|at| at.to_string()),
                name: file_name(image),
                path: image.to_string_lossy().into_owned(),
                close_block: Some(CloseBlock::Service),
                ..RunningProcess::default()
            });
        }
    }
    name_processes(&mut found, all);
    found
}

fn image_key(path: &Path) -> String {
    normalize_exe_path_key(&path.to_string_lossy())
}

/// 멈출 서비스의 프로세스를 뺀다. `parents`는 (프로세스, 부모) 목록이다.
/// 서비스가 사용자 화면에 띄운 같은 실행 파일도 서비스와 함께 끝나므로 뺀다.
pub(crate) fn set_apart(processes: &mut Vec<RunningProcess>, services: &[ServiceInfo], parents: &HashMap<u32, u32>) {
    processes.retain(|p| {
        let part = |s: &ServiceInfo| {
            s.pid == p.pid
                || (parents.get(&p.pid) == Some(&s.pid)
                    && s.image.as_deref().map(image_key) == Some(normalize_exe_path_key(&p.path)))
        };
        !services.iter().any(part)
    });
}

pub(crate) fn describe(services: &[ServiceInfo]) -> Vec<ProgramService> {
    let mut described: Vec<ProgramService> = services
        .iter()
        .map(|s| ProgramService {
            name: s.name.clone(),
            display_name: if s.display_name.is_empty() { s.name.clone() } else { s.display_name.clone() },
            process: s.image.as_deref().map(file_name).unwrap_or_default(),
        })
        .collect();
    described.sort_by(|a, b| a.name.cmp(&b.name));
    described
}

/// 되돌린 결과. 다시 켜져 있지 않은 서비스만 사용자에게 알린다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServiceRestore {
    /// 다시 켜져 있음. 업데이트가 켰거나 PatchCrab이 켰다.
    Running,
    /// 새 버전에는 이 서비스가 없음
    Gone,
    NotStarted,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceOutcome {
    pub name: String,
    pub display_name: String,
    pub restore: ServiceRestore,
    /// 업데이트한 뒤의 이름. 바뀌었을 때만 있다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub renamed_to: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning_i18n: Option<Message>,
}

/// 멈춘 서비스. 업데이트의 성공 여부와 관계없이 [`Self::restore`]를 부른다.
#[must_use]
pub struct Stopped<'a> {
    control: &'a dyn ServiceControl,
    services: Vec<ProgramService>,
    /// 멈추기 전에 등록되어 있던 서비스의 이름. 업데이트로 새로 생긴 서비스를 구분한다.
    before: HashSet<String>,
}

impl<'a> Stopped<'a> {
    /// 모두 멈추고, 스스로 다시 켜지면 한 번 더 멈춘다. 그래도 켜지면 멈춘 것을 되돌리고 이유를 돌려준다.
    /// `gone`은 서비스의 프로세스가 모두 끝났는지 확인한다.
    pub fn stop(
        control: &'a dyn ServiceControl,
        services: &[ProgramService],
        gone: &dyn Fn() -> bool,
    ) -> Result<Self, (Message, Vec<ServiceOutcome>)> {
        let before = control.list().into_iter().flatten().map(|s| s.name.to_lowercase()).collect();
        let stopped = Self { control, services: services.to_vec(), before };
        for service in services {
            if let Err(code) = stopped.stop_one(&service.name) {
                let reason = msg!(ServiceStopFailed, name = &service.display_name, code = code);
                return Err((reason, stopped.restore(&[], false)));
            }
        }
        let restarted = |s: &&ProgramService| !matches!(control.state(&s.name), Some(ServiceState::Stopped) | None);
        for attempt in 0..2 {
            let watched = Instant::now();
            while watched.elapsed() < RESTART_WATCH && !services.iter().any(|s| restarted(&s)) {
                std::thread::sleep(POLL);
            }
            let again: Vec<&ProgramService> = services.iter().filter(restarted).collect();
            let Some(first) = again.first() else { break };
            let failed = again.iter().find_map(|s| stopped.stop_one(&s.name).err());
            if attempt == 1 || failed.is_some() {
                let reason = msg!(ServiceRestartsItself, name = &first.display_name);
                return Err((reason, stopped.restore(&[], false)));
            }
        }
        let waited = Instant::now();
        while !gone() {
            if waited.elapsed() >= CHANGE_LIMIT {
                let names = services.iter().map(|s| s.display_name.as_str()).collect::<Vec<_>>().join(", ");
                return Err((msg!(ServiceStillRunning, name = names), stopped.restore(&[], false)));
            }
            std::thread::sleep(POLL);
        }
        Ok(stopped)
    }

    fn stop_one(&self, name: &str) -> Result<(), u32> {
        /// 이미 멈춰 있음
        const NOT_ACTIVE: u32 = 1062;
        match self.control.stop(name) {
            Ok(()) | Err(NOT_ACTIVE) => {}
            Err(code) => return Err(code),
        }
        self.wait(name, ServiceState::Stopped)
    }

    fn wait(&self, name: &str, wanted: ServiceState) -> Result<(), u32> {
        /// 정해진 시간 안에 응답하지 않음
        const TIMEOUT: u32 = 1053;
        /// 서비스가 등록되어 있지 않음
        const MISSING: u32 = 1060;
        let started = Instant::now();
        loop {
            let state = match self.control.state(name) {
                Some(state) if state == wanted => return Ok(()),
                Some(state) => state,
                // 멈추기를 기다릴 때는 없어진 것도 멈춘 것이다.
                None if wanted == ServiceState::Stopped => return Ok(()),
                None => return Err(MISSING),
            };
            // 켜라고 한 서비스가 곧바로 멈추면 끝까지 기다리지 않는다.
            let gave_up = wanted == ServiceState::Running && state == ServiceState::Stopped;
            if started.elapsed() >= CHANGE_LIMIT || (gave_up && started.elapsed() >= RESTART_WATCH) {
                return Err(TIMEOUT);
            }
            std::thread::sleep(POLL);
        }
    }

    /// 켜져 있던 서비스를 다시 켠다. `dirs`는 업데이트하기 전과 뒤의 프로그램 폴더이다.
    /// 이름이 없어졌으면 그 폴더에서 같은 실행 파일을 쓰는 새 서비스를 찾는다.
    /// `updated`는 새 버전이 설치되었는지이다. 설치되지 않았는데 서비스가 없어졌으면 되돌릴 수 없으므로 알린다.
    pub fn restore(self, dirs: &[PathBuf], updated: bool) -> Vec<ServiceOutcome> {
        self.services.iter().map(|service| self.restore_one(service, dirs, updated)).collect()
    }

    fn restore_one(&self, service: &ProgramService, dirs: &[PathBuf], updated: bool) -> ServiceOutcome {
        let outcome = |restore, renamed_to: Option<String>, warning: Option<Message>| {
            let (warning, warning_i18n) = sentence(warning);
            ServiceOutcome {
                name: service.name.clone(),
                display_name: service.display_name.clone(),
                restore,
                renamed_to,
                warning,
                warning_i18n,
            }
        };
        // 설치가 끝난 직후에는 서비스를 다시 등록하는 중일 수 있어 잠시 기다린다.
        let looked = Instant::now();
        let (found, successor) = loop {
            let found = self.control.state(&service.name).is_some();
            let successor = if found { None } else { self.successor(service, dirs) };
            if found || successor.is_some() || looked.elapsed() >= RESTART_WATCH {
                break (found, successor);
            }
            std::thread::sleep(POLL);
        };
        let renamed = match found {
            true => None,
            false => match successor {
                Some(name) => Some(name),
                None => {
                    let name = &service.display_name;
                    let warning = if updated { msg!(ServiceNotInNewVersion, name = name) } else { msg!(ServiceMissing, name = name) };
                    return outcome(ServiceRestore::Gone, None, Some(warning));
                }
            },
        };
        let name = renamed.as_deref().unwrap_or(&service.name);
        match self.start_one(name) {
            Ok(()) => outcome(ServiceRestore::Running, renamed, None),
            Err(code) => {
                let warning = msg!(ServiceNotRestored, name = &service.display_name, service = name, code = code);
                outcome(ServiceRestore::NotStarted, renamed, Some(warning))
            }
        }
    }

    fn successor(&self, service: &ProgramService, dirs: &[PathBuf]) -> Option<String> {
        let found: Vec<ServiceInfo> = self
            .control
            .list()?
            .into_iter()
            .filter(|s| !self.before.contains(&s.name.to_lowercase()))
            .filter(|s| {
                s.image.as_deref().is_some_and(|image| {
                    file_name(image).eq_ignore_ascii_case(&service.process) && dirs.iter().any(|dir| holds(dir, image))
                })
            })
            .collect();
        match found.as_slice() {
            [only] => Some(only.name.clone()),
            _ => None,
        }
    }

    fn start_one(&self, name: &str) -> Result<(), u32> {
        start(self.control, name)?;
        self.wait(name, ServiceState::Running)
    }
}

/// 이미 켜져 있으면 성공으로 본다.
fn start(control: &dyn ServiceControl, name: &str) -> Result<(), u32> {
    const ALREADY_RUNNING: u32 = 1056;
    match control.start(name) {
        Ok(()) | Err(ALREADY_RUNNING) => Ok(()),
        Err(code) => Err(code),
    }
}

/// 도중에 꺼진 실행이 멈춰 둔 서비스를 다시 켠다. 잠시 기다려도 켜져 있지 않거나 등록이 없으면 거짓이다.
/// 켜라는 요청이 받아들여져도 곧바로 멈추는 서비스가 있어, 요청의 결과가 아니라 상태로 판단한다.
pub(crate) fn revive(control: &dyn ServiceControl, name: &str) -> bool {
    /// 멈추는 중이던 서비스가 멈춘 뒤 켜지기까지 기다리는 시간
    const LIMIT: Duration = Duration::from_secs(10);
    let began = Instant::now();
    let mut tried = None;
    loop {
        match control.state(name) {
            Some(ServiceState::Running) => return true,
            None => return false,
            Some(ServiceState::Stopped) => match tried {
                None if start(control, name).is_err() => return false,
                None => tried = Some(Instant::now()),
                Some(at) if at.elapsed() >= RESTART_WATCH => return false,
                Some(_) => {}
            },
            Some(ServiceState::Changing) => {}
        }
        if began.elapsed() >= LIMIT {
            return false;
        }
        std::thread::sleep(POLL);
    }
}

/// 이 PC의 서비스. Windows가 아니면 없다.
pub fn system() -> Option<&'static dyn ServiceControl> {
    #[cfg(windows)]
    return Some(&System);
    #[cfg(not(windows))]
    None
}

#[cfg(windows)]
struct System;

#[cfg(windows)]
mod windows;

#[cfg(test)]
mod tests;
