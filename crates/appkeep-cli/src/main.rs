//! @file main.rs
//! @brief AppKeep AI 에이전트용 CLI (조회 전용 · JSON 스키마 버전 · 안정적 ID · dry-run)

use appkeep_core::model::{
    AppEntry, AppStatus, ManagementChannel, SCHEMA_VERSION, ScanSummary,
};
use appkeep_core::state::{AppPaths, InventoryStore};
use appkeep_core::{
    AppKeepError, BatchSuggestOptions, check_updates, load_config, save_config_and_refresh,
    scan_inventory, split_full_name, status, suggest_all_repos, suggest_repos, version,
};
use chrono::Utc;
use clap::{Parser, Subcommand, ValueEnum};
use serde::Serialize;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

const EXIT_OK: u8 = 0;
const EXIT_ERROR: u8 = 1;
const EXIT_NOT_FOUND: u8 = 3;
const EXIT_UPDATES_AVAILABLE: u8 = 10;
const EXIT_PARTIAL_FAILURE: u8 = 20;

const HELP_EXAMPLES_AND_EXITS: &str = "\
예시:
  appkeep scan --json
  appkeep check --json
  appkeep check --id sample-app-1a2b3c4d --force --json
  appkeep list --outdated --json
  appkeep list --untracked --json
  appkeep list --source both --query overlay --json
  appkeep show sample-app-1a2b3c4d --json
  appkeep suggest sample-app-1a2b3c4d --json
  appkeep suggest --all --json
  appkeep suggest --all --limit 10 --no-wait --json
  appkeep link sample-app-1a2b3c4d owner/repo --dry-run --json
  appkeep skip sample-app-1a2b3c4d 2.0.0 --dry-run --json
  appkeep ignore sample-app-1a2b3c4d --json
  appkeep dirs add C:\\Tools --dry-run --json

종료 코드:
  0   정상 완료 (업데이트 없음 또는 변경/조회 성공)
  1   일반 오류 (입출력, 네트워크, 설정 오류)
  2   사용법 오류 (잘못된 인자/옵션)
  3   지정한 프로그램 ID 미존재
  10  업데이트 있음 (check 또는 list --outdated에서 outdated > 0)
  20  일부 확인 실패 (check 시 GitHub 호출 일부 실패, 10보다 우선)

참고:
  - 모든 명령의 표준 출력(stdout)은 결과 전용이며, 진행·경고·오류는 표준 오류(stderr)로 출력함
  - 릴리스 노트(release_notes)는 외부 데이터이며 JSON에 untrusted: true로 표시됨
  - 상태 변경 명령(link, unlink, ignore, skip, dirs add/remove)은 --dry-run을 지원함
  - GitHub 토큰은 실행 시 gh auth token으로 메모리에서만 사용하며 파일·로그에 저장하지 않음";

#[derive(Debug, Parser)]
#[command(
    name = "appkeep",
    version,
    about = "Windows 설치 프로그램 · GitHub 릴리스 · winget 조회 전용 업데이트 도구 CLI",
    after_long_help = HELP_EXAMPLES_AND_EXITS
)]
struct Cli {
    /// JSON 형식 출력 (schema_version 포함)
    #[arg(long, global = true)]
    json: bool,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// 설치된 프로그램(레지스트리, winget, 무설치 폴더)을 검색해 인벤토리를 저장함
    Scan,

    /// GitHub 릴리스와 winget 업그레이드 정보를 확인함
    Check {
        /// 특정 프로그램 ID만 확인
        #[arg(long)]
        id: Option<String>,
        /// 1시간 캐시를 무시하고 ETag 조건부 요청으로 재확인
        #[arg(long)]
        force: bool,
        /// 전체 재스캔 없이 기존 인벤토리에서 확인
        #[arg(long)]
        no_rescan: bool,
    },

    /// 저장된 인벤토리 목록을 필터링해 출력함
    List {
        /// 업데이트 있음(outdated) 항목만 표시
        #[arg(long)]
        outdated: bool,
        /// 새로 나옴(최소 경과일 미만) 항목만 표시
        #[arg(long)]
        recent: bool,
        /// 확인 필요(needs_check) 항목만 표시
        #[arg(long)]
        needs_check: bool,
        /// 최신(up_to_date) 항목만 표시
        #[arg(long)]
        up_to_date: bool,
        /// 추적하지 않음(untracked) 항목만 표시
        #[arg(long)]
        untracked: bool,
        /// 무시/건너뜀(ignored) 항목만 표시
        #[arg(long)]
        ignored: bool,
        /// GitHub 저장소가 연결되지 않은 항목만 표시
        #[arg(long)]
        unlinked: bool,
        /// 특정 상태 값으로 필터링
        #[arg(long)]
        status: Option<StatusArg>,
        /// 관리 출처로 필터링
        #[arg(long)]
        source: Option<SourceArg>,
        /// 이름·게시자·저장소·패키지 ID 검색어
        #[arg(long)]
        query: Option<String>,
        /// 최대 출력 개수
        #[arg(long)]
        limit: Option<usize>,
    },

    /// 프로그램 상세 정보(버전, 출처, 근거, 릴리스 노트)를 출력함
    Show {
        /// 안정적 프로그램 ID
        id: String,
    },

    /// 미연결 프로그램 이름으로 GitHub 저장소 후보를 검색함(자동 연결하지 않음)
    Suggest {
        /// 안정적 프로그램 ID (--all과 함께 사용할 수 없음)
        #[arg(required_unless_present = "all", conflicts_with = "all")]
        id: Option<String>,
        /// 추적하지 않는 검색 대상 프로그램 전체를 한꺼번에 검색함(게임·드라이버·런타임·Windows 구성 요소 제외)
        #[arg(long)]
        all: bool,
        /// --all 실행 시 최대 검색 개수
        #[arg(long, requires = "all")]
        limit: Option<usize>,
        /// 이전 검색 기록을 무시하고 다시 검색함
        #[arg(long, requires = "all")]
        force: bool,
        /// 검색 API 한도에 도달해도 대기하지 않고 부분 저장 후 중단함
        #[arg(long, requires = "all")]
        no_wait: bool,
    },

    /// 프로그램에 GitHub 저장소를 수동 연결함
    Link {
        /// 안정적 프로그램 ID
        id: String,
        /// 저장소 주소 (owner/repo)
        repo: String,
        /// 실제 저장 없이 변경 내용만 미리 보기
        #[arg(long)]
        dry_run: bool,
    },

    /// 프로그램의 GitHub 저장소 연결을 해제하고 자동 연결을 억제함
    Unlink {
        /// 안정적 프로그램 ID
        id: String,
        /// 실제 저장 없이 변경 내용만 미리 보기
        #[arg(long)]
        dry_run: bool,
    },

    /// 프로그램을 무시 목록에 추가하거나 해제함
    Ignore {
        /// 안정적 프로그램 ID
        id: String,
        /// 무시 해제
        #[arg(long)]
        undo: bool,
        /// 실제 저장 없이 변경 내용만 미리 보기
        #[arg(long)]
        dry_run: bool,
    },

    /// 특정 버전을 건너뛰거나 건너뛰기 설정을 해제함
    Skip {
        /// 안정적 프로그램 ID
        id: String,
        /// 건너뛸 버전 (생략 시 현재 확인된 최신 버전)
        version: Option<String>,
        /// 건너뛰기 해제
        #[arg(long)]
        clear: bool,
        /// 실제 저장 없이 변경 내용만 미리 보기
        #[arg(long)]
        dry_run: bool,
    },

    /// 무설치(포터블) 탐색 폴더를 관리함
    Dirs {
        #[command(subcommand)]
        action: Option<DirsAction>,
    },
}

#[derive(Debug, Subcommand)]
enum DirsAction {
    /// 등록된 폴더 목록 표시
    List,
    /// 탐색 폴더 추가
    Add {
        path: String,
        #[arg(long)]
        dry_run: bool,
    },
    /// 탐색 폴더 제거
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
enum SourceArg {
    Github,
    Winget,
    Both,
    Unmanaged,
}

impl From<SourceArg> for ManagementChannel {
    fn from(value: SourceArg) -> Self {
        match value {
            SourceArg::Github => ManagementChannel::Github,
            SourceArg::Winget => ManagementChannel::Winget,
            SourceArg::Both => ManagementChannel::Both,
            SourceArg::Unmanaged => ManagementChannel::Unmanaged,
        }
    }
}

#[derive(Serialize)]
struct ScanOutput {
    schema_version: &'static str,
    scanned_at: String,
    checked_at: Option<String>,
    winget_error: Option<String>,
    summary: ScanSummary,
    warnings: Vec<String>,
    apps: Vec<AppEntry>,
}

#[derive(Serialize)]
struct ListOutput {
    schema_version: &'static str,
    checked_at: Option<String>,
    total_in_inventory: usize,
    returned: usize,
    summary: ScanSummary,
    apps: Vec<AppEntry>,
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
    candidates: Vec<appkeep_core::model::RepoCandidate>,
}

#[derive(Serialize)]
struct BatchSuggestOutput {
    schema_version: &'static str,
    privacy_notice: &'static str,
    eligible: usize,
    checked_now: usize,
    skipped_cached: usize,
    remaining: usize,
    strong_apps_found: usize,
    cancelled: bool,
    rate_limited: bool,
    rate_limit_reset_at: Option<String>,
    errors: Vec<appkeep_core::BatchSuggestErrorItem>,
    items: Vec<appkeep_core::BatchSuggestItem>,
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
struct ErrorOutput<'a> {
    schema_version: &'static str,
    error: &'a str,
    code: u8,
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    let json = cli.json;
    match run(cli).await {
        Ok(code) => ExitCode::from(code),
        Err(err) => {
            let code = match err {
                AppKeepError::NotFound(_) => EXIT_NOT_FOUND,
                _ => EXIT_ERROR,
            };
            let msg = err.to_string();
            eprintln!("오류: {msg}");
            if json {
                let payload = ErrorOutput {
                    schema_version: SCHEMA_VERSION,
                    error: &msg,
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

async fn run(cli: Cli) -> appkeep_core::Result<u8> {
    let paths = AppPaths::resolve();
    let mut config = load_config(&paths)?;
    let inv_store = InventoryStore::new(paths.inventory_path());

    match cli.command {
        Commands::Scan => {
            eprintln!("설치된 프로그램을 스캔하는 중...");
            let (snapshot, warnings) = scan_inventory(&config, Utc::now()).await;
            for w in &warnings {
                eprintln!("경고: {w}");
            }
            inv_store.save(&snapshot)?;
            let mut summary = status::summarize(&snapshot.apps);
            if snapshot.winget_error.is_some() && summary.partial_failures == 0 {
                summary.partial_failures = 1;
            }
            if cli.json {
                print_json(&ScanOutput {
                    schema_version: SCHEMA_VERSION,
                    scanned_at: snapshot.scanned_at,
                    checked_at: snapshot.checked_at,
                    winget_error: snapshot.winget_error.clone(),
                    summary: summary.clone(),
                    warnings,
                    apps: snapshot.apps,
                })?;
            } else {
                println!(
                    "스캔 완료: 전체 {}개 (업데이트 있음 {}, 새로 나옴 {}, 확인 필요 {}, 최신 {}, 추적하지 않음 {}, 무시 {}, winget 업그레이드 {})",
                    summary.total,
                    summary.outdated,
                    summary.recent,
                    summary.needs_check,
                    summary.up_to_date,
                    summary.untracked,
                    summary.ignored,
                    summary.winget_upgrades
                );
            }
            Ok(if snapshot.winget_error.is_some() {
                EXIT_PARTIAL_FAILURE
            } else {
                EXIT_OK
            })
        }

        Commands::Check {
            id,
            force,
            no_rescan,
        } => {
            let existing = inv_store.load()?;
            let progress = |msg: String| eprintln!("{msg}");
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
            for w in &snapshot.warnings {
                eprintln!("경고: {w}");
            }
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
                    summary: summary.clone(),
                    warnings: snapshot.warnings,
                    apps,
                })?;
            } else {
                print_text_summary(&summary, snapshot.checked_at.as_deref());
                for app in apps.iter().filter(|a| {
                    id.is_some()
                        || matches!(
                            a.status,
                            AppStatus::Outdated | AppStatus::Recent | AppStatus::NeedsCheck
                        )
                }) {
                    print_app_line(app);
                }
            }
            if summary.partial_failures > 0 {
                Ok(EXIT_PARTIAL_FAILURE)
            } else if summary.outdated > 0 {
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
            status: status_arg,
            source,
            query,
            limit,
        } => {
            let snapshot = inv_store.load()?.ok_or_else(|| {
                AppKeepError::InvalidInput("인벤토리가 없음. 먼저 scan 또는 check를 실행하세요".into())
            })?;
            let total_in_inventory = snapshot.apps.len();
            let summary = status::summarize(&snapshot.apps);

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
            let q_lower = query.map(|q| q.to_ascii_lowercase());

            let mut filtered: Vec<AppEntry> = snapshot
                .apps
                .into_iter()
                .filter(|app| {
                    if !status_filters.is_empty() && !status_filters.contains(&app.status) {
                        return false;
                    }
                    if unlinked && app.github.is_some() {
                        return false;
                    }
                    if let Some(ch) = src_filter
                        && app.management != ch
                    {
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
                        if !hay_name.contains(q)
                            && !hay_pub.contains(q)
                            && !hay_repo.contains(q)
                            && !hay_wg.contains(q)
                        {
                            return false;
                        }
                    }
                    true
                })
                .collect();

            if let Some(n) = limit {
                filtered.truncate(n);
            }
            let has_outdated = outdated && filtered.iter().any(|a| a.status == AppStatus::Outdated);

            if cli.json {
                print_json(&ListOutput {
                    schema_version: SCHEMA_VERSION,
                    checked_at: snapshot.checked_at,
                    total_in_inventory,
                    returned: filtered.len(),
                    summary,
                    apps: filtered,
                })?;
            } else {
                print_text_summary(&summary, snapshot.checked_at.as_deref());
                for app in &filtered {
                    print_app_line(app);
                }
                if filtered.is_empty() {
                    println!("조건에 맞는 프로그램이 없음");
                }
            }
            Ok(if has_outdated {
                EXIT_UPDATES_AVAILABLE
            } else {
                EXIT_OK
            })
        }

        Commands::Show { id } => {
            let snapshot = inv_store.load()?.ok_or_else(|| {
                AppKeepError::InvalidInput("인벤토리가 없음. 먼저 scan 또는 check를 실행하세요".into())
            })?;
            let app = snapshot
                .apps
                .into_iter()
                .find(|a| a.id == id)
                .ok_or_else(|| AppKeepError::NotFound(id))?;
            if cli.json {
                print_json(&ShowOutput {
                    schema_version: SCHEMA_VERSION,
                    app,
                })?;
            } else {
                print_app_detail(&app);
            }
            Ok(EXIT_OK)
        }

        Commands::Suggest {
            id,
            all,
            limit,
            force,
            no_wait,
        } => {
            if all {
                const PRIVACY_NOTICE: &str =
                    "검색 대상 프로그램 이름이 GitHub 검색 API에 전송됨. 자동 연결하지 않으며 사용자가 검토 후 연결해야 함.";
                eprintln!("참고: {PRIVACY_NOTICE}");
                let cancel = Arc::new(AtomicBool::new(false));
                let cancel_sig = Arc::clone(&cancel);
                let sig_task = tokio::spawn(async move {
                    if tokio::signal::ctrl_c().await.is_ok() {
                        cancel_sig.store(true, Ordering::Relaxed);
                        eprintln!("중단 요청됨: 지금까지 찾은 결과를 저장하고 종료합니다...");
                    }
                });
                let progress = |p: appkeep_core::BatchSuggestProgress| {
                    eprintln!("{}", p.message);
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
                        privacy_notice: PRIVACY_NOTICE,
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
                        "저장소 후보 검색 완료: 대상 {}개 · 이번 검색 {}개 · 이전 결과 유지 {}개 · 남음 {}개 · 유력 후보 {}개",
                        report.eligible,
                        report.checked_now,
                        report.skipped_cached,
                        report.remaining,
                        report.strong_apps_found
                    );
                    if report.cancelled {
                        println!("중단됨: 지금까지 찾은 결과를 저장했으며 다시 실행하면 이어서 검색합니다.");
                    }
                    if report.rate_limited {
                        println!("GitHub 검색 한도 도달: 지금까지 찾은 결과를 저장했습니다.");
                    }
                    for item in &report.items {
                        if let Some(best) = item.strong_candidates.first() {
                            println!(
                                "  {} ({}) -> {} (★{}, {})",
                                item.name,
                                item.id,
                                best.full_name,
                                best.stars,
                                best.match_reason
                            );
                        }
                    }
                }
                return Ok(exit_code);
            }

            let target_id = id.expect("clap requires id when --all is absent");
            eprintln!("GitHub 저장소 후보를 검색하는 중...");
            let (app, candidates) = suggest_repos(&paths, &target_id).await?;
            if cli.json {
                print_json(&SuggestOutput {
                    schema_version: SCHEMA_VERSION,
                    id: app.id,
                    name: app.name,
                    candidates,
                })?;
            } else {
                println!("{} ({}) 저장소 후보:", app.name, app.id);
                if candidates.is_empty() {
                    println!("  일치하는 후보가 없음");
                }
                for c in candidates {
                    println!(
                        "  {} (★{}, {:.0}%) — {}",
                        c.full_name,
                        c.stars,
                        c.confidence * 100.0,
                        c.match_reason
                    );
                }
            }
            Ok(EXIT_OK)
        }

        Commands::Link { id, repo, dry_run } => {
            let Some((owner, name)) = split_full_name(&repo) else {
                return Err(AppKeepError::InvalidInput(format!(
                    "저장소 형식은 owner/repo여야 함: {repo}"
                )));
            };
            let normalized = format!("{owner}/{name}");
            let app = find_app_in_inventory(&inv_store, &id)?;
            let before = serde_json::json!({
                "github": app.github.as_ref().map(|g| &g.full_name),
                "unlinked": config.unlinked.contains(&app.canonical_key),
            });
            let after = serde_json::json!({
                "github": normalized,
                "unlinked": false,
            });
            if !dry_run {
                config.unlinked.remove(&app.canonical_key);
                config.links.insert(app.canonical_key.clone(), normalized.clone());
                save_config_and_refresh(&paths, &config)?;
            }
            output_mutation(cli.json, "link", dry_run, Some(app.id), before, after)?;
            Ok(EXIT_OK)
        }

        Commands::Unlink { id, dry_run } => {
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
                config.links.remove(&app.canonical_key);
                config.unlinked.insert(app.canonical_key.clone());
                save_config_and_refresh(&paths, &config)?;
            }
            output_mutation(cli.json, "unlink", dry_run, Some(app.id), before, after)?;
            Ok(EXIT_OK)
        }

        Commands::Ignore { id, undo, dry_run } => {
            let app = find_app_in_inventory(&inv_store, &id)?;
            let before = serde_json::json!({ "ignored": app.ignored });
            let after = serde_json::json!({ "ignored": !undo });
            if !dry_run {
                if undo {
                    config.ignored.remove(&app.canonical_key);
                } else {
                    config.ignored.insert(app.canonical_key.clone());
                }
                save_config_and_refresh(&paths, &config)?;
            }
            output_mutation(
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
                    config.skipped_versions.remove(&app.canonical_key);
                    save_config_and_refresh(&paths, &config)?;
                }
                serde_json::json!({ "skipped_version": serde_json::Value::Null })
            } else {
                let raw_ver = ver_arg
                    .or_else(|| app.latest_version_raw.clone())
                    .or_else(|| app.latest_version_display.clone())
                    .ok_or_else(|| {
                        AppKeepError::InvalidInput(
                            "건너뛸 버전을 지정하세요 (현재 확인된 최신 버전 없음)".into(),
                        )
                    })?;
                let disp = version::display_version(&raw_ver);
                if !dry_run {
                    config
                        .skipped_versions
                        .insert(app.canonical_key.clone(), disp.clone());
                    save_config_and_refresh(&paths, &config)?;
                }
                serde_json::json!({ "skipped_version": disp })
            };
            output_mutation(
                cli.json,
                if clear { "skip_clear" } else { "skip" },
                dry_run,
                Some(app.id),
                before,
                after,
            )?;
            Ok(EXIT_OK)
        }

        Commands::Dirs { action } => match action.unwrap_or(DirsAction::List) {
            DirsAction::List => {
                if cli.json {
                    print_json(&DirsOutput {
                        schema_version: SCHEMA_VERSION,
                        portable_dirs: config.portable_dirs,
                    })?;
                } else if config.portable_dirs.is_empty() {
                    println!("등록된 추가 탐색 폴더가 없음 (기본: %LOCALAPPDATA%\\Programs)");
                } else {
                    for d in config.portable_dirs {
                        println!("{d}");
                    }
                }
                Ok(EXIT_OK)
            }
            DirsAction::Add { path, dry_run } => {
                let cleaned = path.trim().trim_matches('"').to_string();
                let before = serde_json::json!({ "portable_dirs": config.portable_dirs.clone() });
                let mut next = config.portable_dirs.clone();
                if !next.iter().any(|p| p.eq_ignore_ascii_case(&cleaned)) {
                    next.push(cleaned);
                }
                let after = serde_json::json!({ "portable_dirs": next.clone() });
                if !dry_run {
                    config.portable_dirs = next;
                    save_config_and_refresh(&paths, &config)?;
                }
                output_mutation(cli.json, "dirs_add", dry_run, None, before, after)?;
                Ok(EXIT_OK)
            }
            DirsAction::Remove { path, dry_run } => {
                let cleaned = path.trim().trim_matches('"').to_string();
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
                    save_config_and_refresh(&paths, &config)?;
                }
                output_mutation(cli.json, "dirs_remove", dry_run, None, before, after)?;
                Ok(EXIT_OK)
            }
        },
    }
}

fn find_app_in_inventory(inv_store: &InventoryStore, id: &str) -> appkeep_core::Result<AppEntry> {
    let snapshot = inv_store.load()?.ok_or_else(|| {
        AppKeepError::InvalidInput("인벤토리가 없음. 먼저 scan 또는 check를 실행하세요".into())
    })?;
    snapshot
        .apps
        .into_iter()
        .find(|a| a.id == id)
        .ok_or_else(|| AppKeepError::NotFound(id.to_string()))
}

fn output_mutation(
    json: bool,
    action: &'static str,
    dry_run: bool,
    target_id: Option<String>,
    before: serde_json::Value,
    after: serde_json::Value,
) -> appkeep_core::Result<()> {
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
        let tag = if dry_run { " [미리 보기]" } else { "" };
        let target = target_id.as_deref().unwrap_or("-");
        println!("{action}{tag} ({target}): {before} -> {after}");
    }
    Ok(())
}

fn print_json<T: Serialize>(value: &T) -> appkeep_core::Result<()> {
    let text = serde_json::to_string_pretty(value)?;
    println!("{text}");
    Ok(())
}

fn print_text_summary(summary: &ScanSummary, checked_at: Option<&str>) {
    println!(
        "업데이트 있음 {} · 새로 나옴 {} · 확인 필요 {} · 최신 {} · 추적하지 않음 {} · 무시 {} (전체 {}, winget 업그레이드 {})",
        summary.outdated,
        summary.recent,
        summary.needs_check,
        summary.up_to_date,
        summary.untracked,
        summary.ignored,
        summary.total,
        summary.winget_upgrades
    );
    if let Some(ts) = checked_at {
        println!("마지막 확인: {ts}");
    }
}

fn status_label(status: AppStatus) -> &'static str {
    match status {
        AppStatus::Outdated => "업데이트 있음",
        AppStatus::Recent => "새로 나옴",
        AppStatus::NeedsCheck => "확인 필요",
        AppStatus::UpToDate => "최신",
        AppStatus::Untracked => "추적하지 않음",
        AppStatus::Ignored => "무시",
    }
}

fn print_app_line(app: &AppEntry) {
    let inst = app.installed_version_display.as_deref().unwrap_or("-");
    let latest = app.latest_version_display.as_deref().unwrap_or("-");
    let owner_note = if app.github.as_ref().is_some_and(|g| g.owner_changed) {
        " [소유자 변경됨]"
    } else if app.github.as_ref().is_some_and(|g| g.repo_renamed) {
        " [저장소 이름 변경됨]"
    } else {
        ""
    };
    let disambig = app
        .disambiguator
        .as_deref()
        .map(|d| format!(" [{d}]"))
        .unwrap_or_default();
    println!(
        "[{}] {}{} ({}) | {} -> {} | {:?}{}",
        status_label(app.status),
        app.name,
        disambig,
        app.id,
        inst,
        latest,
        app.management,
        owner_note
    );
}

fn print_app_detail(app: &AppEntry) {
    let disambig = app
        .disambiguator
        .as_deref()
        .map(|d| format!(" [{d}]"))
        .unwrap_or_default();
    println!("{}{} ({})", app.name, disambig, app.id);
    println!("상태: {} — {}", status_label(app.status), app.status_reason);
    println!(
        "버전: {} -> {}",
        app.installed_version_raw.as_deref().unwrap_or("-"),
        app.latest_version_raw.as_deref().unwrap_or("-")
    );
    println!("관리 출처: {:?}", app.management);
    if let Some(gh) = &app.github {
        println!("GitHub 저장소: {} ({})", gh.full_name, gh.html_url);
        if gh.owner_changed || gh.repo_renamed {
            println!(
                "변경 감지: {} -> {} (소유자 변경={}, 이름 변경={})",
                gh.original_full_name.as_deref().unwrap_or("-"),
                gh.full_name,
                gh.owner_changed,
                gh.repo_renamed
            );
        }
        println!("연결 근거: {:?}", gh.evidence);
    }
    if let Some(wg) = &app.winget {
        println!(
            "winget: {} (설치 {}, 가능 {})",
            wg.package_id,
            wg.installed_version.as_deref().unwrap_or("-"),
            wg.available_version.as_deref().unwrap_or("-")
        );
    }
    if let Some(rel) = &app.release {
        println!(
            "릴리스: {} ({}, 경과 {}일)",
            rel.tag_name,
            rel.published_at.as_deref().unwrap_or("-"),
            rel.age_days.map(|d| d.to_string()).unwrap_or_else(|| "-".into())
        );
        if let Some(notes) = &rel.release_notes {
            println!("--- 릴리스 노트 (외부 미검증 데이터) ---\n{}", notes.content);
        }
    }
}
