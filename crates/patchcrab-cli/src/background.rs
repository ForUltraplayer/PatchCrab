//! @file background.rs
//! @brief 정해진 간격으로 새 버전을 확인해 알리는 기능을 켜고 끄는 명령

use crate::{EXIT_ERROR, EXIT_OK, EXIT_PARTIAL_FAILURE, print_json, print_warning};
use clap::Subcommand;
use patchcrab_core::Result;
use patchcrab_core::background::{RegistrationState, background_status, set_background_check};
use patchcrab_core::model::{BackgroundCheck, SCHEMA_VERSION};
use patchcrab_core::state::AppPaths;
use patchcrab_i18n::{Lang, label, message_or, tr};

#[derive(Debug, Subcommand)]
pub enum BackgroundAction {
    Status,
    On {
        #[arg(long, default_value_t = BackgroundCheck::default().interval_hours)]
        interval_hours: u32,
    },
    Off,
}

pub async fn run(paths: &AppPaths, lang: Lang, json: bool, action: Option<BackgroundAction>) -> Result<u8> {
    let action = action.unwrap_or(BackgroundAction::Status);
    let changes = !matches!(action, BackgroundAction::Status);
    let status = match action {
        BackgroundAction::Status => background_status(paths).await?,
        BackgroundAction::On { interval_hours } => set_background_check(paths, BackgroundCheck { enabled: true, interval_hours }).await?,
        BackgroundAction::Off => set_background_check(paths, BackgroundCheck::default()).await?,
    };
    // 설정은 바뀌었어도 예약이 남았거나 확인하지 못했으면 일부만 된 것이다. 제거 프로그램이 이 값을 보고 알린다.
    let code = match (changes && status.problem.is_some(), status.settings_error.is_some()) {
        (true, _) => EXIT_PARTIAL_FAILURE,
        (false, true) => EXIT_ERROR,
        (false, false) => EXIT_OK,
    };
    if json {
        let mut value = serde_json::to_value(&status)?;
        value["schema_version"] = SCHEMA_VERSION.into();
        print_json(&value)?;
        return Ok(code);
    }
    if status.enabled {
        println!("{}", tr!(lang, "background.on", hours = status.interval_hours as usize));
    } else {
        println!("{}", tr!(lang, "background.off"));
    }
    if let (Some(at), Some(outcome)) = (&status.last_run_at, &status.last_outcome) {
        println!("  {}", tr!(lang, "background.last_run", time = at, outcome = label(lang, "background_outcome", outcome)));
    }
    let problem = match (status.enabled, status.registration) {
        (true, RegistrationState::Absent) => Some("background.not_registered"),
        (false, RegistrationState::Present) => Some("background.still_registered"),
        _ => status.app_moved.then_some("background.app_moved"),
    };
    if let Some(key) = problem {
        print_warning(lang, tr!(lang, key));
    }
    let details = [(&status.problem, &status.problem_i18n), (&status.settings_error, &status.settings_error_i18n)];
    for (text, coded) in details.into_iter().filter_map(|(text, coded)| Some((text.as_ref()?, coded))) {
        print_warning(lang, message_or(lang, coded.as_ref(), text));
    }
    if let Some(reason) = &status.unsupported_reason {
        println!("  {}", message_or(lang, status.unsupported_reason_i18n.as_ref(), reason));
    }
    Ok(code)
}
