//! @file run.rs
//! @brief 확인받은 설치 계획의 실행: 다운로드 · 검증 · 설치 · 확인 · 목록 등록

use super::{ConsentKind, InstallBlock, InstallConsent, InstallPlan, InstallPlanStore, RequiredConsent, installed_since, setup_steps};
use crate::detect::registry::RegistryRawEntry;
use crate::detect::zone::same_program_name;
use crate::detect::{self, pe_version};
use crate::diagnostics::log::{Event, ItemFinished, RunKind};
use crate::diagnostics::run::Recorder;
use crate::inspect::{NextStep, quoted};
use crate::message::Message;
use crate::model::{
    AppConfig, AppEntry, InstallRecord, SCHEMA_VERSION, SignatureInfo, SignatureReasonCode, SignatureStatus, SystemManager, sentence,
};
use crate::security::cache::SecurityCacheStore;
use crate::state::{AppPaths, AppliedPortableVersion, ConfigStore, InventoryStore, PortableVersionStore};
use crate::update::asset::{AssetChoice, AssetKind, InstallForm};
use crate::update::download::{self, DownloadEvent, FailureKind};
use crate::update::failure::{self, InstallFailure};
use crate::update::host::KeepAwake;
use crate::update::resume::ResumeStore;
use crate::update::runner::{self, OutcomeCounts, ProgressPhase, ProgressWait, UpdateProgressEvent};
use crate::update::staging::{self, Staging};
use crate::update::sys::{self, ProcessWatch, ShellExecOutcome};
use crate::update::{HistoryOutcome, HistoryRecord, HistoryStore, RunControl, RunLock, UpdateRuntime, backup, installer_zip, verify, winget_code};
use crate::{PatchCrabError, Result, product, security, setup, version};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};

/// 설치 파일이 끝난 뒤 등록 정보가 생기기를 기다리는 시간. 업데이트와 같은 값을 쓴다.
const SETTLE_GRACE: Duration = Duration::from_secs(5);
const LEFTOVER_LIMIT: Duration = Duration::from_secs(2 * 60);
const PROMPT_LIMIT: Duration = Duration::from_secs(10);
const MSI_LOG: &str = "windows-installer.log";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstallResult {
    pub schema_version: String,
    pub plan_id: String,
    pub run_id: String,
    pub repo: String,
    pub name: String,
    pub version: Option<String>,
    pub outcome: HistoryOutcome,
    pub block_code: Option<InstallBlock>,
    /// 지금 멈춘 이유를 풀려면 확인받아야 하는 것
    pub required_options: Vec<RequiredConsent>,
    pub reason: String,
    pub reason_i18n: Message,
    pub next_action: Option<String>,
    pub next_action_i18n: Option<Message>,
    /// 종료 코드와 설치 로그에서 찾은 실패 이유
    pub failure: Option<InstallFailure>,
    pub exit_code: Option<i32>,
    pub artifact_name: Option<String>,
    pub sha256: Option<String>,
    pub signature: Option<SignatureInfo>,
    /// 목록에 등록한 프로그램
    pub app_id: Option<String>,
    pub installed_version: Option<String>,
    pub location: Option<String>,
    pub executable_path: Option<String>,
    pub warnings: Vec<Message>,
    pub next_command: Option<String>,
    pub next_steps: Vec<NextStep>,
}

/// 설치를 끝내지 못한 이유
struct Stop {
    outcome: HistoryOutcome,
    code: Option<InstallBlock>,
    reason: Message,
    next: Option<Message>,
    required: Vec<RequiredConsent>,
    failure: Option<Box<InstallFailure>>,
    exit_code: Option<i32>,
}

impl Stop {
    fn failed(code: impl Into<Option<InstallBlock>>, reason: Message, next: impl Into<Option<Message>>) -> Self {
        Self { outcome: HistoryOutcome::Failed, code: code.into(), reason, next: next.into(), required: Vec::new(), failure: None, exit_code: None }
    }

    fn cancelled(reason: Message) -> Self {
        Self { outcome: HistoryOutcome::UserCancelled, ..Self::failed(InstallBlock::UserCancelled, reason, None) }
    }

    fn consent(required: Vec<RequiredConsent>) -> Self {
        Self { required, ..Self::failed(InstallBlock::ConfirmationRequired, msg!(InstallNeedsConsent), msg!(NextConfirmOptions)) }
    }

    fn io(e: &io::Error) -> Self {
        Self::failed(None, msg!(InstallMoveFailed, detail = e), msg!(NextCheckDisk))
    }
}

/// 설치한 뒤 목록에 등록할 것
struct Placed {
    app: AppEntry,
    location: Option<String>,
    /// PC를 다시 시작해야 끝남
    reboot: bool,
    exit_code: Option<i32>,
}

type OnProgress<'a> = Option<&'a (dyn Fn(UpdateProgressEvent) + Send + Sync)>;

/// 실행하는 동안 함께 쓰는 것
struct Run<'a> {
    paths: &'a AppPaths,
    plan: &'a InstallPlan,
    asset: &'a AssetChoice,
    consent: InstallConsent,
    control: &'a RunControl,
    runtime: &'a UpdateRuntime,
    rec: Arc<Recorder>,
    on_progress: OnProgress<'a>,
    resumed_from: AtomicU64,
    /// 받은 파일의 해시와 서명. 멈추더라도 결과에 적는다.
    checked: std::sync::Mutex<(Option<String>, Option<SignatureInfo>)>,
}

impl Run<'_> {
    fn emit(&self, stage: &str, cancellable: bool, bytes: u64, total: Option<u64>, message: Message) {
        self.rec.stage(&self.plan.plan_id, stage);
        let Some(on_progress) = self.on_progress else { return };
        on_progress(UpdateProgressEvent {
            app_id: self.plan.plan_id.clone(),
            app_name: self.plan.name.clone(),
            item_index: 1,
            item_total: 1,
            completed: OutcomeCounts::default(),
            waiting_for: match stage {
                "wait_finish" => Some(ProgressWait::LeftoverProcess),
                "wait_prompt" => Some(ProgressWait::WindowsPrompt),
                "apply" if self.plan.form == Some(InstallForm::Installer) => Some(ProgressWait::InstallerWindow),
                "apply" if self.plan.form == Some(InstallForm::Deb) => Some(ProgressWait::AdminApproval),
                _ => None,
            },
            stage: stage.to_string(),
            phase: ProgressPhase::of(stage),
            cancellable,
            downloaded_bytes: bytes,
            total_bytes: total,
            resumed_from: Some(self.resumed_from.load(Ordering::Relaxed)).filter(|bytes| *bytes > 0),
            run_downloaded_bytes: bytes,
            run_total_bytes: total.unwrap_or(0),
            run_total_incomplete: total.is_none(),
            elevation_needed: self.plan.form == Some(InstallForm::Deb) && !self.runtime.running_as_admin(),
            download_slow: false,
            stalled_secs: None,
            downloader: None,
            downloader_hint: None,
            message: message.to_string(),
            message_i18n: message,
        });
    }

    fn is_cancelled(&self) -> bool {
        self.control.cancel.load(Ordering::Relaxed) || self.control.stop_after_current.load(Ordering::Relaxed)
    }

    fn missing(&self, kinds: impl IntoIterator<Item = RequiredConsent>) -> std::result::Result<(), Stop> {
        let required: Vec<_> = kinds.into_iter().filter(|need| !self.consent.has(need.kind)).collect();
        if required.is_empty() { Ok(()) } else { Err(Stop::consent(required)) }
    }

    fn check_space(&self, staging: &Path) -> std::result::Result<(), Stop> {
        // 압축은 풀면 커지므로 두 배로 본다. 여유 공간을 읽지 못하면 막지 않는다.
        let size = self.asset.size;
        let places = [Some((staging.to_path_buf(), size * 3)), self.plan.target_dir.as_ref().map(|dir| (PathBuf::from(dir), size * 2))];
        let short = places.into_iter().flatten().find_map(|(dir, needed)| {
            let free = self.runtime.free_disk(&dir)?;
            (free < needed).then_some((dir, needed, free))
        });
        let Some((dir, needed, free)) = short else { return Ok(()) };
        let mb = |bytes: u64| (bytes / (1024 * 1024)) as usize;
        let drive = if cfg!(windows) { dir.components().next().map(|c| c.as_os_str().to_string_lossy().into_owned()).unwrap_or_default() } else { dir.display().to_string() };
        let reason = msg!(InstallDiskLow, drive = drive, required_mb = mb(needed) + 1, free_mb = mb(free));
        Err(Stop::failed(InstallBlock::DiskSpaceLow, reason, msg!(NextFreeSpaceRetry)))
    }

    async fn download(&self, dest: &Path, store: Option<&ResumeStore>) -> std::result::Result<download::DownloadResult, Stop> {
        let asset = self.asset;
        let said = || msg!(ProgressDownload, file = &asset.name);
        self.emit("download", true, 0, Some(asset.size), said());
        let (received, retries, resumed) = (AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0));
        let on_event = |event: DownloadEvent| match event {
            DownloadEvent::Progress { bytes, total } => {
                received.store(bytes, Ordering::Relaxed);
                self.emit("download", true, bytes, total, said());
            }
            DownloadEvent::Retry { attempt, max, wait, resumable, failure } => {
                retries.store(u64::from(attempt), Ordering::Relaxed);
                let kept = if resumable { received.load(Ordering::Relaxed) } else { 0 };
                let (seconds, attempt, max) = (wait.as_secs().max(1) as usize, attempt as usize, max as usize);
                let message = msg!(ProgressDownloadRetry, file = &asset.name, seconds = seconds, attempt = attempt, max = max, reason = failure.message);
                self.emit("download", true, kept, Some(asset.size), message);
            }
            DownloadEvent::Resumed { from, earlier_run } => {
                resumed.fetch_add(1, Ordering::Relaxed);
                if earlier_run {
                    self.resumed_from.store(from, Ordering::Relaxed);
                }
            }
        };
        let expected = self.plan.verification.as_ref().and_then(|v| v.expected_sha256.as_deref());
        let started = Instant::now();
        let done = download::download_resumable(
            &asset.download_url,
            dest,
            self.runtime.allow_insecure_localhost,
            self.control.cancel.clone(),
            &self.runtime.download,
            Some(&on_event),
            store,
            expected,
        )
        .await;
        self.rec.log.write(&Event::Download {
            app_id: &self.plan.repo,
            file: &asset.name,
            url: &asset.download_url,
            bytes: done.as_ref().map_or_else(|_| received.load(Ordering::Relaxed), |d| d.bytes),
            elapsed_ms: started.elapsed().as_millis() as u64,
            retries: retries.load(Ordering::Relaxed) as u32,
            resumed: resumed.load(Ordering::Relaxed) as u32,
            failure: done.as_ref().err().map(|f| &f.message),
        });
        let done = done.map_err(|failure| match failure.kind {
            FailureKind::Cancelled => Stop::cancelled(failure.message),
            FailureKind::Http(404 | 410) => Stop::failed(None, failure.message, msg!(NextInspectAgain)),
            FailureKind::Disk => Stop::failed(None, failure.message, msg!(NextCheckDisk)),
            _ => Stop::failed(None, failure.message, msg!(NextCheckNetwork)),
        })?;

        self.emit("verify", true, done.bytes, Some(done.bytes), msg!(ProgressVerify));
        self.checked.lock().unwrap_or_else(|e| e.into_inner()).0 = Some(done.sha256.clone());
        match expected {
            Some(expected) => verify::verify_sha256_or_delete(&done.file_path, &done.sha256, expected)
                .map_err(|e| Stop::failed(InstallBlock::AssetChanged, e.message(), msg!(NextMaybeTampered)))?,
            // 대조할 해시가 없으면 계획에 적힌 크기로만 확인한다.
            None if asset.size > 0 && done.bytes != asset.size => {
                return Err(Stop::failed(InstallBlock::AssetChanged, msg!(InstallSizeDiffers), msg!(NextInspectAgain)));
            }
            None => {}
        }
        Ok(done)
    }

    /// 실행할 파일의 서명과 권한을 확인한다. 서명이 있는데 맞지 않는 파일은 확인을 받아도 실행하지 않는다.
    fn check_file(&self, file: &Path) -> std::result::Result<(), Stop> {
        let info = match &self.runtime.read_signature {
            Some(read) => read(file),
            None => verify::inspect_authenticode_signature(Some(file)),
        };
        self.rec.log.write(&Event::Verified {
            app_id: &self.plan.repo,
            sha256: self.checked.lock().unwrap_or_else(|e| e.into_inner()).0.as_deref().unwrap_or_default(),
            expected_sha256: self.plan.verification.as_ref().and_then(|v| v.expected_sha256.as_deref()),
            signer: &serde_json::to_value(&info).unwrap_or_default(),
        });
        let (status, reason) = (info.status, info.reason_code);
        self.checked.lock().unwrap_or_else(|e| e.into_inner()).1 = Some(info);
        if cfg!(not(windows)) {
            return Ok(());
        }
        match status {
            SignatureStatus::Valid => {}
            SignatureStatus::Unsigned => self.missing([RequiredConsent::new(ConsentKind::Unsigned, msg!(ConfirmUnsigned))])?,
            // 직접 만든 인증서로 서명한 것처럼 Windows가 신뢰하지 않는 서명. 만든 곳을 확인할 수 없기는 서명이 없는 것과 같다.
            SignatureStatus::Unchecked if reason == Some(SignatureReasonCode::SignatureNotValid) && !verify::is_changed_after_signing(file) => {
                self.missing([RequiredConsent::new(ConsentKind::Unsigned, msg!(ConfirmUntrusted))])?;
            }
            SignatureStatus::Unchecked => {
                return Err(Stop::failed(InstallBlock::SignatureInvalid, msg!(InstallSignatureBroken), msg!(NextCheckSource)));
            }
        }
        Ok(())
    }

    async fn install(&self) -> std::result::Result<Placed, Stop> {
        let running_as_admin = self.runtime.running_as_admin();
        self.emit("preflight", true, 0, None, msg!(ProgressPreflight));
        self.check_space(&staging::parent(self.paths, running_as_admin))?;
        let slug = backup::sanitize_path_segment(&self.plan.name);
        let staging = Staging::create(self.paths, &slug, running_as_admin, self.runtime.make_protected.as_ref())
            .map_err(|e| Stop::failed(None, msg!(TempFolderFailed, detail = e), msg!(NextCheckDisk)))?;
        // 관리자 권한이면 일반 권한의 프로그램이 바꿀 수 있는 폴더의 내용을 이어 쓰지 않는다.
        let store = (!running_as_admin).then(|| ResumeStore::new(self.paths));
        let file = self.download(&staging.path().join(&self.asset.name), store.as_ref()).await?;
        let placed = match self.plan.form {
            Some(InstallForm::Installer) => self.run_installer(&staging, &file).await,
            Some(InstallForm::Deb) => self.run_deb(&file).await,
            _ => self.place(&staging, &file),
        };
        // 확인만 받으면 되는 파일은 남겨 두어 다시 받지 않게 한다.
        if let (Err(Stop { code: Some(InstallBlock::ConfirmationRequired), .. }), Some(store)) = (&placed, &store) {
            store.keep_finished(&self.asset.download_url, &file.file_path, &file.sha256);
        }
        placed
    }

    /// 무설치 프로그램을 새 폴더에 둔다. 다 준비한 뒤 폴더째 옮기므로, 실패하면 설치할 곳에 아무것도 남지 않는다.
    fn place(&self, staging: &Staging, file: &download::DownloadResult) -> std::result::Result<Placed, Stop> {
        let plan = self.plan;
        let target = PathBuf::from(plan.target_dir.as_deref().unwrap_or_default());
        let no_program = || Stop::failed(InstallBlock::NoProgram, msg!(InstallNoProgram), msg!(NextOpenReleasePage));
        let ready = match self.asset.kind {
            AssetKind::PortableZip | AssetKind::PortableTar => {
                let limits = self.runtime.zip_limits.clone().unwrap_or_default();
                runner::extract_archive(self.asset.kind, &file.file_path, &staging.path().join("extracted"), &limits)
                    .map_err(|e| Stop::failed(None, e.message(), msg!(NextArchiveRejected)))?
            }
            _ => {
                let pe = pe_version::read_pe_metadata(&file.file_path);
                if cfg!(windows) && detect::received::is_installer(&file.file_path, pe.as_ref()) {
                    let next = msg!(NextOpenReleasePage);
                    return Err(Stop::failed(InstallBlock::AssetIsInstaller, msg!(InstallFileIsInstaller), next));
                }
                // 업데이트할 때 같은 이름의 파일을 바꾸므로, 버전과 플랫폼이 없는 이름으로 둔다.
                let extension = if self.asset.kind == AssetKind::AppImage { ".AppImage" } else { std::env::consts::EXE_SUFFIX };
                let folder = staging.path().join("single");
                fs::create_dir_all(&folder).map_err(|e| Stop::io(&e))?;
                let single = folder.join(format!("{}{extension}", super::folder_name(&plan.name)));
                fs::copy(&file.file_path, &single).map_err(|e| Stop::io(&e))?;
                make_executable(&single).map_err(|e| Stop::io(&e))?;
                folder
            }
        };
        let (exe, _) = detect::portable::resolve_manual_registration_target(&ready).map_err(|_| no_program())?;
        if cfg!(not(windows)) && !detect::program::runs_on_this_pc(&exe) {
            return Err(no_program());
        }
        self.check_file(&exe)?;
        let release_url = plan.release.as_ref().map_or(plan.repo_url.as_str(), |r| r.html_url.as_str());
        let _ = verify::write_zone_identifier(&exe, release_url, &file.final_url);
        if self.is_cancelled() {
            return Err(Stop::cancelled(msg!(ResultCancelledBeforeApply)));
        }
        self.emit("apply", false, file.bytes, Some(file.bytes), msg!(ProgressInstallPlace));
        move_folder(&ready, &target).map_err(|e| Stop::io(&e))?;

        self.emit("post_verify", false, file.bytes, Some(file.bytes), msg!(ProgressInstallRegister));
        let registered = self.record_version(&target).and_then(|()| Ok(crate::register_manual_app(self.paths, &target, None, false)?.1));
        match registered {
            Ok(app) => Ok(Placed { app, location: Some(target.to_string_lossy().into_owned()), reboot: false, exit_code: None }),
            Err(e) => Err(Stop {
                outcome: HistoryOutcome::NeedsVerification,
                ..Stop::failed(None, msg!(InstallNotRegistered, detail = e), msg!(NextCheckInstalledYourself))
            }),
        }
    }

    /// 파일에 버전이 적혀 있지 않은 프로그램도 설치한 릴리스의 버전으로 보이게 한다.
    fn record_version(&self, target: &Path) -> Result<()> {
        let (Some(version), Ok((exe, _))) = (&self.plan.version, detect::portable::resolve_manual_registration_target(target)) else {
            return Ok(());
        };
        let executable_path = exe.to_string_lossy().into_owned();
        PortableVersionStore::new(self.paths.portable_versions_path()).upsert(AppliedPortableVersion {
            canonical_key: format!("portable:{}", crate::state::normalize_exe_path_key(&executable_path)),
            executable_path,
            version: version.clone(),
            exe_sha256: verify::compute_file_sha256(&exe)?,
            applied_at: Utc::now().to_rfc3339(),
        })?;
        Ok(())
    }

    async fn run_installer(&self, staging: &Staging, file: &download::DownloadResult) -> std::result::Result<Placed, Stop> {
        let limits = self.runtime.zip_limits.clone().unwrap_or_default();
        let installer = match self.asset.kind {
            AssetKind::InstallerZip => installer_zip::extract(&file.file_path, &staging.path().join("installer"), &limits)
                .map_err(|e| Stop::failed(InstallBlock::NoProgram, e.message(), msg!(NextInstallFromReleasePage)))?,
            _ => file.file_path.clone(),
        };
        self.check_file(&installer)?;
        if asks_for_admin(&installer) && !self.runtime.running_as_admin() {
            self.missing([RequiredConsent::new(ConsentKind::Elevated, msg!(ConfirmElevated))])?;
        }
        if self.is_cancelled() {
            return Err(Stop::cancelled(msg!(ResultCancelledBeforeApply)));
        }
        let release_url = self.plan.release.as_ref().map_or(self.plan.repo_url.as_str(), |r| r.html_url.as_str());
        let _ = verify::write_zone_identifier(&installer, release_url, &file.final_url);

        let before = self.runtime.registry();
        let began = SystemTime::now();
        let started = Instant::now();
        let tell_open = || self.emit("apply", false, file.bytes, Some(file.bytes), msg!(ProgressInstallerOpen));
        tell_open();
        let rec = Arc::clone(&self.rec);
        let mut processes = ProcessWatch::start(None).with_on_root(Arc::new(move |pid, at| rec.child(pid, at)));
        let log = staging.path().join(MSI_LOG);
        let outcome = if let Some(command) = &self.runtime.mock_installer_command_override {
            let mut command = tokio::process::Command::new(command);
            command.arg(&installer);
            #[cfg(windows)]
            command.creation_flags(0x0800_0000);
            match command.status().await {
                Ok(status) => ShellExecOutcome::Exited(status.code().unwrap_or(-1)),
                Err(e) => ShellExecOutcome::Failed(msg!(InstallerLaunchFailed, detail = e)),
            }
        } else {
            let is_msi = installer_zip::is_msi(&installer);
            let program = if is_msi { PathBuf::from("msiexec.exe") } else { installer.clone() };
            let parameters = is_msi.then(|| format!("/i \"{}\" /L*V \"{}\"", installer.display(), log.display()));
            let hidden = self.runtime.mock_shell_exec_show_hidden;
            let (launched, mut on_launched) = tokio::sync::oneshot::channel();
            let mut watched = std::mem::replace(&mut processes, ProcessWatch::start(None));
            let run = tokio::task::spawn_blocking(move || {
                let outcome = sys::run_installer_watched(&program, parameters.as_deref(), hidden, &mut watched, launched);
                (outcome, watched)
            });
            if tokio::time::timeout(self.runtime.prompt_limit.unwrap_or(PROMPT_LIMIT), &mut on_launched).await.is_err() {
                self.emit("wait_prompt", false, file.bytes, Some(file.bytes), msg!(ProgressWaitPrompt));
                if on_launched.await.is_ok() {
                    tell_open();
                }
            }
            match run.await {
                Ok((outcome, watched)) => {
                    processes = watched;
                    outcome
                }
                Err(e) => ShellExecOutcome::Failed(msg!(InstallerTaskFailed, detail = e)),
            }
        };
        let exit_code = if let ShellExecOutcome::Exited(code) = outcome { Some(code) } else { None };
        self.rec.command(&self.plan.repo, &self.asset.name, &[], exit_code, started);
        let reboot = exit_code.is_some_and(sys::is_reboot_required_code);
        let stop = |code, reason, next: Option<Message>| Stop { exit_code, ..Stop::failed(code, reason, next) };
        let problem = match outcome {
            ShellExecOutcome::UserCancelled => return Err(Stop::cancelled(msg!(ResultPromptCancelled))),
            ShellExecOutcome::Failed(reason) => return Err(Stop::failed(None, reason, msg!(NextCheckAdminApproval))),
            ShellExecOutcome::Exited(0) => None,
            ShellExecOutcome::Exited(_) if reboot => None,
            ShellExecOutcome::Exited(code) if sys::is_user_cancelled_code(code) => {
                Some(Stop { exit_code, ..Stop::cancelled(msg!(ResultInstallCancelled)) })
            }
            ShellExecOutcome::Exited(code) if sys::is_elevation_missing_code(code) => {
                Some(stop(Some(InstallBlock::ElevationMissing), msg!(ResultElevationMissing, exit_code = code), Some(msg!(NextApproveAdmin))))
            }
            ShellExecOutcome::Exited(code) if winget_code::is_antivirus_block(code) => {
                let reason = msg!(ResultAntivirusBlocked, code = winget_code::display(code));
                Some(stop(Some(InstallBlock::AntivirusBlocked), reason, Some(msg!(NextCheckAntivirus))))
            }
            ShellExecOutcome::Exited(code) => {
                let temp = self.runtime.installer_logs().map(|dir| failure::temp_logs(&dir, began, &self.asset.name));
                let logs: Vec<String> = failure::read_log(&log).into_iter().chain(temp.unwrap_or_default()).collect();
                Some(match failure::explain(Some(code), &logs, self.rec.log.redactor()) {
                    Some(found) => {
                        let (reason, next) = (found.message_i18n.clone(), found.next_action_i18n.clone());
                        Stop { failure: Some(Box::new(found)), ..stop(None, reason, Some(next)) }
                    }
                    None => stop(None, msg!(ResultInstallNotFinished, exit_code = code), Some(msg!(NextRetryInstall))),
                })
            }
        };

        self.emit("post_verify", false, file.bytes, Some(file.bytes), msg!(ProgressInstallRegister));
        let found = self.wait_for_entry(&before, &mut processes, problem.is_none()).await;
        match (problem, found) {
            (None, Some(entry)) => {
                let app = self.register_entry(entry).map_err(|e| Stop {
                    outcome: HistoryOutcome::NeedsVerification,
                    exit_code,
                    ..Stop::failed(None, msg!(InstallNotRegistered, detail = e), msg!(NextCheckInstalledYourself))
                })?;
                let location = app.install_location.clone().or_else(|| app.found_location.as_ref().map(|f| f.path.clone()));
                Ok(Placed { app, location, reboot, exit_code })
            }
            (None, None) => Err(Stop {
                outcome: if reboot { HistoryOutcome::RebootRequired } else { HistoryOutcome::NeedsVerification },
                ..stop(None, msg!(InstallEntryNotFound), Some(if reboot { msg!(NextRestartPc) } else { msg!(NextCheckInstalledYourself) }))
            }),
            // 실패했다고 끝났지만 새로 등록된 것이 있으면 설치되지 않았다고 단정하지 않는다.
            (Some(problem), Some(_)) if problem.outcome == HistoryOutcome::Failed => {
                Err(Stop { outcome: HistoryOutcome::NeedsVerification, ..problem })
            }
            (Some(problem), _) => Err(problem),
        }
    }

    /// 설치 파일이 새로 만들거나 바꾼 등록. 설치 파일이 먼저 끝나고 뒤에서 계속 설치하기도 하므로 잠시 기다린다.
    async fn wait_for_entry(&self, before: &[RegistryRawEntry], processes: &mut ProcessWatch, ended_well: bool) -> Option<RegistryRawEntry> {
        let grace = if ended_well { self.runtime.settle_grace.unwrap_or(SETTLE_GRACE) } else { Duration::ZERO };
        let limit = self.runtime.leftover_limit.unwrap_or(LEFTOVER_LIMIT);
        let started = Instant::now();
        let mut idle_since = None;
        let mut last: Option<RegistryRawEntry> = None;
        let mut told = false;
        loop {
            processes.refresh();
            let busy = processes.is_busy();
            let found = new_entry(before, self.runtime.registry(), &self.plan.name);
            // 등록하는 도중의 값을 읽지 않도록 두 번 같을 때 정한다. 설치가 끝나고 실행된 프로그램은 기다리지 않는다.
            if found.is_some() && found == last {
                return found;
            }
            last = found;
            if busy && started.elapsed() < limit {
                idle_since = None;
                if !told && started.elapsed() > Duration::from_secs(1) {
                    self.emit("wait_finish", false, 0, None, msg!(ProgressWaitLeftover));
                    told = true;
                }
            } else if idle_since.get_or_insert_with(Instant::now).elapsed() >= grace && last.is_none() {
                return None;
            }
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
    }

    /// 제거 목록의 새 등록을 프로그램 목록에 바로 넣는다. 다음 검색에서도 같은 키로 찾는다.
    fn register_entry(&self, entry: RegistryRawEntry) -> Result<AppEntry> {
        let config = crate::load_config(self.paths)?;
        let mut apps = detect::merge::merge_sources(vec![entry], vec![], vec![], &HashMap::new(), &config);
        detect::install_folder::find_missing(&mut apps);
        apps.pop().ok_or_else(|| PatchCrabError::InvalidInput(msg!(RegisterFailed)))
    }

    async fn run_deb(&self, file: &download::DownloadResult) -> std::result::Result<Placed, Stop> {
        use crate::update::system;
        let runner = self.runtime.system();
        let unreadable = || Stop::failed(InstallBlock::NoProgram, msg!(ResultDebUnreadable), msg!(NextOpenReleasePage));
        let path = std::path::absolute(&file.file_path).map_err(|_| unreadable())?;
        let deb = system::read_deb(&runner.tools, &path).await.ok_or_else(unreadable)?;
        let native = runner.tools.read("dpkg", &["--print-architecture"]).await.map_err(|_| unreadable())?;
        if deb.arch != "all" && deb.arch != native.trim() {
            let reason = msg!(ResultDebOtherArch, found = &deb.arch, installed = native.trim());
            return Err(Stop::failed(InstallBlock::NoAsset, reason, msg!(NextOpenReleasePage)));
        }
        let action = system::apt_file_action(&path);
        let others = runner::accept_simulation(&runner, &action, &[&deb.name])
            .map_err(|reason| Stop::failed(InstallBlock::SystemConflict, reason, msg!(NextOpenReleasePage)))?;
        if !others.is_empty() {
            let packages = runner::describe_changes(&others);
            self.missing([RequiredConsent::new(ConsentKind::SystemChanges, msg!(ConfirmSystemChanges, packages = packages))])?;
        }
        if verify::compute_file_sha256(&path).ok().as_deref() != Some(file.sha256.as_str()) {
            return Err(Stop::failed(InstallBlock::AssetChanged, msg!(ResultDebChanged), msg!(NextInspectAgain)));
        }
        self.emit("apply", false, file.bytes, Some(file.bytes), msg!(ProgressSystemRun, manager = "apt", name = &deb.name));
        let args = system::apt_command(others.iter().all(|c| c.to.is_some()), &action);
        let done = runner
            .run("apt-get", &args, true, &self.plan.repo, &self.rec)
            .await
            .map_err(|e| Stop::failed(None, e, msg!(NextSystemRetry, manager = "apt")))?;
        self.emit("post_verify", false, file.bytes, Some(file.bytes), msg!(ProgressInstallRegister));
        let entries = detect::system::scan(&runner.tools).await.entries;
        let entry = entries.into_iter().find(|e| e.info.manager == SystemManager::Apt && e.info.bare_name() == deb.name);
        match entry.filter(|e| done.succeeded() && e.version.as_deref() == Some(deb.version.as_str())) {
            Some(entry) => {
                let config = crate::load_config(self.paths).unwrap_or_default();
                let app = one_package(entry, &config).ok_or_else(|| Stop::failed(None, msg!(RegisterFailed), msg!(NextRefreshList)))?;
                Ok(Placed { app, location: None, reboot: false, exit_code: done.exit_code })
            }
            None => {
                let problem = system::explain(SystemManager::Apt, &done);
                Err(Stop { exit_code: done.exit_code, ..Stop::failed(None, problem.reason, problem.next) })
            }
        }
    }
}

fn one_package(entry: detect::system::SystemRawEntry, config: &AppConfig) -> Option<AppEntry> {
    let mut apps = Vec::new();
    detect::merge::add_system_packages(&mut apps, vec![entry], config);
    apps.pop()
}

/// 설치하는 동안 새로 생기거나 버전이 바뀐 등록 가운데 이 프로그램의 것.
/// 함께 설치되는 런타임과 섞이지 않게 이름이 맞는 것을 먼저 찾고, 없으면 새로 생긴 것이 하나뿐일 때만 정한다.
fn new_entry(before: &[RegistryRawEntry], after: Vec<RegistryRawEntry>, name: &str) -> Option<RegistryRawEntry> {
    let old: HashMap<String, &RegistryRawEntry> = before.iter().map(|e| (e.arp_id.to_ascii_lowercase(), e)).collect();
    let changed: Vec<RegistryRawEntry> = after
        .into_iter()
        .filter(|e| old.get(&e.arp_id.to_ascii_lowercase()).is_none_or(|was| was.display_version != e.display_version))
        .collect();
    let plain = |text: &str| text.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect::<String>();
    let wanted = plain(name);
    let named = |e: &&RegistryRawEntry| {
        same_program_name(&e.display_name, name) || (wanted.len() >= 3 && plain(&e.display_name).contains(&wanted))
    };
    let mine: Vec<&RegistryRawEntry> = changed.iter().filter(named).collect();
    match (mine.as_slice(), changed.as_slice()) {
        ([one], _) => Some((*one).clone()),
        // 같은 프로그램이 묶음(EXE)과 MSI로 두 번 등록되면 제거할 때 쓰는 묶음 쪽을 고른다.
        ([first, ..], _) => mine.iter().find(|e| e.installer_kind == crate::model::InstallerKind::Exe).or(Some(first)).map(|e| (*e).clone()),
        ([], [one]) => Some(one.clone()),
        ([], _) => None,
    }
}

/// 실행 파일에 들어 있는 매니페스트가 관리자 권한을 요구하는지. 설치 파일은 대부분 이것으로 권한을 요청한다.
fn asks_for_admin(file: &Path) -> bool {
    use std::io::Read;
    const LIMIT: u64 = 64 * 1024 * 1024;
    let mut bytes = Vec::new();
    let read = fs::File::open(file).and_then(|f| f.take(LIMIT).read_to_end(&mut bytes));
    let wanted = b"requireAdministrator";
    read.is_ok() && bytes.starts_with(b"MZ") && bytes.windows(wanted.len()).any(|w| w == wanted)
}

/// 폴더째 옮긴다. 다른 드라이브이면 옆에 복사한 뒤 이름을 바꾸므로, 도중에 실패해도 반쯤 만든 폴더가 남지 않는다.
fn move_folder(from: &Path, to: &Path) -> io::Result<()> {
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent)?;
    }
    // 비어 있는 폴더를 골랐으면 그 자리에 둔다. 비어 있지 않으면 지워지지 않아 여기서 멈춘다.
    if to.exists() {
        fs::remove_dir(to)?;
    }
    if fs::rename(from, to).is_ok() {
        return Ok(());
    }
    let name = to.file_name().unwrap_or_default().to_string_lossy();
    let beside = to.with_file_name(format!(".{name}.{}", std::process::id()));
    let copied = backup::copy_folder(from, &beside).map_err(io::Error::other).and_then(|()| fs::rename(&beside, to));
    if copied.is_err() {
        let _ = fs::remove_dir_all(&beside);
    }
    copied
}

#[cfg(windows)]
fn make_executable(_: &Path) -> io::Result<()> {
    Ok(())
}

#[cfg(not(windows))]
fn make_executable(file: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(file, fs::Permissions::from_mode(0o755))
}

/// 저장된 설치 계획을 실행하고, 끝나면 프로그램 목록을 다시 읽는다.
pub async fn execute_install_plan(
    lock: &RunLock,
    paths: &AppPaths,
    plan_id: &str,
    consent: InstallConsent,
    control: RunControl,
    on_progress: OnProgress<'_>,
) -> Result<InstallResult> {
    staging::clean_leftovers(paths);
    let result = execute_install_plan_with_runtime(lock, paths, plan_id, consent, control, &UpdateRuntime::default(), on_progress).await?;
    // 등록은 이미 했다. 다시 읽지 못해도 다음 확인 때 채워진다.
    if let Some(app_id) = &result.app_id {
        let _ = Box::pin(crate::refresh::refresh_inventory(paths, std::slice::from_ref(app_id))).await;
    }
    Ok(result)
}

pub async fn execute_install_plan_with_runtime(
    _lock: &RunLock,
    paths: &AppPaths,
    plan_id: &str,
    consent: InstallConsent,
    control: RunControl,
    runtime: &UpdateRuntime,
    on_progress: OnProgress<'_>,
) -> Result<InstallResult> {
    let plan = InstallPlanStore::new(paths).load(plan_id)?;
    let Some(asset) = plan.asset.as_ref().filter(|_| plan.block_code.is_none()) else {
        let reason = plan.blocked_reason_i18n.clone().unwrap_or_else(|| msg!(InstallNoFile));
        let stop = Stop::failed(plan.block_code.or(Some(InstallBlock::NoAsset)), reason, plan.next_action_i18n.clone());
        return Ok(stopped(&plan, consent, String::new(), stop, (None, None)));
    };
    let _awake = KeepAwake::start();
    let rec = Arc::new(Recorder::start(paths, RunKind::Install, 1, Some(&plan.plan_id)));
    let method = match plan.form {
        Some(InstallForm::Installer) => "githubinstaller",
        Some(InstallForm::Deb) => "githubdeb",
        _ => "githubportable",
    };
    rec.new_item(&plan.plan_id, &plan.name, method, plan.version.as_deref());
    let run = Run {
        paths,
        plan: &plan,
        asset,
        consent,
        control: &control,
        runtime,
        rec: Arc::clone(&rec),
        on_progress,
        resumed_from: AtomicU64::new(0),
        checked: std::sync::Mutex::default(),
    };
    let ended = match (installed_since(paths, &plan)?, run.missing(plan.required_options.clone())) {
        (Some(app), _) => Err(Stop::failed(InstallBlock::AlreadyInstalled, msg!(InstallAlreadyInstalled, name = &app.name), None)),
        (None, Err(stop)) => Err(stop),
        (None, Ok(())) => Box::pin(run.install()).await,
    };
    let checked = std::mem::take(&mut *run.checked.lock().unwrap_or_else(|e| e.into_inner()));
    let mut result = match ended {
        Err(stop) => stopped(&plan, consent, rec.run_id.clone(), stop, checked),
        Ok(placed) => match register(paths, &plan, asset, method, &placed, checked.0.clone()) {
            Ok(app) => finished(&plan, rec.run_id.clone(), placed, app, checked),
            Err(e) => {
                let reason = msg!(InstallNotRegistered, detail = e);
                let stop = Stop {
                    outcome: HistoryOutcome::NeedsVerification,
                    exit_code: placed.exit_code,
                    ..Stop::failed(None, reason, msg!(NextCheckInstalledYourself))
                };
                stopped(&plan, consent, rec.run_id.clone(), stop, checked)
            }
        },
    };
    record(paths, &rec, method, &mut result);
    Ok(result)
}

/// 저장소 연결과 설치 정보를 저장하고, 확인해 둔 릴리스까지 넣어 목록에 바로 최신 상태로 보이게 한다.
fn register(paths: &AppPaths, plan: &InstallPlan, asset: &AssetChoice, method: &str, placed: &Placed, sha256: Option<String>) -> Result<AppEntry> {
    let mut config: AppConfig = crate::load_config(paths)?;
    let key = &placed.app.canonical_key;
    let now = Utc::now();
    config.link_repo(key, plan.repo.clone(), plan.package.clone());
    let tag = plan.release.as_ref().map(|r| r.tag_name.clone()).unwrap_or_default();
    let mut record = config.setups.get(key).cloned().unwrap_or_default();
    record.reason = plan.reason.clone().or(record.reason);
    record.installed = Some(InstallRecord {
        repo: plan.repo.clone(),
        version: plan.version.clone(),
        asset_pattern: setup::asset_pattern(&asset.name, &tag),
        asset: asset.name.clone(),
        tag,
        sha256,
        kind: method.to_string(),
        location: placed.location.clone(),
        installed_at: now.to_rfc3339(),
    });
    setup::put(&mut config, key, record);
    ConfigStore::new(paths.config_path()).save(&config)?;

    let store = InventoryStore::new(paths.inventory_path());
    let mut snapshot = store.load()?.ok_or_else(|| PatchCrabError::InvalidInput(msg!(ScanRequired)))?;
    snapshot.apps.retain(|a| a.canonical_key != *key);
    let mut app = placed.app.clone();
    detect::merge::apply_config_overrides(&mut app, &config);
    app.first_seen_at.get_or_insert_with(|| now.to_rfc3339());
    app.installed_at.get_or_insert_with(|| now.format("%Y-%m-%d").to_string());
    app.release.clone_from(&plan.release);
    app.check_meta.checked_at = Some(plan.created_at.clone());
    let id = app.id.clone();
    snapshot.apps.push(app);
    let security_cache = SecurityCacheStore::new(paths.security_cache_path()).load();
    if let Some(app) = snapshot.apps.last_mut() {
        security::refresh_app(app, &security_cache, config.min_release_age_days, now);
    }
    detect::merge::assign_disambiguators(&mut snapshot.apps);
    crate::finish_judgements(&mut snapshot.apps, &config);
    crate::sort_apps(&mut snapshot.apps);
    store.save(&snapshot)?;
    snapshot.apps.into_iter().find(|a| a.id == id).ok_or_else(|| PatchCrabError::NotFound(Message::external(id)))
}

fn finished(plan: &InstallPlan, run_id: String, placed: Placed, app: AppEntry, checked: (Option<String>, Option<SignatureInfo>)) -> InstallResult {
    let version = app.installed_version_display.clone();
    let reason = msg!(InstallDone, name = &app.name, version = version.as_deref().unwrap_or("-"));
    let (next_action, next_action_i18n) = sentence(placed.reboot.then(|| msg!(NextRestartPc)));
    let next_steps = setup_steps(&plan.readme_url, &app.id);
    // 설치한 것과 다른 버전으로 등록되면 알린다. 설치 파일이 이전 번호를 적어 두는 프로그램이 있다.
    let differs = version.as_deref().zip(plan.version.as_deref()).filter(|(now, planned)| !version::same_version(now, planned));
    InstallResult {
        outcome: if placed.reboot { HistoryOutcome::RebootRequired } else { HistoryOutcome::Succeeded },
        block_code: None,
        required_options: Vec::new(),
        reason: reason.to_string(),
        reason_i18n: reason,
        next_action,
        next_action_i18n,
        failure: None,
        exit_code: placed.exit_code,
        app_id: Some(app.id),
        installed_version: version.clone(),
        location: placed.location,
        executable_path: app.executable_path,
        warnings: differs.map(|(now, planned)| msg!(InstallVersionDiffers, installed = now, planned = planned)).into_iter().collect(),
        next_command: next_steps.iter().find_map(|s| s.command.clone()),
        next_steps,
        ..base(plan, run_id, checked)
    }
}

fn stopped(plan: &InstallPlan, consent: InstallConsent, run_id: String, stop: Stop, checked: (Option<String>, Option<SignatureInfo>)) -> InstallResult {
    let (next_action, next_action_i18n) = sentence(stop.next);
    let run = |extra: String| format!("{} install {} --plan {} --yes{}{extra}", product::COMMAND, plan.repo, plan.plan_id, consent.options());
    let next_steps = match stop.code {
        // 필요한 옵션을 명령에 미리 붙이지 않는다. 붙이면 사용자에게 묻지 않고 그대로 실행하기 쉽다.
        Some(InstallBlock::ConfirmationRequired) => vec![NextStep::new(msg!(NextConfirmOptions), Some(run(String::new())))],
        Some(InstallBlock::AssetIsInstaller) => {
            let command = format!("{} install {} --as installer --asset {}", product::COMMAND, plan.repo, quoted(plan.asset.as_ref().map_or("", |a| a.name.as_str())));
            vec![NextStep::new(msg!(StepMakePlan), Some(command))]
        }
        Some(InstallBlock::AssetChanged | InstallBlock::AlreadyInstalled) => {
            vec![NextStep::new(msg!(NextInspectAgain), Some(format!("{} inspect {}", product::COMMAND, plan.repo)))]
        }
        _ => Vec::new(),
    };
    InstallResult {
        outcome: stop.outcome,
        block_code: stop.code,
        required_options: stop.required,
        reason: stop.reason.to_string(),
        reason_i18n: stop.reason,
        next_action,
        next_action_i18n,
        failure: stop.failure.map(|f| *f),
        exit_code: stop.exit_code,
        next_command: next_steps.iter().find_map(|s| s.command.clone()),
        next_steps,
        ..base(plan, run_id, checked)
    }
}

fn base(plan: &InstallPlan, run_id: String, (sha256, signature): (Option<String>, Option<SignatureInfo>)) -> InstallResult {
    InstallResult {
        schema_version: SCHEMA_VERSION.to_string(),
        plan_id: plan.plan_id.clone(),
        run_id,
        repo: plan.repo.clone(),
        name: plan.name.clone(),
        version: plan.version.clone(),
        outcome: HistoryOutcome::Failed,
        block_code: None,
        required_options: Vec::new(),
        reason: String::new(),
        reason_i18n: Message::external(""),
        next_action: None,
        next_action_i18n: None,
        failure: None,
        exit_code: None,
        artifact_name: plan.asset.as_ref().map(|a| a.name.clone()),
        sha256,
        signature,
        app_id: None,
        installed_version: None,
        location: None,
        executable_path: None,
        warnings: Vec::new(),
        next_command: None,
        next_steps: Vec::new(),
    }
}

/// 로그와 기록에 남긴다. 확인을 받지 않아 시작하지 않은 것은 기록에 남기지 않는다.
fn record(paths: &AppPaths, rec: &Recorder, method: &str, result: &mut InstallResult) {
    rec.log.write(&Event::ItemFinished(ItemFinished {
        app_id: result.app_id.as_deref().unwrap_or(&result.repo),
        method: None,
        outcome: result.outcome,
        block_code: None,
        install_state: None,
        state_basis: None,
        exit_code: result.exit_code,
        version_after: result.installed_version.as_deref(),
        winget_log: None,
        reason: Some(&result.reason_i18n),
    }));
    rec.finish(None, 0);
    if matches!(result.block_code, Some(InstallBlock::ConfirmationRequired | InstallBlock::AlreadyInstalled)) {
        return;
    }
    let now = Utc::now();
    let saved = HistoryStore::new(paths.history_path()).append(HistoryRecord {
        history_id: format!("hist-{}", now.timestamp_millis()),
        app_id: result.app_id.clone().unwrap_or_else(|| result.plan_id.clone()),
        app_name: result.name.clone(),
        timestamp: now.to_rfc3339(),
        method: method.to_string(),
        from_version: None,
        to_version: result.installed_version.clone().or_else(|| result.version.clone()),
        artifact_name: result.artifact_name.clone(),
        sha256: result.sha256.clone(),
        outcome: result.outcome,
        message: result.reason.clone(),
        message_i18n: Some(result.reason_i18n.clone()),
        next_action: result.next_action.clone(),
        next_action_i18n: result.next_action_i18n.clone(),
        backup_id: None,
        can_rollback: false,
        install_state: None,
        state_basis: None,
        exit_code: result.exit_code,
        installer_exit_code: None,
        reinstall_command: None,
        run_id: Some(rec.run_id.clone()),
        version_after: result.installed_version.clone(),
        target_version: result.version.clone(),
        winget_log: None,
        separate_install: None,
        install_sign: None,
        failure: result.failure.clone(),
    });
    match saved {
        Ok(None) => {}
        Ok(Some(path)) => result.warnings.push(msg!(HistoryCorruptPreserved, path = path)),
        Err(e) => result.warnings.push(msg!(HistorySaveFailed, detail = e)),
    }
}
