//! @file main.rs
//! @brief PatchCrab AI 에이전트용 CLI (세 언어 표시 · JSON 스키마 버전 · 안정적 ID · dry-run)

mod background;
mod discover;
mod help;
mod install;
mod releases;
mod self_update;
mod text;
#[cfg(windows)]
mod user_path;

use patchcrab_core::diagnostics::{bundle, log::install_panic_hook, run::{Interruption, recover}};
use patchcrab_core::model::{
    AppEntry, AppStatus, InstallScope, LookupStatus, ManagementChannel, NoInformationReason, OriginEvidenceCode,
    RegisterOutcome, RiskSource, SCHEMA_VERSION, ScanSummary, SecurityLevel, SystemScanError, ToolScanError,
    UnknownOriginSummary, UpdateRiskInfo, UpdateRiskTier, VersionEvidence, WingetMatch,
};
use patchcrab_core::message::{Message, MessageCode};
use patchcrab_core::origin;
use patchcrab_core::state::{AppPaths, InventoryStore};
use patchcrab_core::update::{
    BlockCode, HistoryOutcome, HistoryStore, InstallState, PlanStore, RunControl, RunLock, UpdateExecuteOptions, UpdateProgressEvent, VersionRequest,
    backup as update_backup, close_app_or_force, execute_update_plan, prepare_update_plan, prepare_version_plan, rollback_any,
};
use patchcrab_core::update::stored_backups::{self, FailedRemoval, StoredBackup};
use patchcrab_core::update::system::SystemRunner;
use patchcrab_core::uninstall::{execute_uninstall, prepare_uninstall};
use patchcrab_core::{
    PatchCrabError, BatchSuggestOptions, check_updates, find_winget_candidates, hydrate_snapshot_for_view, load_config,
    edit_config, msg, refresh, register_manual_app, risk as core_risk, save_config_and_refresh, save_links_and_refresh, save_scanned, scan_inventory_with_paths,
    set_app_note, set_link_package, set_origin_hidden, set_received_shown, set_winget_id, split_full_name, status, suggest_all_repos, suggest_repos,
    unregister_manual_app, version,
};
use chrono::Utc;
use patchcrab_i18n::{Lang, label, message, message_or, tr};
use clap::{CommandFactory, FromArgMatches, Parser, Subcommand, ValueEnum};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

const EXIT_OK: u8 = 0;
const EXIT_ERROR: u8 = 1;
const EXIT_NOT_FOUND: u8 = 3;
const EXIT_UPDATES_AVAILABLE: u8 = 10;
const EXIT_CONFIRM_REQUIRED: u8 = 11;
const EXIT_REBOOT_REQUIRED: u8 = 12;
const EXIT_VULNERABLE: u8 = 13;
const EXIT_PARTIAL_FAILURE: u8 = 20;

/// 명령과 인자의 설명은 `locales/*/cli.json`의 `help.*`에서 넣는다(help.rs).
#[derive(Debug, Parser)]
#[command(
    name = "pcrab",
    version = patchcrab_core::product::VERSION_LINE
)]
struct Cli {
    #[arg(long, global = true)]
    json: bool,

    #[arg(long, global = true, value_parser = clap::builder::PossibleValuesParser::new(Lang::ALL.map(Lang::code)))]
    lang: Option<String>,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    Scan,

    /// apt의 패키지 목록을 새로 받는다.
    #[command(hide = cfg!(windows))]
    RefreshIndex,

    /// 설치 프로그램만 부르는 명령이라 도움말에 나오지 않는다.
    #[cfg(windows)]
    #[command(hide = true)]
    InstallerPath {
        action: user_path::PathAction,
        folder: Option<String>,
    },

    Diagnose {
        id: Option<String>,
        #[arg(long)]
        out: Option<PathBuf>,
        #[arg(long)]
        all_apps: bool,
    },

    Check {
        #[arg(long)]
        id: Option<String>,
        #[arg(long)]
        force: bool,
        #[arg(long)]
        no_rescan: bool,
    },

    List {
        #[arg(long)]
        outdated: bool,
        #[arg(long)]
        recent: bool,
        #[arg(long)]
        needs_check: bool,
        #[arg(long)]
        up_to_date: bool,
        #[arg(long)]
        untracked: bool,
        #[arg(long)]
        ignored: bool,
        #[arg(long)]
        unlinked: bool,
        #[arg(long)]
        unknown_origin: bool,
        #[arg(long)]
        status: Option<StatusArg>,
        #[arg(long)]
        security: bool,
        #[arg(long)]
        source: Option<SourceArg>,
        #[arg(long)]
        risk: Option<RiskFilterArg>,
        #[arg(long)]
        received: bool,
        #[arg(long)]
        query: Option<String>,
        #[arg(long)]
        limit: Option<usize>,
    },

    Show {
        id: String,
    },

    Suggest {
        #[arg(required_unless_present = "all", conflicts_with = "all")]
        id: Option<String>,
        #[arg(long)]
        all: bool,
        #[arg(long, conflicts_with = "all", hide = cfg!(not(windows)))]
        winget: bool,
        #[arg(long, requires = "all")]
        limit: Option<usize>,
        #[arg(long, requires = "all")]
        force: bool,
        #[arg(long, requires = "all")]
        no_wait: bool,
    },

    Link {
        id: String,
        #[arg(required_unless_present_any = ["package", "winget"])]
        repo: Option<String>,
        #[arg(long)]
        package: Option<String>,
        #[arg(long, conflicts_with_all = ["repo", "package"], hide = cfg!(not(windows)))]
        winget: Option<String>,
        #[arg(long)]
        dry_run: bool,
    },

    Unlink {
        id: String,
        #[arg(long, hide = cfg!(not(windows)))]
        winget: bool,
        #[arg(long, conflicts_with = "winget")]
        package: bool,
        #[arg(long)]
        dry_run: bool,
    },

    Ignore {
        id: String,
        #[arg(long)]
        undo: bool,
        #[arg(long)]
        dry_run: bool,
    },

    Skip {
        id: String,
        version: Option<String>,
        #[arg(long)]
        clear: bool,
        #[arg(long)]
        dry_run: bool,
    },

    Pin {
        id: String,
        #[arg(long)]
        reason: Option<String>,
        #[arg(long, conflicts_with = "reason")]
        undo: bool,
        #[arg(long)]
        dry_run: bool,
    },

    Releases(releases::ReleasesArgs),

    Discover(discover::DiscoverArgs),

    /// 설치하기 전에 GitHub 저장소를 확인한다. 아무것도 받거나 바꾸지 않는다.
    Inspect(install::PickArgs),

    Install(install::InstallArgs),

    SetupLog(install::SetupLogArgs),

    AgentGuide,

    SelfUpdate(self_update::SelfUpdateArgs),

    Background {
        #[command(subcommand)]
        action: Option<background::BackgroundAction>,
    },

    Update {
        #[arg(required = true)]
        ids: Vec<String>,
        #[arg(long)]
        plan: Option<String>,
        #[arg(long, requires = "plan")]
        yes: bool,
        // 계획에 정해진 것을 실행할 때 다시 고르면 확인받은 내용과 달라진다.
        #[arg(long, conflicts_with = "plan")]
        to: Option<String>,
        #[arg(long, requires = "to")]
        pin: bool,
        #[arg(long)]
        allow_downgrade: bool,
        #[arg(long)]
        asset: Vec<String>,
        #[arg(long)]
        allow_unverified: bool,
        #[arg(long)]
        allow_owner_change: bool,
        #[arg(long)]
        allow_protected: bool,
        #[arg(long)]
        allow_recent: bool,
        #[arg(long)]
        allow_version_mismatch: bool,
        #[arg(long)]
        allow_scope_change: bool,
        #[arg(long)]
        allow_uninstall_previous: bool,
        // 이 네 가지는 winget과 Windows 서비스에만 해당한다.
        #[arg(long, hide = cfg!(not(windows)))]
        allow_driver_update: bool,
        #[arg(long, hide = cfg!(not(windows)))]
        overwrite_modified: bool,
        #[arg(long, hide = cfg!(not(windows)))]
        allow_locale_change: bool,
        #[arg(long, hide = cfg!(not(windows)))]
        stop_services: bool,
        #[arg(long, hide = cfg!(windows))]
        allow_system_changes: bool,
        #[arg(long, requires = "yes")]
        close_running: bool,
        #[arg(long, requires = "close_running")]
        force_close: bool,
        #[arg(long)]
        progress_json: bool,
    },

    Rollback {
        id: String,
        #[arg(long)]
        backup: Option<String>,
        #[arg(long)]
        dry_run: bool,
    },

    Backups {
        #[command(subcommand)]
        action: Option<BackupsAction>,
    },

    Protect {
        id: String,
        #[arg(long)]
        undo: bool,
        #[arg(long)]
        dry_run: bool,
    },

    Risk {
        id: String,
        #[arg(required_unless_present = "reset", conflicts_with = "reset")]
        tier: Option<RiskArg>,
        #[arg(long)]
        reset: bool,
        #[arg(long)]
        dry_run: bool,
    },

    History {
        #[arg(long)]
        id: Option<String>,
        #[arg(long)]
        limit: Option<usize>,
    },

    Dirs {
        #[command(subcommand)]
        action: Option<DirsAction>,
    },

    Note {
        id: String,
        #[arg(required_unless_present = "clear", conflicts_with = "clear")]
        text: Option<String>,
        #[arg(long)]
        clear: bool,
        #[arg(long)]
        dry_run: bool,
    },

    OriginHide {
        id: String,
        #[arg(long)]
        undo: bool,
        #[arg(long)]
        dry_run: bool,
    },

    ReceivedShow {
        id: String,
        #[arg(long)]
        undo: bool,
        #[arg(long)]
        dry_run: bool,
    },

    Uninstall {
        id: String,
        #[arg(long)]
        plan: Option<String>,
        #[arg(long, requires = "plan")]
        yes: bool,
        #[arg(long, requires = "yes")]
        close_running: bool,
        #[arg(long, requires = "close_running")]
        force_close: bool,
    },

    Register {
        path: String,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        repo: Option<String>,
        #[arg(long)]
        dry_run: bool,
    },

    Unregister {
        id: String,
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Debug, Subcommand)]
enum BackupsAction {
    List,
    Remove {
        #[arg(required = true)]
        ids: Vec<String>,
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Debug, Subcommand)]
enum DirsAction {
    List,
    Add {
        path: String,
        #[arg(long)]
        dry_run: bool,
    },
    Remove {
        path: String,
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum StatusArg {
    Outdated,
    Recent,
    NeedsCheck,
    UpToDate,
    Untracked,
    Ignored,
}

impl From<StatusArg> for AppStatus {
    fn from(value: StatusArg) -> Self {
        match value {
            StatusArg::Outdated => AppStatus::Outdated,
            StatusArg::Recent => AppStatus::Recent,
            StatusArg::NeedsCheck => AppStatus::NeedsCheck,
            StatusArg::UpToDate => AppStatus::UpToDate,
            StatusArg::Untracked => AppStatus::Untracked,
            StatusArg::Ignored => AppStatus::Ignored,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum RiskArg {
    Easy,
    #[value(alias = "one_by_one")]
    OneByOne,
    #[value(alias = "when_needed")]
    WhenNeeded,
}

impl From<RiskArg> for UpdateRiskTier {
    fn from(value: RiskArg) -> Self {
        match value {
            RiskArg::Easy => UpdateRiskTier::Easy,
            RiskArg::OneByOne => UpdateRiskTier::OneByOne,
            RiskArg::WhenNeeded => UpdateRiskTier::WhenNeeded,
        }
    }
}

/// 영향 모름은 직접 지정할 수 있는 구분이 아니므로 목록을 거를 때만 고른다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum RiskFilterArg {
    Easy,
    #[value(alias = "one_by_one")]
    OneByOne,
    #[value(alias = "when_needed")]
    WhenNeeded,
    Unknown,
}

impl RiskFilterArg {
    fn matches(self, risk: &UpdateRiskInfo) -> bool {
        match self {
            RiskFilterArg::Easy => risk.tier == UpdateRiskTier::Easy,
            RiskFilterArg::OneByOne => risk.tier == UpdateRiskTier::OneByOne,
            RiskFilterArg::WhenNeeded => risk.tier == UpdateRiskTier::WhenNeeded,
            RiskFilterArg::Unknown => risk.unclassified,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum SourceArg {
    Github,
    Winget,
    Both,
    Unmanaged,
    Npm,
    Uv,
    #[value(hide = cfg!(windows))]
    Apt,
    #[value(hide = cfg!(windows))]
    Flatpak,
    #[value(hide = cfg!(windows))]
    Snap,
}

impl From<SourceArg> for ManagementChannel {
    fn from(value: SourceArg) -> Self {
        match value {
            SourceArg::Github => ManagementChannel::Github,
            SourceArg::Winget => ManagementChannel::Winget,
            SourceArg::Both => ManagementChannel::Both,
            SourceArg::Unmanaged => ManagementChannel::Unmanaged,
            SourceArg::Npm => ManagementChannel::Npm,
            SourceArg::Uv => ManagementChannel::Uv,
            SourceArg::Apt => ManagementChannel::Apt,
            SourceArg::Flatpak => ManagementChannel::Flatpak,
            SourceArg::Snap => ManagementChannel::Snap,
        }
    }
}

#[derive(Serialize)]
struct ScanOutput {
    schema_version: &'static str,
    scanned_at: String,
    checked_at: Option<String>,
    winget_error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    winget_error_i18n: Option<Message>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    tool_scan_errors: Vec<ToolScanError>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    system_scan_errors: Vec<SystemScanError>,
    summary: ScanSummary,
    warnings: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    warnings_i18n: Vec<Message>,
    apps: Vec<AppEntry>,
}

#[derive(Serialize)]
struct ListOutput {
    schema_version: &'static str,
    checked_at: Option<String>,
    total_in_inventory: usize,
    returned: usize,
    summary: ScanSummary,
    #[serde(skip_serializing_if = "Option::is_none")]
    unknown_origin: Option<UnknownOriginSummary>,
    apps: Vec<AppEntry>,
}

#[derive(Serialize)]
struct RegisterOutput {
    schema_version: &'static str,
    dry_run: bool,
    outcome: RegisterOutcome,
    app: AppEntry,
    #[serde(skip_serializing_if = "Option::is_none")]
    linked_repo: Option<String>,
}

#[derive(Serialize)]
struct DiagnoseOutput {
    schema_version: &'static str,
    /// 저장한 파일. `--out`이 없으면 저장하지 않으므로 없다.
    path: Option<String>,
    #[serde(flatten)]
    bundle: bundle::Bundle,
}

#[derive(Serialize)]
struct ShowOutput {
    schema_version: &'static str,
    app: AppEntry,
}

#[derive(Serialize)]
struct SuggestOutput {
    schema_version: &'static str,
    id: String,
    name: String,
    candidates: Vec<patchcrab_core::model::RepoCandidate>,
}

#[derive(Serialize)]
struct WingetCandidateOutput {
    schema_version: &'static str,
    id: String,
    name: String,
    #[serde(flatten)]
    report: patchcrab_core::model::WingetCandidateReport,
}

#[derive(Serialize)]
struct BatchSuggestOutput {
    schema_version: &'static str,
    privacy_notice: String,
    privacy_notice_i18n: Message,
    eligible: usize,
    checked_now: usize,
    skipped_cached: usize,
    remaining: usize,
    strong_apps_found: usize,
    cancelled: bool,
    rate_limited: bool,
    rate_limit_reset_at: Option<String>,
    errors: Vec<patchcrab_core::BatchSuggestErrorItem>,
    items: Vec<patchcrab_core::BatchSuggestItem>,
}

#[derive(Serialize)]
struct MutationOutput {
    schema_version: &'static str,
    action: &'static str,
    dry_run: bool,
    target_id: Option<String>,
    before: serde_json::Value,
    after: serde_json::Value,
}

#[derive(Serialize)]
struct DirsOutput {
    schema_version: &'static str,
    portable_dirs: Vec<String>,
}

#[derive(Serialize)]
struct HistoryOutput {
    schema_version: &'static str,
    returned: usize,
    entries: Vec<patchcrab_core::update::HistoryRecord>,
}

#[derive(Serialize)]
struct RollbackOutput {
    schema_version: &'static str,
    dry_run: bool,
    app_id: String,
    backup: patchcrab_core::update::BackupRecord,
    #[serde(skip_serializing_if = "Option::is_none")]
    history_warning: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    history_warning_i18n: Option<Message>,
}

#[derive(Serialize)]
struct RemoveBackupsOutput {
    schema_version: &'static str,
    /// 거짓이면 지우지 않고 대상만 보여 준 것이다.
    executed: bool,
    backups: Vec<StoredBackup>,
    failed: Vec<FailedRemoval>,
    /// 지우면 더는 되돌릴 수 없는 프로그램
    left_without_backup: Vec<String>,
    freed_bytes: u64,
}

#[derive(Serialize)]
struct ErrorOutput {
    schema_version: &'static str,
    error: String,
    error_i18n: Message,
    code: u8,
}

#[tokio::main]
async fn main() -> ExitCode {
    install_panic_hook(AppPaths::resolve());
    patchcrab_core::update::system::use_sudo();
    let args = std::env::args_os().collect::<Vec<_>>();
    let words = args.iter().skip(1).map(|a| a.to_string_lossy().into_owned()).collect::<Vec<_>>();
    // 설정 파일을 읽지 못하는 경우의 오류는 run에서 알린다.
    let setting = help::requested_language(&words)
        .or_else(|| load_config(&AppPaths::resolve()).ok().map(|c| c.language))
        .unwrap_or_default();
    let lang = Lang::resolve(setting);
    let cli = help::localize(Cli::command(), lang)
        .try_get_matches_from(args)
        .and_then(|matches| Cli::from_arg_matches(&matches))
        .unwrap_or_else(|e| e.exit());
    let json = cli.json;
    match Box::pin(run(cli, lang)).await {
        Ok(code) => ExitCode::from(code),
        Err(err) => {
            let code = match err {
                PatchCrabError::NotFound(_) => EXIT_NOT_FOUND,
                _ => EXIT_ERROR,
            };
            let error_i18n = err.message();
            eprintln!("{}", tr!(lang, "error_prefix", message = message(lang, &error_i18n)));
            if json {
                let payload = ErrorOutput {
                    schema_version: SCHEMA_VERSION,
                    error: err.to_string(),
                    error_i18n,
                    code,
                };
                if let Ok(text) = serde_json::to_string_pretty(&payload) {
                    println!("{text}");
                }
            }
            ExitCode::from(code)
        }
    }
}

async fn run(cli: Cli, lang: Lang) -> patchcrab_core::Result<u8> {
    let paths = AppPaths::resolve();
    // 목록을 읽거나 바꾸는 명령에서만 확인한다. 조회 명령은 파일을 바꾸지 않아야 한다. 자체 업데이트가 도중에 꺼졌을 때만 예외이다.
    let changes = matches!(
        cli.command,
        Commands::Scan
            | Commands::RefreshIndex
            | Commands::Check { .. }
            | Commands::Update { yes: true, .. }
            | Commands::Uninstall { yes: true, .. }
            | Commands::Rollback { dry_run: false, .. }
    );
    let changes = changes || matches!(&cli.command, Commands::Install(args) if args.runs());
    let changes = changes || matches!(cli.command, Commands::SelfUpdate(_));
    if changes || self_update::is_interrupted() {
        self_update::tell_settled(&paths, lang);
    }
    if changes {
        tell_interrupted(lang, recover(&paths).await);
    }
    let mut config = match load_config(&paths) {
        // 설정이 손상되어도 설치하고 제거할 때 PATH는 바꿀 수 있어야 한다.
        #[cfg(windows)]
        Err(_) if matches!(cli.command, Commands::InstallerPath { .. }) => Default::default(),
        // 제거할 때 설정이 손상되어 있어도 등록한 예약은 지워야 한다.
        Err(_) if matches!(cli.command, Commands::Background { action: Some(background::BackgroundAction::Off) }) => Default::default(),
        loaded => loaded?,
    };
    let inv_store = InventoryStore::new(paths.inventory_path());

    match cli.command {
        Commands::Scan => {
            eprintln!("{}", tr!(lang, "scan.started"));
            // 이전 목록이 있으면 등록 이름이 바뀐 프로그램의 설정과 마지막 확인 결과를 이어받는다.
            let (mut snapshot, warnings, moves) = match inv_store.load()? {
                Some(previous) => refresh::rescan(&paths, &mut config, previous, Utc::now(), true).await?,
                None => {
                    let (snapshot, warnings) = scan_inventory_with_paths(&paths, &config, Utc::now()).await;
                    (snapshot, warnings, Vec::new())
                }
            };
            for w in &warnings {
                print_warning(lang, message(lang, w));
            }
            for e in &snapshot.tool_scan_errors {
                print_warning(lang, text::tool_scan_error_text(lang, e.manager, e.code));
            }
            for e in &snapshot.system_scan_errors {
                print_warning(lang, text::system_scan_error_text(lang, e.manager, e.code));
            }
            save_scanned(&paths, &mut snapshot, &config, &moves)?;
            let mut summary = status::summarize(&snapshot.apps);
            let list_failed =
                snapshot.winget_error.is_some() || !snapshot.tool_scan_errors.is_empty() || !snapshot.system_scan_errors.is_empty();
            if list_failed && summary.partial_failures == 0 {
                summary.partial_failures = 1;
            }
            if cli.json {
                print_json(&ScanOutput {
                    schema_version: SCHEMA_VERSION,
                    scanned_at: snapshot.scanned_at,
                    checked_at: snapshot.checked_at,
                    winget_error: snapshot.winget_error,
                    winget_error_i18n: snapshot.winget_error_i18n,
                    tool_scan_errors: snapshot.tool_scan_errors,
                    system_scan_errors: snapshot.system_scan_errors,
                    summary: summary.clone(),
                    warnings: warnings.iter().map(ToString::to_string).collect(),
                    warnings_i18n: warnings,
                    apps: snapshot.apps,
                })?;
            } else {
                println!(
                    "{}",
                    tr!(
                        lang,
                        "scan.done",
                        count = summary.total,
                        outdated = summary.outdated,
                        recent = summary.recent,
                        needs_check = summary.needs_check,
                        up_to_date = summary.up_to_date,
                        untracked = summary.untracked,
                        ignored = summary.ignored,
                        winget = summary.winget_upgrades
                    )
                );
            }
            Ok(if list_failed {
                EXIT_PARTIAL_FAILURE
            } else {
                EXIT_OK
            })
        }

        Commands::RefreshIndex => {
            eprintln!("{}", tr!(lang, "refresh_index.started"));
            patchcrab_core::update::refresh_package_index(&paths).await?;
            if cli.json {
                print_json(&serde_json::json!({ "schema_version": SCHEMA_VERSION, "refreshed": true }))?;
            } else {
                println!("{}", tr!(lang, "refresh_index.done"));
            }
            Ok(EXIT_OK)
        }

        Commands::Check {
            id,
            force,
            no_rescan,
        } => {
            let existing = inv_store.load()?;
            let progress = |m: Message| eprintln!("{}", message(lang, &m));
            let (snapshot, summary) = check_updates(
                &paths,
                &config,
                existing,
                id.as_deref(),
                force,
                !no_rescan,
                Some(&progress),
            )
            .await?;
            for (i, w) in snapshot.warnings.iter().enumerate() {
                print_warning(lang, message_or(lang, snapshot.warnings_i18n.get(i), w));
            }
            for e in &snapshot.tool_scan_errors {
                print_warning(lang, text::tool_scan_error_text(lang, e.manager, e.code));
            }
            for e in &snapshot.system_scan_errors {
                print_warning(lang, text::system_scan_error_text(lang, e.manager, e.code));
            }
            warn_security_lookups(lang, &snapshot.apps);
            let apps = if let Some(target_id) = &id {
                snapshot
                    .apps
                    .into_iter()
                    .filter(|a| &a.id == target_id)
                    .collect()
            } else {
                snapshot.apps
            };
            if cli.json {
                print_json(&ScanOutput {
                    schema_version: SCHEMA_VERSION,
                    scanned_at: snapshot.scanned_at,
                    checked_at: snapshot.checked_at,
                    winget_error: snapshot.winget_error,
                    winget_error_i18n: snapshot.winget_error_i18n,
                    tool_scan_errors: snapshot.tool_scan_errors,
                    system_scan_errors: snapshot.system_scan_errors,
                    summary: summary.clone(),
                    warnings: snapshot.warnings,
                    warnings_i18n: snapshot.warnings_i18n,
                    apps,
                })?;
            } else {
                print_text_summary(lang, &summary, snapshot.checked_at.as_deref());
                for app in apps.iter().filter(|a| {
                    id.is_some()
                        || matches!(
                            a.status,
                            AppStatus::Outdated | AppStatus::Recent | AppStatus::NeedsCheck
                        )
                }) {
                    print_app_line(lang, app, false);
                }
            }
            if summary.partial_failures > 0 {
                Ok(EXIT_PARTIAL_FAILURE)
            } else if summary.outdated > summary.pinned_outdated {
                Ok(EXIT_UPDATES_AVAILABLE)
            } else {
                Ok(EXIT_OK)
            }
        }

        Commands::List {
            outdated,
            recent,
            needs_check,
            up_to_date,
            untracked,
            ignored,
            unlinked,
            unknown_origin,
            status: status_arg,
            security,
            source,
            risk,
            received,
            query,
            limit,
        } => {
            let mut snapshot = inv_store.load()?.ok_or_else(|| {
                PatchCrabError::InvalidInput(msg!(CliInventoryRequired))
            })?;
            hydrate_snapshot_for_view(&paths, &config, &mut snapshot);
            let total_in_inventory = snapshot.apps.len();
            let summary = status::summarize(&snapshot.apps);
            let received_files = summary.received_files;

            let security_lookup_failed = security && warn_security_lookups(lang, &snapshot.apps);

            let (base_apps, unknown_origin_summary) = if unknown_origin {
                let (items, u_sum) =
                    origin::classify_unknown_origin(&snapshot.apps, &config.origin_hidden);
                (items, Some(u_sum))
            } else {
                (snapshot.apps, None)
            };

            let mut status_filters = Vec::new();
            if outdated {
                status_filters.push(AppStatus::Outdated);
            }
            if recent {
                status_filters.push(AppStatus::Recent);
            }
            if needs_check {
                status_filters.push(AppStatus::NeedsCheck);
            }
            if up_to_date {
                status_filters.push(AppStatus::UpToDate);
            }
            if untracked {
                status_filters.push(AppStatus::Untracked);
            }
            if ignored {
                status_filters.push(AppStatus::Ignored);
            }
            if let Some(s) = status_arg {
                status_filters.push(s.into());
            }
            let src_filter = source.map(ManagementChannel::from);
            // 받은 파일은 개수에 넣지 않으므로 상태나 출처로 거른 결과에도 넣지 않는다.
            let hide_received = !received
                && (!status_filters.is_empty()
                    || unlinked
                    || security
                    || source.is_some()
                    || risk.is_some()
                    || (!cli.json && query.is_none()));
            let q_lower = query.map(|q| q.to_lowercase());

            let mut filtered: Vec<AppEntry> = base_apps
                .into_iter()
                .filter(|app| {
                    if app.received_file.is_none() && received || app.received_file.is_some() && hide_received {
                        return false;
                    }
                    if !status_filters.is_empty() && !status_filters.contains(&app.status) {
                        return false;
                    }
                    if unlinked && app.github.is_some() {
                        return false;
                    }
                    if let Some(ch) = src_filter {
                        let matches_source = match ch {
                            ManagementChannel::Github => matches!(
                                app.management,
                                ManagementChannel::Github | ManagementChannel::Both
                            ),
                            ManagementChannel::Winget => matches!(
                                app.management,
                                ManagementChannel::Winget | ManagementChannel::Both
                            ),
                            other => app.management == other,
                        };
                        if !matches_source {
                            return false;
                        }
                    }
                    if security && app.security.level == SecurityLevel::NoInformation {
                        return false;
                    }
                    if risk.is_some_and(|r| !r.matches(&app.update_risk)) {
                        return false;
                    }
                    if let Some(q) = &q_lower {
                        let hay_name = app.name.to_lowercase();
                        let hay_pub = app.publisher.as_deref().unwrap_or("").to_lowercase();
                        let hay_repo = app
                            .github
                            .as_ref()
                            .map(|g| g.full_name.to_lowercase())
                            .unwrap_or_default();
                        let hay_wg = app
                            .winget
                            .as_ref()
                            .map(|w| w.package_id.to_lowercase())
                            .unwrap_or_default();
                        let hay_note = app.note.as_deref().unwrap_or("").to_lowercase();
                        let hay_reason =
                            app.setup.as_ref().and_then(|s| s.reason.as_deref()).unwrap_or("").to_lowercase();
                        if !hay_name.contains(q)
                            && !hay_reason.contains(q)
                            && !hay_pub.contains(q)
                            && !hay_repo.contains(q)
                            && !hay_wg.contains(q)
                            && !hay_note.contains(q)
                        {
                            return false;
                        }
                    }
                    true
                })
                .collect();

            let security_exit = security.then(|| {
                filtered.sort_by_key(|a| {
                    let level = match a.security.level {
                        SecurityLevel::KnownExploited => 0,
                        SecurityLevel::Vulnerable => 1,
                        SecurityLevel::MakerStatedFix => 2,
                        SecurityLevel::AdvisoryNeedsCheck => 3,
                        SecurityLevel::NoInformation => 4,
                    };
                    (level, std::cmp::Reverse(a.security.severity))
                });
                if filtered.iter().any(|a| {
                    matches!(a.security.level, SecurityLevel::KnownExploited | SecurityLevel::Vulnerable)
                }) {
                    EXIT_VULNERABLE
                } else if security_lookup_failed {
                    EXIT_PARTIAL_FAILURE
                } else {
                    EXIT_OK
                }
            });
            if let Some(n) = limit {
                filtered.truncate(n);
            }
            let has_outdated = outdated && filtered.iter().any(|a| a.status == AppStatus::Outdated && !a.is_quietly_pinned());

            if cli.json {
                print_json(&ListOutput {
                    schema_version: SCHEMA_VERSION,
                    checked_at: snapshot.checked_at,
                    total_in_inventory,
                    returned: filtered.len(),
                    summary,
                    unknown_origin: unknown_origin_summary,
                    apps: filtered,
                })?;
            } else {
                if let Some(u) = &unknown_origin_summary {
                    println!(
                        "{}",
                        tr!(
                            lang,
                            "unknown_origin.summary",
                            count = u.shown,
                            unsigned = u.unsigned,
                            unchecked = u.unchecked,
                            signed = u.signed,
                            excluded = u.excluded_total,
                            game = u.excluded_by_reason.game,
                            driver = u.excluded_by_reason.driver,
                            system_component = u.excluded_by_reason.system_component,
                            hidden = u.excluded_by_reason.hidden_by_user
                        )
                    );
                } else {
                    print_text_summary(lang, &summary, snapshot.checked_at.as_deref());
                }
                for app in &filtered {
                    print_app_line(lang, app, security);
                }
                if filtered.is_empty() {
                    println!("{}", tr!(lang, "list.empty"));
                }
                if hide_received && received_files > 0 {
                    println!("{}", tr!(lang, "list.received_hidden", count = received_files));
                }
            }
            Ok(match security_exit {
                Some(code) if code != EXIT_OK => code,
                _ if has_outdated => EXIT_UPDATES_AVAILABLE,
                _ => EXIT_OK,
            })
        }

        Commands::Show { id } => {
            let mut snapshot = inv_store.load()?.ok_or_else(|| {
                PatchCrabError::InvalidInput(msg!(CliInventoryRequired))
            })?;
            hydrate_snapshot_for_view(&paths, &config, &mut snapshot);
            let app = snapshot
                .apps
                .into_iter()
                .find(|a| a.id == id)
                .ok_or_else(|| PatchCrabError::NotFound(Message::external(id)))?;
            if cli.json {
                print_json(&ShowOutput {
                    schema_version: SCHEMA_VERSION,
                    app,
                })?;
            } else {
                print_app_detail(lang, &app);
            }
            Ok(EXIT_OK)
        }

        Commands::Suggest {
            id: Some(id),
            winget: true,
            ..
        } => {
            eprintln!("{}", tr!(lang, "suggest.winget_started"));
            let (app, report) = find_winget_candidates(&paths, &id).await?;
            if cli.json {
                print_json(&WingetCandidateOutput {
                    schema_version: SCHEMA_VERSION,
                    id: app.id,
                    name: app.name,
                    report,
                })?;
                return Ok(EXIT_OK);
            }
            println!(
                "{}",
                tr!(
                    lang,
                    "suggest.winget_heading",
                    name = &app.name,
                    version = app.installed_version_display.as_deref().unwrap_or("-")
                )
            );
            if report.candidates.is_empty() {
                println!("  {}", tr!(lang, "suggest.none"));
            }
            for c in &report.candidates {
                println!(
                    "  {} | {} | {} | {}",
                    c.package_id,
                    c.name,
                    c.catalog_version.as_deref().unwrap_or("-"),
                    label(lang, "winget_match", &c.match_result)
                );
                if let Some(version) = &c.available_version {
                    println!("    {}", tr!(lang, "winget_link.available", version = version));
                }
                if c.other_edition && c.match_result == WingetMatch::Matched {
                    println!("    {}", tr!(lang, "winget_link.other_edition"));
                }
                if c.catalog_older && c.match_result == WingetMatch::Matched {
                    println!("    {}", tr!(lang, "winget_link.catalog_older"));
                }
            }
            if report.unchecked > 0 {
                println!("  {}", tr!(lang, "winget_link.unchecked", count = report.unchecked));
            }
            if report.candidates.iter().any(|c| c.match_result == WingetMatch::Matched) {
                let command = format!("pcrab link {} --winget <ID>", app.id);
                println!("{}", tr!(lang, "suggest.winget_hint", command = command));
            }
            Ok(EXIT_OK)
        }

        Commands::Suggest {
            id,
            all,
            winget: _,
            limit,
            force,
            no_wait,
        } => {
            if all {
                let privacy_notice = msg!(CliSuggestPrivacy);
                eprintln!("{}", tr!(lang, "note_prefix", message = message(lang, &privacy_notice)));
                let cancel = Arc::new(AtomicBool::new(false));
                let cancel_sig = Arc::clone(&cancel);
                let sig_task = tokio::spawn(async move {
                    if tokio::signal::ctrl_c().await.is_ok() {
                        cancel_sig.store(true, Ordering::Relaxed);
                        eprintln!("{}", tr!(lang, "suggest.stopping"));
                    }
                });
                let progress = |p: patchcrab_core::BatchSuggestProgress| {
                    eprintln!("{}", message(lang, &p.message_i18n));
                };
                let opts = BatchSuggestOptions {
                    limit,
                    force,
                    max_rate_limit_wait_secs: if no_wait { 0 } else { 65 },
                };
                let (_, _, report) =
                    suggest_all_repos(&paths, opts, cancel, Some(&progress)).await?;
                sig_task.abort();

                let exit_code = if report.rate_limited {
                    EXIT_PARTIAL_FAILURE
                } else {
                    EXIT_OK
                };
                if cli.json {
                    print_json(&BatchSuggestOutput {
                        schema_version: SCHEMA_VERSION,
                        privacy_notice: privacy_notice.to_string(),
                        privacy_notice_i18n: privacy_notice,
                        eligible: report.eligible,
                        checked_now: report.checked_now,
                        skipped_cached: report.skipped_cached,
                        remaining: report.remaining,
                        strong_apps_found: report.strong_apps_found,
                        cancelled: report.cancelled,
                        rate_limited: report.rate_limited,
                        rate_limit_reset_at: report.rate_limit_reset_at,
                        errors: report.errors,
                        items: report.items,
                    })?;
                } else {
                    println!(
                        "{}",
                        tr!(
                            lang,
                            "suggest.done",
                            eligible = report.eligible,
                            checked = report.checked_now,
                            cached = report.skipped_cached,
                            remaining = report.remaining,
                            strong = report.strong_apps_found
                        )
                    );
                    if report.cancelled {
                        println!("{}", tr!(lang, "suggest.cancelled"));
                    }
                    if report.rate_limited {
                        println!("{}", tr!(lang, "suggest.rate_limited"));
                    }
                    for item in &report.items {
                        if let Some(best) = item.strong_candidates.first() {
                            println!(
                                "  {} ({}) -> {} (★{}, {})",
                                item.name,
                                item.id,
                                best.full_name,
                                best.stars,
                                message_or(lang, best.match_reason_i18n.as_ref(), &best.match_reason)
                            );
                        }
                    }
                }
                return Ok(exit_code);
            }

            let target_id = id.expect("clap requires id when --all is absent");
            eprintln!("{}", tr!(lang, "suggest.started"));
            let (app, candidates) = suggest_repos(&paths, &target_id).await?;
            if cli.json {
                print_json(&SuggestOutput {
                    schema_version: SCHEMA_VERSION,
                    id: app.id,
                    name: app.name,
                    candidates,
                })?;
            } else {
                println!("{}", tr!(lang, "suggest.heading", name = &app.name, id = &app.id));
                if candidates.is_empty() {
                    println!("  {}", tr!(lang, "suggest.none"));
                }
                for c in candidates {
                    println!(
                        "  {} (★{}, {:.0}%) — {}",
                        c.full_name,
                        c.stars,
                        c.confidence * 100.0,
                        message_or(lang, c.match_reason_i18n.as_ref(), &c.match_reason)
                    );
                }
            }
            Ok(EXIT_OK)
        }

        Commands::Link {
            id,
            winget: Some(package_id),
            dry_run,
            ..
        } => {
            let (app, before, after) = set_winget_id(&paths, &id, Some(&package_id), dry_run).await?;
            let was_unlinked = config.unlinked_winget.contains(&app.canonical_key);
            output_mutation(
                lang,
                cli.json,
                "link_winget",
                dry_run,
                Some(app.id),
                serde_json::json!({ "winget_id": before, "winget_unlinked": was_unlinked }),
                serde_json::json!({ "winget_id": after, "winget_unlinked": false }),
            )?;
            Ok(EXIT_OK)
        }

        Commands::Link {
            id,
            repo: None,
            package,
            dry_run,
            ..
        } => {
            let (app, before, after) = set_link_package(&paths, &id, package.as_deref(), dry_run)?;
            output_mutation(
                lang,
                cli.json,
                "link_package",
                dry_run,
                Some(app.id),
                serde_json::json!({ "package": before }),
                serde_json::json!({ "package": after }),
            )?;
            Ok(EXIT_OK)
        }

        Commands::Link {
            id,
            repo: Some(repo),
            package,
            dry_run,
            winget: None,
        } => {
            if let Some(name) = package.as_deref().filter(|p| !version::is_package_name(p)) {
                return Err(PatchCrabError::InvalidInput(msg!(TagPackageInvalid, package = name)));
            }
            let Some((owner, name)) = split_full_name(&repo) else {
                return Err(PatchCrabError::InvalidInput(msg!(RepoFormatInvalid, repo = repo)));
            };
            let normalized = format!("{owner}/{name}");
            let app = find_app_in_inventory(&inv_store, &id)?;
            let mut before = serde_json::json!({
                "github": app.github.as_ref().map(|g| &g.full_name),
                "unlinked": config.unlinked.contains(&app.canonical_key),
            });
            let mut after = serde_json::json!({
                "github": normalized,
                "unlinked": false,
            });
            if package.is_some() {
                before["package"] = serde_json::json!(config.link_packages.get(&app.canonical_key));
                after["package"] = serde_json::json!(package);
            }
            if !dry_run {
                let mut config = edit_config(&paths, false)?;
                config.link_repo(&app.canonical_key, normalized, package);
                save_links_and_refresh(&paths, config, std::slice::from_ref(&app.canonical_key))?;
            }
            output_mutation(lang, cli.json, "link", dry_run, Some(app.id), before, after)?;
            Ok(EXIT_OK)
        }

        Commands::Unlink {
            id,
            winget: true,
            dry_run,
            ..
        } => {
            let (app, before, after) = set_winget_id(&paths, &id, None, dry_run).await?;
            let was_unlinked = config.unlinked_winget.contains(&app.canonical_key);
            output_mutation(
                lang,
                cli.json,
                "unlink_winget",
                dry_run,
                Some(app.id),
                serde_json::json!({ "winget_id": before, "winget_unlinked": was_unlinked }),
                serde_json::json!({ "winget_id": after, "winget_unlinked": true }),
            )?;
            Ok(EXIT_OK)
        }

        Commands::Unlink {
            id,
            package: true,
            dry_run,
            ..
        } => {
            let (app, before, after) = set_link_package(&paths, &id, None, dry_run)?;
            output_mutation(
                lang,
                cli.json,
                "unlink_package",
                dry_run,
                Some(app.id),
                serde_json::json!({ "package": before }),
                serde_json::json!({ "package": after }),
            )?;
            Ok(EXIT_OK)
        }

        Commands::Unlink { id, dry_run, .. } => {
            let app = find_app_in_inventory(&inv_store, &id)?;
            let before = serde_json::json!({
                "github": app.github.as_ref().map(|g| &g.full_name),
                "unlinked": config.unlinked.contains(&app.canonical_key),
            });
            let after = serde_json::json!({
                "github": serde_json::Value::Null,
                "unlinked": true,
            });
            if !dry_run {
                let mut config = edit_config(&paths, false)?;
                config.unlink_repo(&app.canonical_key);
                save_config_and_refresh(&paths, config)?;
            }
            output_mutation(lang, cli.json, "unlink", dry_run, Some(app.id), before, after)?;
            Ok(EXIT_OK)
        }

        Commands::Ignore { id, undo, dry_run } => {
            let app = find_app_in_inventory(&inv_store, &id)?;
            let before = serde_json::json!({ "ignored": app.ignored });
            let after = serde_json::json!({ "ignored": !undo });
            if !dry_run {
                let mut config = edit_config(&paths, false)?;
                if undo {
                    config.ignored.remove(&app.canonical_key);
                } else {
                    config.ignored.insert(app.canonical_key.clone());
                }
                save_config_and_refresh(&paths, config)?;
            }
            output_mutation(
                lang,
                cli.json,
                if undo { "unignore" } else { "ignore" },
                dry_run,
                Some(app.id),
                before,
                after,
            )?;
            Ok(EXIT_OK)
        }

        Commands::Skip {
            id,
            version: ver_arg,
            clear,
            dry_run,
        } => {
            let app = find_app_in_inventory(&inv_store, &id)?;
            let before = serde_json::json!({ "skipped_version": app.skipped_version });
            let after = if clear {
                if !dry_run {
                    let mut config = edit_config(&paths, false)?;
                    config.skipped_versions.remove(&app.canonical_key);
                    save_config_and_refresh(&paths, config)?;
                }
                serde_json::json!({ "skipped_version": serde_json::Value::Null })
            } else {
                let raw_ver = ver_arg
                    .or_else(|| app.latest_version_raw.clone())
                    .or_else(|| app.latest_version_display.clone())
                    .ok_or_else(|| {
                        PatchCrabError::InvalidInput(msg!(CliSkipVersionRequired))
                    })?;
                let disp = version::display_version(&raw_ver);
                if !dry_run {
                    let mut config = edit_config(&paths, false)?;
                    config
                        .skipped_versions
                        .insert(app.canonical_key.clone(), disp.clone());
                    save_config_and_refresh(&paths, config)?;
                }
                serde_json::json!({ "skipped_version": disp })
            };
            output_mutation(
                lang,
                cli.json,
                if clear { "skip_clear" } else { "skip" },
                dry_run,
                Some(app.id),
                before,
                after,
            )?;
            Ok(EXIT_OK)
        }

        Commands::Pin { id, reason, undo, dry_run } => {
            let (app, before, after) = if undo {
                let (app, before) = patchcrab_core::unpin_app(&paths, &id, dry_run)?;
                (app, before, None)
            } else {
                let (app, before, pin) = patchcrab_core::pin_app(&paths, &id, reason.as_deref(), dry_run)?;
                (app, before, Some(pin))
            };
            output_mutation(
                lang,
                cli.json,
                if undo { "unpin" } else { "pin" },
                dry_run,
                Some(app.id),
                serde_json::json!({ "pin": before }),
                serde_json::json!({ "pin": after }),
            )?;
            Ok(EXIT_OK)
        }

        Commands::Releases(args) => releases::run(&paths, lang, cli.json, args).await,
        Commands::Discover(args) => discover::run(&paths, lang, cli.json, args).await,

        Commands::Dirs { action } => match action.unwrap_or(DirsAction::List) {
            DirsAction::List => {
                if cli.json {
                    print_json(&DirsOutput {
                        schema_version: SCHEMA_VERSION,
                        portable_dirs: config.portable_dirs,
                    })?;
                } else if config.portable_dirs.is_empty() {
                    println!("{}", tr!(lang, "dirs.empty"));
                } else {
                    for d in config.portable_dirs {
                        println!("{d}");
                    }
                }
                Ok(EXIT_OK)
            }
            DirsAction::Add { path, dry_run } => {
                let cleaned = path.trim().trim_matches('"').to_string();
                let mut config = edit_config(&paths, dry_run)?;
                let before = serde_json::json!({ "portable_dirs": config.portable_dirs.clone() });
                let mut next = config.portable_dirs.clone();
                if !next.iter().any(|p| p.eq_ignore_ascii_case(&cleaned)) {
                    next.push(cleaned);
                }
                let after = serde_json::json!({ "portable_dirs": next.clone() });
                if !dry_run {
                    config.portable_dirs = next;
                    save_config_and_refresh(&paths, config)?;
                }
                output_mutation(lang, cli.json, "dirs_add", dry_run, None, before, after)?;
                Ok(EXIT_OK)
            }
            DirsAction::Remove { path, dry_run } => {
                let cleaned = path.trim().trim_matches('"').to_string();
                let mut config = edit_config(&paths, dry_run)?;
                let before = serde_json::json!({ "portable_dirs": config.portable_dirs.clone() });
                let next: Vec<String> = config
                    .portable_dirs
                    .iter()
                    .filter(|p| !p.eq_ignore_ascii_case(&cleaned))
                    .cloned()
                    .collect();
                let after = serde_json::json!({ "portable_dirs": next.clone() });
                if !dry_run {
                    config.portable_dirs = next;
                    save_config_and_refresh(&paths, config)?;
                }
                output_mutation(lang, cli.json, "dirs_remove", dry_run, None, before, after)?;
                Ok(EXIT_OK)
            }
        },

        Commands::Note {
            id,
            text,
            clear,
            dry_run,
        } => {
            let target_note = if clear { None } else { text.as_deref() };
            let (app, before, after) = set_app_note(&paths, &id, target_note, dry_run)?;
            output_mutation(
                lang,
                cli.json,
                if clear { "note_clear" } else { "note_set" },
                dry_run,
                Some(app.id),
                serde_json::json!({ "note": before }),
                serde_json::json!({ "note": after }),
            )?;
            Ok(EXIT_OK)
        }

        Commands::OriginHide { id, undo, dry_run } => {
            let (app, before, after) = set_origin_hidden(&paths, &id, !undo, dry_run)?;
            output_mutation(
                lang,
                cli.json,
                if undo { "origin_show" } else { "origin_hide" },
                dry_run,
                Some(app.id),
                serde_json::json!({ "origin_hidden": before }),
                serde_json::json!({ "origin_hidden": after }),
            )?;
            Ok(EXIT_OK)
        }

        Commands::ReceivedShow { id, undo, dry_run } => {
            let (app, before, after) = set_received_shown(&paths, &id, !undo, dry_run)?;
            output_mutation(
                lang,
                cli.json,
                if undo { "received_group" } else { "received_show" },
                dry_run,
                Some(app.id),
                serde_json::json!({ "received_shown": before }),
                serde_json::json!({ "received_shown": after }),
            )?;
            Ok(EXIT_OK)
        }

        Commands::Uninstall { id, plan: Some(plan_id), yes: true, close_running, force_close } => {
            let (lock, interrupted) = RunLock::acquire(&paths).await?;
            tell_interrupted(lang, interrupted);
            // Ctrl+C는 제거 프로그램을 끝내지 않고 기다리기만 멈춘다.
            let stop = Arc::new(AtomicBool::new(false));
            let stop_sig = Arc::clone(&stop);
            let sig_task = tokio::spawn(async move {
                if tokio::signal::ctrl_c().await.is_ok() {
                    stop_sig.store(true, Ordering::Relaxed);
                }
            });
            if close_running {
                let name = find_app_in_inventory(&inv_store, &id)?.name;
                eprintln!("{}", tr!(lang, "uninstall.closing", name = name));
                let last = std::cell::Cell::new(None);
                let outcome = close_app_or_force(&paths, &id, force_close, &|| stop.load(Ordering::Relaxed), &|p| {
                    if last.replace(Some(p.phase)) != Some(p.phase) {
                        eprintln!("{}", label(lang, "close_phase", &p.phase));
                    }
                })?;
                if let Some(reason) = outcome.close_block {
                    eprintln!("{}", label(lang, "close_block", &reason));
                }
            }
            eprintln!("{}", tr!(lang, "uninstall.in_progress_cli"));
            let result = execute_uninstall(&lock, &paths, &id, &plan_id, stop).await?;
            sig_task.abort();
            if cli.json {
                print_json(&result)?;
            } else {
                text::print_uninstall_result(lang, &result);
            }
            Ok(match result.outcome {
                HistoryOutcome::Uninstalled => EXIT_OK,
                HistoryOutcome::UserCancelled => EXIT_CONFIRM_REQUIRED,
                HistoryOutcome::RebootRequired => EXIT_REBOOT_REQUIRED,
                _ => EXIT_PARTIAL_FAILURE,
            })
        }

        Commands::Uninstall { id, .. } => {
            let plan = prepare_uninstall(&paths, &id)?;
            let blocked = plan.block_code.is_some();
            if cli.json {
                print_json(&plan)?;
            } else {
                text::print_uninstall_plan(lang, &plan);
            }
            Ok(if blocked { EXIT_CONFIRM_REQUIRED } else { EXIT_OK })
        }

        Commands::Register {
            path,
            name,
            repo,
            dry_run,
        } => {
            let linked_repo = match repo.as_deref() {
                Some(r) => {
                    let Some((owner, rname)) = split_full_name(r) else {
                        return Err(PatchCrabError::InvalidInput(msg!(RepoFormatInvalid, repo = r)));
                    };
                    Some(format!("{owner}/{rname}"))
                }
                None => None,
            };
            let (outcome, app) =
                register_manual_app(&paths, Path::new(&path), name.as_deref(), dry_run)?;
            if !dry_run
                && let Some(ref repo_full) = linked_repo
            {
                let mut cfg = edit_config(&paths, false)?;
                cfg.link_repo(&app.canonical_key, repo_full.clone(), None);
                save_links_and_refresh(&paths, cfg, std::slice::from_ref(&app.canonical_key))?;
            }
            if cli.json {
                print_json(&RegisterOutput {
                    schema_version: SCHEMA_VERSION,
                    dry_run,
                    outcome,
                    app,
                    linked_repo,
                })?;
            } else {
                println!(
                    "{}{}: {} ({})",
                    label(lang, "register", &outcome),
                    preview_tag(lang, dry_run),
                    app.name,
                    app.id
                );
                if let Some(r) = linked_repo {
                    println!("  {}", tr!(lang, "register.linked_repo", repo = r));
                }
            }
            Ok(EXIT_OK)
        }

        Commands::Unregister { id, dry_run } => {
            let target = unregister_manual_app(&paths, &id, dry_run)?;
            output_mutation(
                lang,
                cli.json,
                "unregister",
                dry_run,
                Some(target.id),
                serde_json::json!({ "manual_registered": true }),
                serde_json::json!({ "manual_registered": false, "files_deleted": false }),
            )?;
            Ok(EXIT_OK)
        }

        Commands::Update {
            ids,
            plan,
            yes,
            to,
            pin,
            allow_downgrade,
            asset,
            allow_unverified,
            allow_owner_change,
            allow_protected,
            allow_recent,
            allow_version_mismatch,
            allow_scope_change,
            allow_uninstall_previous,
            allow_driver_update,
            overwrite_modified,
            allow_locale_change,
            stop_services,
            allow_system_changes,
            close_running,
            force_close,
            progress_json,
        } => {
            let mut overrides = HashMap::new();
            for spec in asset {
                if let Some((k, v)) = spec.split_once('=') {
                    overrides.insert(k.trim().to_string(), v.trim().to_string());
                } else if ids.len() == 1 {
                    overrides.insert(ids[0].clone(), spec.trim().to_string());
                } else {
                    return Err(PatchCrabError::InvalidInput(msg!(CliAssetFormat, spec = spec)));
                }
            }

            if !yes {
                let created = match (to, ids.as_slice()) {
                    (None, _) => prepare_update_plan(&paths, &ids, &overrides).await?,
                    (Some(tag), [id]) => prepare_version_plan(&paths, id, &VersionRequest { tag, pin }, &overrides).await?,
                    (Some(_), _) => return Err(PatchCrabError::InvalidInput(msg!(OneAppPerVersion))),
                };
                if cli.json {
                    print_json(&created)?;
                } else {
                    println!("{}", tr!(lang, "update.plan_created", plan_id = &created.plan_id));
                    if created.running_as_admin {
                        println!("{}", tr!(lang, "update.admin_notice"));
                    }
                    if created.other_account {
                        println!("{}", tr!(lang, "update.other_account_notice"));
                    }
                    if created.fullscreen_active {
                        println!("{}", tr!(lang, "update.fullscreen_notice"));
                    }
                    // 막힌 항목은 실행하지 않으므로 화면과 같이 먼저 실행하는 수에 넣지 않는다.
                    let attention = created.items.iter().filter(|i| i.needs_attention && i.blocked_reason.is_none()).count();
                    if attention > 0 {
                        println!("{}", tr!(lang, "update.attention_first", count = attention));
                    }
                    let mb = |bytes: u64| bytes.div_ceil(1024 * 1024) as usize;
                    if created.download.known_bytes > 0 {
                        println!("{}", tr!(lang, "update.download_known", mb = mb(created.download.known_bytes)));
                    }
                    if created.download.unknown_items > 0 {
                        println!("{}", tr!(lang, "update.download_unknown", count = created.download.unknown_items));
                    }
                    for short in &created.download.shortages {
                        println!(
                            "{}",
                            tr!(
                                lang,
                                "update.disk_short_cli",
                                drive = &short.drive,
                                name = &short.app_name,
                                needed_mb = mb(short.needed_bytes),
                                free_mb = short.free_bytes as usize / (1024 * 1024)
                            )
                        );
                    }
                    if !created.also_changed.is_empty() {
                        println!("{}", tr!(lang, "update.also_changed", count = created.also_changed.len()));
                        for package in &created.also_changed {
                            let old = package.from.as_deref().unwrap_or("-");
                            match &package.to {
                                Some(new) => println!("  {} {old} -> {new}", package.name),
                                None => println!("  {} {old} -> {}", package.name, tr!(lang, "update.package_removed")),
                            }
                        }
                    }
                    for it in &created.items {
                        let asset_text = it
                            .selected_asset
                            .as_ref()
                            .map(|a| format!("{} ({} bytes)", a.name, a.size))
                            .unwrap_or_else(|| it.winget_id.clone().unwrap_or_else(|| "-".into()));
                        println!(
                            "  {} ({}) | {} | {} -> {} | {} | {} | {}",
                            it.app_name,
                            it.app_id,
                            label(lang, "method", &it.method),
                            it.from_version.as_deref().unwrap_or("-"),
                            it.to_version.as_deref().unwrap_or("-"),
                            asset_text,
                            tr!(lang, "update.plan_verification", kind = text::verification(lang, it)),
                            if it.can_rollback {
                                tr!(lang, "update.plan_rollback_yes")
                            } else {
                                tr!(lang, "update.plan_rollback_no")
                            }
                        );
                        if let Some(command) = &it.command {
                            println!("    {}", tr!(lang, "update.tool_command", command = command));
                            let path = it.install_location.as_deref().unwrap_or("-");
                            println!("    {}", tr!(lang, "package.location", path = path));
                        }
                        if let Some(reason) = &it.blocked_reason {
                            let reason = message_or(lang, it.blocked_reason_i18n.as_ref(), reason);
                            println!("    {}", tr!(lang, "update.blocked", reason = reason));
                            if it.block_code == Some(BlockCode::OwnApp) {
                                println!("    {}", tr!(lang, "self_update.hint", command = "pcrab self-update"));
                            }
                        } else if it.needs_asset_selection {
                            println!("    {}", tr!(lang, "update.blocked", reason = tr!(lang, "core.result_asset_ambiguous")));
                            it.asset_candidates.iter().for_each(|a| println!("      {}", a.name));
                            println!("    {}", tr!(lang, "core.next_select_asset"));
                        }
                        if let Some(switch) = &it.switch {
                            for caution in &switch.cautions {
                                println!("    {}", tr!(lang, "warning_prefix", message = message(lang, &caution.message_i18n)));
                            }
                            if switch.downgrade && it.blocked_reason.is_none() {
                                println!("    {}", tr!(lang, "core.next_allow_downgrade"));
                            }
                        }
                        if let Some(w) = &it.repo_warning {
                            println!("    {}", tr!(lang, "warning_prefix", message = message_or(lang, it.repo_warning_i18n.as_ref(), w)));
                        }
                        if let Some(w) = &it.asset_version_warning {
                            let w = message_or(lang, it.asset_version_warning_i18n.as_ref(), w);
                            println!("    {}", tr!(lang, "update.version_warning", warning = w));
                        }
                        if let Some(w) = &it.installer_format_warning {
                            let w = message_or(lang, it.installer_format_warning_i18n.as_ref(), w);
                            println!("    {}", tr!(lang, "update.format_warning", warning = w));
                        }
                        println!(
                            "    {}",
                            tr!(lang, "update.install_scope", scope = label(lang, "install_scope", &it.install_scope))
                        );
                        if it.both_scopes && it.blocked_reason.is_none() {
                            let scope = label(lang, "install_scope", &it.install_scope);
                            println!("    {}", tr!(lang, "update.both_scopes", scope = scope));
                        }
                        if let Some(w) = &it.scope_warning {
                            let w = message_or(lang, it.scope_warning_i18n.as_ref(), w);
                            println!("    {}", tr!(lang, "warning_prefix", message = w));
                        }
                        if let Some(behavior) = it.upgrade_behavior {
                            let text = label(lang, "upgrade_behavior", &behavior);
                            println!("    {}", tr!(lang, "update.behavior", behavior = text));
                            if behavior.removes_first() {
                                println!("    {}", tr!(lang, "update.removes_previous"));
                            }
                        }
                        if it.driver {
                            println!("    {}", tr!(lang, "update.driver_warning"));
                        }
                        if let Some(modified) = &it.modified_portable {
                            println!("    {}", tr!(lang, "update.modified_portable", file = &modified.file));
                            if let Some(version) = &modified.version {
                                println!("    {}", tr!(lang, "update.modified_portable_version", version = version));
                            }
                        }
                        if let Some(change) = &it.locale_change {
                            println!("    {}", tr!(lang, "update.locale_change", installed = &change.installed, new = &change.new));
                        }
                        if !it.services.is_empty() {
                            let names = it.services.iter().map(|s| s.display_name.as_str()).collect::<Vec<_>>().join(", ");
                            println!("    {}", tr!(lang, "update.services", services = names));
                        }
                        if !it.running_processes.is_empty() {
                            let processes = it.running_processes.join(", ");
                            println!(
                                "    {}",
                                match &it.close_block {
                                    Some(block) => {
                                        let reason = label(lang, "close_block", block);
                                        tr!(lang, "update.running_blocked", processes = processes, reason = reason)
                                    }
                                    None => tr!(lang, "update.running", processes = processes),
                                }
                            );
                            text::print_used_by(lang, &it.running);
                            text::print_restarters(lang, &it.running);
                        } else if it.running_unknown {
                            println!("    {}", tr!(lang, "update.running_unknown"));
                        }
                    }
                    if let Some(command) = &created.admin_command {
                        println!("{}", tr!(lang, "update.admin_command", command = command));
                    }
                    if created.items.iter().any(|it| it.block_code != Some(BlockCode::OwnApp)) {
                        let command =
                            format!("pcrab update {} --plan {} --yes", ids.join(" "), created.plan_id);
                        println!("{}", tr!(lang, "update.run_hint", command = command));
                    }
                }
                return Ok(EXIT_OK);
            }

            let plan_id = plan.expect("clap requires --plan with --yes");
            let loaded_plan = PlanStore::new(paths.plans_dir()).load(&plan_id)?;
            let req_set: HashSet<&str> = ids.iter().map(String::as_str).collect();
            let plan_set: HashSet<&str> = loaded_plan.items.iter().map(|i| i.app_id.as_str()).collect();
            if req_set != plan_set {
                return confirm_required(lang, cli.json, msg!(CliPlanMismatch, plan_id = plan_id));
            }

            let control = RunControl::default();
            let sig_task = stop_on_ctrl_c(lang, control.clone());
            let progress = progress_printer(lang, progress_json);
            let (lock, interrupted) = RunLock::acquire(&paths).await?;
            tell_interrupted(lang, interrupted);
            let run = execute_update_plan(
                &lock,
                &paths,
                &plan_id,
                &UpdateExecuteOptions {
                    allow_unverified,
                    allow_owner_change,
                    allow_protected,
                    allow_recent,
                    allow_phased: allow_recent,
                    allow_version_mismatch,
                    allow_downgrade,
                    allow_scope_change,
                    allow_uninstall_previous,
                    allow_driver_update,
                    allow_overwrite_modified: overwrite_modified,
                    allow_locale_change,
                    allow_stop_services: stop_services,
                    allow_system_changes,
                    close_running,
                    force_close,
                },
                control,
                Some(&progress),
            )
            .await?;
            sig_task.abort();

            if cli.json {
                print_json(&run)?;
            } else {
                println!("{}", text::run_summary(lang, &run));
                if run.removed > 0 {
                    println!("{}", tr!(lang, "update.removed_notice", count = run.removed));
                }
                for r in &run.results {
                    println!(
                        "  {} ({}): {} — {}",
                        r.app_name,
                        r.app_id,
                        text::result_label(lang, r),
                        message_or(lang, r.reason_i18n.as_ref(), &r.reason)
                    );
                    if let Some(state) = &r.install_state {
                        let state = label(lang, "install_state", state);
                        println!("    {}", tr!(lang, "update.install_state", state = state));
                    }
                    if let Some(change) = &r.scope_change {
                        println!("    {}", tr!(lang, "warning_prefix", message = message(lang, &change.message_i18n)));
                    }
                    for service in &r.services {
                        if let Some(warning) = &service.warning {
                            let warning = message_or(lang, service.warning_i18n.as_ref(), warning);
                            println!("    {}", tr!(lang, "warning_prefix", message = warning));
                        }
                    }
                    if let Some(failure) = &r.failure {
                        install::print_failure(lang, "    ", failure, &r.reason);
                    }
                    if let Some(next) = &r.next_action {
                        let next = message_or(lang, r.next_action_i18n.as_ref(), next);
                        println!("    {}", tr!(lang, "update.next_action", action = next));
                    }
                    if let Some(command) = &r.reopen_command {
                        println!("    {}", tr!(lang, "update.reopen", command = command));
                    }
                    if let Some(command) = &r.reinstall_command {
                        println!("    {}", tr!(lang, "update.reinstall", command = command));
                    }
                    if !r.leftover_files.is_empty() {
                        println!("    {}", tr!(lang, "update.leftover_files", count = r.leftover_files.len(), files = r.leftover_files.join(", ")));
                    }
                    for p in &r.preserved_config_files {
                        println!(
                            "    {}",
                            tr!(
                                lang,
                                "update.config_kept",
                                path = &p.relative_path,
                                new_path = &p.new_default_path
                            )
                        );
                    }
                }
                if !run.not_run.is_empty() {
                    println!("{}", tr!(lang, "update.not_run", count = run.not_run.len()));
                    for item in &run.not_run {
                        println!("  {} ({}): {}", item.app_name, item.app_id, label(lang, "not_run", &item.reason));
                    }
                }
                if let Some(command) = &run.admin_command {
                    println!("{}", tr!(lang, "update.admin_command", command = command));
                }
                // 삭제된 프로그램은 업데이트가 아니라 다시 설치해야 하므로 뺀다.
                // 권한이 없어 시작하지 않은 항목과 이 프로그램 자신은 같은 명령을 다시 실행해도 막히므로 화면과 같이 뺀다.
                let failed: Vec<&str> = run
                    .results
                    .iter()
                    .filter(|r| r.outcome == HistoryOutcome::Failed && r.install_state != Some(InstallState::Removed))
                    .filter(|r| !r.not_started_for_admin() && r.block_code != Some(BlockCode::OwnApp))
                    // 백신이 막은 파일은 그대로 다시 받아도 또 막힌다.
                    .filter(|r| r.retry_recommended)
                    .filter(|r| run.admin_command.is_none() || r.block_code != Some(BlockCode::AdminRequired))
                    .map(|r| r.app_id.as_str())
                    .collect();
                if !failed.is_empty() {
                    let command = format!("pcrab update {}", failed.join(" "));
                    println!("{}", tr!(lang, "update.retry_failed", command = command));
                }
                if let Some(e) = &run.refresh_error {
                    let e = message_or(lang, run.refresh_error_i18n.as_ref(), e);
                    println!("{}", tr!(lang, "warning_prefix", message = e));
                }
                for (i, w) in run.history_warnings.iter().enumerate() {
                    let w = message_or(lang, run.history_warnings_i18n.get(i), w);
                    println!("{}", tr!(lang, "warning_prefix", message = w));
                }
            }

            let only_confirm_blocks = run.failed > 0
                && run.needs_verification == 0
                && run
                    .results
                    .iter()
                    .filter(|r| r.outcome == HistoryOutcome::Failed)
                    .all(|r| {
                        r.block_code
                            .is_some_and(BlockCode::requires_user_confirmation)
                    });
            let exit_code = if only_confirm_blocks {
                EXIT_CONFIRM_REQUIRED
            } else if run.failed > 0 || run.needs_verification > 0 {
                EXIT_PARTIAL_FAILURE
            } else if run.user_cancelled > 0 || !run.not_run.is_empty() {
                EXIT_CONFIRM_REQUIRED
            } else if run.reboot_required > 0 {
                EXIT_REBOOT_REQUIRED
            } else {
                EXIT_OK
            };
            Ok(exit_code)
        }

        Commands::Inspect(args) => install::run_inspect(&paths, lang, cli.json, args).await,
        Commands::Install(args) => install::run_install(&paths, lang, cli.json, args).await,
        Commands::AgentGuide => {
            print!("{}", include_str!("../../../skills/patchcrab/SKILL.md"));
            Ok(EXIT_OK)
        }
        Commands::Background { action } => background::run(&paths, lang, cli.json, action).await,
        Commands::SelfUpdate(args) => self_update::run(&paths, lang, cli.json, args).await,
        Commands::SetupLog(args) => install::run_setup_log(&paths, lang, cli.json, args),

        #[cfg(windows)]
        Commands::InstallerPath { action, folder } => Ok(user_path::run(action, folder)),

        Commands::Diagnose { id, out, all_apps } => {
            let language = serde_json::to_value(lang)?;
            let options = bundle::Options {
                app_id: id.as_deref(),
                all_apps,
                language: language.as_str().unwrap_or_default(),
            };
            let made = bundle::build(&paths, &options).await?;
            let saved = match &out {
                Some(path) => {
                    made.write(path)?;
                    Some(std::path::absolute(path).unwrap_or_else(|_| path.clone()).display().to_string())
                }
                None => None,
            };
            if cli.json {
                print_json(&DiagnoseOutput { schema_version: SCHEMA_VERSION, path: saved, bundle: made })?;
                return Ok(EXIT_OK);
            }
            if made.apps.is_empty() {
                println!("{}", tr!(lang, "diagnose.no_apps"));
            } else {
                println!("{}", tr!(lang, "diagnose.apps", names = made.apps.join(", ")));
            }
            for file in &made.files {
                println!("  {}", tr!(lang, "diagnose.file", name = &file.name, size = file.bytes));
            }
            println!("{}", tr!(lang, "diagnose.redacted", count = made.redactions));
            match saved {
                Some(path) => {
                    println!("{}", tr!(lang, "diagnose.saved", path = path));
                    println!("{}", tr!(lang, "diagnose.not_sent"));
                }
                None => println!("{}", tr!(lang, "diagnose.not_saved")),
            }
            Ok(EXIT_OK)
        }

        Commands::Rollback {
            id,
            backup,
            dry_run,
        } => {
            if dry_run {
                let target_bk = update_backup::choose_for_rollback(&paths.backups_dir(), &id, backup.as_deref())?;
                if cli.json {
                    print_json(&RollbackOutput {
                        schema_version: SCHEMA_VERSION,
                        dry_run: true,
                        app_id: id,
                        backup: target_bk,
                        history_warning: None,
                        history_warning_i18n: None,
                    })?;
                } else {
                    println!(
                        "{}",
                        tr!(
                            lang,
                            "rollback.preview",
                            name = &target_bk.app_name,
                            version = target_bk.from_version.as_deref().unwrap_or("-"),
                            backup_id = &target_bk.backup_id
                        )
                    );
                }
                return Ok(EXIT_OK);
            }

            let (lock, interrupted) = RunLock::acquire(&paths).await?;
            tell_interrupted(lang, interrupted);
            let outcome = rollback_any(&lock, &paths, &id, backup.as_deref(), &SystemRunner::default()).await?;
            if cli.json {
                print_json(&RollbackOutput {
                    schema_version: SCHEMA_VERSION,
                    dry_run: false,
                    app_id: id,
                    backup: outcome.backup,
                    history_warning: outcome.history_warning,
                    history_warning_i18n: outcome.history_warning_i18n,
                })?;
            } else {
                println!(
                    "{}",
                    tr!(
                        lang,
                        "rollback.done",
                        name = &outcome.backup.app_name,
                        backup_id = &outcome.backup.backup_id
                    )
                );
                if let Some(w) = &outcome.history_warning {
                    let w = message_or(lang, outcome.history_warning_i18n.as_ref(), w);
                    println!("{}", tr!(lang, "warning_prefix", message = w));
                }
            }
            Ok(EXIT_OK)
        }

        Commands::Backups { action } => match action.unwrap_or(BackupsAction::List) {
            BackupsAction::List => {
                let list = stored_backups::list_stored(&paths, &config);
                if cli.json {
                    print_json(&list)?;
                    return Ok(EXIT_OK);
                }
                println!("{}", tr!(lang, "backups.title", size = text::size(list.total_bytes)));
                if !list.keep_backups {
                    println!("{}", tr!(lang, "backups.off"));
                }
                if list.keep_backups && list.over_limit {
                    println!("{}", tr!(lang, "backups.over_limit"));
                }
                for b in &list.backups {
                    print_backup(lang, b);
                }
                Ok(EXIT_OK)
            }
            BackupsAction::Remove { ids, yes } => {
                // 잠그면서 남은 백업을 정리하기 전에 읽어야, 그때 지워진 백업을 없는 ID로 보지 않는다.
                let list = stored_backups::list_stored(&paths, &config).backups;
                if let Some(unknown) = ids.iter().find(|id| !list.iter().any(|b| b.backup_id == **id)) {
                    return Err(PatchCrabError::NotFound(msg!(StoredBackupNotFound, backup_id = unknown)));
                }
                let failed = if yes {
                    let (lock, interrupted) = RunLock::acquire(&paths).await?;
                    tell_interrupted(lang, interrupted);
                    stored_backups::remove_stored(&lock, &paths, &ids).failed
                } else {
                    Vec::new()
                };
                // 실행을 시작하면서 먼저 정리된 백업도 지운 것으로 센다.
                let done: Vec<_> = ids.iter().filter(|id| !failed.iter().any(|f| f.backup_id == **id)).cloned().collect();
                let left_without_backup = stored_backups::left_without_backup(&list, &done);
                let backups: Vec<_> = list.into_iter().filter(|b| done.contains(&b.backup_id)).collect();
                let code = match (yes, failed.is_empty()) {
                    (false, _) => EXIT_CONFIRM_REQUIRED,
                    (true, false) => EXIT_PARTIAL_FAILURE,
                    (true, true) => EXIT_OK,
                };
                let freed_bytes = backups.iter().map(|b| b.size_bytes).sum();
                if cli.json {
                    print_json(&RemoveBackupsOutput {
                        schema_version: SCHEMA_VERSION,
                        executed: yes,
                        backups,
                        failed,
                        left_without_backup,
                        freed_bytes,
                    })?;
                    return Ok(code);
                }
                for b in &backups {
                    print_backup(lang, b);
                }
                for f in &failed {
                    print_warning(lang, tr!(lang, "backups.remove_failed", name = &f.app_name, message = message(lang, &f.message_i18n)));
                }
                if yes {
                    println!("{}", tr!(lang, "backups.removed", count = backups.len(), size = text::size(freed_bytes)));
                } else {
                    println!("{}", tr!(lang, "backups.to_remove", count = backups.len(), size = text::size(freed_bytes)));
                    if !left_without_backup.is_empty() {
                        println!("{}", tr!(lang, "backups.last", names = left_without_backup.join(", ")));
                    }
                    println!("{}", tr!(lang, "backups.confirm", command = format!("pcrab backups remove {} --yes", quoted(&ids))));
                }
                Ok(code)
            }
        },

        Commands::Protect { id, undo, dry_run } => {
            let app = find_app_in_inventory(&inv_store, &id)?;
            let before = serde_json::json!({ "protected": app.protected });
            let after = serde_json::json!({ "protected": !undo });
            if !dry_run {
                let mut config = edit_config(&paths, false)?;
                if undo {
                    config.protected.remove(&app.canonical_key);
                } else {
                    config.protected.insert(app.canonical_key.clone());
                }
                save_config_and_refresh(&paths, config)?;
            }
            output_mutation(
                lang,
                cli.json,
                if undo { "unprotect" } else { "protect" },
                dry_run,
                Some(app.id),
                before,
                after,
            )?;
            Ok(EXIT_OK)
        }

        Commands::Risk {
            id,
            tier,
            reset,
            dry_run,
        } => {
            let mut app = find_app_in_inventory(&inv_store, &id)?;
            let prev_override = config.risk_overrides.get(&app.canonical_key).copied();
            core_risk::evaluate_app_risk(&mut app, prev_override);
            let before = serde_json::json!({ "update_risk": app.update_risk.clone() });

            let next_override = if reset {
                None
            } else {
                tier.map(UpdateRiskTier::from)
            };
            let after_risk = core_risk::compute_app_risk(&app, next_override);
            let after = serde_json::json!({ "update_risk": after_risk });

            if !dry_run {
                let mut config = edit_config(&paths, false)?;
                match next_override {
                    Some(t) => {
                        config.risk_overrides.insert(app.canonical_key.clone(), t);
                    }
                    None => {
                        config.risk_overrides.remove(&app.canonical_key);
                    }
                }
                save_config_and_refresh(&paths, config)?;
            }
            output_mutation(
                lang,
                cli.json,
                if reset { "risk_reset" } else { "risk_set" },
                dry_run,
                Some(app.id),
                before,
                after,
            )?;
            Ok(EXIT_OK)
        }

        Commands::History { id, limit } => {
            let mut entries = HistoryStore::new(paths.history_path()).load()?;
            if let Some(target_id) = &id {
                entries.retain(|e| &e.app_id == target_id);
            }
            if let Some(n) = limit {
                entries.truncate(n);
            }
            stored_backups::drop_missing_rollbacks(&paths, &mut entries);
            if cli.json {
                print_json(&HistoryOutput {
                    schema_version: SCHEMA_VERSION,
                    returned: entries.len(),
                    entries,
                })?;
            } else if entries.is_empty() {
                println!("{}", tr!(lang, "history.empty"));
            } else {
                for e in entries {
                    println!(
                        "{} | {} ({}) | {} | {} — {}",
                        e.timestamp,
                        e.app_name,
                        e.app_id,
                        text::history_method(lang, &e.method),
                        if e.not_started_for_admin() { tr!(lang, "outcome.admin_required") } else { label(lang, "outcome", &e.outcome) },
                        message_or(lang, e.message_i18n.as_ref(), &e.message)
                    );
                }
            }
            Ok(EXIT_OK)
        }
    }
}

fn find_app_in_inventory(inv_store: &InventoryStore, id: &str) -> patchcrab_core::Result<AppEntry> {
    let snapshot = inv_store.load()?.ok_or_else(|| {
        PatchCrabError::InvalidInput(msg!(CliInventoryRequired))
    })?;
    snapshot
        .apps
        .into_iter()
        .find(|a| a.id == id)
        .ok_or_else(|| PatchCrabError::NotFound(Message::external(id)))
}

/// 그대로 붙여 넣어 실행할 수 있게, 빈칸이나 기호가 있는 ID를 따옴표로 묶는다. 남은 파일의 ID는 폴더 이름이다.
fn quoted(ids: &[String]) -> String {
    let plain = |id: &str| id.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'));
    let quote = |id: &String| match cfg!(windows) {
        _ if plain(id) => id.clone(),
        true => format!("\"{id}\""),
        false => format!("'{}'", id.replace('\'', r"'\''")),
    };
    ids.iter().map(quote).collect::<Vec<_>>().join(" ")
}

fn print_backup(lang: Lang, b: &StoredBackup) {
    let state = match (b.leftover, b.restorable) {
        (true, _) => format!(" [{}]", tr!(lang, "backups.leftover")),
        (_, false) => format!(" [{}]", label(lang, "outcome", &HistoryOutcome::RolledBack)),
        _ => String::new(),
    };
    let (version, created_at) = (b.version.as_deref().unwrap_or("-"), b.created_at.as_deref().unwrap_or("-"));
    println!("{} | {} | {version} | {created_at} | {}{state}", b.backup_id, b.app_name, text::size(b.size_bytes));
}

fn preview_tag(lang: Lang, dry_run: bool) -> String {
    if dry_run { format!(" {}", tr!(lang, "preview_tag")) } else { String::new() }
}

fn print_warning(lang: Lang, text: String) {
    eprintln!("{}", tr!(lang, "warning_prefix", message = text));
}

fn tell_interrupted(lang: Lang, found: Option<Interruption>) {
    if let Some(found) = found {
        let reason = message(lang, &found.message_i18n);
        eprintln!("{}", tr!(lang, "interrupted.notice", name = &found.app_name, message = reason));
    }
}

/// 지정한 계획이 요청과 달라 실행하지 않음
fn confirm_required(lang: Lang, json: bool, error_i18n: Message) -> patchcrab_core::Result<u8> {
    eprintln!("{}", tr!(lang, "error_prefix", message = message(lang, &error_i18n)));
    if json {
        print_json(&ErrorOutput {
            schema_version: SCHEMA_VERSION,
            error: error_i18n.to_string(),
            error_i18n,
            code: EXIT_CONFIRM_REQUIRED,
        })?;
    }
    Ok(EXIT_CONFIRM_REQUIRED)
}

/// winget과 설치 명령은 별도 콘솔(CREATE_NO_WINDOW)에서 실행되어 Ctrl+C를 받지 않는다.
/// 그래서 한 번은 지금 항목을 마친 뒤 멈추고, 두 번째는 내려받는 중일 때 바로 취소한다.
fn stop_on_ctrl_c(lang: Lang, control: RunControl) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            control.stop_after_current.store(true, Ordering::Relaxed);
            eprintln!("{}", tr!(lang, "update.stopping"));
        }
        if tokio::signal::ctrl_c().await.is_ok() {
            control.cancel.store(true, Ordering::Relaxed);
            eprintln!("{}", tr!(lang, "update.cancelling"));
        }
    })
}

/// 진행 상황을 표준 오류에 적는다.
fn progress_printer(lang: Lang, progress_json: bool) -> impl Fn(UpdateProgressEvent) + Send + Sync {
    let last_line = std::sync::Mutex::new(String::new());
    move |ev: UpdateProgressEvent| {
        if progress_json {
            if let Ok(line) = serde_json::to_string(&ev) {
                eprintln!("{line}");
            }
            return;
        }
        // 멈춘 시간은 1초마다 바뀌므로, 느려진 것을 처음 알릴 때만 적는다.
        let slow_line = format!("{} {} slow", ev.item_index, ev.stage);
        if ev.download_slow && last_line.lock().is_ok_and(|last| *last == slow_line) {
            return;
        }
        let line = format!(
            "[{}/{} · {} · {}] {}",
            ev.item_index,
            ev.item_total,
            ev.app_name,
            label(lang, "stage", &ev.stage),
            message(lang, &ev.message_i18n)
        );
        // 받은 크기만 바뀐 알림은 같은 줄이므로 다시 적지 않는다.
        if let Ok(mut last) = last_line.lock()
            && *last != line
        {
            eprintln!("{line}");
            if ev.downloader_hint.is_some() {
                eprintln!("  {}", tr!(lang, "update.winget_slow_hint"));
            }
            *last = if ev.download_slow { slow_line } else { line };
        }
    }
}

fn output_mutation(
    lang: Lang,
    json: bool,
    action: &'static str,
    dry_run: bool,
    target_id: Option<String>,
    before: serde_json::Value,
    after: serde_json::Value,
) -> patchcrab_core::Result<()> {
    if json {
        print_json(&MutationOutput {
            schema_version: SCHEMA_VERSION,
            action,
            dry_run,
            target_id,
            before,
            after,
        })?;
    } else {
        let tag = preview_tag(lang, dry_run);
        let target = target_id.as_deref().unwrap_or("-");
        println!("{action}{tag} ({target}): {before} -> {after}");
    }
    Ok(())
}

fn print_json<T: Serialize>(value: &T) -> patchcrab_core::Result<()> {
    let text = serde_json::to_string_pretty(value)?;
    println!("{text}");
    Ok(())
}

fn print_text_summary(lang: Lang, summary: &ScanSummary, checked_at: Option<&str>) {
    println!(
        "{}",
        tr!(
            lang,
            "summary",
            outdated = summary.outdated,
            recent = summary.recent,
            needs_check = summary.needs_check,
            up_to_date = summary.up_to_date,
            untracked = summary.untracked,
            ignored = summary.ignored,
            total = summary.total,
            winget = summary.winget_upgrades
        )
    );
    if summary.pinned > 0 {
        println!("{}", tr!(lang, "summary.pinned", count = summary.pinned, held = summary.pinned_outdated));
    }
    if let Some(ts) = checked_at {
        println!("{}", tr!(lang, "last_checked", time = ts));
    }
}

fn name_with_disambiguator(lang: Lang, app: &AppEntry) -> String {
    match &app.disambiguator {
        Some(d) => {
            let d = message_or(lang, app.disambiguator_i18n.as_ref(), d);
            format!("{} [{d}]", app.name)
        }
        None => app.name.clone(),
    }
}

fn risk_texts(lang: Lang, app: &AppEntry) -> (String, String) {
    let risk = &app.update_risk;
    (
        message(lang, &core_risk::tier_label(risk.tier, risk.unclassified)),
        message_or(lang, risk.reason_i18n.as_ref(), &risk.reason),
    )
}

/// `이전 -> 최신`. 두 버전이 같으면 하나만 쓴다. 실행 파일의 버전으로 최신임을 판정했으면 그 버전만 쓴다.
fn version_change(lang: Lang, app: &AppEntry, installed: Option<&str>, latest: Option<&str>) -> String {
    let by_file = app.status_reason_i18n.as_ref().is_some_and(|m| m.code == MessageCode::ExecutableUpToDate);
    match &app.executable_version {
        Some(file) if app.status == AppStatus::UpToDate && by_file => {
            tr!(lang, "line.version_from_file", version = file.version.as_str())
        }
        // 표기만 다른 같은 버전이면 설치된 버전만 쓴다.
        _ => match (installed, latest) {
            (Some(installed), Some(latest)) if version::same_version(installed, latest) => installed.to_string(),
            _ => format!("{} -> {}", installed.unwrap_or("-"), latest.unwrap_or("-")),
        },
    }
}

/// 새 버전이 있지만 이 프로그램 자신이라 `self-update`로 업데이트해야 하는 항목
fn waits_for_own_release(app: &AppEntry) -> bool {
    app.itself && matches!(app.status, AppStatus::Outdated | AppStatus::Recent)
}

fn print_app_line(lang: Lang, app: &AppEntry, show_security_level: bool) {
    let repo_note = match &app.github {
        Some(g) if g.owner_changed => format!(" [{}]", tr!(lang, "line.owner_changed")),
        Some(g) if g.repo_renamed => format!(" [{}]", tr!(lang, "line.repo_renamed")),
        _ if app.received_file.is_some() => format!(" [{}]", tr!(lang, "line.received")),
        _ if waits_for_own_release(app) => format!(" [{}]", tr!(lang, "line.own_release")),
        _ => String::new(),
    };
    let (tier, reason) = risk_texts(lang, app);
    let risk = if app.update_risk.source == RiskSource::User {
        tr!(lang, "line.risk_user", tier = tier, reason = reason)
    } else {
        tr!(lang, "line.risk", tier = tier, reason = reason)
    };
    let security_note = if show_security_level {
        let label = text::security_label(lang, &app.security);
        format!(" | {}", tr!(lang, "line.security", label = label))
    } else if app.security.fixed_by_update.is_some() {
        format!(" | {}", tr!(lang, "line.security_fix"))
    } else {
        String::new()
    };
    let earlier = app.earlier_result_at.as_ref().map(|at| format!(" | {}", tr!(lang, "line.earlier_result", time = at)));
    let pin_note = app.pin.as_ref().map(|pin| format!(" [{}]", label(lang, "pin_state", &pin.state))).unwrap_or_default();
    println!(
        "[{}] {} ({}) | {} | {} | {risk}{security_note}{repo_note}{pin_note}{}",
        label(lang, "status", &app.status),
        name_with_disambiguator(lang, app),
        app.id,
        version_change(
            lang,
            app,
            app.installed_version_display.as_deref(),
            app.latest_version_display.as_deref()
        ),
        label(lang, "management", &app.management),
        earlier.unwrap_or_default(),
    );
}

/// 보안 자료 조회 실패를 표준 오류에 알린다. 업데이트 확인 결과와 종료 코드는 바꾸지 않는다.
fn warn_security_lookups(lang: Lang, apps: &[AppEntry]) -> bool {
    let failed = apps
        .iter()
        .flat_map(|a| &a.security.lookups)
        .filter(|l| l.error.is_some() || l.status == LookupStatus::Failed)
        .map(|l| label(lang, "security_source", &l.source))
        .collect::<std::collections::BTreeSet<_>>();
    if !failed.is_empty() {
        let sources = failed.iter().cloned().collect::<Vec<_>>().join(", ");
        print_warning(lang, tr!(lang, "security.lookups_failed", sources = sources));
    }
    let pending = apps
        .iter()
        .filter(|a| a.security.no_information_reason == Some(NoInformationReason::Pending))
        .count();
    if pending > 0 {
        let text = tr!(lang, "security.lookups_pending", count = pending);
        eprintln!("{}", tr!(lang, "note_prefix", message = text));
    }
    !failed.is_empty()
}

fn print_app_detail(lang: Lang, app: &AppEntry) {
    println!("{} ({})", name_with_disambiguator(lang, app), app.id);
    let (status, reason) = (label(lang, "status", &app.status), text::status_reason_text(lang, app));
    println!(
        "{}",
        match status == reason {
            true => tr!(lang, "detail.status_only", status = status),
            false => tr!(lang, "detail.status", status = status, reason = reason),
        }
    );
    if let Some(at) = &app.earlier_result_at {
        println!("  {}", tr!(lang, "earlier_result_detail", time = at));
    }
    if waits_for_own_release(app) {
        println!("  {}", tr!(lang, "self_update.hint", command = "pcrab self-update"));
    }
    text::print_security(lang, app);
    let (tier, reason) = risk_texts(lang, app);
    let source = if app.update_risk.source == RiskSource::User {
        tr!(lang, "detail.risk_user")
    } else {
        tr!(lang, "detail.risk_auto")
    };
    println!("{}", tr!(lang, "detail.risk", tier = tier, source = source, reason = reason));
    println!(
        "{}",
        tr!(
            lang,
            "detail.version",
            version =
                version_change(lang, app, app.current_version(), app.latest_version_raw.as_deref())
        )
    );
    if let Some(own) = &app.own_version {
        println!("  {}", tr!(lang, "version.own", version = version::display_version(own)));
    }
    let scope_name = |scope| label(lang, "install_scope", scope);
    println!("{}", tr!(lang, "detail.install_scope", scope = scope_name(&app.install_scope.scope)));
    if app.install_scope.scope == InstallScope::Unknown && !app.install_scope.evidence.is_empty() {
        let evidence = app.install_scope.evidence.iter();
        let evidence: Vec<String> =
            evidence.map(|e| format!("{} {}", label(lang, "scope_source", &e.source), scope_name(&e.scope))).collect();
        println!("  {}", tr!(lang, "detail.scope_conflict", evidence = evidence.join(", ")));
    }
    if let Some(VersionEvidence::ReleaseDigest { repo, tag, file_name }) = &app.version_evidence {
        println!("  {}", tr!(lang, "version_evidence.release_digest", repo = repo, tag = tag, file = file_name));
    }
    if let Some(received) = &app.received_file {
        println!("{}", tr!(lang, "detail.received", reason = label(lang, "received_reason", &received.reason)));
        if let Some(id) = &received.program_id {
            println!("  {}", tr!(lang, "detail.received_program", id = id));
        }
    }
    for copy in &app.received_copies {
        println!(
            "{}",
            tr!(
                lang,
                "detail.received_copy",
                file = &copy.file_name,
                version = copy.version.as_deref().unwrap_or("-"),
                path = &copy.path
            )
        );
    }
    println!(
        "{}",
        tr!(lang, "detail.management", source = label(lang, "management", &app.management))
    );
    text::print_package(lang, app);
    let evidence = label(lang, "origin_evidence", &app.origin.evidence_code);
    if let Some(gh) = &app.github {
        println!("{}", tr!(lang, "detail.repo", repo = &gh.full_name, url = &gh.html_url));
        match gh.archived {
            Some(true) => println!("{}", tr!(lang, "detail.archived")),
            Some(false) => println!("{}", tr!(lang, "detail.not_archived")),
            None => {}
        }
        let from = gh.original_full_name.as_deref().unwrap_or("-");
        if gh.owner_changed {
            println!("{}", tr!(lang, "detail.owner_changed", from = from, to = &gh.full_name));
        }
        if gh.repo_renamed {
            println!("{}", tr!(lang, "detail.repo_renamed", from = from, to = &gh.full_name));
        }
        println!("{}", tr!(lang, "detail.link_evidence", evidence = evidence));
        if gh.packages.len() > 1 || gh.package.is_some() {
            let chosen = gh.package.as_deref().unwrap_or("-");
            println!("{}", tr!(lang, "detail.tag_package", package = chosen, packages = gh.packages.join(", ")));
        }
    } else if app.origin.evidence_code != OriginEvidenceCode::None {
        println!("{}", tr!(lang, "detail.origin_evidence", evidence = evidence));
    }
    if let Some(sig) = &app.signature {
        println!("{}", tr!(lang, "detail.signature", signer = text::signature_label(lang, sig)));
    }
    let installed_at = app.installed_at.clone().unwrap_or_else(|| tr!(lang, "detail.unknown"));
    println!("{}", tr!(lang, "detail.installed_at", date = installed_at));
    let first_seen =
        app.first_seen_at.clone().unwrap_or_else(|| tr!(lang, "detail.first_seen_pending"));
    println!("{}", tr!(lang, "detail.first_seen", date = first_seen));
    if let Some(note) = &app.note {
        println!("{}", tr!(lang, "detail.note", note = note));
    }
    if let Some(status) = &app.pin {
        let state = label(lang, "pin_state", &status.state);
        println!("{}", tr!(lang, "detail.pin", version = &status.pin.version, state = state, time = &status.pin.pinned_at));
        if let Some(reason) = &status.pin.reason {
            println!("  {}", tr!(lang, "detail.pin_reason", text = reason));
        }
    }
    if let Some(setup) = &app.setup {
        install::print_setup(lang, setup);
    }
    if !app.origin_candidates.is_empty() {
        println!("{}", tr!(lang, "detail.candidates"));
        for cand in &app.origin_candidates {
            let target = cand
                .github_repo
                .clone()
                .or_else(|| cand.download_site.clone())
                .unwrap_or_else(|| tr!(lang, "detail.unknown_target"));
            let reasons = cand
                .reasons
                .iter()
                .map(|reason| label(lang, "origin_match", reason))
                .collect::<Vec<_>>()
                .join(", ");
            println!("  {} ({}) — {}", cand.file_name, target, reasons);
        }
    }
    for desc in &app.descriptions {
        let source = label(lang, "description_source", &desc.source);
        println!("{}", tr!(lang, "detail.description", source = source, text = &desc.content));
    }
    if let Some(wg) = &app.winget {
        println!(
            "{}",
            tr!(
                lang,
                "detail.winget",
                id = &wg.package_id,
                installed = wg.installed_version.as_deref().unwrap_or("-"),
                available = wg.available_version.as_deref().unwrap_or("-")
            )
        );
        if let Some(result) = &wg.confirmed_match {
            println!("  {}", tr!(lang, "detail.winget_confirmed", result = label(lang, "winget_match", result)));
        }
    }
    if let Some(other) = &app.other_winget {
        println!("{}", tr!(lang, "detail.winget_not_used", id = &other.package_id));
    }
    if app.winget_unlinked {
        println!("{}", tr!(lang, "detail.winget_unlinked", id = app.unlinked_winget_id.as_deref().unwrap_or("-")));
    }
    if let Some(found) = &app.found_location {
        println!("{}", tr!(lang, "detail.found_location", path = &found.path));
    }
    for missing in app.install_health.iter().flat_map(|h| &h.missing) {
        println!("{}", tr!(lang, "detail.missing_file", path = &missing.path));
    }
    if let Some(rel) = &app.release {
        let date = rel.published_at.as_deref().unwrap_or("-");
        println!(
            "{}",
            match rel.age_days {
                Some(days) => tr!(
                    lang,
                    "detail.release_age",
                    tag = &rel.tag_name,
                    date = date,
                    count = days
                ),
                None => tr!(lang, "detail.release", tag = &rel.tag_name, date = date),
            }
        );
        println!("{}", tr!(lang, "detail.release_page", url = &rel.html_url));
        if let Some(notes) = &rel.release_notes {
            println!("{}\n{}", tr!(lang, "detail.release_notes"), notes.content);
        }
    }
}
