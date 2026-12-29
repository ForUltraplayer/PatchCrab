//! @file install.rs
//! @brief 저장소 확인 · 새 프로그램 설치 · 설치한 뒤 바꾼 설정의 기록 명령

use crate::{
    EXIT_CONFIRM_REQUIRED, EXIT_OK, EXIT_PARTIAL_FAILURE, EXIT_REBOOT_REQUIRED, confirm_required, output_mutation, preview_tag, print_json,
    print_warning, progress_printer, stop_on_ctrl_c, tell_interrupted, text,
};
use clap::{Args, ValueEnum};
use patchcrab_core::inspect::{Caution, CautionCode, Elevation, InspectOptions, NextStep, RepoInspection, RepoTarget, inspect};
use patchcrab_core::install::{
    InstallBlock, InstallConsent, InstallOptions, InstallPlan, InstallPlanStore, InstallResult, execute_install_plan, prepare_install_plan,
};
use patchcrab_core::model::{AppSetup, SetupKind};
use patchcrab_core::setup::{self, NewStep};
use patchcrab_core::state::AppPaths;
use patchcrab_core::update::asset::InstallForm;
use patchcrab_core::update::failure::InstallFailure;
use patchcrab_core::update::{HistoryOutcome, RunControl, RunLock, VerificationInfo, VerificationKind};
use patchcrab_core::{Result, load_app, msg, version};
use patchcrab_i18n::{Lang, label, message, message_or, tr};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum FormArg {
    Installer,
    Portable,
    Deb,
}

impl From<FormArg> for InstallForm {
    fn from(form: FormArg) -> Self {
        match form {
            FormArg::Installer => Self::Installer,
            FormArg::Portable => Self::Portable,
            FormArg::Deb => Self::Deb,
        }
    }
}

/// `inspect`와 `install`이 함께 쓰는 고르기 옵션
#[derive(Debug, Args)]
pub struct PickArgs {
    repo: String,
    #[arg(long)]
    tag: Option<String>,
    #[arg(long)]
    package: Option<String>,
    #[arg(long)]
    asset: Option<String>,
    #[arg(long = "as")]
    form: Option<FormArg>,
    #[arg(long)]
    prerelease: bool,
    #[arg(long)]
    repo_id: Option<u64>,
}

impl PickArgs {
    fn target(&self) -> Result<RepoTarget> {
        let mut target = RepoTarget::parse(&self.repo)?;
        target.tag = self.tag.clone().or(target.tag);
        target.package.clone_from(&self.package);
        Ok(target)
    }
}

#[derive(Debug, Args)]
pub struct InstallArgs {
    #[command(flatten)]
    pick: PickArgs,
    #[arg(long)]
    dir: Option<PathBuf>,
    #[arg(long)]
    reason: Option<String>,
    #[arg(long)]
    pin: bool,
    // 계획에 정해진 것을 실행할 때 다시 고르면 확인받은 내용과 달라진다.
    #[arg(long, conflicts_with_all = ["tag", "package", "asset", "form", "prerelease", "dir", "reason", "pin", "repo_id"], requires = "yes")]
    plan: Option<String>,
    #[arg(long, requires = "plan")]
    yes: bool,
    #[arg(long)]
    allow_recent: bool,
    #[arg(long)]
    allow_unverified: bool,
    #[arg(long, hide = cfg!(not(windows)))]
    allow_unsigned: bool,
    #[arg(long)]
    allow_elevated: bool,
    #[arg(long, hide = cfg!(windows))]
    allow_system_changes: bool,
    #[arg(long)]
    progress_json: bool,
}

impl InstallArgs {
    pub fn runs(&self) -> bool {
        self.yes
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum SetupKindArg {
    Config,
    Environment,
    Startup,
    Command,
    Note,
}

impl From<SetupKindArg> for SetupKind {
    fn from(kind: SetupKindArg) -> Self {
        match kind {
            SetupKindArg::Config => Self::Config,
            SetupKindArg::Environment => Self::Environment,
            SetupKindArg::Startup => Self::Startup,
            SetupKindArg::Command => Self::Command,
            SetupKindArg::Note => Self::Note,
        }
    }
}

#[derive(Debug, Args)]
pub struct SetupLogArgs {
    id: String,
    text: Option<String>,
    #[arg(long, requires = "text")]
    kind: Option<SetupKindArg>,
    #[arg(long, requires = "text")]
    source: Option<String>,
    #[arg(long, requires = "text")]
    how_to_revert: Option<String>,
    #[arg(long, conflicts_with = "text")]
    remove: Option<String>,
    #[arg(long, conflicts_with_all = ["text", "remove"])]
    reason: Option<String>,
    #[arg(long, conflicts_with_all = ["text", "remove", "reason"])]
    clear_reason: bool,
    #[arg(long)]
    dry_run: bool,
}

fn tell_first_scan(lang: Lang, paths: &AppPaths) {
    if !paths.inventory_path().exists() {
        eprintln!("{}", tr!(lang, "scan.started"));
    }
}

fn verification(lang: Lang, info: &VerificationInfo) -> String {
    match (info.kind, &info.checksum_asset_name) {
        (VerificationKind::ChecksumFile, Some(name)) => {
            let source = message_or(lang, info.checksum_asset_name_i18n.as_ref(), name);
            tr!(lang, "verification.checksum_file_named", source = source)
        }
        (kind, _) => label(lang, "verification", &kind),
    }
}

fn print_cautions(lang: Lang, cautions: &[Caution]) {
    if !cautions.is_empty() {
        println!("{}", tr!(lang, "inspect.cautions"));
        cautions.iter().for_each(|c| println!("  - {}", message(lang, &c.message_i18n)));
    }
}

pub fn print_next(lang: Lang, steps: &[NextStep]) {
    if steps.is_empty() {
        return;
    }
    println!("{}", tr!(lang, "inspect.next"));
    for (index, step) in steps.iter().enumerate() {
        println!("  {}. {}", index + 1, message(lang, &step.text_i18n));
        if let Some(command) = &step.command {
            println!("     {command}");
        }
    }
}

fn print_inspection(lang: Lang, found: &RepoInspection) {
    let repo = &found.repo;
    println!("{}", repo.full_name);
    if let Some(description) = &repo.description {
        println!("  {}", setup::clean_text(&description.content));
    }
    println!("  {}", repo.html_url);
    let unknown = || tr!(lang, "detail.unknown");
    println!(
        "  {}",
        tr!(
            lang,
            "inspect.repo",
            stars = repo.stars,
            license = repo.license.clone().unwrap_or_else(unknown),
            pushed = repo.pushed_at.clone().unwrap_or_else(unknown)
        )
    );
    if let Some(release) = &found.release {
        let date = release.published_at.as_deref().unwrap_or("-");
        println!(
            "{}",
            match release.age_days {
                Some(days) => tr!(lang, "detail.release_age", tag = &release.tag_name, date = date, count = days),
                None => tr!(lang, "detail.release", tag = &release.tag_name, date = date),
            }
        );
    }
    let usable: Vec<_> = found.assets.iter().filter(|a| a.usable).collect();
    if !usable.is_empty() {
        println!("{}", tr!(lang, "inspect.files", os = &found.os, arch = &found.arch));
        for file in usable {
            let details = [
                Some(text::size(file.size)),
                file.kind.map(|kind| label(lang, "asset_kind", &kind)),
                file.recommended.then(|| tr!(lang, "inspect.recommended")),
            ];
            println!("  {} | {}", file.name, details.into_iter().flatten().collect::<Vec<_>>().join(" | "));
        }
    }
    if let Some(info) = &found.verification {
        println!("{}", tr!(lang, "update.plan_verification", kind = verification(lang, info)));
    }
    for app in &found.installed {
        println!(
            "{}",
            tr!(lang, "inspect.installed", name = &app.name, id = &app.app_id, version = app.version.as_deref().unwrap_or("-"))
        );
    }
    print_cautions(lang, &found.cautions);
    print_next(lang, &found.next_steps);
}

pub async fn run_inspect(paths: &AppPaths, lang: Lang, json: bool, args: PickArgs) -> Result<u8> {
    let target = args.target()?;
    tell_first_scan(lang, paths);
    let options = InspectOptions { form: args.form.map(Into::into), asset: args.asset, include_prerelease: args.prerelease, expected_repo_id: args.repo_id };
    let found = inspect(paths, &target, &options).await?;
    if json {
        print_json(&found)?;
    } else {
        print_inspection(lang, &found);
    }
    Ok(EXIT_OK)
}

fn print_plan(lang: Lang, plan: &InstallPlan) {
    println!("{}", tr!(lang, "install.plan", name = &plan.name, version = plan.version.as_deref().unwrap_or("-"), plan_id = &plan.plan_id));
    println!("  {}", plan.repo_url);
    if let Some(file) = &plan.asset {
        println!("  {}", tr!(lang, "install.file", name = &file.name, size = text::size(file.size), kind = label(lang, "asset_kind", &file.kind)));
        println!("  {}", tr!(lang, "install.url", url = &file.download_url));
    }
    if let Some(info) = &plan.verification {
        println!("  {}", tr!(lang, "update.plan_verification", kind = verification(lang, info)));
        if let Some(hash) = &info.expected_sha256 {
            println!("  SHA-256: {hash}");
        }
    }
    if let Some(dir) = &plan.target_dir {
        println!("  {}", tr!(lang, "package.location", path = dir));
    }
    if let Some(elevation) = plan.elevation.filter(|e| *e != Elevation::NotNeeded) {
        println!("  {}", label(lang, "elevation_need", &elevation));
    }
    if let Some(reason) = &plan.reason {
        println!("  {}", tr!(lang, "setup.reason", text = reason));
    }
    if plan.pin {
        println!("  {}", tr!(lang, "install.pin"));
    }
    // 자기 자신이면 아래의 다음 단계 하나로 충분하다.
    let own = plan.block_code == Some(InstallBlock::OwnApp);
    print_cautions(lang, &plan.cautions.iter().filter(|c| !own || c.code != CautionCode::OwnRepo).cloned().collect::<Vec<_>>());
    if let Some(reason) = &plan.blocked_reason {
        println!("{}", tr!(lang, "update.blocked", reason = message_or(lang, plan.blocked_reason_i18n.as_ref(), reason)));
        if plan.needs_asset_selection {
            plan.asset_candidates.iter().for_each(|a| println!("  {} | {}", a.name, text::size(a.size)));
        }
        if let Some(next) = plan.next_action.as_ref().filter(|_| !own) {
            println!("{}", tr!(lang, "update.next_action", action = message_or(lang, plan.next_action_i18n.as_ref(), next)));
        }
    } else {
        print_required(lang, &plan.required_options);
        if !plan.possible_options.is_empty() {
            println!("{}", tr!(lang, "install.possible_options", options = plan.possible_options.join(", ")));
        }
    }
    print_next(lang, &plan.next_steps);
}

pub fn print_required(lang: Lang, required: &[patchcrab_core::install::RequiredConsent]) {
    if !required.is_empty() {
        println!("{}", tr!(lang, "install.required_options"));
        required.iter().for_each(|r| println!("  {}: {}", r.option, message(lang, &r.message_i18n)));
    }
}

/// 설치하지 못한 이유의 근거. 결과 줄에 이미 나온 문장은 다시 쓰지 않는다.
pub fn print_failure(lang: Lang, indent: &str, failure: &InstallFailure, reason: &str) {
    if failure.message != reason {
        println!("{indent}{}", message(lang, &failure.message_i18n));
    }
    if let Some(detail) = failure.detail.as_ref().filter(|detail| !failure.message.contains(detail.as_str())) {
        println!("{indent}{}", tr!(lang, "install.log_line", text = detail));
    }
    if let (Some(component), Some(url)) = (&failure.component, &failure.component_url) {
        println!("{indent}{}", tr!(lang, "install.component_url", component = component, url = url));
    }
}

fn print_result(lang: Lang, result: &InstallResult) {
    println!("{} ({}): {} — {}", result.name, result.repo, label(lang, "outcome", &result.outcome), message(lang, &result.reason_i18n));
    if let Some(failure) = &result.failure {
        print_failure(lang, "  ", failure, &result.reason);
    }
    if let Some(next) = &result.next_action {
        println!("  {}", tr!(lang, "update.next_action", action = message_or(lang, result.next_action_i18n.as_ref(), next)));
    }
    if let (Some(name), Some(hash)) = (&result.artifact_name, &result.sha256) {
        println!("  {name} | SHA-256: {hash}");
    }
    if let Some(signature) = &result.signature {
        println!("  {}", tr!(lang, "detail.signature", signer = text::signature_label(lang, signature)));
    }
    print_required(lang, &result.required_options);
    if let Some(id) = &result.app_id {
        println!("  {}", tr!(lang, "install.registered", id = id, version = result.installed_version.as_deref().map_or("-".into(), version::display_version)));
    }
    if let Some(path) = result.location.as_ref().or(result.executable_path.as_ref()) {
        println!("  {}", tr!(lang, "package.location", path = path));
    }
    result.warnings.iter().for_each(|w| println!("  {}", tr!(lang, "warning_prefix", message = message(lang, w))));
    print_next(lang, &result.next_steps);
}

pub async fn run_install(paths: &AppPaths, lang: Lang, json: bool, args: InstallArgs) -> Result<u8> {
    let target = args.pick.target()?;
    let Some(plan_id) = args.plan else {
        let reason = args.reason.as_deref().map(setup::checked_reason).transpose()?;
        let dir = args.dir.map(std::path::absolute).transpose()?;
        tell_first_scan(lang, paths);
        let options = InstallOptions {
            form: args.pick.form.map(Into::into),
            asset: args.pick.asset,
            dir,
            include_prerelease: args.pick.prerelease,
            reason,
            pin: args.pin,
            expected_repo_id: args.pick.repo_id,
        };
        let plan = prepare_install_plan(paths, &target, &options).await?;
        if json {
            print_json(&plan)?;
        } else {
            print_plan(lang, &plan);
        }
        return Ok(if plan.block_code.is_some() { EXIT_CONFIRM_REQUIRED } else { EXIT_OK });
    };

    let plan = InstallPlanStore::new(paths).load(&plan_id)?;
    if !plan.repo.eq_ignore_ascii_case(&target.full_name()) {
        return confirm_required(lang, json, msg!(CliInstallPlanMismatch, plan_id = plan_id, repo = &plan.repo));
    }
    let consent = InstallConsent {
        allow_recent: args.allow_recent,
        allow_unverified: args.allow_unverified,
        allow_unsigned: args.allow_unsigned,
        allow_elevated: args.allow_elevated,
        allow_system_changes: args.allow_system_changes,
    };
    let control = RunControl::default();
    let signals = stop_on_ctrl_c(lang, control.clone());
    let progress = progress_printer(lang, args.progress_json);
    let (lock, interrupted) = RunLock::acquire(paths).await?;
    tell_interrupted(lang, interrupted);
    let result = execute_install_plan(&lock, paths, &plan_id, consent, control, Some(&progress)).await?;
    signals.abort();
    if json {
        print_json(&result)?;
    } else {
        print_result(lang, &result);
    }
    Ok(match result.outcome {
        HistoryOutcome::Succeeded => EXIT_OK,
        HistoryOutcome::RebootRequired => EXIT_REBOOT_REQUIRED,
        HistoryOutcome::UserCancelled => EXIT_CONFIRM_REQUIRED,
        _ if result.block_code.is_some_and(|code| code.requires_user()) => EXIT_CONFIRM_REQUIRED,
        _ => EXIT_PARTIAL_FAILURE,
    })
}

pub fn print_setup(lang: Lang, setup: &AppSetup) {
    if let Some(reason) = &setup.reason {
        println!("{}", tr!(lang, "setup.reason", text = reason));
    }
    if let Some(from) = &setup.installed {
        println!("{}", tr!(lang, "setup.installed", repo = &from.repo, tag = &from.tag, file = &from.asset, time = &from.installed_at));
    }
    if setup.steps.is_empty() {
        return;
    }
    println!("{}", tr!(lang, "setup.steps", count = setup.steps.len()));
    for step in &setup.steps {
        println!("  [{}] {} | {} | {}", step.id, step.recorded_at, label(lang, "setup_kind", &step.kind), step.text);
        if let Some(url) = &step.source_url {
            println!("      {}", tr!(lang, "setup.source", url = url));
        }
        if let Some(how) = &step.how_to_revert {
            println!("      {}", tr!(lang, "setup.revert", text = how));
        }
    }
}

pub fn run_setup_log(paths: &AppPaths, lang: Lang, json: bool, args: SetupLogArgs) -> Result<u8> {
    let SetupLogArgs { id, text, kind, source, how_to_revert, remove, reason, clear_reason, dry_run } = args;
    if let Some(text) = text {
        let new = NewStep { kind: kind.map(Into::into).unwrap_or_default(), text, source_url: source, how_to_revert };
        let (app, step) = setup::record_step(paths, &id, new, dry_run)?;
        if json {
            output_mutation(lang, true, "setup_record", dry_run, Some(app.id), serde_json::Value::Null, serde_json::json!({ "step": step }))?;
        } else {
            println!("{}{}", tr!(lang, "setup.recorded", name = &app.name, step = &step.id), preview_tag(lang, dry_run));
        }
    } else if let Some(step_id) = remove {
        let (app, step) = setup::remove_step(paths, &id, &step_id, dry_run)?;
        if json {
            output_mutation(lang, true, "setup_remove", dry_run, Some(app.id), serde_json::json!({ "step": step }), serde_json::Value::Null)?;
        } else {
            println!("{}{}", tr!(lang, "setup.removed", name = &app.name, step = &step.id), preview_tag(lang, dry_run));
        }
    } else if reason.is_some() || clear_reason {
        let before = load_app(paths, &id)?.setup.and_then(|s| s.reason);
        let (app, after) = setup::set_reason(paths, &id, reason.as_deref(), dry_run)?;
        output_mutation(
            lang,
            json,
            "setup_reason",
            dry_run,
            Some(app.id),
            serde_json::json!({ "reason": before }),
            serde_json::json!({ "reason": after }),
        )?;
    } else {
        let app = load_app(paths, &id)?;
        let setup = app.setup.unwrap_or_default();
        if json {
            print_json(&serde_json::json!({
                "schema_version": patchcrab_core::model::SCHEMA_VERSION,
                "app_id": app.id,
                "app_name": app.name,
                "setup": setup,
            }))?;
        } else if setup.is_empty() {
            print_warning(lang, tr!(lang, "setup.empty", name = &app.name));
        } else {
            println!("{} ({})", app.name, app.id);
            print_setup(lang, &setup);
        }
    }
    Ok(EXIT_OK)
}
