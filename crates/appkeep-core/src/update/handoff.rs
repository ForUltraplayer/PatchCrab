//! @file handoff.rs
//! @brief 확인한 계획 하나만 관리자 권한의 다른 프로세스로 실행하고 진행과 결과를 받아 옴
//!
//! 앱은 일반 권한으로 두고, 관리자 권한이 필요한 항목만 같은 실행 파일을 관리자 권한으로 한 번 더 실행해 처리한다.
//! 그 프로세스는 창을 띄우지 않고 계획을 마치면 끝난다. 두 프로세스는 `handoff` 폴더의 파일로 주고받는다.
//!
//! 이 폴더는 일반 권한으로도 바꿀 수 있다. 그래서 요청 파일의 해시를 명령줄로 넘기고, 관리자 권한 쪽은 한 번 읽은
//! 내용의 해시가 같을 때만 그 내용대로 실행한다. 프로그램 목록도 같은 방법으로 확인한다.

use crate::diagnostics::run::Interruption;
use crate::message::Message;
use crate::model::InventorySnapshot;
use crate::state::{AppPaths, write_json_atomic};
use crate::update::run_lock::RunLock;
use crate::update::runner::{
    RunControl, UpdateExecuteOptions, UpdatePlan, UpdateProgressEvent, UpdateRunSummary, UpdateRuntime,
    refresh_after, run_plan,
};
use crate::update::sys::ShellExecOutcome;
use crate::{AppKeepError, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// 앱을 이 인자로 실행하면 창을 띄우지 않고 요청만 처리한다.
pub const APPLY_ARGUMENT: &str = "--apply-plan";
const REQUEST: &str = "request.json";
const EVENTS: &str = "events.jsonl";
const RESULT: &str = "result.json";
const CANCEL: &str = "cancel";
const STOP: &str = "stop";
const POLL: Duration = Duration::from_millis(200);

#[derive(Serialize, Deserialize)]
struct Request {
    app_version: String,
    config_dir: PathBuf,
    cache_dir: PathBuf,
    data_dir: PathBuf,
    /// 목록 파일의 해시. 실행할 명령에 쓰는 등록 정보가 확인한 뒤에 바뀌지 않았는지 본다.
    inventory_sha256: String,
    options: UpdateExecuteOptions,
    plan: UpdatePlan,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Reply {
    Done(UpdateRunSummary),
    Refused(Message),
}

/// 관리자 권한 쪽에 넘길 요청
pub struct Handoff {
    dir: PathBuf,
    sha256: String,
}

fn sha256(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn changed() -> AppKeepError {
    AppKeepError::InvalidInput(msg!(AdminPlanChanged))
}

impl Handoff {
    /// 잠금을 쥔 동안에는 다른 요청이 실행 중일 수 없으므로 남아 있는 폴더를 지우고 새로 만든다.
    pub fn create(_lock: &RunLock, paths: &AppPaths, plan: &UpdatePlan, options: &UpdateExecuteOptions) -> Result<Self> {
        let root = paths.cache_dir.join("handoff");
        let _ = fs::remove_dir_all(&root);
        let dir = root.join(&plan.plan_id);
        fs::create_dir_all(&dir)?;
        let request = serde_json::to_vec(&Request {
            app_version: env!("CARGO_PKG_VERSION").into(),
            config_dir: std::path::absolute(&paths.config_dir)?,
            cache_dir: std::path::absolute(&paths.cache_dir)?,
            data_dir: std::path::absolute(&paths.data_dir)?,
            inventory_sha256: sha256(&fs::read(paths.inventory_path())?),
            options: options.clone(),
            plan: plan.clone(),
        })?;
        fs::write(dir.join(REQUEST), &request)?;
        Ok(Self { dir: std::path::absolute(dir)?, sha256: sha256(&request) })
    }

    /// 관리자 권한으로 실행할 앱의 인자
    pub fn arguments(&self) -> [String; 3] {
        [APPLY_ARGUMENT.into(), self.dir.join(REQUEST).to_string_lossy().into_owned(), self.sha256.clone()]
    }

    /// 앱을 관리자 권한으로 실행하고 끝날 때까지 진행 상황과 멈춤 신호를 주고받는다.
    /// `launch`는 인자를 받아 끝날 때까지 기다리면서 넘겨받은 함수를 되풀이해 부른다.
    pub fn run(
        self,
        control: &RunControl,
        on_progress: &(dyn Fn(UpdateProgressEvent) + Send + Sync),
        launch: impl FnOnce(&str, &mut dyn FnMut()) -> ShellExecOutcome,
    ) -> Result<UpdateRunSummary> {
        let parameters = self.arguments().map(|a| format!("\"{a}\"")).join(" ");
        let mut read_to = 0;
        let mut relay = || {
            set_flag(&self.dir.join(CANCEL), control.cancel.load(Ordering::Relaxed));
            set_flag(&self.dir.join(STOP), control.stop_after_current.load(Ordering::Relaxed));
            read_to = forward_events(&self.dir.join(EVENTS), read_to, on_progress);
        };
        let outcome = launch(&parameters, &mut relay);
        relay();
        let reply = fs::read(self.dir.join(RESULT)).ok().and_then(|bytes| serde_json::from_slice::<Reply>(&bytes).ok());
        let _ = fs::remove_dir_all(&self.dir);
        match (reply, outcome) {
            (Some(Reply::Done(summary)), _) => Ok(summary),
            (Some(Reply::Refused(reason)), _) => Err(AppKeepError::Command(reason)),
            (None, ShellExecOutcome::UserCancelled) => Err(AppKeepError::Command(msg!(AdminRunDeclined))),
            (None, ShellExecOutcome::Failed(reason)) => Err(AppKeepError::Command(msg!(AdminRunNotStarted, detail = reason))),
            (None, ShellExecOutcome::Exited(_)) => Err(AppKeepError::Command(msg!(AdminRunLost))),
        }
    }
}

fn set_flag(path: &Path, on: bool) {
    if on != path.exists() {
        let _ = if on { fs::write(path, b"") } else { fs::remove_file(path) };
    }
}

/// 새로 적힌 줄을 넘기고 읽은 위치를 돌려준다. 쓰는 중인 마지막 줄은 다음에 읽는다.
fn forward_events(path: &Path, from: u64, on_progress: &(dyn Fn(UpdateProgressEvent) + Send + Sync)) -> u64 {
    let mut read_to = from;
    let Ok(mut file) = File::open(path) else { return from };
    if file.seek(SeekFrom::Start(from)).is_err() {
        return from;
    }
    let mut reader = BufReader::new(file.take(u64::MAX));
    let mut line = String::new();
    while reader.read_line(&mut line).is_ok_and(|n| n > 0) && line.ends_with('\n') {
        read_to += line.len() as u64;
        if let Ok(event) = serde_json::from_str(&line) {
            on_progress(event);
        }
        line.clear();
    }
    read_to
}

/// 일반 권한의 앱에서 관리자 권한으로 실행한 결과를 목록에 반영한다.
/// 그쪽이 도중에 꺼졌으면 여기서 잠그면서 상태를 확인해 함께 돌려준다.
pub async fn finish(
    paths: &AppPaths,
    result: Result<UpdateRunSummary>,
    on_progress: &(dyn Fn(UpdateProgressEvent) + Send + Sync),
) -> (Result<UpdateRunSummary>, Option<Interruption>) {
    let (_lock, interrupted) = match RunLock::acquire(paths).await {
        Ok(locked) => locked,
        // 그사이 다른 실행이 시작되었으면 그 실행이 끝날 때 목록을 다시 읽는다.
        Err(_) => return (result, None),
    };
    let result = match result {
        Ok(mut summary) => {
            refresh_after(paths, &mut summary, Some(on_progress)).await;
            Ok(summary)
        }
        Err(e) => Err(e),
    };
    (result, interrupted)
}

/// 관리자 권한 쪽에서 요청을 처리하고 결과 파일을 남긴다. 요청을 확인하지 못하면 아무것도 실행하지 않는다.
/// 돌려주는 값은 결과를 남겼는지이다.
pub async fn apply(request: &Path, expected_sha256: &str, runtime: &UpdateRuntime) -> bool {
    let Some(dir) = request.parent() else { return false };
    let reply = match apply_checked(request, dir, expected_sha256, runtime).await {
        Ok(summary) => Reply::Done(summary),
        Err(e) => Reply::Refused(e.message()),
    };
    write_json_atomic(&dir.join(RESULT), &reply).is_ok()
}

async fn apply_checked(request: &Path, dir: &Path, expected_sha256: &str, runtime: &UpdateRuntime) -> Result<UpdateRunSummary> {
    let bytes = fs::read(request)?;
    if !sha256(&bytes).eq_ignore_ascii_case(expected_sha256) {
        return Err(changed());
    }
    let request: Request = serde_json::from_slice(&bytes)?;
    if request.app_version != env!("CARGO_PKG_VERSION") {
        return Err(changed());
    }
    let paths = AppPaths { config_dir: request.config_dir, cache_dir: request.cache_dir, data_dir: request.data_dir };
    let (_lock, _) = RunLock::acquire(&paths).await?;
    let inventory = fs::read(paths.inventory_path())?;
    if sha256(&inventory) != request.inventory_sha256 {
        return Err(changed());
    }
    let snapshot: InventorySnapshot = serde_json::from_slice(&inventory)?;

    // 미리 만들어 둔 파일이나 링크에 이어 쓰지 않는다.
    let events = Mutex::new(File::options().create_new(true).append(true).open(dir.join(EVENTS))?);
    let on_progress = |event: UpdateProgressEvent| {
        if let (Ok(mut file), Ok(mut line)) = (events.lock(), serde_json::to_vec(&event)) {
            line.push(b'\n');
            let _ = file.write_all(&line);
        }
    };
    let control = RunControl::default();
    let finished = AtomicBool::new(false);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            while !finished.load(Ordering::Relaxed) {
                control.cancel.store(dir.join(CANCEL).exists(), Ordering::Relaxed);
                control.stop_after_current.store(dir.join(STOP).exists(), Ordering::Relaxed);
                std::thread::sleep(POLL);
            }
        });
        let _done = Finished(&finished);
        tokio::task::block_in_place(|| {
            tokio::runtime::Handle::current().block_on(Box::pin(run_plan(
                &paths,
                request.plan,
                snapshot,
                &request.options,
                control.clone(),
                runtime,
                Some(&on_progress),
            )))
        })
    })
}

/// 실행이 패닉으로 끝나도 신호를 읽는 스레드가 멈추게 한다.
struct Finished<'a>(&'a AtomicBool);

impl Drop for Finished<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}
