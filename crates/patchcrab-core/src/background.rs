//! @file background.rs
//! @brief 새 버전을 정해진 간격으로 확인해 알리는 기능: 운영체제에 등록 · 해제, 확인 실행, 이미 알린 것 기억
//!
//! 기본은 꺼짐이다. 사용자가 직접 켤 때만 등록하고 끌 때 지운다. 설정을 읽거나 앱을 시작하는 것만으로는 등록을 바꾸지 않는다.
//! 상시 실행하는 프로세스는 없다. 운영체제가 시각이 되면 앱을 창 없이 한 번 실행하고, 확인이 끝나면 앱도 끝난다.

use crate::message::Message;
use crate::model::{AppStatus, BackgroundCheck, InventorySnapshot};
use crate::self_update::{OwnForm, OwnHost};
use crate::state::{AppPaths, ConfigStore, InventoryStore, write_json_atomic};
use crate::update::{RunLock, UpdateRuntime};
use crate::{PatchCrabError, Result, load_config, product};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// 운영체제가 앱을 창 없이 실행할 때 넘기는 인자
pub const ARGUMENT: &str = "--background-check";
pub const INTERVAL_HOURS: std::ops::RangeInclusive<u32> = 6..=168;
const TASK: &str = "PatchCrab update check";
const UNIT: &str = "patchcrab-check";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchedulerKind {
    /// Windows 작업 스케줄러
    Tasks,
    /// systemd의 사용자 타이머
    Systemd,
}

/// 명령을 실행해 성공했는지와 출력을 돌려준다. 시험에서는 실행하지 않고 인자만 적는 함수로 바꾼다.
pub type RunTool = Arc<dyn Fn(&str, &[String]) -> io::Result<(bool, String)> + Send + Sync>;

/// 운영체제의 예약 기능. 현재 사용자의 것만 쓰므로 관리자 권한이 필요 없다.
#[derive(Clone)]
pub struct Scheduler {
    pub kind: SchedulerKind,
    /// 등록할 때 쓰는 파일을 두는 폴더. systemd는 여기에 있는 파일이 곧 등록이다.
    pub folder: PathBuf,
    pub run: RunTool,
    /// 자료 폴더를 따로 지정한 시험 · 격리 실행. 예약은 PC에 하나뿐이고 이 폴더를 물려받지 않으므로, 실제 예약을 읽지도 바꾸지도 않는다.
    pub isolated: bool,
}

impl Scheduler {
    pub fn current(paths: &AppPaths) -> Self {
        let isolated = std::env::var_os("PATCHCRAB_DATA_DIR").is_some();
        if cfg!(windows) {
            return Self { kind: SchedulerKind::Tasks, folder: paths.plans_dir(), run: Arc::new(run_tool), isolated };
        }
        let config = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|p| p.is_absolute());
        let config = config.or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".config"))).unwrap_or_default();
        Self { kind: SchedulerKind::Systemd, folder: config.join("systemd").join("user"), run: Arc::new(run_tool), isolated }
    }

    fn call(&self, tool: &str, args: &[&str]) -> std::result::Result<(), Message> {
        let args: Vec<String> = args.iter().map(ToString::to_string).collect();
        match (self.run)(tool, &args) {
            Ok((true, _)) => Ok(()),
            Ok((false, text)) => Err(msg!(BackgroundRegisterFailed, detail = text.trim())),
            Err(e) => Err(msg!(BackgroundRegisterFailed, detail = e)),
        }
    }

    fn succeeds(&self, tool: &str, args: &[&str]) -> bool {
        self.call(tool, args).is_ok()
    }

    fn unit(&self, kind: &str) -> PathBuf {
        self.folder.join(format!("{UNIT}.{kind}"))
    }

    pub fn is_registered(&self) -> bool {
        match self.kind {
            _ if self.isolated => false,
            SchedulerKind::Tasks => self.succeeds("schtasks", &["/Query", "/TN", TASK]),
            SchedulerKind::Systemd => self.unit("timer").is_file() && self.succeeds("systemctl", &["--user", "is-enabled", &format!("{UNIT}.timer")]),
        }
    }

    fn register(&self, app: &Path, hours: u32, now: DateTime<Utc>) -> std::result::Result<(), Message> {
        if self.isolated {
            return Err(msg!(BackgroundIsolated));
        }
        let failed = |e: io::Error| msg!(BackgroundRegisterFailed, detail = e);
        fs::create_dir_all(&self.folder).map_err(failed)?;
        match self.kind {
            SchedulerKind::Tasks => {
                let file = self.folder.join("background-task.xml");
                fs::write(&file, utf16(&task_xml(app, hours, now))).map_err(failed)?;
                let made = self.call("schtasks", &["/Create", "/TN", TASK, "/XML", &file.to_string_lossy(), "/F"]);
                let _ = fs::remove_file(&file);
                made
            }
            SchedulerKind::Systemd => {
                fs::write(self.unit("service"), service_unit(app)).map_err(failed)?;
                fs::write(self.unit("timer"), timer_unit(hours)).map_err(failed)?;
                let timer = format!("{UNIT}.timer");
                self.call("systemctl", &["--user", "daemon-reload"])
                    .and_then(|()| self.call("systemctl", &["--user", "enable", &timer]))
                    // 이미 켜져 있던 타이머도 새 간격을 쓰게 한다.
                    .and_then(|()| self.call("systemctl", &["--user", "restart", &timer]))
            }
        }
    }

    /// 등록되어 있지 않으면 아무것도 하지 않는다.
    pub fn unregister(&self) -> std::result::Result<(), Message> {
        match self.kind {
            _ if self.isolated => Ok(()),
            SchedulerKind::Tasks if !self.is_registered() => Ok(()),
            SchedulerKind::Tasks => self.call("schtasks", &["/Delete", "/TN", TASK, "/F"]),
            SchedulerKind::Systemd => {
                let files = [self.unit("timer"), self.unit("service")];
                if !files.iter().any(|file| file.exists()) {
                    return Ok(());
                }
                let stopped = self.call("systemctl", &["--user", "disable", "--now", &format!("{UNIT}.timer")]);
                // 멈추지 못했어도 파일이 없으면 다음 로그인부터 실행되지 않는다.
                for file in files.iter().filter(|file| file.exists()) {
                    fs::remove_file(file).map_err(|e| msg!(BackgroundRegisterFailed, detail = e))?;
                }
                let _ = self.call("systemctl", &["--user", "daemon-reload"]);
                stopped
            }
        }
    }
}

fn run_tool(tool: &str, args: &[String]) -> io::Result<(bool, String)> {
    // 사용자 폴더에 같은 이름으로 둔 파일을 실행하지 않도록 시스템 폴더의 것을 쓴다.
    let path = if cfg!(windows) {
        PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into())).join("System32").join(format!("{tool}.exe"))
    } else {
        Path::new("/usr/bin").join(tool)
    };
    let mut command = std::process::Command::new(path);
    command.args(args).stdin(std::process::Stdio::null());
    crate::update::sys::outside_app_image(&mut command);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut command, windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
    let output = command.output()?;
    let text = if output.stderr.is_empty() { output.stdout } else { output.stderr };
    Ok((output.status.success(), console_text(&text)))
}

/// `schtasks`는 오류를 UTF-8이 아니라 콘솔의 문자 집합(한국어 Windows는 CP949)으로 적는다.
#[cfg(windows)]
fn console_text(bytes: &[u8]) -> String {
    use windows_sys::Win32::Globalization::{CP_OEMCP, MultiByteToWideChar};
    let length = i32::try_from(bytes.len()).unwrap_or(0);
    // 한 바이트가 UTF-16 두 단위보다 많아지지 않는다.
    let mut wide = vec![0u16; bytes.len() * 2];
    let written = unsafe { MultiByteToWideChar(CP_OEMCP, 0, bytes.as_ptr(), length, wide.as_mut_ptr(), wide.len() as i32) };
    String::from_utf16_lossy(&wide[..written.max(0) as usize])
}

#[cfg(not(windows))]
fn console_text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn utf16(text: &str) -> Vec<u8> {
    std::iter::once(0xfeff).chain(text.encode_utf16()).flat_map(u16::to_le_bytes).collect()
}

fn escape_xml(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// 로그인해 있을 때만 일반 권한으로 실행한다. 배터리로 쓰는 중에도 실행하고, PC가 꺼져 있어 지나간 시각은 다음에 한 번만 실행한다.
fn task_xml(app: &Path, hours: u32, now: DateTime<Utc>) -> String {
    let user = std::env::var("USERNAME").ok().filter(|name| !name.is_empty()).map(|name| {
        let name = std::env::var("USERDOMAIN").map_or(name.clone(), |domain| format!(r"{domain}\{name}"));
        format!("<UserId>{}</UserId>", escape_xml(&name))
    });
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Description>{name}: checks for app updates and shows a notification. Turn it off in {name}.</Description></RegistrationInfo>
  <Triggers><TimeTrigger><Repetition><Interval>PT{hours}H</Interval></Repetition><StartBoundary>{start}</StartBoundary><Enabled>true</Enabled></TimeTrigger></Triggers>
  <Principals><Principal id="Author">{user}<LogonType>InteractiveToken</LogonType><RunLevel>LeastPrivilege</RunLevel></Principal></Principals>
  <Settings><MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy><DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries><StopIfGoingOnBatteries>false</StopIfGoingOnBatteries><StartWhenAvailable>true</StartWhenAvailable><RunOnlyIfNetworkAvailable>true</RunOnlyIfNetworkAvailable><ExecutionTimeLimit>PT1H</ExecutionTimeLimit></Settings>
  <Actions Context="Author"><Exec><Command>{app}</Command><Arguments>{ARGUMENT}</Arguments></Exec></Actions>
</Task>
"#,
        name = product::NAME,
        start = (now + chrono::Duration::hours(i64::from(hours))).format("%Y-%m-%dT%H:%M:%SZ"),
        user = user.unwrap_or_default(),
        app = escape_xml(&app.to_string_lossy()),
    )
}

/// 앱을 지운 뒤 파일이 남아도 오류를 내지 않도록 실행 파일이 있을 때만 시작한다.
fn service_unit(app: &Path) -> String {
    let path = app.to_string_lossy().replace('%', "%%");
    let quoted = path.replace('\\', r"\\").replace('"', "\\\"").replace('$', "$$");
    format!(
        "[Unit]\nDescription={name} update check\nConditionPathExists={path}\n\n[Service]\nType=oneshot\nExecStart=\"{quoted}\" {ARGUMENT}\n",
        name = product::NAME
    )
}

fn timer_unit(hours: u32) -> String {
    format!(
        "[Unit]\nDescription={} update check\n\n[Timer]\nOnStartupSec=15min\nOnUnitActiveSec={hours}h\n\n[Install]\nWantedBy=timers.target\n",
        product::NAME
    )
}

/// 마지막 실행과 이미 알린 버전
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct State {
    #[serde(default)]
    app: Option<PathBuf>,
    #[serde(default)]
    last_run_at: Option<String>,
    #[serde(default)]
    last_outcome: Option<BackgroundOutcome>,
    /// 프로그램 ID와 알린 버전. 같은 버전을 두 번 알리지 않는다.
    #[serde(default)]
    notified: BTreeMap<String, String>,
}

impl State {
    fn load(paths: &AppPaths) -> Self {
        fs::read_to_string(paths.background_path()).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackgroundStatus {
    pub enabled: bool,
    pub interval_hours: u32,
    /// 이 설치 형태에서 켤 수 있음
    pub supported: bool,
    pub unsupported_reason: Option<String>,
    pub unsupported_reason_i18n: Option<Message>,
    /// 운영체제에 등록되어 있음
    pub registered: bool,
    /// 켠 뒤 앱의 위치가 바뀌어 다시 켜야 함
    pub app_moved: bool,
    pub last_run_at: Option<String>,
    pub last_outcome: Option<BackgroundOutcome>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackgroundOutcome {
    /// 꺼져 있어 확인하지 않음
    Disabled,
    /// 마지막 확인에서 정해진 간격이 지나지 않음
    TooSoon,
    /// 앱이나 명령이 업데이트 · 삭제를 실행 중임
    Busy,
    NothingNew,
    Notified,
    Failed,
}

/// 새로 알릴 업데이트
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub names: Vec<String>,
}

/// 예약에 등록할 앱의 실행 파일. 설치 형태를 알 수 없거나 직접 빌드한 파일은 등록하지 않는다.
async fn app_to_run(host: &OwnHost, runtime: &UpdateRuntime) -> std::result::Result<PathBuf, Message> {
    let own = host.install(runtime).await.map_err(|_| msg!(BackgroundUnsupported))?;
    let app = match own.form {
        OwnForm::WindowsInstaller | OwnForm::WindowsPortable => own.location.join(product::app_file()),
        OwnForm::Deb => own.location.with_file_name(product::app_file()),
        OwnForm::AppImage => own.location,
    };
    if app.is_file() { Ok(app) } else { Err(msg!(BackgroundUnsupported)) }
}

pub async fn background_status(paths: &AppPaths) -> Result<BackgroundStatus> {
    background_status_with(paths, &Scheduler::current(paths), &OwnHost::current(), &UpdateRuntime::default()).await
}

pub async fn background_status_with(paths: &AppPaths, scheduler: &Scheduler, host: &OwnHost, runtime: &UpdateRuntime) -> Result<BackgroundStatus> {
    let BackgroundCheck { enabled, interval_hours } = load_config(paths)?.background_check;
    let state = State::load(paths);
    let app = app_to_run(host, runtime).await;
    let reason = app.as_ref().err().cloned();
    Ok(BackgroundStatus {
        enabled,
        interval_hours,
        supported: app.is_ok(),
        unsupported_reason: reason.as_ref().map(Message::to_string),
        unsupported_reason_i18n: reason,
        registered: scheduler.is_registered(),
        app_moved: enabled && app.is_ok_and(|app| state.app.as_ref().is_some_and(|registered| *registered != app)),
        last_run_at: state.last_run_at,
        last_outcome: state.last_outcome,
    })
}

/// 사용자가 켜거나 끌 때만 부른다. 이미 켜져 있으면 간격과 앱의 위치를 새로 등록한다.
pub async fn set_background_check(paths: &AppPaths, wanted: BackgroundCheck) -> Result<BackgroundStatus> {
    set_background_check_with(paths, wanted, &Scheduler::current(paths), &OwnHost::current(), &UpdateRuntime::default()).await
}

pub async fn set_background_check_with(
    paths: &AppPaths,
    wanted: BackgroundCheck,
    scheduler: &Scheduler,
    host: &OwnHost,
    runtime: &UpdateRuntime,
) -> Result<BackgroundStatus> {
    let save = |wanted: BackgroundCheck| -> Result<()> {
        let mut config = load_config(paths)?;
        config.background_check = wanted;
        ConfigStore::new(paths.config_path()).save(&config)
    };
    if !wanted.enabled {
        // 설정 파일이 손상되어 읽지 못해도 예약은 지운다. 앱을 제거할 때도 이 순서로 부른다.
        let removed = scheduler.unregister().map_err(PatchCrabError::Command);
        let current = load_config(paths)?.background_check;
        // 등록을 지우지 못해도 설정은 끈다. 그러면 남은 예약이 실행되어도 확인하지 않고 끝난다. 켠 적이 없으면 파일을 쓰지 않는다.
        if current.enabled {
            save(BackgroundCheck { enabled: false, ..current })?;
        }
        removed?;
        let _ = fs::remove_file(paths.background_path());
        return background_status_with(paths, scheduler, host, runtime).await;
    }
    if !INTERVAL_HOURS.contains(&wanted.interval_hours) {
        return Err(PatchCrabError::InvalidInput(msg!(BackgroundInterval, min = *INTERVAL_HOURS.start() as usize, max = *INTERVAL_HOURS.end() as usize)));
    }
    let app = app_to_run(host, runtime).await.map_err(PatchCrabError::Command)?;
    let made = scheduler.register(&app, wanted.interval_hours, Utc::now()).map_err(PatchCrabError::Command);
    let saved = made.and_then(|()| save(wanted)).and_then(|()| {
        let state = State { app: Some(app), ..State::load(paths) };
        write_json_atomic(&paths.background_path(), &state)
    });
    if let Err(e) = saved {
        // 설정에는 꺼짐으로 보이는데 등록만 남는 일이 없게 한다.
        let _ = scheduler.unregister();
        let _ = save(BackgroundCheck { enabled: false, ..wanted });
        return Err(e);
    }
    background_status_with(paths, scheduler, host, runtime).await
}

/// 예약된 시각에 한 번 실행한다. 새로 알릴 것이 있을 때만 `notify`를 부른다.
pub async fn run_background_check(paths: &AppPaths, notify: impl Fn(&Notice) -> bool) -> BackgroundOutcome {
    let check = || async {
        let existing = InventoryStore::new(paths.inventory_path()).load()?;
        Ok(Box::pin(crate::check_updates(paths, &load_config(paths)?, existing, None, false, true, None)).await?.0)
    };
    run_background_check_with(paths, Utc::now(), check, notify).await
}

pub async fn run_background_check_with<C: Future<Output = Result<InventorySnapshot>>>(
    paths: &AppPaths,
    now: DateTime<Utc>,
    check: impl FnOnce() -> C,
    notify: impl Fn(&Notice) -> bool,
) -> BackgroundOutcome {
    let Ok(config) = load_config(paths) else { return BackgroundOutcome::Failed };
    let BackgroundCheck { enabled, interval_hours } = config.background_check;
    if !enabled {
        return BackgroundOutcome::Disabled;
    }
    let mut state = State::load(paths);
    let elapsed = state
        .last_run_at
        .as_deref()
        .and_then(|at| DateTime::parse_from_rfc3339(at).ok())
        .map(|at| now - at.with_timezone(&Utc))
        // 시계를 앞으로 돌렸다가 되돌리면 음수가 된다. 이때는 확인한다.
        .filter(|elapsed| *elapsed >= chrono::Duration::zero());
    // 예약이 몇 분 일찍 실행되어도 한 번을 거르지 않게 1시간을 뺀다.
    if elapsed.is_some_and(|elapsed| elapsed < chrono::Duration::hours(i64::from(interval_hours) - 1)) {
        return BackgroundOutcome::TooSoon;
    }
    // 업데이트하는 동안 목록을 다시 읽으면 바뀌는 중인 버전을 저장할 수 있다.
    let Ok(_lock) = RunLock::hold(paths) else { return BackgroundOutcome::Busy };
    let outcome = match check().await {
        Err(_) => BackgroundOutcome::Failed,
        Ok(snapshot) => {
            let updates: BTreeMap<String, (String, String)> = snapshot
                .apps
                .iter()
                .filter(|app| app.status == AppStatus::Outdated && app.received_file.is_none())
                .map(|app| (app.id.clone(), (app.name.clone(), app.latest_version_raw.clone().unwrap_or_default())))
                .collect();
            let new: Vec<String> =
                updates.iter().filter(|(id, (_, version))| state.notified.get(*id) != Some(version)).map(|(_, (name, _))| name.clone()).collect();
            if new.is_empty() {
                BackgroundOutcome::NothingNew
            } else if notify(&Notice { names: new }) {
                // 업데이트한 프로그램은 빠지므로 목록이 계속 늘지 않는다.
                state.notified = updates.into_iter().map(|(id, (_, version))| (id, version)).collect();
                BackgroundOutcome::Notified
            } else {
                BackgroundOutcome::Failed
            }
        }
    };
    (state.last_run_at, state.last_outcome) = (Some(now.to_rfc3339()), Some(outcome));
    let _ = write_json_atomic(&paths.background_path(), &state);
    outcome
}

#[cfg(test)]
mod tests;
