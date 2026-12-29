//! @file handoff.rs
//! @brief 확인한 계획 하나만 관리자 권한의 다른 프로세스로 실행하고 진행과 결과를 받아 옴
//!
//! 앱은 일반 권한으로 두고, 관리자 권한이 필요한 항목만 같은 실행 파일을 관리자 권한으로 한 번 더 실행해 처리한다.
//! 그 프로세스는 창을 띄우지 않고 계획을 마치면 끝난다. 두 프로세스는 `handoff` 폴더의 파일로 주고받는다.
//!
//! 이 폴더는 일반 권한으로도 바꿀 수 있다. 그래서 요청 파일의 해시를 명령줄로 넘기고, 관리자 권한 쪽은 한 번 읽은
//! 내용의 해시가 같을 때만 그 내용대로 실행한다. 프로그램 목록과 설정도 같은 방법으로 확인한다.
//! 요청은 한 번만 쓸 수 있게 읽은 뒤 지운다.
//!
//! 막지 못하는 것: 일반 권한의 프로그램이 스스로 요청을 만들어 PatchCrab을 관리자 권한으로 실행하는 일. 그 프로그램은
//! 다른 실행 파일을 관리자 권한으로 실행할 수도 있으며, 어느 쪽이든 Windows의 관리자 확인을 거친다.

use crate::diagnostics::run::Interruption;
use crate::message::Message;
use crate::model::{AppConfig, InventorySnapshot};
use crate::state::{AppPaths, InventoryStore};
use crate::update::run_lock::RunLock;
use crate::update::runner::{
    AppConsents, RunControl, UpdatePlan, UpdateProgressEvent, UpdateRunSummary, UpdateRuntime,
    refresh_after, run_plan,
};
use crate::update::staging;
use crate::update::sys::ShellExecOutcome;
use crate::{PatchCrabError, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::ffi::OsString;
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
    /// 설정 파일의 해시. 파일이 없으면 `None`이다.
    config_sha256: Option<String>,
    consents: AppConsents,
    plan: UpdatePlan,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Reply {
    Done(UpdateRunSummary),
    /// 실행하기 전에 거절함. 바뀐 것이 없다.
    Refused(Message),
    /// 실행을 시작한 뒤에 오류로 끝남
    Failed(Message),
}

/// 관리자 권한으로 실행한 결과
#[derive(Debug)]
pub struct Ended {
    pub result: Result<UpdateRunSummary>,
    /// 하나라도 실행했을 수 있는지. 아니면 같은 계획으로 다시 할 수 있다.
    pub started: bool,
}

/// 화면에 보여 준 관리자 권한 계획. 시작하지 못했으면 다시 누를 수 있게 남겨 둔다.
#[derive(Default)]
pub struct ConfirmedPlan(Mutex<Option<UpdatePlan>>);

impl ConfirmedPlan {
    fn plan(&self) -> std::sync::MutexGuard<'_, Option<UpdatePlan>> {
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn set(&self, plan: UpdatePlan) {
        *self.plan() = Some(plan);
    }

    pub fn get(&self, plan_id: &str) -> Result<UpdatePlan> {
        self.plan().clone().filter(|p| p.plan_id == plan_id).ok_or_else(changed)
    }

    pub fn settle(&self, plan_id: &str, ended: &Ended) {
        let _ = self.plan().take_if(|p| ended.started && p.plan_id == plan_id);
    }
}

/// 관리자 권한 쪽에 넘길 요청
pub struct Handoff {
    dir: PathBuf,
    sha256: String,
}

fn sha256(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn changed() -> PatchCrabError {
    PatchCrabError::InvalidInput(msg!(AdminPlanChanged))
}

impl Handoff {
    /// 잠금을 쥔 동안에는 다른 요청이 실행 중일 수 없으므로 남아 있는 폴더를 지우고 새로 만든다.
    pub fn create(_lock: &RunLock, paths: &AppPaths, plan: &UpdatePlan, consents: &AppConsents) -> Result<Self> {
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
            config_sha256: read_config(paths)?.map(|bytes| sha256(&bytes)),
            consents: consents.clone(),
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
    ) -> Ended {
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
        let failed = |started, reason| Ended { result: Err(PatchCrabError::Command(reason)), started };
        match (reply, outcome) {
            (Some(Reply::Done(summary)), _) => Ended { result: Ok(summary), started: true },
            (Some(Reply::Refused(reason)), _) => failed(false, reason),
            (Some(Reply::Failed(reason)), _) => failed(true, reason),
            (None, ShellExecOutcome::UserCancelled) => failed(false, msg!(AdminRunDeclined)),
            (None, ShellExecOutcome::Failed(reason)) => failed(false, msg!(AdminRunNotStarted, detail = reason)),
            (None, ShellExecOutcome::Exited(_)) => failed(true, msg!(AdminRunLost)),
        }
    }
}

fn read_config(paths: &AppPaths) -> Result<Option<Vec<u8>>> {
    match fs::read(paths.config_path()) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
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

/// 관리자 권한으로 실행된 앱이 처음에 부른다. 요청을 처리하는 실행이 아니면 `None`, 맞으면 처리한 뒤의 종료 코드이다.
/// `args`에는 실행 파일의 경로를 넣지 않는다.
pub fn serve(args: impl IntoIterator<Item = OsString>, runtime: UpdateRuntime) -> Option<i32> {
    let mut args = args.into_iter();
    if args.next()? != APPLY_ARGUMENT {
        return None;
    }
    let (Some(request), Some(sha256), None) =
        (args.next().map(PathBuf::from), args.next().and_then(|v| v.into_string().ok()), args.next())
    else {
        return Some(2);
    };
    // 주 스레드의 스택은 Windows에서 1MB라 업데이트를 실행하기에 모자란다.
    let applied = std::thread::Builder::new().stack_size(8 * 1024 * 1024).spawn(move || {
        let executor = tokio::runtime::Builder::new_multi_thread().enable_all().build().ok()?;
        Some(executor.block_on(apply(&request, &sha256, &runtime)))
    });
    let done = applied.ok().and_then(|thread| thread.join().ok()).flatten().unwrap_or(false);
    Some(if done { 0 } else { 1 })
}

/// 관리자 권한 쪽에서 요청을 처리하고 결과 파일을 남긴다. 요청을 확인하지 못하면 아무것도 실행하지 않는다.
/// 돌려주는 값은 결과를 남겼는지이다.
pub async fn apply(request: &Path, expected_sha256: &str, runtime: &UpdateRuntime) -> bool {
    let Some(dir) = request.parent() else { return false };
    // 결과를 남길 수 없으면 실행하지 않는다. 다 쓸 때까지 열어 두어 다른 프로그램이 쓰는 중인 내용을 읽지 못하게 한다.
    let Ok(mut result) = create_new(&dir.join(RESULT), false) else { return false };
    let reply = match check(request, expected_sha256, runtime).await {
        Ok(job) => match job.run(dir, runtime).await {
            Ok(summary) => Reply::Done(summary),
            Err(e) => Reply::Failed(e.message()),
        },
        Err(e) => Reply::Refused(e.message()),
    };
    serde_json::to_vec(&reply).is_ok_and(|json| result.write_all(&json).and_then(|()| result.flush()).is_ok())
}

/// 미리 만들어 둔 파일이나 링크에는 쓰지 않는다. `shared`가 아니면 닫을 때까지 다른 프로그램이 열 수 없다.
fn create_new(path: &Path, shared: bool) -> std::io::Result<File> {
    let mut options = File::options();
    options.write(true).create_new(true);
    #[cfg(windows)]
    if !shared {
        std::os::windows::fs::OpenOptionsExt::share_mode(&mut options, 0);
    }
    #[cfg(not(windows))]
    let _ = shared;
    options.open(path)
}

/// 확인을 마친 요청. 실행하는 동안 잠금을 쥔다.
struct Job {
    _lock: RunLock,
    paths: AppPaths,
    plan: UpdatePlan,
    snapshot: InventorySnapshot,
    config: AppConfig,
    consents: AppConsents,
}

async fn check(request: &Path, expected_sha256: &str, runtime: &UpdateRuntime) -> Result<Job> {
    let bytes = fs::read(request)?;
    if !sha256(&bytes).eq_ignore_ascii_case(expected_sha256) {
        return Err(changed());
    }
    let file = request;
    let request: Request = serde_json::from_slice(&bytes)?;
    if request.app_version != env!("CARGO_PKG_VERSION") || !request.plan.for_admin {
        return Err(changed());
    }
    if !runtime.running_as_admin() {
        return Err(PatchCrabError::Command(msg!(AdminRunNotElevated)));
    }
    // 지우지 못하면 같은 요청을 다시 쓸 수 있으므로 실행하지 않는다.
    fs::remove_file(file)?;
    let paths = AppPaths { config_dir: request.config_dir, cache_dir: request.cache_dir, data_dir: request.data_dir };
    let (lock, _) = RunLock::acquire(&paths).await?;
    let inventory = fs::read(paths.inventory_path())?;
    let config = read_config(&paths)?;
    if sha256(&inventory) != request.inventory_sha256 || config.as_deref().map(sha256) != request.config_sha256 {
        return Err(changed());
    }
    let config: AppConfig = config.and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default();
    let mut snapshot = InventoryStore::parse(&inventory)?;
    crate::prefer_linked_repos(&mut snapshot.apps, &config);
    Ok(Job {
        _lock: lock,
        paths,
        plan: request.plan,
        snapshot,
        config,
        consents: request.consents,
    })
}

impl Job {
    async fn run(self, dir: &Path, runtime: &UpdateRuntime) -> Result<UpdateRunSummary> {
        staging::clean_leftovers(&self.paths);
        let events = Mutex::new(create_new(&dir.join(EVENTS), true)?);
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
                    &self.paths,
                    self.plan,
                    self.snapshot,
                    self.config,
                    self.consents.into(),
                    control.clone(),
                    runtime,
                    Some(&on_progress),
                )))
            })
        })
    }
}

/// 실행이 패닉으로 끝나도 신호를 읽는 스레드가 멈추게 한다.
struct Finished<'a>(&'a AtomicBool);

impl Drop for Finished<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}
