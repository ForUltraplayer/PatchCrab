//! @file own.rs
//! @brief 이 앱 자신에 관한 IPC 명령: 자체 업데이트, 주기적 확인 설정, 다른 곳에서 바뀐 목록 알림

use crate::begin_run;
use patchcrab_core::background::{BackgroundStatus, background_status as core_status, set_background_check as core_set};
use patchcrab_core::install::InstallConsent;
use patchcrab_core::message::Message;
use patchcrab_core::model::BackgroundCheck;
use patchcrab_core::self_update::{
    OwnHost, SelfUpdatePlan, SelfUpdateResult, SettledSelfUpdate, execute_self_update as core_execute, prepare_self_update as core_prepare, settle,
    start_installer,
};
use patchcrab_core::state::AppPaths;
use patchcrab_core::update::{RunControl, RunSlot, UpdateProgressEvent};
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, SystemTime};
use tauri::Emitter;

/// 새 버전을 확인하고 실행할 계획을 만든다. 아무것도 받거나 바꾸지 않는다.
#[tauri::command]
pub(crate) async fn prepare_self_update() -> Result<SelfUpdatePlan, Message> {
    Ok(core_prepare(&AppPaths::resolve()).await?)
}

/// 진행 상황은 `self-update-progress`로 보낸다. 성공하면 사용자에게 물은 뒤 `finish_self_update`를 부른다.
#[tauri::command]
pub(crate) async fn execute_self_update(
    app_handle: tauri::AppHandle,
    state: tauri::State<'_, RunSlot>,
    plan_id: String,
    consent: InstallConsent,
) -> Result<SelfUpdateResult, Message> {
    let (paths, control) = (AppPaths::resolve(), RunControl::default());
    let running = begin_run(&app_handle, &state, &paths, control.clone()).await?;
    let handle = app_handle.clone();
    let progress = move |event: UpdateProgressEvent| drop(handle.emit("self-update-progress", &event));
    Ok(core_execute(running.lock(), &paths, &plan_id, consent, control, Some(&progress)).await?)
}

/// `install`이면 받아 둔 설치 파일을 시작하고 앱을 끝낸다. 아니면 이미 바꾼 파일로 앱을 다시 시작한다. 성공하면 돌아오지 않는다.
#[tauri::command]
pub(crate) fn finish_self_update(app_handle: tauri::AppHandle, state: tauri::State<'_, RunSlot>, install: bool) -> Result<(), Message> {
    // 다른 프로그램을 바꾸는 중에 끝내면 그 프로그램이 망가질 수 있다.
    if state.current().is_some() {
        return Err(patchcrab_core::msg!(AnotherRunActive));
    }
    if !install {
        app_handle.restart()
    }
    start_installer(&AppPaths::resolve(), true)?;
    app_handle.exit(0);
    Ok(())
}

/// 앱을 시작할 때 확인한 지난번 자체 업데이트의 결과. 화면이 한 번 가져가면 비운다.
pub(crate) struct Settled(Mutex<Option<SettledSelfUpdate>>);

impl Settled {
    /// 창을 열기 전에 부른다. 도중에 꺼진 교체가 있으면 화면이 무엇을 하든 먼저 되돌려 둔다.
    pub(crate) fn check(paths: &AppPaths) -> Self {
        Self(Mutex::new(settle(paths, &OwnHost::here())))
    }
}

#[tauri::command]
pub(crate) fn take_settled_self_update(state: tauri::State<'_, Settled>) -> Option<SettledSelfUpdate> {
    state.0.lock().ok()?.take()
}

#[tauri::command]
pub(crate) async fn background_status() -> Result<BackgroundStatus, Message> {
    Ok(core_status(&AppPaths::resolve()).await?)
}

/// 사용자가 설정을 바꿀 때만 부른다. 켜면 운영체제에 예약을 등록하고 끄면 지운다.
#[tauri::command]
pub(crate) async fn set_background_check(enabled: bool, interval_hours: u32) -> Result<BackgroundStatus, Message> {
    Ok(core_set(&AppPaths::resolve(), BackgroundCheck { enabled, interval_hours }).await?)
}

fn changed_at(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|meta| meta.modified()).ok()
}

/// `pcrab`이나 주기적 확인이 목록이나 설정을 바꾸면 `inventory-changed`를 보낸다. 화면은 `reload_inventory`로 다시 읽는다.
/// 이 앱이 저장한 것도 알리지만, 다시 읽어도 같은 내용이다.
pub(crate) fn watch_inventory(app_handle: tauri::AppHandle) {
    const EVERY: Duration = Duration::from_secs(2);
    let paths = AppPaths::resolve();
    let files = [paths.inventory_path(), paths.config_path()];
    std::thread::spawn(move || {
        let read = || files.each_ref().map(|file| changed_at(file));
        let mut seen = read();
        loop {
            std::thread::sleep(EVERY);
            let now = read();
            if now != seen {
                seen = now;
                if app_handle.emit("inventory-changed", ()).is_err() {
                    return;
                }
            }
        }
    });
}
