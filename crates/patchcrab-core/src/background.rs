//! @file background.rs
//! @brief 새 버전을 정해진 간격으로 확인해 알리는 기능: 운영체제에 등록 · 해제, 확인 실행, 이미 알린 것 기억
//!
//! 기본은 꺼짐이다. 사용자가 직접 켤 때만 등록하고 끌 때 지운다. 설정을 읽거나 앱을 시작하는 것만으로는 등록을 바꾸지 않는다.
//! 상시 실행하는 프로세스는 없다. 운영체제가 시각이 되면 앱을 창 없이 한 번 실행하고, 확인이 끝나면 앱도 끝난다.

use crate::message::{Message, MessageCode};
use crate::model::{AppStatus, BackgroundCheck, InventorySnapshot};
use crate::self_update::{OwnForm, OwnHost};
use crate::state::{AppPaths, InventoryStore, write_json_atomic};
use crate::update::{RunLock, UpdateRuntime};
use crate::{PatchCrabError, Result, edit_config, load_config, product};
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
/// 작업 스케줄러에 등록하는 이름의 앞부분. 뒤에 계정의 SID를 붙인다. 0.2.0-rc.1은 이 이름만 썼다.
const TASK: &str = "PatchCrab update check";
const UNIT: &str = "patchcrab-check";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchedulerKind {
    /// Windows 작업 스케줄러
    Tasks,
    /// systemd의 사용자 타이머
    Systemd,
}

/// 실행한 명령의 종료 코드와 출력. 신호로 끝났으면 종료 코드가 없다.
#[derive(Debug, Clone, Default)]
pub struct ToolOutput {
    pub code: Option<i32>,
    /// 오류 출력. 비어 있으면 표준 출력이다.
    pub text: String,
}

/// 명령을 실행하는 함수. 시험에서는 실행하지 않고 인자만 적는 함수로 바꾼다.
pub type RunTool = Arc<dyn Fn(&str, &[String]) -> io::Result<ToolOutput> + Send + Sync>;

/// 운영체제에 물은 결과. 묻지 못한 것을 없는 것으로 보지 않는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Registration {
    Present,
    Absent,
    Unknown(Message),
}

/// 운영체제의 예약 기능. 현재 사용자의 것만 쓰므로 관리자 권한이 필요 없다.
#[derive(Clone)]
pub struct Scheduler {
    pub kind: SchedulerKind,
    /// 등록할 때 쓰는 파일을 두는 폴더. systemd는 여기에 있는 파일이 곧 등록이다.
    pub folder: PathBuf,
    pub run: RunTool,
    /// 지금 실행 중인 계정의 SID. 작업 스케줄러의 이름은 PC 전체에서 하나뿐이라 계정마다 다르게 짓는 데 쓴다.
    pub account: Option<String>,
    /// 자료 폴더를 따로 지정한 시험 · 격리 실행. 예약은 PC에 하나뿐이고 이 폴더를 물려받지 않으므로, 실제 예약을 읽지도 바꾸지도 않는다.
    pub isolated: bool,
}

type Step<T = ()> = std::result::Result<T, Message>;

impl Scheduler {
    pub fn current(paths: &AppPaths) -> Self {
        let isolated = std::env::var_os("PATCHCRAB_DATA_DIR").is_some();
        #[cfg(windows)]
        return Self { kind: SchedulerKind::Tasks, folder: paths.plans_dir(), run: Arc::new(run_tool), account: crate::update::sys::current_user_sid(), isolated };
        #[cfg(not(windows))]
        {
            let _ = paths;
            let config = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|p| p.is_absolute());
            let config = config.or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".config"))).unwrap_or_default();
            Self { kind: SchedulerKind::Systemd, folder: config.join("systemd").join("user"), run: Arc::new(run_tool), account: None, isolated }
        }
    }

    /// 어느 단계에서 왜 실패했는지 알 수 있도록 시작하지 못한 것과 오류로 끝난 것을 나누고 종료 코드를 적는다.
    fn call(&self, tool: &str, args: &[&str]) -> Step<String> {
        let owned: Vec<String> = args.iter().map(ToString::to_string).collect();
        // `--user`는 언제나 같으므로 무엇을 하는 명령인지만 적는다.
        let command = format!("{tool} {}", args.iter().find(|arg| **arg != "--user").unwrap_or(&""));
        let output = (self.run)(tool, &owned).map_err(|e| msg!(BackgroundStepStart, command = &command, detail = clean(&e.to_string())))?;
        if output.code == Some(0) {
            return Ok(output.text);
        }
        let code = output.code.map_or_else(|| "?".to_string(), |code| code.to_string());
        Err(match clean(&output.text) {
            detail if detail.is_empty() => msg!(BackgroundStepExitOnly, command = command, code = code),
            detail => msg!(BackgroundStepExit, command = command, code = code, detail = detail),
        })
    }

    fn unit(&self, kind: &str) -> PathBuf {
        self.folder.join(format!("{UNIT}.{kind}"))
    }

    fn task(&self) -> Step<String> {
        self.account.as_ref().map(|sid| format!("{TASK} {sid}")).ok_or_else(|| msg!(BackgroundStepAccount))
    }

    /// 예약이 있는지 묻는다. `was_on`은 이 계정이 켠 적이 있다는 뜻으로, 확인하지 못한 까닭을 알릴지 정하는 데만 쓴다.
    pub fn registration(&self, was_on: bool) -> Registration {
        if self.isolated {
            return Registration::Absent;
        }
        match self.kind {
            SchedulerKind::Tasks => {
                let own = self.task().map_or_else(Registration::Unknown, |name| self.query_task(&name));
                if own != Registration::Absent {
                    return own;
                }
                match self.shared_task() {
                    SharedTask::Ours => Registration::Present,
                    // 이 계정이 켰는데 계정별 예약이 없으면 이전 이름의 것이 이 계정의 예약일 수 있다.
                    SharedTask::Unknown(e) if was_on => Registration::Unknown(e),
                    _ => Registration::Absent,
                }
            }
            SchedulerKind::Systemd => match self.timer_is_on() {
                Ok(true) => Registration::Present,
                Ok(false) => Registration::Absent,
                // systemd를 쓰지 않는 PC에서는 켠 적도 없고 만든 파일도 없으면 예약이 있을 수 없다.
                Err(_) if !was_on && !self.unit("timer").exists() => Registration::Absent,
                Err(e) => Registration::Unknown(e),
            },
        }
    }

    fn query_task(&self, name: &str) -> Registration {
        match self.call("schtasks", &["/Query", "/TN", name]) {
            Ok(_) => Registration::Present,
            Err(e) if is_missing_task(&e) => Registration::Absent,
            Err(e) => Registration::Unknown(e),
        }
    }

    /// 0.2.0-rc.1은 모든 계정에서 같은 이름을 썼다. 이 계정이 이 앱을 실행하도록 만든 것만 이 계정의 예약으로 본다.
    fn shared_task(&self) -> SharedTask {
        match self.call("schtasks", &["/Query", "/TN", TASK, "/XML"]) {
            Ok(xml) if self.account.as_deref().is_some_and(|sid| is_our_task(&xml, sid)) => SharedTask::Ours,
            Ok(_) => SharedTask::Others,
            Err(e) if is_missing_task(&e) => SharedTask::Others,
            Err(e) => SharedTask::Unknown(e),
        }
    }

    /// 유닛 파일이 없어도 이미 읽어 들인 타이머는 계속 돌 수 있으므로 파일이 아니라 사용자 관리자에게 묻는다.
    fn timer_is_on(&self) -> Step<bool> {
        let timer = format!("{UNIT}.timer");
        let shown = self.call("systemctl", &["--user", "show", &timer, "--property=ActiveState,UnitFileState"])?;
        let is = |property: &str, value: &str| shown.lines().any(|line| line.trim().split_once('=') == Some((property, value)));
        Ok(is("ActiveState", "active") || is("ActiveState", "activating") || is("UnitFileState", "enabled"))
    }

    /// 실패하면 이미 있던 예약을 그대로 둔다. 새로 만든 것을 확인한 뒤에만 이전 이름의 예약을 지우며,
    /// 그 예약을 지우지 못한 까닭은 등록에 성공한 것과 따로 돌려준다.
    fn register(&self, app: &Path, hours: u32, now: DateTime<Utc>) -> Step<Option<Message>> {
        if self.isolated {
            return Err(msg!(BackgroundIsolated));
        }
        let file_failed = |e: io::Error| msg!(BackgroundStepFile, detail = clean(&e.to_string()));
        match self.kind {
            SchedulerKind::Tasks => {
                let name = self.task()?;
                let file = self.folder.join("background-task.xml");
                fs::create_dir_all(&self.folder).and_then(|()| fs::write(&file, utf16(&task_xml(app, hours, now, self.account.as_deref().unwrap_or_default())))).map_err(file_failed)?;
                let made = self.call("schtasks", &["/Create", "/TN", &name, "/XML", &file.to_string_lossy(), "/F"]);
                let _ = fs::remove_file(&file);
                made?;
                match self.query_task(&name) {
                    Registration::Present => Ok(match self.shared_task() {
                        SharedTask::Ours => self.delete_task(TASK).err(),
                        _ => None,
                    }),
                    Registration::Absent => Err(msg!(BackgroundStepNotMade)),
                    Registration::Unknown(e) => Err(e),
                }
            }
            SchedulerKind::Systemd => {
                let files = [(self.unit("service"), service_unit(app)), (self.unit("timer"), timer_unit(hours))];
                let before = files.each_ref().map(|(file, _)| fs::read(file).ok());
                let timer = format!("{UNIT}.timer");
                let made = fs::create_dir_all(&self.folder)
                    .and_then(|()| files.iter().try_for_each(|(file, text)| fs::write(file, text)))
                    .map_err(file_failed)
                    .and_then(|()| self.call("systemctl", &["--user", "daemon-reload"]))
                    .and_then(|_| self.call("systemctl", &["--user", "enable", &timer]))
                    // 이미 켜져 있던 타이머도 새 간격을 쓰게 한다.
                    .and_then(|_| self.call("systemctl", &["--user", "restart", &timer]));
                if made.is_err() && before.iter().all(Option::is_some) {
                    files.iter().zip(before).for_each(|((file, _), text)| drop(fs::write(file, text.unwrap_or_default())));
                    let _ = self.call("systemctl", &["--user", "daemon-reload"]);
                    let _ = self.call("systemctl", &["--user", "restart", &timer]);
                }
                made.map(|_| None)
            }
        }
    }

    /// 지운 뒤에 다시 물어, 없어진 것을 확인했을 때만 성공이다. 등록되어 있지 않으면 아무것도 하지 않는다.
    pub fn unregister(&self, was_on: bool) -> Step {
        match self.kind {
            _ if self.isolated => Ok(()),
            SchedulerKind::Tasks => {
                let name = self.task()?;
                let own = self.query_task(&name);
                // 이 계정이 켰는데 계정별 예약이 없을 때만 이전 이름의 것을 확인하지 못한 것이 문제가 된다.
                let unsure = was_on && own == Registration::Absent;
                let removed = match own {
                    Registration::Absent => Ok(()),
                    Registration::Unknown(e) => Err(e),
                    Registration::Present => self.delete_task(&name),
                };
                removed.and(match self.shared_task() {
                    SharedTask::Ours => self.delete_task(TASK),
                    SharedTask::Unknown(e) if unsure => Err(e),
                    _ => Ok(()),
                })
            }
            SchedulerKind::Systemd => {
                let files = [self.unit("timer"), self.unit("service")];
                let has_files = files.iter().any(|file| file.symlink_metadata().is_ok());
                if !has_files && self.registration(was_on) == Registration::Absent {
                    return Ok(());
                }
                let timer = format!("{UNIT}.timer");
                let stopped = self.call("systemctl", &["--user", "stop", &timer]);
                let disabled = self.call("systemctl", &["--user", "disable", &timer]);
                // 멈추지 못했어도 파일이 없으면 다음 로그인부터 실행되지 않는다.
                let deleted = files.iter().filter(|file| file.symlink_metadata().is_ok()).try_for_each(fs::remove_file);
                let reloaded = self.call("systemctl", &["--user", "daemon-reload"]);
                deleted.map_err(|e| msg!(BackgroundStepFile, detail = clean(&e.to_string())))?;
                // 이미 멈춰 있던 타이머는 멈추거나 끄는 명령이 오류로 끝날 수 있으므로, 실제로 남아 있을 때만 그 오류를 알린다.
                if self.timer_is_on()? {
                    return stopped.and(disabled).and(Err(msg!(BackgroundStepStillThere)));
                }
                reloaded.map(drop)
            }
        }
    }

    fn delete_task(&self, name: &str) -> Step {
        let deleted = self.call("schtasks", &["/Delete", "/TN", name, "/F"]);
        match self.query_task(name) {
            Registration::Absent => Ok(()),
            Registration::Present => deleted.and(Err(msg!(BackgroundStepStillThere))),
            Registration::Unknown(e) => Err(e),
        }
    }
}

/// 모든 계정이 함께 쓰던 이전 이름의 예약
enum SharedTask {
    Ours,
    /// 없거나 다른 계정 · 다른 프로그램의 것이라 건드리지 않음
    Others,
    Unknown(Message),
}

/// `schtasks`는 작업이 없을 때와 권한이 없을 때 모두 1로 끝나고 이유는 Windows의 언어로 적는다.
/// Windows가 주는 "파일이 없음" 문장과 같을 때만 작업이 없는 것으로 본다.
fn is_missing_task(error: &Message) -> bool {
    let Some(crate::message::Param::Text(detail)) = error.params.get("detail") else { return false };
    [2, 3].iter().any(|code| {
        let localized = io::Error::from_raw_os_error(*code).to_string();
        let localized = localized.split(" (os error").next().unwrap_or_default().trim();
        cfg!(windows) && !localized.is_empty() && detail.contains(localized)
    }) || ["cannot find the file specified", "cannot find the path specified"].iter().any(|text| detail.contains(text))
}

/// 작업의 실행 계정이 이 계정이고, 이 앱을 확인용 인자로 실행하는 것인지
fn is_our_task(xml: &str, sid: &str) -> bool {
    let value = |tag: &str| {
        let (_, rest) = xml.split_once(&format!("<{tag}>"))?;
        Some(rest.split_once("</")?.0.trim().replace("&amp;", "&"))
    };
    let name = |key: &str| std::env::var(key).ok().filter(|name| !name.is_empty());
    // 등록한 뒤에는 SID로 바뀌어 있지만, 이전 버전은 이름으로 적었다.
    let own = value("UserId").is_some_and(|user| {
        user.eq_ignore_ascii_case(sid)
            || name("USERNAME").zip(name("USERDOMAIN")).is_some_and(|(user_name, domain)| user.eq_ignore_ascii_case(&format!(r"{domain}\{user_name}")))
    });
    let runs_this = value("Command").is_some_and(|command| {
        let file = command.trim_matches('"').rsplit(['\\', '/']).next().unwrap_or_default().to_string();
        file.eq_ignore_ascii_case(&product::app_file())
    });
    own && runs_this && value("Arguments").as_deref() == Some(ARGUMENT)
}

/// 화면에 그대로 보여 줄 수 있게 한 줄로 줄이고 사용자와 PC의 이름을 가린다.
fn clean(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    crate::diagnostics::redact::Redactor::system().apply(&line).text.chars().take(300).collect()
}

fn run_tool(tool: &str, args: &[String]) -> io::Result<ToolOutput> {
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
    Ok(ToolOutput { code: output.status.code(), text: console_text(&text) })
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
/// 실행할 계정은 환경 변수의 이름이 아니라 지금 프로세스를 실행한 계정의 SID로 적는다. 이름은 다른 계정과 같을 수 있다.
fn task_xml(app: &Path, hours: u32, now: DateTime<Utc>, sid: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Description>{name}: checks for app updates and shows a notification. Turn it off in {name}.</Description></RegistrationInfo>
  <Triggers><TimeTrigger><Repetition><Interval>PT{hours}H</Interval></Repetition><StartBoundary>{start}</StartBoundary><Enabled>true</Enabled></TimeTrigger></Triggers>
  <Principals><Principal id="Author"><UserId>{user}</UserId><LogonType>InteractiveToken</LogonType><RunLevel>LeastPrivilege</RunLevel></Principal></Principals>
  <Settings><MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy><DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries><StopIfGoingOnBatteries>false</StopIfGoingOnBatteries><StartWhenAvailable>true</StartWhenAvailable><RunOnlyIfNetworkAvailable>true</RunOnlyIfNetworkAvailable><ExecutionTimeLimit>PT1H</ExecutionTimeLimit></Settings>
  <Actions Context="Author"><Exec><Command>{app}</Command><Arguments>{ARGUMENT}</Arguments></Exec></Actions>
</Task>
"#,
        name = product::NAME,
        start = (now + chrono::Duration::hours(i64::from(hours))).format("%Y-%m-%dT%H:%M:%SZ"),
        user = escape_xml(sid),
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
    /// 운영체제에 등록되어 있는 것을 확인함
    pub registered: bool,
    pub registration: RegistrationState,
    /// 예약을 확인하거나 지우지 못한 까닭. 설정과 예약은 따로 바뀌므로 `enabled`가 거짓이어도 있을 수 있다.
    #[serde(default)]
    pub problem: Option<String>,
    #[serde(default)]
    pub problem_i18n: Option<Message>,
    /// 끌 때 설정 파일이 손상되어 있어 바꾸지 않고 남겨 둔 까닭
    #[serde(default)]
    pub settings_error: Option<String>,
    #[serde(default)]
    pub settings_error_i18n: Option<Message>,
    /// 켠 뒤 앱의 위치가 바뀌어 다시 켜야 함
    pub app_moved: bool,
    pub last_run_at: Option<String>,
    pub last_outcome: Option<BackgroundOutcome>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RegistrationState {
    Present,
    Absent,
    /// 권한이 없거나 명령이 실패해 확인하지 못함
    Unknown,
}

impl BackgroundStatus {
    fn with_problem(self, problem: Message) -> Self {
        Self { problem: Some(problem.to_string()), problem_i18n: Some(problem), ..self }
    }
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
    /// 운영체제가 알림을 받아들임. 사용자가 보았는지는 알 수 없음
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
    Ok(status_of(paths, load_config(paths)?.background_check, scheduler, host, runtime).await)
}

async fn status_of(paths: &AppPaths, setting: BackgroundCheck, scheduler: &Scheduler, host: &OwnHost, runtime: &UpdateRuntime) -> BackgroundStatus {
    let BackgroundCheck { enabled, interval_hours } = setting;
    let state = State::load(paths);
    let app = app_to_run(host, runtime).await;
    let reason = app.as_ref().err().cloned();
    let (registration, problem) = match scheduler.registration(enabled) {
        Registration::Present => (RegistrationState::Present, None),
        Registration::Absent => (RegistrationState::Absent, None),
        Registration::Unknown(e) => (RegistrationState::Unknown, Some(msg!(BackgroundQueryFailed, detail = e))),
    };
    BackgroundStatus {
        enabled,
        interval_hours,
        supported: app.is_ok(),
        unsupported_reason: reason.as_ref().map(Message::to_string),
        unsupported_reason_i18n: reason,
        registered: registration == RegistrationState::Present,
        registration,
        problem: problem.as_ref().map(Message::to_string),
        problem_i18n: problem,
        settings_error: None,
        settings_error_i18n: None,
        app_moved: enabled && app.is_ok_and(|app| state.app.as_ref().is_some_and(|registered| *registered != app)),
        last_run_at: state.last_run_at,
        last_outcome: state.last_outcome,
    }
}

/// 사용자가 켜거나 끌 때만 부른다. 이미 켜져 있으면 간격과 앱의 위치를 새로 등록한다.
/// 끌 때 예약을 지우지 못했거나 설정 파일을 읽지 못했으면 오류가 아니라 결과의 `problem`과 `settings_error`로 알린다.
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
        let mut config = edit_config(paths, false)?;
        config.background_check = wanted;
        config.save()
    };
    let failed = |detail: Message| msg!(BackgroundRegisterFailed, detail = detail);
    let current = load_config(paths);
    if !wanted.enabled {
        // 설정 파일이 손상되어 읽지 못해도 예약은 지운다. 앱을 제거할 때도 이 순서로 부른다. 손상된 파일은 고칠 수 있게 그대로 둔다.
        let was_on = current.as_ref().map_or(true, |config| config.background_check.enabled);
        let removed = scheduler.unregister(was_on);
        // 등록을 지우지 못해도 설정은 끈다. 그러면 남은 예약이 실행되어도 확인하지 않고 끝난다. 켠 적이 없으면 파일을 쓰지 않는다.
        let (setting, settings_error) = match current {
            Ok(config) if config.background_check.enabled => {
                let off = BackgroundCheck { enabled: false, ..config.background_check };
                save(off)?;
                (off, None)
            }
            Ok(config) => (config.background_check, None),
            Err(e) => (BackgroundCheck::default(), Some(msg!(BackgroundSettingsUnreadable, detail = e))),
        };
        if removed.is_ok() {
            let _ = fs::remove_file(paths.background_path());
        }
        let status = status_of(paths, setting, scheduler, host, runtime).await;
        let status = BackgroundStatus { settings_error: settings_error.as_ref().map(Message::to_string), settings_error_i18n: settings_error, ..status };
        return Ok(match removed {
            Ok(()) => status,
            Err(e) => status.with_problem(failed(e)),
        });
    }
    if !INTERVAL_HOURS.contains(&wanted.interval_hours) {
        return Err(PatchCrabError::InvalidInput(msg!(BackgroundInterval, min = *INTERVAL_HOURS.start() as usize, max = *INTERVAL_HOURS.end() as usize)));
    }
    let was_on = current?.background_check.enabled;
    let app = app_to_run(host, runtime).await.map_err(PatchCrabError::Command)?;
    let existed = scheduler.registration(was_on) != Registration::Absent;
    let made = scheduler.register(&app, wanted.interval_hours, Utc::now()).map_err(|e| match e.code {
        MessageCode::BackgroundIsolated => PatchCrabError::Command(e),
        _ => PatchCrabError::Command(failed(e)),
    });
    let saved = made.and_then(|leftover| {
        save(wanted)?;
        let state = State { app: Some(app), ..State::load(paths) };
        write_json_atomic(&paths.background_path(), &state)?;
        Ok(leftover)
    });
    match saved {
        Ok(leftover) => {
            let status = background_status_with(paths, scheduler, host, runtime).await?;
            Ok(leftover.map_or(status.clone(), |e| status.with_problem(failed(e))))
        }
        // 다시 등록하지 못했어도 이전 예약은 그대로 있으므로 켜진 채로 둔다.
        Err(e) if existed && was_on => Err(e),
        Err(e) => {
            // 설정에는 꺼짐으로 보이는데 등록만 남는 일이 없게 한다. 원래 있던 것은 지우지 않는다.
            if !existed {
                let _ = scheduler.unregister(true);
            }
            if was_on {
                let _ = save(BackgroundCheck { enabled: false, ..wanted });
            }
            Err(e)
        }
    }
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
            // 고정한 프로그램은 보안 수정이 있을 때만 알린다. 고정하기 전에 같은 버전을 이미 알렸어도 한 번은 알리도록 다르게 적는다.
            let updates: BTreeMap<String, (String, String)> = snapshot
                .apps
                .iter()
                .filter(|app| app.status == AppStatus::Outdated && app.received_file.is_none() && !app.is_quietly_pinned())
                .map(|app| {
                    let version = app.latest_version_raw.clone().unwrap_or_default();
                    let known = if app.pin.is_some() { format!("security:{version}") } else { version };
                    (app.id.clone(), (app.name.clone(), known))
                })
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
