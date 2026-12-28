//! @file log.rs
//! @brief 로컬 로그. 한 줄에 사건 하나를 JSON으로 적고 크기가 차면 번호를 붙여 넘김
//!
//! 정해 둔 사건만 받으며, 헤더, 환경 변수, 다른 프로세스의 명령줄을 받는 사건은 없다.
//! 패닉, 화면 오류, 다운로드 실패처럼 자유로운 문장이 들어오는 사건은 적기 전에 [`Redactor`]로 가린다.
//! 쓰지 못해도 오류를 돌려주지 않는다. 로그 때문에 업데이트가 멈추면 안 된다.

use super::redact::Redactor;
use crate::message::Message;
use crate::state::AppPaths;
use crate::update::install_state::{InstallState, StateBasis};
use crate::update::runner::{BlockCode, OutcomeCounts, UpdateItemResult};
use crate::update::services::ServiceOutcome;
use crate::update::{CloseBlock, HistoryOutcome, UpdateMethod};
use chrono::Utc;
use serde::Serialize;
use serde_json::Value;
use std::fs::{self, File};
use std::io::Write;
use std::path::PathBuf;

/// 50개를 한 번에 업데이트하면 대략 100KB를 쓴다. 다섯 파일이면 그런 실행 50번쯤이 남아, 며칠 뒤에 제보해도 찾을 수 있다.
pub const MAX_FILE_BYTES: u64 = 1024 * 1024;
pub const MAX_FILES: usize = 5;
/// 한 사건이 파일 하나를 다 쓰지 않게 하는 글자 수
const MAX_TEXT_CHARS: usize = 2000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunKind {
    Update,
    Uninstall,
    Rollback,
    Install,
}

#[derive(Debug, Serialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event<'a> {
    AppStarted { version: &'a str, commit: &'a str, arch: &'a str, running_as_admin: bool, other_account: bool },
    AppStopped,
    CheckStarted { force: bool, rescan: bool, only: usize },
    CheckFinished {
        elapsed_ms: u64,
        apps: usize,
        outdated: usize,
        rate_limited: bool,
        winget_error: Option<&'a Message>,
        warnings: &'a [Message],
    },
    CheckFailed { elapsed_ms: u64, reason: Message },
    RunStarted { kind: RunKind, items: usize, plan_id: Option<&'a str>, running_as_admin: bool },
    ItemStarted {
        app_id: &'a str,
        app_name: &'a str,
        method: &'a str,
        arp_id: Option<&'a str>,
        from_version: Option<&'a str>,
        to_version: Option<&'a str>,
    },
    Stage { app_id: &'a str, stage: &'a str },
    Download {
        app_id: &'a str,
        file: &'a str,
        url: &'a str,
        bytes: u64,
        elapsed_ms: u64,
        retries: u32,
        resumed: u32,
        failure: Option<&'a Message>,
    },
    Verified { app_id: &'a str, sha256: &'a str, expected_sha256: Option<&'a str>, signer: &'a Value },
    /// PatchCrab이 스스로 실행한 명령만 적는다.
    Command {
        app_id: &'a str,
        program: &'a str,
        args: &'a [String],
        exit_code: Option<i32>,
        elapsed_ms: u64,
        installer_exit_code: Option<&'a str>,
        winget_log: Option<&'a str>,
    },
    /// 프로세스는 이름만 적는다.
    Close {
        app_id: &'a str,
        forced: bool,
        closed: bool,
        close_block: Option<CloseBlock>,
        remaining: Vec<&'a str>,
    },
    /// 업데이트하느라 멈춘 서비스를 되돌린 결과
    Services { app_id: &'a str, services: &'a [ServiceOutcome] },
    ItemFinished(ItemFinished<'a>),
    RunFinished { kind: RunKind, elapsed_ms: u64, counts: Option<OutcomeCounts>, not_run: usize },
    Interrupted { kind: RunKind, interrupted_run_id: &'a str, app_id: &'a str, stage: &'a str, still_running: bool },
    Panic { location: String, message: &'a str },
    UiError { kind: &'a str, message: &'a str, stack: Option<&'a str> },
}

#[derive(Debug, Serialize)]
pub struct ItemFinished<'a> {
    pub app_id: &'a str,
    pub method: Option<UpdateMethod>,
    pub outcome: HistoryOutcome,
    pub block_code: Option<BlockCode>,
    pub install_state: Option<InstallState>,
    pub state_basis: Option<StateBasis>,
    pub exit_code: Option<i32>,
    pub version_after: Option<&'a str>,
    /// 보관한 winget 로그 사본의 파일 이름
    pub winget_log: Option<&'a str>,
    pub reason: Option<&'a Message>,
}

impl<'a> From<&'a UpdateItemResult> for ItemFinished<'a> {
    fn from(r: &'a UpdateItemResult) -> Self {
        Self {
            app_id: &r.app_id,
            method: Some(r.method),
            outcome: r.outcome,
            block_code: r.block_code,
            install_state: r.install_state,
            state_basis: r.state_basis,
            exit_code: r.exit_code,
            version_after: r.verified_version.as_deref(),
            winget_log: r.winget_log.as_deref(),
            reason: r.reason_i18n.as_ref(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Log {
    dir: PathBuf,
    run_id: Option<String>,
    redactor: Redactor,
}

pub fn log_dir(paths: &AppPaths) -> PathBuf {
    paths.data_dir.join("logs")
}

/// 최신 파일부터의 경로. 없는 파일도 들어 있다.
pub fn log_files(paths: &AppPaths) -> Vec<PathBuf> {
    let dir = log_dir(paths);
    (0..MAX_FILES).map(|n| numbered(&dir, n)).collect()
}

fn numbered(dir: &std::path::Path, n: usize) -> PathBuf {
    dir.join(if n == 0 { "patchcrab.jsonl".to_string() } else { format!("patchcrab.{n}.jsonl") })
}

impl Log {
    pub fn new(paths: &AppPaths) -> Self {
        Self { dir: log_dir(paths), run_id: None, redactor: Redactor::system() }
    }

    pub fn for_run(self, run_id: &str) -> Self {
        Self { run_id: Some(run_id.to_string()), ..self }
    }

    pub fn redactor(&self) -> &Redactor {
        &self.redactor
    }

    pub fn write(&self, event: &Event) {
        let _ = self.try_write(event);
    }

    fn try_write(&self, event: &Event) -> std::io::Result<()> {
        let mut line = serde_json::json!({
            "time": Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            "process": process_name(),
            "pid": std::process::id(),
            "run_id": self.run_id,
        });
        if let (Value::Object(line), Value::Object(fields)) = (&mut line, serde_json::to_value(event)?) {
            line.extend(fields.into_iter().filter(|(_, value)| !value.is_null()));
        }
        shorten(&mut line);
        self.redactor.apply_json(&mut line);
        fs::create_dir_all(&self.dir)?;
        let path = numbered(&self.dir, 0);
        if fs::metadata(&path).is_ok_and(|m| m.len() >= MAX_FILE_BYTES) {
            self.rotate();
        }
        // 앱과 CLI가 함께 쓸 수 있어 한 줄을 한 번에 덧붙인다.
        File::options().create(true).append(true).open(path)?.write_all(format!("{line}\n").as_bytes())
    }

    /// 다른 프로세스가 넘기는 중이면 그대로 두고 지금 파일에 이어 쓴다.
    fn rotate(&self) {
        let Ok(lock) = File::options().create(true).truncate(false).write(true).open(self.dir.join("rotate.lock")) else {
            return;
        };
        let full = || fs::metadata(numbered(&self.dir, 0)).is_ok_and(|m| m.len() >= MAX_FILE_BYTES);
        if lock.try_lock().is_ok() && full() {
            let _ = fs::remove_file(numbered(&self.dir, MAX_FILES - 1));
            for n in (0..MAX_FILES - 1).rev() {
                let _ = fs::rename(numbered(&self.dir, n), numbered(&self.dir, n + 1));
            }
        }
    }
}

fn shorten(value: &mut Value) {
    match value {
        Value::String(text) => *text = text.chars().take(MAX_TEXT_CHARS).collect(),
        Value::Array(items) => items.iter_mut().for_each(shorten),
        Value::Object(fields) => fields.values_mut().for_each(shorten),
        _ => {}
    }
}

fn process_name() -> String {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned()))
        .unwrap_or_default()
}

/// 패닉이 난 자리와 이유를 로그에 남긴다. 원래의 처리도 그대로 실행한다.
pub fn install_panic_hook(paths: AppPaths) {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let payload = info.payload();
        let message = payload
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| payload.downcast_ref::<String>().cloned())
            .unwrap_or_default();
        // 소스 위치에는 빌드한 PC의 폴더가 들어 있을 수 있어 파일 이름만 남긴다.
        let location = info.location().map_or(String::new(), |l| {
            format!("{}:{}", l.file().rsplit(['\\', '/']).next().unwrap_or_default(), l.line())
        });
        Log::new(&paths).write(&Event::Panic { location, message: &message });
        previous(info);
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(paths: &AppPaths) -> Vec<Value> {
        let text = fs::read_to_string(log_files(paths).remove(0)).unwrap_or_default();
        text.lines().map(|l| serde_json::from_str(l).unwrap()).collect()
    }

    #[test]
    fn writes_one_redacted_event_per_line() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(dir.path().join("데이터"));
        let log = Log::new(&paths).for_run("run-1");
        let args = ["--id".to_string(), r"C:\Users\someone\a b.exe".to_string(), "--token=abc".to_string()];
        log.write(&Event::Command {
            app_id: "a",
            program: "winget",
            args: &args,
            exit_code: Some(-5),
            elapsed_ms: 1,
            installer_exit_code: None,
            winget_log: None,
        });
        log.write(&Event::AppStopped);
        let lines = lines(&paths);
        assert_eq!(lines.len(), 2);
        assert_eq!((lines[0]["event"].as_str(), lines[0]["run_id"].as_str()), (Some("command"), Some("run-1")));
        assert_eq!(lines[0]["args"][1], r"C:\Users\<user>\a b.exe");
        assert_eq!(lines[0]["args"][2], "--token=<redacted>");
        assert!(lines[0].get("winget_log").is_none());
    }

    /// 화면이 넘긴 글자도 다른 사건처럼 가리고, 어느 줄에서 났는지는 남긴다.
    #[test]
    fn ui_errors_are_redacted_and_keep_the_script_position() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(dir.path().to_path_buf());
        Log::new(&paths).write(&Event::UiError {
            kind: "error",
            message: r"TypeError: cannot read C:\Users\someone\한글 폴더\a.json?token=abc123secret",
            stack: Some("at render (http://tauri.localhost/assets/index-Ab12.js:10:2000)"),
        });
        let line = lines(&paths).remove(0);
        assert_eq!((line["event"].as_str(), line["kind"].as_str()), (Some("ui_error"), Some("error")));
        let message = line["message"].as_str().unwrap();
        assert!(!message.contains("someone") && !message.contains("abc123secret"), "{message}");
        assert!(line["stack"].as_str().unwrap().contains("index-Ab12.js:10:2000"), "{line}");
    }

    #[test]
    fn keeps_a_fixed_number_of_files() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(dir.path().to_path_buf());
        let log = Log::new(&paths);
        fs::create_dir_all(log_dir(&paths)).unwrap();
        for round in 0..MAX_FILES + 2 {
            let mut full = format!("{{\"round\":{round}}}\n").into_bytes();
            full.resize(MAX_FILE_BYTES as usize, b' ');
            fs::write(numbered(&log_dir(&paths), 0), full).unwrap();
            log.write(&Event::AppStopped);
        }
        let files = log_files(&paths);
        assert!(files.iter().all(|f| f.is_file()));
        assert_eq!(fs::read_dir(log_dir(&paths)).unwrap().count(), MAX_FILES + 1);
        assert_eq!(lines(&paths).len(), 1);
        assert!(fs::read_to_string(&files[1]).unwrap().starts_with("{\"round\":6}"));
    }

    #[test]
    fn an_unwritable_folder_is_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(dir.path().to_path_buf());
        // 폴더가 있어야 할 자리에 파일이 있다.
        fs::write(log_dir(&paths), b"x").unwrap();
        Log::new(&paths).write(&Event::AppStopped);
        assert!(log_dir(&paths).is_file());
    }
}
