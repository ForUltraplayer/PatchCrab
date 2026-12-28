//! @file background.rs
//! @brief 정해진 간격으로 새 버전을 확인해 알리는 기능을 켜고 끄는 명령

use crate::{EXIT_OK, print_json, print_warning};
use clap::Subcommand;
use patchcrab_core::Result;
use patchcrab_core::background::{background_status, set_background_check};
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
    let status = match action.unwrap_or(BackgroundAction::Status) {
        BackgroundAction::Status => background_status(paths).await?,
        BackgroundAction::On { interval_hours } => set_background_check(paths, BackgroundCheck { enabled: true, interval_hours }).await?,
        BackgroundAction::Off => set_background_check(paths, BackgroundCheck::default()).await?,
    };
    if json {
        let mut value = serde_json::to_value(&status)?;
        value["schema_version"] = SCHEMA_VERSION.into();
        print_json(&value)?;
        return Ok(EXIT_OK);
    }
    if status.enabled {
        println!("{}", tr!(lang, "background.on", hours = status.interval_hours as usize));
    } else {
        println!("{}", tr!(lang, "background.off"));
    }
    if let (Some(at), Some(outcome)) = (&status.last_run_at, &status.last_outcome) {
        println!("  {}", tr!(lang, "background.last_run", time = at, outcome = label(lang, "background_outcome", outcome)));
    }
    let problem = match (status.enabled, status.registered) {
        (true, false) => Some("background.not_registered"),
        (false, true) => Some("background.still_registered"),
        _ => status.app_moved.then_some("background.app_moved"),
    };
    if let Some(key) = problem {
        print_warning(lang, tr!(lang, key));
    }
    if let Some(reason) = &status.unsupported_reason {
        println!("  {}", message_or(lang, status.unsupported_reason_i18n.as_ref(), reason));
    }
    Ok(EXIT_OK)
}
