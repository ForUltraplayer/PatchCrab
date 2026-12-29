//! @file self_update.rs
//! @brief 이 프로그램 자신을 업데이트하는 명령

use crate::install::{print_next, print_required};
use crate::{
    EXIT_CONFIRM_REQUIRED, EXIT_OK, EXIT_PARTIAL_FAILURE, print_json, progress_printer, stop_on_ctrl_c, tell_interrupted, text,
};
use clap::Args;
use patchcrab_core::install::InstallConsent;
use patchcrab_core::self_update::{
    OwnHost, SelfUpdateBlock, SelfUpdateOutcome, SelfUpdatePlan, SelfUpdateResult, execute_self_update, needs_recovery, prepare_self_update, settle,
    start_installer,
};
use patchcrab_core::state::AppPaths;
use patchcrab_core::update::{RunControl, RunLock};
use patchcrab_core::{Result, msg};
use patchcrab_i18n::{Lang, label, message, message_or, tr};

#[derive(Debug, Args)]
pub struct SelfUpdateArgs {
    #[arg(long, requires = "yes")]
    plan: Option<String>,
    #[arg(long, requires = "plan")]
    yes: bool,
    #[arg(long)]
    allow_recent: bool,
    #[arg(long, hide = cfg!(windows))]
    allow_system_changes: bool,
    #[arg(long)]
    progress_json: bool,
}

/// 자체 업데이트가 도중에 꺼져 앱이 열리지 않을 수 있음. 이때는 어떤 명령이든 실행하면 되돌린다.
pub fn is_interrupted() -> bool {
    needs_recovery(&OwnHost::here())
}

/// 지난번 자체 업데이트가 끝났는지 확인해 알린다.
pub fn tell_settled(paths: &AppPaths, lang: Lang) {
    if let Some(settled) = settle(paths, &OwnHost::here()) {
        eprintln!("{}", message(lang, &settled.message_i18n));
    }
}

fn print_plan(lang: Lang, plan: &SelfUpdatePlan) {
    println!(
        "{}",
        tr!(lang, "self_update.versions", current = &plan.current_version, latest = plan.latest_version.as_deref().unwrap_or("-"))
    );
    if let Some(form) = &plan.form {
        println!("  {}", tr!(lang, "self_update.form", form = label(lang, "own_form", form)));
    }
    if let Some(path) = &plan.location {
        println!("  {}", tr!(lang, "package.location", path = path));
    }
    if let Some(file) = &plan.asset {
        println!("  {} ({}) | SHA-256: {}", file.name, text::size(file.size), file.sha256);
    }
    if let Some(release) = plan.release.as_ref().filter(|_| plan.update_available) {
        println!("  {}", tr!(lang, "detail.release_page", url = &release.html_url));
    }
    if let Some(reason) = &plan.blocked_reason {
        println!("{}", message_or(lang, plan.blocked_reason_i18n.as_ref(), reason));
    }
    if let Some(next) = &plan.next_action {
        println!("{}", tr!(lang, "update.next_action", action = message_or(lang, plan.next_action_i18n.as_ref(), next)));
    }
    print_required(lang, &plan.required_options);
    print_next(lang, &plan.next_steps);
}

fn print_result(lang: Lang, result: &SelfUpdateResult) {
    println!("{}", message(lang, &result.reason_i18n));
    if let Some(next) = &result.next_action {
        println!("{}", tr!(lang, "update.next_action", action = message_or(lang, result.next_action_i18n.as_ref(), next)));
    }
    print_required(lang, &result.required_options);
}

pub async fn run(paths: &AppPaths, lang: Lang, json: bool, args: SelfUpdateArgs) -> Result<u8> {
    let Some(plan_id) = args.plan else {
        let plan = prepare_self_update(paths).await?;
        if json {
            print_json(&plan)?;
        } else {
            print_plan(lang, &plan);
        }
        let blocked = plan.block_code.is_some_and(|code| code != SelfUpdateBlock::UpToDate);
        return Ok(if blocked { EXIT_CONFIRM_REQUIRED } else { EXIT_OK });
    };
    let consent = InstallConsent { allow_recent: args.allow_recent, allow_system_changes: args.allow_system_changes, ..Default::default() };
    let control = RunControl::default();
    let signals = stop_on_ctrl_c(lang, control.clone());
    let progress = progress_printer(lang, args.progress_json);
    let (lock, interrupted) = RunLock::acquire(paths).await?;
    tell_interrupted(lang, interrupted);
    let mut result = execute_self_update(&lock, paths, &plan_id, consent, control, Some(&progress)).await?;
    signals.abort();
    // 설치 파일은 잠금이 남아 있으면 설치하지 않으므로 먼저 놓는다.
    drop(lock);
    if result.outcome == SelfUpdateOutcome::ReadyToInstall {
        start_installer(paths, false)?;
        let next = msg!(NextSelfInstallerRuns);
        (result.next_action, result.next_action_i18n) = (Some(next.to_string()), Some(next));
    }
    if json {
        print_json(&result)?;
    } else {
        print_result(lang, &result);
    }
    Ok(match result.outcome {
        SelfUpdateOutcome::Updated | SelfUpdateOutcome::ReadyToInstall => EXIT_OK,
        SelfUpdateOutcome::UserCancelled => EXIT_CONFIRM_REQUIRED,
        SelfUpdateOutcome::Failed if result.block_code.is_some_and(SelfUpdateBlock::requires_user) => EXIT_CONFIRM_REQUIRED,
        SelfUpdateOutcome::Failed => EXIT_PARTIAL_FAILURE,
    })
}
