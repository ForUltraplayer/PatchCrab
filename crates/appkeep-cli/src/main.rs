//! @file main.rs
//! @brief AppKeep AI 에이전트용 CLI (조회 전용 · JSON 스키마 버전 · 안정적 ID · dry-run)

mod text;

use appkeep_core::model::{
    AppEntry, AppStatus, ManagementChannel, OriginEvidenceCode, OriginMatchReason, RegisterOutcome,
    LookupStatus, NoInformationReason, RiskSource, SCHEMA_VERSION, ScanSummary, SecurityLevel, SignatureInfo, SignatureReasonCode, SignatureStatus,
    ToolScanError, UnknownOriginExclusion, UnknownOriginSummary, UpdateRiskTier,
};
use appkeep_core::origin;
use appkeep_core::state::{AppPaths, InventoryStore};
use appkeep_core::update::{
    BlockCode, HistoryOutcome, HistoryStore, PlanStore, UpdateExecuteOptions, UpdateProgressEvent,
    backup as update_backup, execute_update_plan, prepare_update_plan, rollback_app,
};
use appkeep_core::{
    AppKeepError, BatchSuggestOptions, check_updates, hydrate_snapshot_for_view, load_config,
    register_manual_app, risk as core_risk, save_config_and_refresh, scan_inventory_with_paths,
    set_app_note, set_origin_hidden, split_full_name, status, suggest_all_repos, suggest_repos,
    unregister_manual_app, version,
};
use chrono::Utc;
use clap::{Parser, Subcommand, ValueEnum};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::path::Path;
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

const HELP_EXAMPLES_AND_EXITS: &str = "\
예시:
  appkeep scan --json
  appkeep check --json
  appkeep check --id sample-app-1a2b3c4d --force --json
  appkeep list --outdated --json
  appkeep list --untracked --json
  appkeep list --unknown-origin --json
  appkeep list --risk when-needed --json
  appkeep list --source github --json
  appkeep list --source both --query overlay --json
  appkeep list --source npm --json
  appkeep list --source uv --outdated --json
  appkeep list --security --json
  appkeep list --security --outdated
  appkeep show sample-app-1a2b3c4d --json
  appkeep note sample-app-1a2b3c4d \"영상 편집용 보조 도구\" --dry-run --json
  appkeep note sample-app-1a2b3c4d --clear --json
  appkeep origin-hide sample-app-1a2b3c4d --dry-run --json
  appkeep origin-hide sample-app-1a2b3c4d --undo --json
  appkeep register C:\\Portable\\SampleApp\\SampleApp.exe --dry-run --json
  appkeep register C:\\Portable\\SampleApp --repo owner/repo --json
  appkeep unregister sample-app-1a2b3c4d --dry-run --json
  appkeep risk sample-app-1a2b3c4d when-needed --dry-run --json
  appkeep risk sample-app-1a2b3c4d --reset --json
  appkeep suggest sample-app-1a2b3c4d --json
  appkeep suggest --all --json
  appkeep suggest --all --limit 10 --no-wait --json
  appkeep link sample-app-1a2b3c4d owner/repo --dry-run --json
  appkeep skip sample-app-1a2b3c4d 2.0.0 --dry-run --json
  appkeep ignore sample-app-1a2b3c4d --json
  appkeep update sample-app-1a2b3c4d --json
  appkeep update sample-app-1a2b3c4d --plan plan-0123456789ab --yes --progress-json --json
  appkeep protect sample-app-1a2b3c4d --dry-run --json
  appkeep rollback sample-app-1a2b3c4d --dry-run --json
  appkeep history --limit 20 --json
  appkeep dirs add C:\\Tools --dry-run --json

종료 코드:
  0   정상 완료 (업데이트 없음 또는 변경/조회 성공)
  1   일반 오류 (입출력, 네트워크, 설정 오류)
  2   사용법 오류 (잘못된 인자/옵션)
  3   지정한 프로그램 ID 미존재
  10  업데이트 있음 (check 또는 list --outdated에서 outdated > 0)
  11  사용자 확인 필요 (계획 변경·게이트 미충족·사용자 취소)
  12  재부팅 필요 (업데이트 적용 후 재시작 필요)
  13  설치 버전이 취약한 프로그램 있음 (list --security에서만 사용, 10·20보다 우선)
  20  일부 확인/업데이트 실패 (10·11·12보다 우선, list --security에서는 보안 자료 조회 실패)

참고:
  - 모든 명령의 표준 출력(stdout)은 결과 전용이며, 진행·경고·오류는 표준 오류(stderr)로 출력함
  - 릴리스 노트(release_notes)와 소개(descriptions)는 외부 데이터이며 JSON에 untrusted: true로 표시됨
  - 상태 변경 명령(link, unlink, ignore, skip, protect, risk, note, origin-hide, register, unregister, dirs add/remove)은 --dry-run을 지원함
  - 보안 정보(security)는 업데이트 구분(update_risk)과 별개이며, 자료가 없으면 '정보 없음'으로 표시함
  - npm · uv 도구는 조회만 하며 업데이트 명령(package.update_command)을 실행하지 않음
  - check는 npm 저장소 · PyPI에 해당 도구의 이름과 버전, NVD에 CVE 번호를 보냄
  - --source github 및 --source winget 필터는 GitHub · winget 동시 관리(both) 항목을 포함함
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
    /// 설치된 프로그램(레지스트리, winget, 무설치 폴더, npm · uv 전역 도구)을 검색해 인벤토리를 저장함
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
        /// 출처 모름 묶음(미연결 중 게임·드라이버·시스템 구성 요소·숨김 제외, 서명 없음 우선 정렬)만 표시
        #[arg(long)]
        unknown_origin: bool,
        /// 특정 상태 값으로 필터링
        #[arg(long)]
        status: Option<StatusArg>,
        /// 보안 정보가 있는 항목만 표시 (실제 공격에 쓰임, 취약함, 제작자 표기, 확인 필요 순)
        #[arg(long)]
        security: bool,
        /// 관리 출처로 필터링 (github·winget은 both 동시 관리 항목을 포함)
        #[arg(long)]
        source: Option<SourceArg>,
        /// 업데이트 위험 구분으로 필터링 (easy, one-by-one, when-needed)
        #[arg(long)]
        risk: Option<RiskArg>,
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

    /// 선택한 프로그램의 업데이트 계획을 만들거나(--yes 없음) 확인된 계획을 실행함(전체 일괄 옵션 없음)
    Update {
        /// 업데이트할 프로그램 ID (1개 이상 필수)
        #[arg(required = true)]
        ids: Vec<String>,
        /// 계획 수립 출력에서 받은 계획 ID (--yes 실행 시 필수)
        #[arg(long)]
        plan: Option<String>,
        /// 지정한 계획이 현재 상태와 일치할 때만 실제 업데이트를 실행함
        #[arg(long, requires = "plan")]
        yes: bool,
        /// 사용할 배포 파일 지정 (형식: <id>=<파일명>, 단건일 때 <파일명> 허용)
        #[arg(long)]
        asset: Vec<String>,
        /// SHA-256 검증 정보가 없는 파일도 진행 허용
        #[arg(long)]
        allow_unverified: bool,
        /// 저장소 소유자가 변경된 프로그램도 진행 허용
        #[arg(long)]
        allow_owner_change: bool,
        /// 덮어쓰지 않음으로 보호된 프로그램도 진행 허용
        #[arg(long)]
        allow_protected: bool,
        /// 최소 경과일 미만(새로 나옴) 릴리스도 진행 허용
        #[arg(long)]
        allow_recent: bool,
        /// 배포 파일 이름의 버전이 릴리스 버전과 다른 경우도 진행 허용(설치 버전 이하 차단은 우회 불가)
        #[arg(long)]
        allow_version_mismatch: bool,
        /// 진행 상황을 표준 오류(stderr)에 한 줄 JSON으로 출력
        #[arg(long)]
        progress_json: bool,
    },

    /// 무설치 프로그램의 이전 백업으로 되돌림
    Rollback {
        /// 안정적 프로그램 ID
        id: String,
        /// 복원할 백업 ID (생략 시 가장 최근 백업)
        #[arg(long)]
        backup: Option<String>,
        /// 실제 복원 없이 대상 백업만 확인
        #[arg(long)]
        dry_run: bool,
    },

    /// 직접 수정한 프로그램을 '덮어쓰지 않음' 보호 목록에 추가하거나 해제함
    Protect {
        /// 안정적 프로그램 ID
        id: String,
        /// 보호 해제
        #[arg(long)]
        undo: bool,
        /// 실제 저장 없이 변경 내용만 미리 보기
        #[arg(long)]
        dry_run: bool,
    },

    /// 프로그램의 업데이트 위험 구분 단계를 직접 변경하거나 자동 판정으로 되돌림
    Risk {
        /// 안정적 프로그램 ID
        id: String,
        /// 지정할 단계 (easy, one-by-one, when-needed)
        #[arg(required_unless_present = "reset", conflicts_with = "reset")]
        tier: Option<RiskArg>,
        /// 사용자 지정을 해제하고 자동 판정으로 되돌림
        #[arg(long)]
        reset: bool,
        /// 실제 저장 없이 변경 내용만 미리 보기
        #[arg(long)]
        dry_run: bool,
    },

    /// 업데이트 및 되돌리기 기록을 조회함
    History {
        /// 특정 프로그램 ID로 필터링
        #[arg(long)]
        id: Option<String>,
        /// 최대 출력 개수
        #[arg(long)]
        limit: Option<usize>,
    },

    /// 무설치(포터블) 탐색 폴더를 관리함
    Dirs {
        #[command(subcommand)]
        action: Option<DirsAction>,
    },

    /// 프로그램의 한 줄 메모(200자 이하)를 저장하거나 삭제함
    Note {
        /// 안정적 프로그램 ID
        id: String,
        /// 저장할 한 줄 메모 (200자 이하, --clear와 함께 사용 불가)
        #[arg(required_unless_present = "clear", conflicts_with = "clear")]
        text: Option<String>,
        /// 저장된 메모 삭제
        #[arg(long)]
        clear: bool,
        /// 실제 저장 없이 변경 내용만 미리 보기
        #[arg(long)]
        dry_run: bool,
    },

    /// 출처 모름 묶음에서만 항목을 숨기거나 되돌림(기존 ignore와 분리)
    OriginHide {
        /// 안정적 프로그램 ID
        id: String,
        /// 숨김 해제(출처 모름 묶음에 다시 표시)
        #[arg(long)]
        undo: bool,
        /// 실제 저장 없이 변경 내용만 미리 보기
        #[arg(long)]
        dry_run: bool,
    },

    /// 실행 파일(.exe) 또는 폴더를 무설치 프로그램으로 직접 등록함(이동·실행 없음)
    Register {
        /// 등록할 실행 파일 또는 폴더 경로
        path: String,
        /// 표시 이름 재지정
        #[arg(long)]
        name: Option<String>,
        /// 등록 직후 연결할 GitHub 저장소 (owner/repo)
        #[arg(long)]
        repo: Option<String>,
        /// 실제 저장 없이 변경 내용만 미리 보기
        #[arg(long)]
        dry_run: bool,
    },

    /// 직접 등록한 무설치 프로그램을 AppKeep 목록에서만 해제함(파일 삭제 없음)
    Unregister {
        /// 안정적 프로그램 ID
        id: String,
        /// 실제 저장 없이 변경 내용만 미리 보기
        #[arg(long)]
        dry_run: bool,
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

#[derive(Debug, Clone, Copy, ValueEnum)]
enum SourceArg {
    Github,
    Winget,
    Both,
    Unmanaged,
    Npm,
    Uv,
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
        }
    }
}

#[derive(Serialize)]
struct ScanOutput {
    schema_version: &'static str,
    scanned_at: String,
    checked_at: Option<String>,
    winget_error: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    tool_scan_errors: Vec<ToolScanError>,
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
struct HistoryOutput {
    schema_version: &'static str,
    returned: usize,
    entries: Vec<appkeep_core::update::HistoryRecord>,
}

#[derive(Serialize)]
struct RollbackOutput {
    schema_version: &'static str,
    dry_run: bool,
    app_id: String,
    backup: appkeep_core::update::BackupRecord,
    #[serde(skip_serializing_if = "Option::is_none")]
    history_warning: Option<String>,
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
            let (snapshot, warnings) = scan_inventory_with_paths(&paths, &config, Utc::now()).await;
            for w in &warnings {
                eprintln!("경고: {w}");
            }
            for e in &snapshot.tool_scan_errors {
                eprintln!("경고: {}", text::tool_scan_error_text(e));
            }
            inv_store.save(&snapshot)?;
            let mut summary = status::summarize(&snapshot.apps);
            let list_failed =
                snapshot.winget_error.is_some() || !snapshot.tool_scan_errors.is_empty();
            if list_failed && summary.partial_failures == 0 {
                summary.partial_failures = 1;
            }
            if cli.json {
                print_json(&ScanOutput {
                    schema_version: SCHEMA_VERSION,
                    scanned_at: snapshot.scanned_at,
                    checked_at: snapshot.checked_at,
                    winget_error: snapshot.winget_error.clone(),
                    tool_scan_errors: snapshot.tool_scan_errors,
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
            Ok(if list_failed {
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
            for e in &snapshot.tool_scan_errors {
                eprintln!("경고: {}", text::tool_scan_error_text(e));
            }
            warn_security_lookups(&snapshot.apps);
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
                    tool_scan_errors: snapshot.tool_scan_errors,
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
                    print_app_line(app, false);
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
            unknown_origin,
            status: status_arg,
            security,
            source,
            risk,
            query,
            limit,
        } => {
            let mut snapshot = inv_store.load()?.ok_or_else(|| {
                AppKeepError::InvalidInput("인벤토리가 없음. 먼저 scan 또는 check를 실행하세요".into())
            })?;
            hydrate_snapshot_for_view(&paths, &config, &mut snapshot);
            let total_in_inventory = snapshot.apps.len();
            let summary = status::summarize(&snapshot.apps);

            let security_lookup_failed = security && warn_security_lookups(&snapshot.apps);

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
            let risk_filter = risk.map(UpdateRiskTier::from);
            let q_lower = query.map(|q| q.to_lowercase());

            let mut filtered: Vec<AppEntry> = base_apps
                .into_iter()
                .filter(|app| {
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
                    if let Some(rt) = risk_filter
                        && app.update_risk.tier != rt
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
                        let hay_note = app.note.as_deref().unwrap_or("").to_lowercase();
                        if !hay_name.contains(q)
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
            let has_outdated = outdated && filtered.iter().any(|a| a.status == AppStatus::Outdated);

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
                        "출처 모름 {}개 (서명 없음 {} · 확인하지 못함 {} · 서명 있음 {}) | 제외 {}개 (게임 {} · 드라이버 {} · 시스템 구성 요소 {} · 출처를 찾지 않음 {})",
                        u.shown,
                        u.unsigned,
                        u.unchecked,
                        u.signed,
                        u.excluded_total,
                        u.excluded_by_reason.game,
                        u.excluded_by_reason.driver,
                        u.excluded_by_reason.system_component,
                        u.excluded_by_reason.hidden_by_user
                    );
                } else {
                    print_text_summary(&summary, snapshot.checked_at.as_deref());
                }
                for app in &filtered {
                    print_app_line(app, security);
                }
                if filtered.is_empty() {
                    println!("조건에 맞는 프로그램이 없음");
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
                AppKeepError::InvalidInput("인벤토리가 없음. 먼저 scan 또는 check를 실행하세요".into())
            })?;
            hydrate_snapshot_for_view(&paths, &config, &mut snapshot);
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

        Commands::Note {
            id,
            text,
            clear,
            dry_run,
        } => {
            let target_note = if clear { None } else { text.as_deref() };
            let (app, before, after) = set_app_note(&paths, &id, target_note, dry_run)?;
            output_mutation(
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
                cli.json,
                if undo { "origin_show" } else { "origin_hide" },
                dry_run,
                Some(app.id),
                serde_json::json!({ "origin_hidden": before }),
                serde_json::json!({ "origin_hidden": after }),
            )?;
            Ok(EXIT_OK)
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
                        return Err(AppKeepError::InvalidInput(format!(
                            "저장소 형식은 owner/repo여야 함: {r}"
                        )));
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
                let mut cfg = load_config(&paths)?;
                cfg.unlinked.remove(&app.canonical_key);
                cfg.links.insert(app.canonical_key.clone(), repo_full.clone());
                save_config_and_refresh(&paths, &cfg)?;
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
                let tag = if dry_run { " [미리 보기]" } else { "" };
                let label = match outcome {
                    RegisterOutcome::Registered => "등록됨",
                    RegisterOutcome::AlreadyExists => "이미 목록에 있음",
                };
                println!("{label}{tag}: {} ({})", app.name, app.id);
                if let Some(r) = linked_repo {
                    println!("  연결 저장소: {r}");
                }
            }
            Ok(EXIT_OK)
        }

        Commands::Unregister { id, dry_run } => {
            let target = unregister_manual_app(&paths, &id, dry_run)?;
            output_mutation(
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
            asset,
            allow_unverified,
            allow_owner_change,
            allow_protected,
            allow_recent,
            allow_version_mismatch,
            progress_json,
        } => {
            let mut overrides = HashMap::new();
            for spec in asset {
                if let Some((k, v)) = spec.split_once('=') {
                    overrides.insert(k.trim().to_string(), v.trim().to_string());
                } else if ids.len() == 1 {
                    overrides.insert(ids[0].clone(), spec.trim().to_string());
                } else {
                    return Err(AppKeepError::InvalidInput(format!(
                        "여러 프로그램 선택 시 --asset 형식은 <id>=<파일명>이어야 함: {spec}"
                    )));
                }
            }

            if !yes {
                let created = prepare_update_plan(&paths, &ids, &overrides).await?;
                if cli.json {
                    print_json(&created)?;
                } else {
                    println!("업데이트 계획 생성됨: {}", created.plan_id);
                    if created.running_as_admin {
                        println!("주의: 관리자 권한으로 실행 중입니다 — AppKeep을 닫고 일반 권한으로 다시 여는 것을 권장합니다");
                    }
                    if created.fullscreen_active {
                        println!("참고: 전체 화면 앱(게임 등)이 감지됨 — 설치 창이 위로 뜰 수 있음");
                    }
                    for it in &created.items {
                        let asset_text = it
                            .selected_asset
                            .as_ref()
                            .map(|a| format!("{} ({} bytes)", a.name, a.size))
                            .unwrap_or_else(|| it.winget_id.clone().unwrap_or_else(|| "-".into()));
                        println!(
                            "  {} ({}) | {:?} | {} -> {} | {} | 검증: {:?} | 되돌리기: {}",
                            it.app_name,
                            it.app_id,
                            it.method,
                            it.from_version.as_deref().unwrap_or("-"),
                            it.to_version.as_deref().unwrap_or("-"),
                            asset_text,
                            it.verification.kind,
                            if it.can_rollback { "가능" } else { "보장 안 됨" }
                        );
                        if let Some(reason) = &it.blocked_reason {
                            println!("    차단: {reason}");
                        }
                        if let Some(w) = &it.asset_version_warning {
                            println!("    버전 경고: {w}");
                        }
                        if let Some(w) = &it.installer_format_warning {
                            println!("    형식 경고: {w}");
                        }
                    }
                    println!(
                        "실행하려면: appkeep update {} --plan {} --yes",
                        ids.join(" "),
                        created.plan_id
                    );
                }
                return Ok(EXIT_OK);
            }

            let plan_id = plan.expect("clap requires --plan with --yes");
            let loaded_plan = PlanStore::new(paths.plans_dir()).load(&plan_id)?;
            let req_set: HashSet<&str> = ids.iter().map(String::as_str).collect();
            let plan_set: HashSet<&str> = loaded_plan.items.iter().map(|i| i.app_id.as_str()).collect();
            if req_set != plan_set {
                eprintln!("오류: 지정한 프로그램 ID가 계획({plan_id})의 대상 목록과 일치하지 않습니다.");
                if cli.json {
                    print_json(&ErrorOutput {
                        schema_version: SCHEMA_VERSION,
                        error: "계획 대상 불일치",
                        code: EXIT_CONFIRM_REQUIRED,
                    })?;
                }
                return Ok(EXIT_CONFIRM_REQUIRED);
            }

            let cancel = Arc::new(AtomicBool::new(false));
            let cancel_sig = Arc::clone(&cancel);
            let sig_task = tokio::spawn(async move {
                if tokio::signal::ctrl_c().await.is_ok() {
                    cancel_sig.store(true, Ordering::Relaxed);
                    eprintln!("취소 요청됨: 취소 가능한 단계에서 중단합니다...");
                }
            });
            let progress = move |ev: UpdateProgressEvent| {
                if progress_json {
                    if let Ok(line) = serde_json::to_string(&ev) {
                        eprintln!("{line}");
                    }
                } else {
                    eprintln!("[{} · {}] {}", ev.app_name, ev.stage, ev.message);
                }
            };
            let run = execute_update_plan(
                &paths,
                &plan_id,
                &UpdateExecuteOptions {
                    allow_unverified,
                    allow_owner_change,
                    allow_protected,
                    allow_recent,
                    allow_version_mismatch,
                },
                cancel,
                Some(&progress),
            )
            .await?;
            sig_task.abort();

            if cli.json {
                print_json(&run)?;
            } else {
                println!(
                    "업데이트 결과 ({}): 성공 {} · 재부팅 필요 {} · 취소 {} · 확인 불가 {} · 실패 {}",
                    run.plan_id,
                    run.succeeded,
                    run.reboot_required,
                    run.user_cancelled,
                    run.needs_verification,
                    run.failed
                );
                for r in &run.results {
                    println!(
                        "  {} ({}): {:?} — {}",
                        r.app_name, r.app_id, r.outcome, r.reason
                    );
                    if let Some(next) = &r.next_action {
                        println!("    다음 조치: {next}");
                    }
                    for p in &r.preserved_config_files {
                        println!(
                            "    설정 유지: {} (새 기본 파일: {})",
                            p.relative_path, p.new_default_path
                        );
                    }
                }
                for w in &run.history_warnings {
                    println!("경고: {w}");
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
            } else if run.user_cancelled > 0 {
                EXIT_CONFIRM_REQUIRED
            } else if run.reboot_required > 0 {
                EXIT_REBOOT_REQUIRED
            } else {
                EXIT_OK
            };
            Ok(exit_code)
        }

        Commands::Rollback {
            id,
            backup,
            dry_run,
        } => {
            if dry_run {
                let all = update_backup::list_backups_for_app(&paths.backups_dir(), &id);
                let active: Vec<_> = all
                    .iter()
                    .filter(|b| b.rolled_back_at.is_none())
                    .collect();
                let target_bk = if active.is_empty() {
                    if let Some(req_id) = backup.as_deref()
                        && all
                            .iter()
                            .any(|b| b.backup_id == req_id && b.rolled_back_at.is_some())
                    {
                        return Err(AppKeepError::InvalidInput(format!(
                            "이미 되돌리기를 완료한 백업입니다: {req_id}"
                        )));
                    }
                    return Err(AppKeepError::NotFound(format!("되돌릴 백업이 없음: {id}")));
                } else if let Some(req_id) = backup.as_deref() {
                    let found = all
                        .iter()
                        .find(|b| b.backup_id == req_id)
                        .ok_or_else(|| {
                            AppKeepError::NotFound(format!("되돌릴 백업을 찾지 못함: {req_id}"))
                        })?;
                    if found.rolled_back_at.is_some() {
                        return Err(AppKeepError::InvalidInput(format!(
                            "이미 되돌리기를 완료한 백업입니다: {req_id}"
                        )));
                    }
                    if found.backup_id != active[0].backup_id {
                        return Err(AppKeepError::InvalidInput(format!(
                            "파일 섞임을 막기 위해 가장 최근 백업({})부터 차례로만 되돌릴 수 있습니다.",
                            active[0].backup_id
                        )));
                    }
                    found.clone()
                } else {
                    active[0].clone()
                };
                if cli.json {
                    print_json(&RollbackOutput {
                        schema_version: SCHEMA_VERSION,
                        dry_run: true,
                        app_id: id,
                        backup: target_bk,
                        history_warning: None,
                    })?;
                } else {
                    println!(
                        "되돌리기 미리 보기: {} -> {} ({})",
                        target_bk.app_name,
                        target_bk.from_version.as_deref().unwrap_or("-"),
                        target_bk.backup_id
                    );
                }
                return Ok(EXIT_OK);
            }

            let outcome = rollback_app(&paths, &id, backup.as_deref())?;
            if cli.json {
                print_json(&RollbackOutput {
                    schema_version: SCHEMA_VERSION,
                    dry_run: false,
                    app_id: id,
                    backup: outcome.backup,
                    history_warning: outcome.history_warning,
                })?;
            } else {
                println!(
                    "되돌리기 완료: {} (백업 {})",
                    outcome.backup.app_name, outcome.backup.backup_id
                );
                if let Some(w) = outcome.history_warning {
                    println!("경고: {w}");
                }
            }
            Ok(EXIT_OK)
        }

        Commands::Protect { id, undo, dry_run } => {
            let app = find_app_in_inventory(&inv_store, &id)?;
            let before = serde_json::json!({ "protected": app.protected });
            let after = serde_json::json!({ "protected": !undo });
            if !dry_run {
                if undo {
                    config.protected.remove(&app.canonical_key);
                } else {
                    config.protected.insert(app.canonical_key.clone());
                }
                save_config_and_refresh(&paths, &config)?;
            }
            output_mutation(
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
                match next_override {
                    Some(t) => {
                        config.risk_overrides.insert(app.canonical_key.clone(), t);
                    }
                    None => {
                        config.risk_overrides.remove(&app.canonical_key);
                    }
                }
                save_config_and_refresh(&paths, &config)?;
            }
            output_mutation(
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
            if cli.json {
                print_json(&HistoryOutput {
                    schema_version: SCHEMA_VERSION,
                    returned: entries.len(),
                    entries,
                })?;
            } else if entries.is_empty() {
                println!("업데이트 기록이 없습니다.");
            } else {
                for e in entries {
                    println!(
                        "{} | {} ({}) | {} | {:?} — {}",
                        e.timestamp,
                        e.app_name,
                        e.app_id,
                        e.method,
                        e.outcome,
                        e.message
                    );
                }
            }
            Ok(EXIT_OK)
        }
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

fn print_app_line(app: &AppEntry, show_security_level: bool) {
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
    let risk_src = if app.update_risk.source == RiskSource::User {
        " · 직접 지정"
    } else {
        ""
    };
    let security_note = if show_security_level {
        format!(" | 보안: {}", text::security_label(&app.security))
    } else if app.security.fixed_by_update.is_some() {
        " | 보안 수정".to_string()
    } else {
        String::new()
    };
    println!(
        "[{}] {}{} ({}) | {} -> {} | {:?} | 구분: {}{} ({}){}{}",
        status_label(app.status),
        app.name,
        disambig,
        app.id,
        inst,
        latest,
        app.management,
        core_risk::tier_label(app.update_risk.tier),
        risk_src,
        app.update_risk.reason,
        security_note,
        owner_note
    );
}

/// 보안 자료 조회 실패를 표준 오류에 알린다. 업데이트 확인 결과와 종료 코드는 바꾸지 않는다.
fn warn_security_lookups(apps: &[AppEntry]) -> bool {
    let failed = apps
        .iter()
        .flat_map(|a| &a.security.lookups)
        .filter(|l| l.error.is_some() || l.status == LookupStatus::Failed)
        .map(|l| text::source_label(l.source))
        .collect::<std::collections::BTreeSet<_>>();
    if !failed.is_empty() {
        eprintln!(
            "경고: 보안 자료 일부를 조회하지 못함 ({}). 이전 자료가 있으면 확인 시각과 함께 표시함",
            failed.iter().copied().collect::<Vec<_>>().join(", ")
        );
    }
    let pending = apps
        .iter()
        .filter(|a| a.security.no_information_reason == Some(NoInformationReason::Pending))
        .count();
    if pending > 0 {
        eprintln!("참고: 보안 자료 조회가 남은 프로그램 {pending}개는 다음 check에서 이어서 조회함");
    }
    !failed.is_empty()
}

fn print_app_detail(app: &AppEntry) {
    let disambig = app
        .disambiguator
        .as_deref()
        .map(|d| format!(" [{d}]"))
        .unwrap_or_default();
    let risk_src = if app.update_risk.source == RiskSource::User {
        "직접 지정"
    } else {
        "자동"
    };
    println!("{}{} ({})", app.name, disambig, app.id);
    println!("상태: {} — {}", status_label(app.status), text::status_reason_text(app));
    text::print_security(app);
    println!(
        "업데이트 구분: {} [{}] — {}",
        core_risk::tier_label(app.update_risk.tier),
        risk_src,
        app.update_risk.reason
    );
    println!(
        "버전: {} -> {}",
        app.installed_version_raw.as_deref().unwrap_or("-"),
        app.latest_version_raw.as_deref().unwrap_or("-")
    );
    println!("관리 출처: {:?}", app.management);
    text::print_package(app);
    if let Some(gh) = &app.github {
        println!("GitHub 저장소: {} ({})", gh.full_name, gh.html_url);
        if let Some(archived) = gh.archived {
            println!(
                "보관 여부: {}",
                if archived { "보관됨 (archived)" } else { "보관 안 됨" }
            );
        }
        if gh.owner_changed || gh.repo_renamed {
            println!(
                "변경 감지: {} -> {} (소유자 변경={}, 이름 변경={})",
                gh.original_full_name.as_deref().unwrap_or("-"),
                gh.full_name,
                gh.owner_changed,
                gh.repo_renamed
            );
        }
        println!("연결 근거: {}", origin_evidence_label(app.origin.evidence_code));
    } else if app.origin.evidence_code != OriginEvidenceCode::None {
        println!("출처 근거: {}", origin_evidence_label(app.origin.evidence_code));
    }
    if let Some(sig) = &app.signature {
        println!("서명한 회사: {} (서명은 만든 곳을 확인하는 정보)", signature_label(sig));
    }
    println!(
        "설치 날짜: {}",
        app.installed_at.as_deref().unwrap_or("확인 안 됨")
    );
    println!(
        "처음 발견 날짜: {}",
        app.first_seen_at
            .as_deref()
            .unwrap_or("이 기능이 생긴 뒤부터 기록")
    );
    if let Some(note) = &app.note {
        println!("메모: {note}");
    }
    if !app.origin_candidates.is_empty() {
        println!("출처 후보 (미확정):");
        for cand in &app.origin_candidates {
            let target = cand
                .github_repo
                .as_deref()
                .or(cand.download_site.as_deref())
                .unwrap_or("알 수 없음");
            let reasons = cand
                .reasons
                .iter()
                .map(format_origin_match_reason)
                .collect::<Vec<_>>()
                .join(", ");
            println!("  {} ({}) — {}", cand.file_name, target, reasons);
        }
    }
    for desc in &app.descriptions {
        let src_label = match desc.source.as_str() {
            "github_repo_description" => "GitHub 저장소 소개 (외부 원문)",
            "winget_package_description" => "winget 패키지 설명 (외부 원문)",
            other => other,
        };
        println!("소개 [{src_label}]: {}", desc.content);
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

fn signature_label(sig: &SignatureInfo) -> String {
    match sig.status {
        SignatureStatus::Valid => sig.signer.clone().unwrap_or_else(|| "서명 있음".to_string()),
        SignatureStatus::Unsigned => "서명 없음".to_string(),
        SignatureStatus::Unchecked => {
            let suffix = match sig.reason_code {
                Some(SignatureReasonCode::NoExecutable) => "실행 파일 없음",
                Some(SignatureReasonCode::FileMissing) => "파일 없음",
                Some(SignatureReasonCode::SignatureNotValid) => "서명 상태 미충족",
                Some(SignatureReasonCode::VerifyError) => "확인 오류",
                Some(SignatureReasonCode::UnsupportedPlatform) => "미지원 환경",
                None => "",
            };
            if suffix.is_empty() {
                "확인하지 못함".to_string()
            } else {
                format!("확인하지 못함 ({suffix})")
            }
        }
    }
}

fn origin_evidence_label(code: OriginEvidenceCode) -> &'static str {
    match code {
        OriginEvidenceCode::UserManual => "직접 연결",
        OriginEvidenceCode::RegistryUrl => "설치 정보 주소",
        OriginEvidenceCode::RegistryOwnerUrl => "설치 정보 제작자 주소",
        OriginEvidenceCode::ZoneIdentifier => "실행 파일 다운로드 출처",
        OriginEvidenceCode::DownloadsZoneIdentifier => "이전 다운로드 파일 출처",
        OriginEvidenceCode::WingetPackage => "winget 패키지",
        OriginEvidenceCode::SiteZoneIdentifier => "다운로드 사이트 기록 (미확정)",
        OriginEvidenceCode::SiteRegistryUrl => "설치 정보 사이트 주소 (미확정)",
        OriginEvidenceCode::OriginRecordCandidate => "출처 기록 후보 (미확정)",
        OriginEvidenceCode::NpmGlobalFolder => "npm 전역 설치 폴더",
        OriginEvidenceCode::UvToolReceipt => "uv 도구 설치 기록",
        OriginEvidenceCode::None => "기록 없음",
    }
}

fn format_origin_match_reason(reason: &OriginMatchReason) -> String {
    match reason {
        OriginMatchReason::ArchiveInnerExeAndVersion {
            file_name,
            inner_exe,
            version,
        } => format!("{file_name} 내부 실행 파일({inner_exe}) 및 버전({version}) 일치"),
        OriginMatchReason::ArchiveInnerExe {
            file_name,
            inner_exe,
        } => format!("{file_name} 내부 실행 파일({inner_exe}) 일치"),
        OriginMatchReason::FolderNameExact {
            file_name,
            folder_name,
        } => format!("폴더 이름({folder_name})과 파일 이름({file_name}) 일치"),
        OriginMatchReason::FileNameAndVersion { file_name, version } => {
            format!("파일 이름({file_name}) 및 버전({version}) 일치")
        }
        OriginMatchReason::FileNameNormalized { file_name } => {
            format!("파일 이름({file_name}) 일치")
        }
    }
}

#[allow(dead_code)]
fn exclusion_label(reason: UnknownOriginExclusion) -> &'static str {
    match reason {
        UnknownOriginExclusion::Game => "게임",
        UnknownOriginExclusion::Driver => "드라이버",
        UnknownOriginExclusion::SystemComponent => "시스템 구성 요소",
        UnknownOriginExclusion::HiddenByUser => "출처를 찾지 않음",
    }
}
