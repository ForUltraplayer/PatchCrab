//! @file install.rs
//! @brief 저장소 확인 · 새 프로그램 설치 · 설정 기록의 IPC 명령

use crate::{CheckPayload, begin_run, reload_view};
use patchcrab_core::inspect::{InspectOptions, RepoInspection, RepoTarget, inspect};
use patchcrab_core::install::{InstallConsent, InstallOptions, InstallPlan, InstallResult, execute_install_plan as core_execute, prepare_install_plan as core_prepare};
use patchcrab_core::message::Message;
use patchcrab_core::model::{InventorySnapshot, ScanSummary, SetupKind};
use patchcrab_core::setup::{self, NewStep};
use patchcrab_core::state::AppPaths;
use patchcrab_core::update::asset::InstallForm;
use patchcrab_core::update::{RunControl, RunSlot, UpdateProgressEvent};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use tauri::Emitter;

/// 화면이 고른 것. 비워 두면 최신 릴리스에서 이 PC에 맞는 파일을 고른다.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct InstallRequest {
    /// GitHub 주소 또는 `owner/repo`
    repo: String,
    tag: Option<String>,
    package: Option<String>,
    asset: Option<String>,
    form: Option<InstallForm>,
    include_prerelease: bool,
    /// 무설치 프로그램을 둘 새 폴더
    dir: Option<String>,
    reason: Option<String>,
    /// 찾기 화면에서 고른 저장소의 번호. 지금 GitHub에 있는 저장소와 다르면 설치하지 않는다.
    expected_repo_id: Option<u64>,
    /// 설치한 뒤 그 버전에 고정함
    pin: bool,
}

impl InstallRequest {
    fn target(&self) -> Result<RepoTarget, Message> {
        let mut target = RepoTarget::parse(&self.repo)?;
        target.tag = self.tag.clone().or(target.tag);
        target.package.clone_from(&self.package);
        Ok(target)
    }
}

#[derive(Serialize)]
pub(crate) struct InstallRunPayload {
    /// 목록을 읽지 못했으면 없다. 설치 결과는 그대로 유효하다.
    snapshot: Option<InventorySnapshot>,
    summary: Option<ScanSummary>,
    result: InstallResult,
}

#[tauri::command]
pub(crate) async fn inspect_repo(request: InstallRequest) -> Result<RepoInspection, Message> {
    let options = InspectOptions {
        form: request.form,
        asset: request.asset.clone(),
        include_prerelease: request.include_prerelease,
        expected_repo_id: request.expected_repo_id,
    };
    Ok(inspect(&AppPaths::resolve(), &request.target()?, &options).await?)
}

#[tauri::command]
pub(crate) async fn prepare_install_plan(request: InstallRequest) -> Result<InstallPlan, Message> {
    let target = request.target()?;
    let reason = request.reason.as_deref().filter(|r| !r.trim().is_empty()).map(setup::checked_reason).transpose()?;
    let options = InstallOptions {
        form: request.form,
        asset: request.asset,
        dir: request.dir.filter(|d| !d.trim().is_empty()).map(PathBuf::from),
        include_prerelease: request.include_prerelease,
        reason,
        expected_repo_id: request.expected_repo_id,
        pin: request.pin,
    };
    Ok(core_prepare(&AppPaths::resolve(), &target, &options).await?)
}

/// 진행 상황은 `install-progress`로 보낸다. 취소와 멈추기는 업데이트와 같은 명령을 쓴다.
#[tauri::command]
pub(crate) async fn execute_install_plan(
    app_handle: tauri::AppHandle,
    state: tauri::State<'_, RunSlot>,
    plan_id: String,
    consent: InstallConsent,
) -> Result<InstallRunPayload, Message> {
    let (paths, control) = (AppPaths::resolve(), RunControl::default());
    let running = begin_run(&app_handle, &state, &paths, control.clone()).await?;
    let handle = app_handle.clone();
    let progress = move |event: UpdateProgressEvent| drop(handle.emit("install-progress", &event));
    let result = core_execute(running.lock(), &paths, &plan_id, consent, control, Some(&progress)).await?;
    let (snapshot, summary) = reload_view(&paths).ok().map(|v| (v.snapshot, v.summary)).unzip();
    Ok(InstallRunPayload { snapshot, summary, result })
}

#[derive(Debug, Deserialize)]
pub(crate) struct SetupStepInput {
    #[serde(default)]
    kind: SetupKind,
    text: String,
    #[serde(default)]
    source_url: Option<String>,
    #[serde(default)]
    how_to_revert: Option<String>,
}

#[tauri::command]
pub(crate) fn record_setup_step(app_id: String, step: SetupStepInput) -> Result<CheckPayload, Message> {
    let paths = AppPaths::resolve();
    let SetupStepInput { kind, text, source_url, how_to_revert } = step;
    let filled = |value: Option<String>| value.filter(|v| !v.trim().is_empty());
    setup::record_step(&paths, &app_id, NewStep { kind, text, source_url: filled(source_url), how_to_revert: filled(how_to_revert) }, false)?;
    reload_view(&paths)
}

#[tauri::command]
pub(crate) fn remove_setup_step(app_id: String, step_id: String) -> Result<CheckPayload, Message> {
    let paths = AppPaths::resolve();
    setup::remove_step(&paths, &app_id, &step_id, false)?;
    reload_view(&paths)
}

/// `reason`이 없으면 지운다.
#[tauri::command]
pub(crate) fn set_install_reason(app_id: String, reason: Option<String>) -> Result<CheckPayload, Message> {
    let paths = AppPaths::resolve();
    setup::set_reason(&paths, &app_id, reason.as_deref().filter(|r| !r.trim().is_empty()), false)?;
    reload_view(&paths)
}
