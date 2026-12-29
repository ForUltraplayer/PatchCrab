//! @file apply.rs
//! @brief 확인받은 자체 업데이트의 실행: 다운로드 · 검증 · 형태별 교체 · 설치 파일에 넘기기 · 다음에 시작할 때 결과 확인

use super::swap::{self, Trouble, Work};
use super::{OwnForm, OwnHost, OwnInstall, SelfUpdateAsset, SelfUpdateBlock, SelfUpdatePlan, load_plan};
use crate::diagnostics::log::{Event, RunKind};
use crate::diagnostics::run::Recorder;
use crate::inspect::NextStep;
use crate::install::{ConsentKind, InstallConsent, RequiredConsent};
use crate::message::Message;
use crate::model::{SCHEMA_VERSION, SystemManager};
use crate::state::{AppPaths, write_json_atomic};
use crate::update::download::{self, DownloadEvent, FailureKind};
use crate::update::resume::ResumeStore;
use crate::update::runner::{self, ProgressWait, UpdateProgressEvent};
use crate::update::staging::Staging;
use crate::update::{HistoryOutcome, HistoryRecord, HistoryStore, RunControl, RunLock, RunningProcess, UpdateRuntime, sys, system, verify};
use crate::{PatchCrabError, Result, paths, product, version};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// 설치 파일이 시작된 뒤 이 시간이 지나도 버전이 그대로이면 설치되지 않은 것으로 본다.
const INSTALLER_LIMIT: chrono::Duration = chrono::Duration::minutes(10);
/// 받아 둔 설치 파일을 나중에 실행하도록 보관하는 기간. 지나면 다시 받는다.
const READY_LIMIT: chrono::Duration = chrono::Duration::days(7);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SelfUpdateOutcome {
    /// 파일을 바꾸었음. 열려 있는 앱은 다시 시작해야 새 버전이 된다.
    Updated,
    /// 설치 파일을 받아 확인했음. [`start_installer`]로 시작하고 이 프로그램을 끝내야 설치된다.
    ReadyToInstall,
    Failed,
    UserCancelled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelfUpdateResult {
    pub schema_version: String,
    pub plan_id: String,
    pub form: Option<OwnForm>,
    pub from_version: String,
    pub to_version: Option<String>,
    pub outcome: SelfUpdateOutcome,
    pub block_code: Option<SelfUpdateBlock>,
    pub required_options: Vec<RequiredConsent>,
    pub reason: String,
    pub reason_i18n: Message,
    pub next_action: Option<String>,
    pub next_action_i18n: Option<Message>,
    pub artifact_name: Option<String>,
    pub sha256: Option<String>,
    /// 열려 있는 앱을 다시 시작해야 함
    pub restart_required: bool,
    pub next_command: Option<String>,
    pub next_steps: Vec<NextStep>,
}

/// 다음에 시작할 때 결과를 확인하려고 남기는 기록. 같은 자료 폴더를 쓰는 다른 복사본은 이 기록을 처리하지 않는다.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Record {
    from: String,
    to: String,
    form: OwnForm,
    at: String,
    stage: Stage,
    /// 업데이트한 설치 폴더나 파일. 0.2.0-rc.1의 기록에는 없다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    location: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    setup: Option<Setup>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Stage {
    /// 설치 파일을 받았고 아직 시작하지 않음
    Ready,
    Started,
    Replaced,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Setup {
    path: PathBuf,
    sha256: String,
}

impl Record {
    fn load(paths: &AppPaths) -> Option<Self> {
        serde_json::from_str(&fs::read_to_string(paths.self_update_path()).ok()?).ok()
    }

    fn is_for(&self, location: &Path) -> bool {
        self.location.as_deref().is_none_or(|at| paths::key(&at.to_string_lossy()) == paths::key(&location.to_string_lossy()))
    }

    fn age(&self) -> Option<chrono::Duration> {
        DateTime::parse_from_rfc3339(&self.at).ok().map(|at| Utc::now() - at.with_timezone(&Utc))
    }

    /// 아직 실행하지 않은 설치 파일이 있고 보관 기간이 지나지 않음
    fn is_ready(&self) -> bool {
        self.stage == Stage::Ready && self.age().is_some_and(|age| age < READY_LIMIT) && self.setup.as_ref().is_some_and(|s| s.path.is_file())
    }

    /// 이 프로그램이 만든 위치일 때만 설치 파일이 든 폴더
    fn folder(&self, paths: &AppPaths) -> Option<&Path> {
        self.setup.as_ref()?.path.parent().filter(|dir| dir.parent() == Some(&paths.downloads_staging_dir()))
    }

    fn remove(self, paths: &AppPaths) {
        if let Some(folder) = self.folder(paths) {
            let _ = fs::remove_dir_all(folder);
        }
        let _ = fs::remove_file(paths.self_update_path());
    }
}

/// 나중에 실행하려고 받아 둔 설치 파일의 폴더. 남은 임시 폴더를 정리할 때 뺀다.
pub(crate) fn ready_folder(paths: &AppPaths) -> Option<PathBuf> {
    Record::load(paths).filter(Record::is_ready)?.folder(paths).map(Path::to_path_buf)
}

struct Stop {
    outcome: SelfUpdateOutcome,
    code: Option<SelfUpdateBlock>,
    reason: Message,
    next: Option<Message>,
    required: Vec<RequiredConsent>,
}

impl Stop {
    fn new(code: impl Into<Option<SelfUpdateBlock>>, reason: Message, next: impl Into<Option<Message>>) -> Self {
        Self { outcome: SelfUpdateOutcome::Failed, code: code.into(), reason, next: next.into(), required: Vec::new() }
    }

    fn consent(required: Vec<RequiredConsent>) -> Self {
        Self { required, ..Self::new(SelfUpdateBlock::ConfirmationRequired, msg!(InstallNeedsConsent), msg!(NextConfirmOptions)) }
    }

    /// 이 프로그램의 폴더에 쓰지 못함
    fn folder(e: &io::Error) -> Self {
        match e.kind() {
            io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem => {
                Self::new(SelfUpdateBlock::FolderNotWritable, msg!(SelfFolderNotWritable), msg!(NextSelfFolder))
            }
            _ => Self::new(None, msg!(SelfReplaceFailed, detail = e), msg!(NextCheckDisk)),
        }
    }

    /// 지난번에 바꾸던 파일을 되돌리지 못해 새로 바꿀 수 없음
    fn unresolved(target: &Path, trouble: &Trouble) -> Self {
        // 되돌리지 못한 이전 파일은 작업 폴더에만 있을 수 있어, 그 폴더를 옮기라고 안내하지 않는다.
        let next = if matches!(trouble, Trouble::Io(_)) { msg!(NextSelfCloseApp) } else { msg!(NextSelfRecovery) };
        Self::new(SelfUpdateBlock::RecoveryNeeded, recovery_message(target, trouble), next)
    }

    fn cancelled(reason: Message) -> Self {
        Self { outcome: SelfUpdateOutcome::UserCancelled, ..Self::new(SelfUpdateBlock::UserCancelled, reason, None) }
    }
}

fn recovery_message(target: &Path, trouble: &Trouble) -> Message {
    let path = swap::work_folder(target);
    match trouble {
        Trouble::Io(e) => msg!(SelfRestoreFailed, path = path.display(), detail = e),
        Trouble::Unclear | Trouble::Foreign => msg!(SelfRecoveryUnclear, path = path.display()),
    }
}

pub type SelfUpdateProgress<'a> = Option<&'a (dyn Fn(UpdateProgressEvent) + Send + Sync)>;

struct Run<'a> {
    paths: &'a AppPaths,
    plan: &'a SelfUpdatePlan,
    asset: &'a SelfUpdateAsset,
    own: OwnInstall,
    to: &'a str,
    host: &'a OwnHost,
    consent: InstallConsent,
    control: &'a RunControl,
    runtime: &'a UpdateRuntime,
    rec: Recorder,
    on_progress: SelfUpdateProgress<'a>,
}

pub async fn execute_self_update(
    lock: &RunLock,
    paths: &AppPaths,
    plan_id: &str,
    consent: InstallConsent,
    control: RunControl,
    on_progress: SelfUpdateProgress<'_>,
) -> Result<SelfUpdateResult> {
    let (host, runtime) = (OwnHost::current(), UpdateRuntime::default());
    execute_self_update_with(lock, paths, plan_id, consent, control, &host, &runtime, on_progress).await
}

/// 설치 파일로 설치한 형태는 받아서 확인하기만 한다. 설치하려면 잠금을 놓고 [`start_installer`]를 부른 뒤 바로 끝낸다.
#[allow(clippy::too_many_arguments)]
pub async fn execute_self_update_with(
    _lock: &RunLock,
    paths: &AppPaths,
    plan_id: &str,
    consent: InstallConsent,
    control: RunControl,
    host: &OwnHost,
    runtime: &UpdateRuntime,
    on_progress: SelfUpdateProgress<'_>,
) -> Result<SelfUpdateResult> {
    let plan = load_plan(paths, plan_id)?;
    let (Some(asset), Some(to), None) = (&plan.asset, &plan.latest_version, plan.block_code) else {
        return Err(PatchCrabError::NotFound(msg!(PlanNotFound, plan_id = plan_id)));
    };
    let rec = Recorder::start(paths, RunKind::Update, 0, Some(&plan.plan_id));
    let ended = match host.install(runtime).await {
        Ok(own) if Some(own.form) == plan.form && plan.location.as_deref() == Some(&*own.location.to_string_lossy()) && host.version == plan.current_version => {
            let run = Run { paths, plan: &plan, asset, own, to, host, consent, control: &control, runtime, rec, on_progress };
            let ended = Box::pin(run.execute()).await;
            run.rec.finish(None, 0);
            ended
        }
        _ => Err(Stop::new(SelfUpdateBlock::UnknownInstall, msg!(SelfChangedSincePlan), msg!(NextSelfCheckAgain))),
    };
    let base = |outcome, reason: Message, next: Option<Message>| SelfUpdateResult {
        schema_version: SCHEMA_VERSION.to_string(),
        plan_id: plan.plan_id.clone(),
        form: plan.form,
        from_version: plan.current_version.clone(),
        to_version: plan.latest_version.clone(),
        outcome,
        block_code: None,
        required_options: Vec::new(),
        reason: reason.to_string(),
        reason_i18n: reason,
        next_action: next.as_ref().map(Message::to_string),
        next_action_i18n: next,
        artifact_name: Some(asset.name.clone()),
        sha256: Some(asset.sha256.clone()),
        restart_required: false,
        next_command: None,
        next_steps: Vec::new(),
    };
    let (result, record) = match ended {
        Ok(Some(setup)) => {
            let record = Record { stage: Stage::Ready, setup: Some(setup), ..replaced(&plan, to) };
            // 이전에 받아 둔 다른 설치 파일은 새 기록이 덮어쓰면 찾을 수 없으므로 먼저 지운다.
            if let Some(earlier) = Record::load(paths).filter(|earlier| earlier.folder(paths) != record.folder(paths)) {
                earlier.remove(paths);
            }
            (base(SelfUpdateOutcome::ReadyToInstall, msg!(SelfReadyToInstall), Some(msg!(NextSelfInstallerRuns))), Some(record))
        }
        Ok(None) => {
            let done = base(SelfUpdateOutcome::Updated, msg!(SelfUpdated, version = to), Some(msg!(NextSelfRestart)));
            (SelfUpdateResult { restart_required: true, ..done }, Some(replaced(&plan, to)))
        }
        Err(stop) => {
            let stopped = base(stop.outcome, stop.reason, stop.next);
            (SelfUpdateResult { block_code: stop.code, required_options: stop.required, ..stopped }, None)
        }
    };
    if let Some(record) = &record {
        let saved = write_json_atomic(&paths.self_update_path(), record);
        // 이미 파일을 바꾼 뒤에는 기록을 남기지 못해도 업데이트한 것이다.
        if record.stage == Stage::Ready {
            saved?;
        }
    }
    let outcome = match result.outcome {
        SelfUpdateOutcome::Updated => HistoryOutcome::Succeeded,
        SelfUpdateOutcome::UserCancelled => HistoryOutcome::UserCancelled,
        SelfUpdateOutcome::Failed => HistoryOutcome::Failed,
        SelfUpdateOutcome::ReadyToInstall => return Ok(result),
    };
    if !result.block_code.is_some_and(SelfUpdateBlock::requires_user) {
        remember(paths, plan.form, &plan.current_version, to, outcome, &result.reason_i18n);
    }
    Ok(result)
}

fn replaced(plan: &SelfUpdatePlan, to: &str) -> Record {
    Record {
        from: plan.current_version.clone(),
        to: to.to_string(),
        form: plan.form.unwrap_or(OwnForm::WindowsPortable),
        at: Utc::now().to_rfc3339(),
        stage: Stage::Replaced,
        location: plan.location.as_ref().map(Into::into),
        setup: None,
    }
}

/// 다른 프로그램의 업데이트와 같은 기록에 남긴다. 기록하지 못해도 업데이트 결과는 바뀌지 않는다.
fn remember(paths: &AppPaths, form: Option<OwnForm>, from: &str, to: &str, outcome: HistoryOutcome, reason: &Message) {
    let method = match form {
        Some(OwnForm::WindowsInstaller) => "githubinstaller",
        Some(OwnForm::Deb) => "githubdeb",
        _ => "githubportable",
    };
    let record = HistoryRecord {
        from_version: Some(from.to_string()),
        to_version: Some(to.to_string()),
        target_version: Some(to.to_string()),
        ..HistoryRecord::new(product::COMMAND, product::NAME, method, outcome, reason.clone())
    };
    let _ = HistoryStore::new(paths.history_path()).append(record);
}

impl Run<'_> {
    fn emit(&self, stage: &str, bytes: u64, resumed_from: u64, message: Message) {
        let Some(on_progress) = self.on_progress else { return };
        let asks_admin = self.own.form == OwnForm::Deb && !self.runtime.running_as_admin();
        on_progress(UpdateProgressEvent {
            waiting_for: (stage == "apply" && asks_admin).then_some(ProgressWait::AdminApproval),
            resumed_from: Some(resumed_from).filter(|bytes| *bytes > 0),
            elevation_needed: asks_admin,
            ..UpdateProgressEvent::for_one(&self.plan.plan_id, product::NAME, stage, stage != "apply", bytes, Some(self.asset.size), message)
        });
    }

    fn missing(&self, kinds: impl IntoIterator<Item = RequiredConsent>) -> std::result::Result<(), Stop> {
        let missing: Vec<RequiredConsent> = kinds.into_iter().filter(|c| !self.consent.has(c.kind)).collect();
        if missing.is_empty() { Ok(()) } else { Err(Stop::consent(missing)) }
    }

    /// 설치 파일은 실행 중인 앱과 명령을 묻지 않고 끝낸다. 하던 일을 잃지 않게 다른 창이 열려 있으면 시작하지 않는다.

    async fn execute(&self) -> std::result::Result<Option<Setup>, Stop> {
        self.missing(self.plan.required_options.clone())?;
        self.emit("preflight", 0, 0, msg!(ProgressPreflight));
        if self.own.form == OwnForm::WindowsInstaller && !others_running(&self.own.location, self.runtime.mock_running.as_deref()).is_empty() {
            return Err(Stop::new(SelfUpdateBlock::AppRunning, msg!(SelfAppRunning), msg!(NextSelfCloseApp)));
        }
        match self.own.form {
            OwnForm::WindowsInstaller => {
                if let Some(setup) = self.earlier_setup() {
                    return Ok(Some(setup));
                }
                // 관리자 권한으로 실행 중이어도 설치 파일은 일반 권한으로 실행하므로, 일반 권한으로 읽을 수 있는 폴더에 받는다.
                let staging = self.staging(false)?;
                let file = self.download(staging.path()).await?;
                self.check_signature(&file)?;
                staging.keep();
                Ok(Some(Setup { path: file, sha256: self.asset.sha256.clone() }))
            }
            OwnForm::WindowsPortable => self.replace_folder().await.map(|()| None),
            OwnForm::AppImage => self.replace_app_image().await.map(|()| None),
            OwnForm::Deb => self.install_deb().await.map(|()| None),
        }
    }

    /// "나중에"를 고른 뒤 다시 업데이트하면 받아 둔 설치 파일을 쓴다.
    fn earlier_setup(&self) -> Option<Setup> {
        let record = Record::load(self.paths).filter(|r| r.is_ready() && r.is_for(&self.own.location))?;
        record.setup.filter(|s| s.sha256 == self.asset.sha256 && verify::compute_file_sha256(&s.path).is_ok_and(|now| now == s.sha256))
    }

    /// 되돌릴 수 없는 단계로 넘어가기 직전마다 부른다. 확인하는 동안 취소했으면 바꾸지 않는다.
    fn check_cancelled(&self) -> std::result::Result<(), Stop> {
        let stopped = self.control.cancel.load(Ordering::Relaxed) || self.control.stop_after_current.load(Ordering::Relaxed);
        if stopped { Err(Stop::cancelled(msg!(SelfCancelled))) } else { Ok(()) }
    }

    fn staging(&self, as_admin: bool) -> std::result::Result<Staging, Stop> {
        Staging::create(self.paths, "self-update", as_admin, self.runtime.make_protected.as_ref())
            .map_err(|e| Stop::new(None, msg!(TempFolderFailed, detail = e), msg!(NextCheckDisk)))
    }

    async fn download(&self, folder: &Path) -> std::result::Result<PathBuf, Stop> {
        let asset = self.asset;
        let said = || msg!(ProgressDownload, file = &asset.name);
        let resumed = AtomicU64::new(0);
        self.emit("download", 0, 0, said());
        let on_event = |event: DownloadEvent| match event {
            DownloadEvent::Progress { bytes, .. } => self.emit("download", bytes, resumed.load(Ordering::Relaxed), said()),
            DownloadEvent::Resumed { from, earlier_run: true } => resumed.store(from, Ordering::Relaxed),
            _ => {}
        };
        let store = (!self.runtime.running_as_admin()).then(|| ResumeStore::new(self.paths));
        let started = std::time::Instant::now();
        let done = download::download_resumable(
            &asset.download_url,
            &folder.join(&asset.name),
            self.runtime.allow_insecure_localhost,
            self.control.cancel.clone(),
            &self.runtime.download,
            Some(&on_event),
            store.as_ref(),
            Some(&asset.sha256),
        )
        .await;
        self.rec.log.write(&Event::Download {
            app_id: product::COMMAND,
            file: &asset.name,
            url: &asset.download_url,
            bytes: done.as_ref().map_or(0, |d| d.bytes),
            elapsed_ms: started.elapsed().as_millis() as u64,
            retries: 0,
            resumed: u32::from(resumed.load(Ordering::Relaxed) > 0),
            failure: done.as_ref().err().map(|f| &f.message),
        });
        let done = done.map_err(|failure| match failure.kind {
            FailureKind::Cancelled => Stop::cancelled(failure.message),
            FailureKind::Disk => Stop::new(None, failure.message, msg!(NextCheckDisk)),
            _ => Stop::new(None, failure.message, msg!(NextCheckNetwork)),
        })?;
        self.emit("verify", done.bytes, 0, msg!(ProgressVerify));
        verify::verify_sha256_or_delete(&done.file_path, &done.sha256, &asset.sha256)
            .map_err(|e| Stop::new(SelfUpdateBlock::AssetChanged, e.message(), msg!(NextMaybeTampered)))?;
        self.check_cancelled()?;
        Ok(done.file_path)
    }

    /// 서명이 있는데 내용과 맞지 않는 파일은 실행하지 않는다. 서명이 없는 것은 해시로 확인했으므로 진행한다.
    fn check_signature(&self, file: &Path) -> std::result::Result<(), Stop> {
        if verify::is_changed_after_signing(file) {
            return Err(Stop::new(SelfUpdateBlock::SignatureInvalid, msg!(InstallSignatureBroken), msg!(NextOpenReleasePage)));
        }
        Ok(())
    }

    fn check_version(&self, file: &Path) -> std::result::Result<(), Stop> {
        let found = (self.host.read_version)(file);
        let same = found.is_some_and(|found| found.is_empty() || version::same_version(&found, self.to));
        if same { Ok(()) } else { Err(Stop::new(SelfUpdateBlock::WrongFile, msg!(SelfWrongFile), msg!(NextOpenReleasePage))) }
    }

    async fn replace_folder(&self) -> std::result::Result<(), Stop> {
        let root = &self.own.location;
        swap::recover(root).map_err(|e| Stop::unresolved(root, &e))?;
        let work = Work::new(root).map_err(|e| Stop::folder(&e))?;
        let ended = async {
            let zip = self.download(&work.dir().join("download")).await?;
            let limits = self.runtime.zip_limits.clone().unwrap_or_default();
            let unpacked = verify::extract_zip_safely(&zip, &work.dir().join("unpacked"), &limits)
                .map_err(|e| Stop::new(SelfUpdateBlock::WrongFile, e.message(), msg!(NextOpenReleasePage)))?;
            let app = unpacked.join(product::app_file());
            if !unpacked.join("bin").join(product::cli_file()).is_file() {
                return Err(Stop::new(SelfUpdateBlock::WrongFile, msg!(SelfWrongFile), msg!(NextOpenReleasePage)));
            }
            self.check_version(&app)?;
            self.check_cancelled()?;
            self.emit("apply", self.asset.size, 0, msg!(SelfReplacing));
            let new = swap::new_dir(work.dir());
            fs::rename(&unpacked, &new).and_then(|()| work.replace(&new, Path::new(&product::app_file()))).map_err(|e| Stop::folder(&e))
        }
        .await;
        // 실행 중인 이전 파일은 지워지지 않으므로 다음에 시작할 때 다시 지운다. 바꾸다가 실패했고 되돌리지도 못했으면 그것을 알린다.
        match swap::recover(root) {
            Err(trouble) => Err(Stop::unresolved(root, &trouble)),
            Ok(_) => ended,
        }
    }

    /// 파일 이름과 권한을 그대로 두고 내용만 바꾼다. 바탕 화면의 바로가기가 끊기지 않는다.
    async fn replace_app_image(&self) -> std::result::Result<(), Stop> {
        let file = &self.own.location;
        let Some(name) = file.file_name() else {
            return Err(Stop::new(SelfUpdateBlock::UnknownInstall, msg!(SelfUnknownInstall), None));
        };
        swap::recover(file).map_err(|e| Stop::unresolved(file, &e))?;
        let work = Work::new(file).map_err(|e| Stop::folder(&e))?;
        let ended = async {
            let received = self.download(&work.dir().join("download")).await?;
            self.check_version(&received)?;
            self.check_cancelled()?;
            self.emit("apply", self.asset.size, 0, msg!(SelfReplacing));
            let new = swap::new_dir(work.dir());
            let place = || {
                fs::set_permissions(&received, fs::metadata(file)?.permissions())?;
                fs::create_dir_all(&new)?;
                fs::rename(&received, new.join(name))?;
                work.replace(&new, Path::new(name))
            };
            place().map_err(|e| Stop::folder(&e))
        }
        .await;
        match swap::recover(file) {
            Err(trouble) => Err(Stop::unresolved(file, &trouble)),
            Ok(_) => ended,
        }
    }

    async fn install_deb(&self) -> std::result::Result<(), Stop> {
        let runner = self.runtime.system();
        let staging = self.staging(self.runtime.running_as_admin())?;
        let received = self.download(staging.path()).await?;
        let wrong = |reason| Stop::new(SelfUpdateBlock::WrongFile, reason, msg!(NextOpenReleasePage));
        let path = std::path::absolute(&received).map_err(|_| wrong(msg!(ResultDebUnreadable)))?;
        let deb = system::read_deb(&runner.tools, &path).await.ok_or_else(|| wrong(msg!(ResultDebUnreadable)))?;
        if deb.name != product::DEB_PACKAGE || !version::same_version(&deb.version, self.to) {
            return Err(wrong(msg!(SelfWrongFile)));
        }
        let action = system::apt_file_action(&path);
        let others = runner::accept_simulation(&runner, &action, &[&deb.name])
            .map_err(|reason| Stop::new(SelfUpdateBlock::SystemConflict, reason, msg!(NextOpenReleasePage)))?;
        if !others.is_empty() {
            let packages = runner::describe_changes(&others);
            self.missing([RequiredConsent::new(ConsentKind::SystemChanges, msg!(ConfirmSystemChanges, packages = packages))])?;
        }
        if verify::compute_file_sha256(&path).ok().as_deref() != Some(self.asset.sha256.as_str()) {
            return Err(Stop::new(SelfUpdateBlock::AssetChanged, msg!(ResultDebChanged), msg!(NextSelfCheckAgain)));
        }
        // 패키지를 읽고 모의 실행하는 동안에도 취소할 수 있다. apt를 시작한 뒤에는 멈추지 않는다.
        self.check_cancelled()?;
        self.emit("apply", self.asset.size, 0, msg!(ProgressSystemRun, manager = "apt", name = &deb.name));
        let args = system::apt_command(others.iter().all(|c| c.to.is_some()), &action);
        let done = runner
            .run("apt-get", &args, true, product::COMMAND, &self.rec)
            .await
            .map_err(|e| Stop::new(None, e, msg!(NextSystemRetry, manager = "apt")))?;
        // 끝났다는 종료 코드만으로 정하지 않고 등록된 버전을 다시 읽는다.
        let installed = runner.tools.read("dpkg-query", &["--show", "--showformat=${Version}", product::DEB_PACKAGE]).await.unwrap_or_default();
        if done.succeeded() && version::same_version(installed.trim(), self.to) {
            return Ok(());
        }
        let problem = system::explain(SystemManager::Apt, &done);
        let code = done.no_root.map(|_| SelfUpdateBlock::ElevationMissing);
        Err(Stop::new(code, problem.reason, problem.next))
    }
}

/// 이 설치 폴더의 다른 앱 창과 명령
fn others_running(root: &Path, mock: Option<&[RunningProcess]>) -> Vec<RunningProcess> {
    let own = [root.join(product::app_file()), root.join("bin").join(product::cli_file())].map(|file| paths::key(&file.to_string_lossy()));
    let running = mock.map_or_else(|| sys::running_processes_where(|path| own.contains(&paths::key(path))), <[_]>::to_vec);
    running.into_iter().filter(|process| process.pid != std::process::id()).collect()
}

/// 받아 둔 설치 파일을 시작한다. 설치 파일은 이 프로그램이 끝나야 파일을 바꿀 수 있으므로, 성공하면 바로 끝내야 한다.
/// 받아 둔 파일이 없거나 시작하지 못하면 오류이다. `reopen`이면 설치가 끝난 뒤 앱을 다시 연다.
pub fn start_installer(paths: &AppPaths, reopen: bool) -> Result<()> {
    #[cfg(windows)]
    let launch = sys::spawn_without_admin;
    #[cfg(not(windows))]
    let launch = |_: &Path, _: &str| false;
    start_installer_with(paths, &OwnHost::here(), reopen, None, &launch)
}

pub(super) fn start_installer_with(
    paths: &AppPaths,
    host: &OwnHost,
    reopen: bool,
    running: Option<&[RunningProcess]>,
    launch: &dyn Fn(&Path, &str) -> bool,
) -> Result<()> {
    // 두 창에서 함께 눌러도 한 번만 시작하도록, 잠근 뒤에 기록을 읽고 시작했다고 적은 뒤에 놓는다.
    let lock = RunLock::hold(paths)?;
    let changed = || PatchCrabError::Command(msg!(SelfSetupChanged));
    let location = host.location().ok_or_else(changed)?;
    let ready = Record::load(paths).filter(|r| r.stage == Stage::Ready && r.is_for(&location)).ok_or_else(changed)?;
    // 받은 뒤에 연 다른 창이나 명령도 설치 파일이 묻지 않고 끝내므로, 실행하기 직전에 다시 확인한다.
    if !others_running(&location, running).is_empty() {
        return Err(PatchCrabError::Command(msg!(SelfAppRunning)));
    }
    let intact = ready.is_ready() && ready.setup.as_ref().is_some_and(|s| verify::compute_file_sha256(&s.path).is_ok_and(|now| now == s.sha256));
    let Some(setup) = ready.setup.clone().filter(|_| intact) else {
        ready.remove(paths);
        return Err(changed());
    };
    write_json_atomic(&paths.self_update_path(), &Record { stage: Stage::Started, at: Utc::now().to_rfc3339(), ..ready.clone() })?;
    // 설치 파일은 `run.lock`이 잠겨 있으면 설치하지 않고 끝난다.
    drop(lock);
    // `/P`는 진행 화면만 보이고 묻지 않음, `/UPDATE`는 이전 버전을 지우지 않고 그 위에 설치함, `/R`은 끝난 뒤 앱을 실행함
    if launch(&setup.path, if reopen { "/P /UPDATE /R" } else { "/P /UPDATE" }) {
        return Ok(());
    }
    // 시작하지 못한 설치 파일은 그대로 있으므로 다시 시도할 수 있게 둔다.
    write_json_atomic(&paths.self_update_path(), &ready)?;
    Err(PatchCrabError::Command(msg!(SelfSetupNotStarted)))
}

/// 지난번 자체 업데이트의 결과
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettledSelfUpdate {
    pub from_version: String,
    pub to_version: Option<String>,
    pub updated: bool,
    pub message: String,
    pub message_i18n: Message,
}

/// 도중에 꺼진 교체가 있어 [`settle`]로 되돌려야 하는지. 아무것도 바꾸지 않는다.
pub fn needs_recovery(host: &OwnHost) -> bool {
    host.location().is_some_and(|location| swap::is_interrupted(&location))
}

/// 시작할 때 부른다. 도중에 꺼진 교체를 되돌리고, 설치 파일에 넘긴 업데이트가 끝났는지 확인한다.
/// 다른 실행이 잠금을 쥐고 있으면 아무것도 하지 않는다.
pub fn settle(paths: &AppPaths, host: &OwnHost) -> Option<SettledSelfUpdate> {
    let location = host.location()?;
    if !swap::has_work(&location) && Record::load(paths).is_none() {
        return None;
    }
    let _lock = RunLock::hold(paths).ok()?;
    let said = |from: &str, to: Option<&str>, updated, message: Message| SettledSelfUpdate {
        from_version: from.to_string(),
        to_version: to.map(Into::into),
        updated,
        message: message.to_string(),
        message_i18n: message,
    };
    match swap::recover(&location) {
        Ok(true) => return Some(said(&host.version, None, false, msg!(SelfUndone))),
        // 같은 폴더에 둔 다른 AppImage의 기록이면 그 파일을 실행할 때 되돌린다.
        Err(Trouble::Foreign) if !location.is_dir() => {}
        Err(trouble) => return Some(said(&host.version, None, false, recovery_message(&location, &trouble))),
        Ok(false) => {}
    }
    let record = Record::load(paths).filter(|record| record.is_for(&location))?;
    let updated = version::reaches(&host.version, &record.to);
    let settled = match record.stage {
        // "나중에"를 골랐다. 다른 명령을 실행하거나 앱을 다시 열어도 받아 둔 설치 파일을 남긴다.
        Stage::Ready if !updated && record.is_ready() => return None,
        Stage::Ready => None,
        Stage::Started if !updated && record.age().is_some_and(|age| age < INSTALLER_LIMIT) => return None,
        _ if updated => Some(said(&record.from, Some(&record.to), true, msg!(SelfUpdated, version = &record.to))),
        _ => Some(said(&record.from, Some(&record.to), false, msg!(SelfNotUpdated, version = &record.to))),
    };
    if let (Some(settled), Stage::Started) = (&settled, record.stage) {
        let outcome = if updated { HistoryOutcome::Succeeded } else { HistoryOutcome::NeedsVerification };
        remember(paths, Some(record.form), &record.from, &record.to, outcome, &settled.message_i18n);
    }
    record.remove(paths);
    settled
}
