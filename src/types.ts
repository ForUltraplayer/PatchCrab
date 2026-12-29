/**
 * @file types.ts
 * @brief patchcrab-core JSON 출력과 1:1 대응하는 프런트엔드 타입 정의
 */
import type { CloseView } from "./components/CloseRunning.tsx";
import type { Language } from "./languages.ts";

export type { Language };
export type LanguageSetting = Language | "system";

/** 언어 파일의 `core.<code>` 문장에 넣을 값. 값 자체가 다른 문장일 수 있다. */
export interface Message {
  code: string;
  params?: Record<string, number | string | Message>;
}

export type AppStatus =
  | "outdated"
  | "recent"
  | "needs_check"
  | "up_to_date"
  | "untracked"
  | "ignored";
export type SourceKind = "registry" | "winget" | "portable" | "npm" | "uv" | SystemManager;
/** 배포판의 패키지 관리자(Linux) */
export type SystemManager = "apt" | "flatpak" | "snap";
export type ManagementChannel = "github" | "winget" | "both" | "unmanaged" | "npm" | "uv" | SystemManager;
export type StatusCode =
  | "security_fix_no_wait"
  | "package_update_available"
  | "package_recent"
  | "package_up_to_date"
  | "package_not_public"
  | "package_not_checked"
  | "package_check_failed"
  | "package_version_unreadable";
export type LookupError =
  | "network"
  | "timeout"
  | "rate_limited"
  | "http_error"
  | "not_found"
  | "invalid_response"
  | "too_large";

export type PackageManager = "npm" | "uv";
export type PackageOrigin =
  | "public_registry"
  | "unconfirmed"
  | "git"
  | "local_path"
  | "direct_url"
  | "other_index"
  | "version_not_found"
  | "unreadable";
export type CommandUnavailable = "custom_install_options" | "unsafe_text";

export interface PackageInfo {
  manager: PackageManager;
  name: string;
  origin: PackageOrigin;
  latest_version?: string | null;
  published_at?: string | null;
  age_days?: number | null;
  checked_at?: string | null;
  lookup_error?: LookupError | null;
  update_command?: string | null;
  command_unavailable?: CommandUnavailable | null;
}

export interface ToolScanError {
  manager: PackageManager;
  code: "command_failed" | "timeout" | "invalid_output";
}

export interface SystemScanError {
  manager: SystemManager;
  code: ToolScanError["code"];
}

export type SecurityLevel =
  | "known_exploited"
  | "vulnerable"
  | "maker_stated_fix"
  | "advisory_needs_check"
  | "no_information";
export type Severity = "unknown" | "low" | "medium" | "high" | "critical";
export type SecuritySource = "npm_advisory" | "pypi" | "github_advisory" | "cisa_kev" | "nvd";
export type NoInformationReason = "not_covered" | "no_data" | "failed" | "pending";
export type Applicability = "affected" | "needs_check";
export type NeedsCheckReason =
  | "range_unreadable"
  | "installed_version_unreadable"
  | "other_package"
  | "no_version_data";
export type FixState = "fixed_by_update" | "not_fixed_by_update" | "unknown";

export interface SecurityFinding {
  id: string;
  cve_ids: string[];
  ghsa_ids: string[];
  source: SecuritySource;
  severity: Severity;
  applicability: Applicability;
  needs_check_reason?: NeedsCheckReason | null;
  known_exploited: boolean;
  title?: UntrustedText | null;
  vulnerable_range?: UntrustedText | null;
  fixed_versions: string[];
  fix_state: FixState;
  url?: string | null;
  checked_at?: string | null;
}

export interface SecurityLookup {
  source: SecuritySource;
  status: "found" | "no_data" | "failed" | "pending";
  checked_at?: string | null;
  stale?: boolean;
  error?: LookupError | null;
  remaining?: number;
}

export interface SecurityInfo {
  level: SecurityLevel;
  severity: Severity;
  no_information_reason?: NoInformationReason | null;
  findings: SecurityFinding[];
  maker_statement?: { version: string; mentioned_ids: string[] } | null;
  lookups: SecurityLookup[];
  /** 받을 수 있는 업데이트로 해결되는 확인된 취약점의 단계. 목록의 "보안 수정" 표시는 이 값만 쓴다. */
  fixed_by_update?: "known_exploited" | "vulnerable" | null;
}
export type UpdateRiskTier = "easy" | "one_by_one" | "when_needed";
export type RiskSource = "auto" | "user";

export interface UpdateRiskInfo {
  tier: UpdateRiskTier;
  /** 분류 정보가 없어 `tier`를 기본값으로 둔 상태. "영향 모름"으로 표시한다. */
  unclassified?: boolean;
  reason: string;
  reason_i18n?: Message | null;
  source: RiskSource;
  auto_tier?: UpdateRiskTier | null;
  auto_reason?: string | null;
  auto_reason_i18n?: Message | null;
}

export type LinkEvidence =
  | { kind: "user_manual" }
  | { kind: "registry_url"; field: string; url: string }
  | { kind: "registry_owner_url"; field: string; url: string }
  | { kind: "zone_identifier"; file_path: string; url: string }
  | { kind: "downloads_zone_identifier"; archive_path: string; url: string }
  | { kind: "app_image_update"; file_path: string; url: string };

export type SignatureStatus = "valid" | "unsigned" | "unchecked";
export type SignatureReasonCode =
  | "no_executable"
  | "file_missing"
  | "signature_not_valid"
  | "verify_error"
  | "unsupported_platform";

export interface SignatureInfo {
  status: SignatureStatus;
  signer?: string | null;
  reason_code?: SignatureReasonCode | null;
}

export type SiteOriginEvidence =
  | { code: "zone_identifier"; file_path: string }
  | { code: "registry_url"; field: string };

export interface SiteOrigin {
  host: string;
  url: string;
  evidence: SiteOriginEvidence;
}

export type OriginMatchReason =
  | { code: "archive_inner_exe_and_version"; file_name: string; inner_exe: string; version: string }
  | { code: "archive_inner_exe"; file_name: string; inner_exe: string }
  | { code: "folder_name_exact"; file_name: string; folder_name: string }
  | { code: "file_name_and_version"; file_name: string; version: string }
  | { code: "file_name_normalized"; file_name: string };

export interface OriginCandidate {
  file_name: string;
  github_repo?: string | null;
  download_site?: string | null;
  download_url?: string | null;
  referrer_url?: string | null;
  first_seen_at: string;
  extracted_version?: string | null;
  reasons: OriginMatchReason[];
}

export type OriginKind = "github" | "winget" | "npm" | "uv" | SystemManager | "site" | "candidate" | "none";
export type OriginEvidenceCode =
  | "user_manual"
  | "registry_url"
  | "registry_owner_url"
  | "zone_identifier"
  | "downloads_zone_identifier"
  | "app_image_update"
  | "winget_package"
  | "npm_global_folder"
  | "uv_tool_receipt"
  | "system_package"
  | "site_zone_identifier"
  | "site_registry_url"
  | "origin_record_candidate"
  | "none";

export interface OriginSummary {
  kind: OriginKind;
  confirmed: boolean;
  repo?: string | null;
  site?: string | null;
  url?: string | null;
  evidence_code: OriginEvidenceCode;
}

export type UnknownOriginExclusion =
  | "game"
  | "driver"
  | "system_component"
  | "hidden_by_user";

export interface ManualAppRegistration {
  executable_path: string;
  install_location?: string | null;
  name?: string | null;
  registered_at: string;
}

export type RegisterOutcome = "registered" | "already_exists";

export interface RepoLink {
  owner: string;
  repo: string;
  full_name: string;
  html_url: string;
  original_full_name: string | null;
  owner_changed: boolean;
  repo_renamed: boolean;
  /** 이름은 같지만 GitHub의 저장소 번호가 달라짐 */
  repo_replaced?: boolean;
  archived?: boolean | null;
  evidence: LinkEvidence;
  /** 한 저장소에 패키지가 여럿일 때 비교하도록 고른 패키지 */
  package?: string | null;
  packages?: string[];
}

export interface UntrustedText {
  untrusted: boolean;
  warning: string;
  source: string;
  content: string;
}

export interface ReleaseAsset {
  name: string;
  size: number;
  download_url: string;
  digest?: string | null;
  content_type?: string | null;
}

export interface DownloadArchiveEntry {
  id: string;
  file_name: string;
  archive_path: string;
  size_bytes: number;
  extracted_version: string | null;
  github_full_name: string;
  source_url: string;
  latest_version: string | null;
  latest_release_url: string | null;
  has_update: boolean;
}

export interface ReleaseInfo {
  tag_name: string;
  display_version: string;
  name: string | null;
  published_at: string | null;
  age_days: number | null;
  prerelease: boolean;
  html_url: string;
  release_notes: UntrustedText | null;
  assets?: ReleaseAsset[];
  file_version?: string | null;
}

/** 배포판 패키지 하나의 설치 정보와 업데이트 확인 결과 */
export interface SystemPackage {
  manager: SystemManager;
  name: string;
  branch?: string | null;
  arch?: string | null;
  user_install: boolean;
  origin?: string | null;
  available_version?: string | null;
  revision?: string | null;
  available_revision?: string | null;
  held: boolean;
  phased: boolean;
  auto_update: boolean;
  waiting_for_close: boolean;
  essential: boolean;
  /** 저장소가 아니라 받은 `.deb`로 설치함 */
  local: boolean;
  index_time?: string | null;
  checked_at?: string | null;
}

export interface WingetInfo {
  package_id: string;
  installed_version: string | null;
  available_version: string | null;
  source: string | null;
  local_identifier: string | null;
  installed_scope?: string | null;
  installer_category?: string | null;
  /** 업데이트할 버전의 패키지 정보에서 읽은 값. 아직 읽지 않았으면 없다. */
  upgrade_behavior?: UpgradeBehavior | null;
  /** 업데이트 명령과 같은 조회로 설치본을 찾았는지 */
  found_by_id?: boolean | null;
  /** 사용자가 확정한 ID이면 설치본과 대조한 결과 */
  confirmed_match?: WingetMatch | null;
}

/** winget이 업데이트할 때 기존 버전을 다루는 방식 */
export type UpgradeBehavior = "install" | "uninstall_previous" | "may_uninstall_previous" | "deny" | "unknown";

export type WingetMatch = "matched" | "not_matched" | "check_failed";

export interface WingetCandidate {
  package_id: string;
  name: string;
  catalog_version: string | null;
  match: WingetMatch;
  available_version: string | null;
  catalog_older: boolean;
  other_edition: boolean;
}

export interface WingetCandidateReport {
  query: string;
  candidates: WingetCandidate[];
  unchecked: number;
}

export interface VersionEvidence {
  code: "release_digest";
  repo: string;
  tag: string;
  file_name: string;
}

export interface ReceivedFile {
  reason: "installer" | "same_repo" | "same_product" | "same_release_file";
  program_id?: string | null;
}

export interface ReceivedCopy {
  id: string;
  file_name: string;
  path: string;
  version: string | null;
}

export type UninstallMethod = "registered" | "msi" | "winget" | "recycle_bin" | "tool_command" | SystemManager;

export interface AutostartEntry {
  kind: "run_key" | "startup_folder" | "scheduled_task" | "service";
  name: string;
}

export interface UninstallPlan {
  plan_id: string;
  app_id: string;
  app_name: string;
  version: string | null;
  location: string | null;
  method: UninstallMethod | null;
  command: string | null;
  target_path: string | null;
  /** 이 프로그램이 있어야 동작하여 함께 지워지는 apt 패키지 */
  also_removed?: string[];
  files: string[];
  file_count: number;
  total_bytes: number;
  other_programs: string[];
  can_restore: boolean;
  requires_admin: boolean;
  running_processes: string[];
  running_unknown?: boolean;
  close_block?: CloseBlock | null;
  running?: RunningProcess[];
  autostart: AutostartEntry[];
  block_code: string | null;
  blocked_reason: string | null;
  blocked_reason_i18n?: Message | null;
}

export interface UninstallResult {
  app_id: string;
  app_name: string;
  outcome: HistoryOutcome;
  reason: string;
  reason_i18n?: Message | null;
  next_action: string | null;
  next_action_i18n?: Message | null;
  remaining_autostart: AutostartEntry[];
  history_warning?: string | null;
  history_warning_i18n?: Message | null;
}

export interface UninstallPayload extends CheckPayload {
  result: UninstallResult;
}

export interface RepoCandidate {
  full_name: string;
  owner: string;
  html_url: string;
  description: string | null;
  stars: number;
  updated_at: string | null;
  latest_release_date: string | null;
  latest_release_tag?: string | null;
  publisher_matched?: boolean;
  version_matched?: boolean;
  strong_match: boolean;
  match_reason: string;
  match_reason_i18n?: Message | null;
  confidence: number;
}

export interface CheckMeta {
  checked_at: string | null;
  from_cache: boolean;
  stale_due_to_rate_limit: boolean;
  rate_limit_reset_at: string | null;
  error: string | null;
  error_i18n?: Message | null;
}

export interface AppEntry {
  id: string;
  canonical_key: string;
  name: string;
  publisher: string | null;
  installed_version_raw: string | null;
  installed_version_display: string | null;
  /** 설치한 릴리스의 버전을 설치 버전으로 쓸 때, 프로그램이 등록한 버전 */
  own_version?: string;
  latest_version_raw: string | null;
  latest_version_display: string | null;
  status: AppStatus;
  status_reason: string;
  status_reason_i18n?: Message | null;
  /** 이번 조회에 실패해 이전 결과로 상태를 정했으면 그 결과를 확인한 시각 */
  earlier_result_at?: string | null;
  management: ManagementChannel;
  sources: SourceKind[];
  install_location: string | null;
  executable_path: string | null;
  display_icon: string | null;
  registry_arp_id: string | null;
  winget: WingetInfo | null;
  github: RepoLink | null;
  release: ReleaseInfo | null;
  candidates: RepoCandidate[];
  ignored: boolean;
  skipped_version: string | null;
  suggest_checked_at?: string | null;
  suggest_eligible?: boolean;
  disambiguator?: string | null;
  disambiguator_i18n?: Message | null;
  protected?: boolean;
  modified_warning?: string | null;
  modified_warning_i18n?: Message | null;
  update_risk?: UpdateRiskInfo;
  installed_at?: string | null;
  first_seen_at?: string | null;
  signature?: SignatureInfo | null;
  origin?: OriginSummary;
  origin_site?: SiteOrigin | null;
  origin_candidates?: OriginCandidate[];
  note?: string | null;
  descriptions?: UntrustedText[];
  origin_hidden?: boolean;
  unknown_origin_exclusion?: UnknownOriginExclusion | null;
  manual_registered?: boolean;
  system_package?: SystemPackage | null;
  package?: PackageInfo | null;
  security?: SecurityInfo;
  status_code?: StatusCode | null;
  version_evidence?: VersionEvidence | null;
  downloads_file?: "installer" | "program" | null;
  received_file?: ReceivedFile | null;
  received_copies?: ReceivedCopy[];
  /** 이 프로그램 자신. 실행 중인 자신은 바꿀 수 없어 업데이트하지 않는다. */
  itself?: boolean;
  no_update_file?: boolean;
  executable_version?: { version: string; same_product: boolean } | null;
  install_scope?: InstallScopeInfo;
  install_health?: InstallHealth | null;
  /** 같은 winget 패키지의 새 버전이 다른 항목으로 설치되어 있음 */
  superseded_by?: { app_id: string; name: string; version: string | null } | null;
  /** 사용자가 winget 연결을 끊음. 다시 연결할 때 `unlinked_winget_id`를 쓴다. */
  winget_unlinked?: boolean;
  unlinked_winget_id?: string | null;
  /** 직접 연결한 GitHub 저장소를 먼저 쓰느라 쓰지 않는 winget 패키지 */
  other_winget?: WingetInfo | null;
  /** 등록 정보에 설치 폴더가 없어 다른 근거로 찾은 폴더. `install_location`이 있으면 없다. */
  found_location?: FoundLocation | null;
  /** 설치 이유, PatchCrab으로 설치한 정보, 설치한 뒤 바꾼 설정 */
  setup?: AppSetup | null;
  pin?: PinStatus | null;
  check_meta: CheckMeta;
}

export type PinState = "current" | "update_available" | "security_fix" | "mismatch";

/** 사용자가 고정한 버전과 지금 상태 */
export interface PinStatus {
  tag?: string | null;
  version: string;
  pinned_at: string;
  reason?: string | null;
  state: PinState;
  /** 설치된 버전이 고정한 버전과 같음 */
  matches: boolean;
}

/** 릴리스 목록의 버전 하나. `tag`로 릴리스를 고른다. */
export interface ReleaseChoice {
  tag: string;
  version: string;
  published_at: string | null;
  age_days: number | null;
  prerelease: boolean;
  /** 이 PC에서 쓸 수 있는 배포 파일이 있음 */
  usable: boolean;
  has_digest: boolean;
  package?: string | null;
  relation?: "older" | "installed" | "newer" | null;
  html_url: string;
}

export interface ReleaseListing {
  schema_version: string;
  repo: string;
  app_id?: string | null;
  installed_version?: string | null;
  page: number;
  has_more: boolean;
  hidden_prereleases: number;
  releases: ReleaseChoice[];
}

/** 최신이 아닌 버전으로 업데이트할 때 보내는 값 */
export interface VersionRequest {
  tag: string;
  pin: boolean;
}

export interface InstallFailure {
  code:
    | "missing_component"
    | "disk_full"
    | "access_denied"
    | "installer_busy"
    | "other_version_installed"
    | "blocked_by_policy"
    | "system_not_supported"
    | "damaged_installer"
    | "stated_by_installer";
  /** 먼저 설치해야 하는 구성 요소. 예: `.NET 11 Desktop Runtime (x64)` */
  component?: string | null;
  component_url?: string | null;
  /** 근거로 삼은 설치 로그의 한 줄(외부 프로그램이 쓴 글) */
  detail?: string | null;
  source: "exit_code" | "installer_log";
  message: string;
  message_i18n: Message;
  next_action: string;
  next_action_i18n: Message;
}

export interface FoundLocation {
  path: string;
  source: "display_icon" | "uninstaller" | "start_menu" | "executable";
}

export type SetupKind = "config" | "environment" | "startup" | "command" | "note";

export interface SetupStep {
  id: string;
  recorded_at: string;
  kind: SetupKind;
  text: string;
  source_url?: string | null;
  how_to_revert?: string | null;
}

export interface InstallRecord {
  repo: string;
  tag: string;
  version?: string | null;
  asset: string;
  /** 버전 자리를 `*`로 바꾼 파일 이름 */
  asset_pattern: string;
  sha256?: string | null;
  kind: string;
  location?: string | null;
  installed_at: string;
}

export interface AppSetup {
  reason?: string | null;
  installed?: InstallRecord | null;
  steps?: SetupStep[];
}

export interface ScanSummary {
  total: number;
  outdated: number;
  recent: number;
  needs_check: number;
  up_to_date: number;
  untracked: number;
  ignored: number;
  winget_upgrades: number;
  github_linked: number;
  partial_failures: number;
  suggest_eligible?: number;
  suggest_pending?: number;
  suggest_strong_apps?: number;
  received_files?: number;
  /** 버전을 고정한 프로그램의 수와, 그 가운데 새 버전이 있어도 업데이트하지 않는 수 */
  pinned?: number;
  pinned_outdated?: number;
}

export interface InventorySnapshot {
  schema_version: string;
  scanned_at: string;
  checked_at: string | null;
  min_release_age_days: number;
  winget_error: string | null;
  winget_error_i18n?: Message | null;
  tool_scan_errors?: ToolScanError[];
  system_scan_errors?: SystemScanError[];
  warnings: string[];
  warnings_i18n?: Message[];
  apps: AppEntry[];
  download_archives?: DownloadArchiveEntry[];
}

export interface AppConfig {
  schema_version: string;
  min_release_age_days: number;
  include_prerelease: boolean;
  portable_dirs: string[];
  links: Record<string, string>;
  unlinked: string[];
  ignored: string[];
  skipped_versions: Record<string, string>;
  protected?: string[];
  show_download_archives?: boolean;
  backup_max_count?: number;
  backup_max_mb?: number;
  keep_backups?: boolean;
  risk_overrides?: Record<string, UpdateRiskTier>;
  notes?: Record<string, string>;
  origin_hidden?: string[];
  manual_apps?: ManualAppRegistration[];
  winget_ids?: Record<string, string>;
  unlinked_winget?: string[];
  link_packages?: Record<string, string>;
  received_shown?: string[];
  language?: LanguageSetting;
  /** 프로그램별 설치 이유와 설정 기록. 화면에는 `AppEntry.setup`을 쓴다. */
  setups?: Record<string, AppSetup>;
  /** 기본은 꺼짐. 바꿀 때는 `update_settings`가 아니라 `set_background_check`를 부른다. */
  background_check?: BackgroundCheck;
}

export type Platform = "windows" | "linux";

export interface InitialPayload {
  config: AppConfig;
  /** 설정과 시스템 언어로 정한 실제 표시 언어 */
  language: Language;
  system_language: Language;
  running_as_admin: boolean;
  /** 로그인한 사용자와 다른 계정으로 실행 중임 */
  other_account: boolean;
  /** 저장소를 공개한 뒤에만 제보하기 단추를 보여 준다. */
  reports_open: boolean;
  log_dir: string;
  is_official_release: boolean;
  /** 공식 릴리스가 아닌 빌드의 표시(`dev · <커밋>`) */
  build_label: string;
  platform: Platform;
  snapshot: InventorySnapshot | null;
  summary: ScanSummary | null;
}

/** 도중에 꺼진 업데이트나 삭제를 다음에 시작했을 때 확인한 결과 */
export interface Interruption {
  app_id: string;
  app_name: string;
  message: string;
  message_i18n: Message;
}

export interface InterruptedPayload {
  interruption: Interruption;
  snapshot: InventorySnapshot | null;
  summary: ScanSummary | null;
}

export interface DiagnosticsPreview {
  files: { name: string; bytes: number }[];
  total_bytes: number;
  redactions: number;
  apps: string[];
}

export interface CheckPayload {
  snapshot: InventorySnapshot;
  summary: ScanSummary;
}

export interface SuggestPayload extends CheckPayload {
  candidates: RepoCandidate[];
}

export interface BatchSuggestProgress {
  current: number;
  total: number;
  app_id: string;
  app_name: string;
  stage: string;
  message: string;
  message_i18n?: Message | null;
  waiting_secs: number | null;
  strong_found: number;
}

export interface BatchSuggestErrorItem {
  app_id: string;
  app_name: string;
  error: string;
  error_i18n?: Message | null;
}

export interface BatchSuggestItem {
  id: string;
  name: string;
  publisher: string | null;
  installed_version_raw: string | null;
  strong_candidates: RepoCandidate[];
}

export interface BatchSuggestReport {
  eligible: number;
  checked_now: number;
  skipped_cached: number;
  remaining: number;
  strong_apps_found: number;
  cancelled: boolean;
  rate_limited: boolean;
  rate_limit_reset_at: string | null;
  errors: BatchSuggestErrorItem[];
  items: BatchSuggestItem[];
}

export interface BatchSuggestPayload extends CheckPayload {
  report: BatchSuggestReport;
}

export interface BatchLinkInput {
  app_id: string;
  repo: string;
}

export type UpdateMethod = "winget" | "github_installer" | "github_portable" | "github_deb" | "npm" | "uv" | SystemManager;
export type VerificationKind = "github_digest" | "checksum_file" | "none";
export type BlockCode =
  | "own_app"
  | "plan_drifted"
  | "protected_app"
  | "owner_changed"
  | "recent_release"
  | "asset_selection_required"
  | "unverified_asset"
  | "asset_version_mismatch"
  | "asset_version_not_newer"
  | "no_executable_asset"
  | "release_unread"
  | "unsupported_asset_format"
  | "running_process"
  | "service_running"
  | "service_not_stopped"
  | "user_cancelled"
  | "antivirus_blocked"
  | "reboot_required_before_install"
  | "winget_in_use"
  | "winget_install_in_progress"
  | "admin_context_prohibited"
  | "winget_installer_type_mismatch"
  | "admin_required"
  | "uninstalls_previous"
  | "driver_update"
  | "portable_modified"
  | "locale_differs"
  | "winget_upgrade_denied"
  | "winget_package_not_found"
  | "system_changes"
  | "system_conflict"
  | "system_locked"
  | "pinned"
  | "downgrade"
  | "downgrade_unsupported";
export type CloseBlock =
  | "this_app"
  | "parent_program"
  | "windows_component"
  | "driver"
  | "service"
  | "game"
  | "shared_runtime"
  | "other_program"
  | "elevated"
  | "unchecked";
export type ClosePhase = "waiting" | "waiting_answer" | "not_responding" | "no_window";

export interface RunningProcess {
  pid: number;
  started_at: string | null;
  name: string;
  path: string;
  started_by?: string | null;
  close_block?: CloseBlock | null;
  /** Windows 서비스의 프로세스. 창을 닫아서는 끝나지 않는다. */
  is_service?: boolean;
  service_name?: string | null;
  service_display_name?: string | null;
  /** PC를 다시 시작해도 켜짐 */
  service_auto_start?: boolean;
  /** 이 프로세스를 실행한 다른 프로그램 */
  parent_pid?: number | null;
  parent_name?: string | null;
  /** 닫은 뒤 `parent_name`이 곧바로 다시 실행함 */
  respawned?: boolean;
}

/** 등록되어 있으나 없는 파일. 없는 것이 있을 때만 온다. */
export interface InstallHealth {
  /** 프로그램이 등록만 남고 실제로는 없는 것으로 보임 */
  missing_files: boolean;
  missing: { role: "display_icon" | "uninstaller"; path: string }[];
}

/** 새 버전이 기존 항목을 바꾸지 않고 다른 항목으로 설치됨 */
export interface SeparateInstall {
  name: string;
  version: string | null;
  identifier: string;
  package_id: string;
  previous_remains: boolean;
}

export interface CloseProgress {
  app_id: string;
  app_name: string;
  phase: ClosePhase;
  processes: string[];
}

export interface CloseOutcome {
  app_id: string;
  app_name: string;
  closed: boolean;
  close_block: CloseBlock | null;
  phase: ClosePhase | null;
  remaining: RunningProcess[];
  reopen: { path: string; args?: string } | null;
}

/** 성공하지 못한 항목을 실행한 뒤 다시 읽은 설치 상태 */
export type InstallState = "kept" | "changed" | "removed" | "unknown";

export type HistoryOutcome =
  | "succeeded"
  | "reboot_required"
  | "user_cancelled"
  | "needs_verification"
  | "failed"
  | "rolled_back"
  | "uninstalled";

export interface PreservedConfigFile {
  relative_path: string;
  new_default_path: string;
}

export type AssetKind =
  | "installer_exe"
  | "installer_msi"
  | "portable_zip"
  | "portable_exe"
  | "installer_zip"
  | "unsupported_archive"
  | "app_image"
  | "portable_tar"
  | "deb";

export interface AssetChoice {
  name: string;
  size: number;
  download_url: string;
  digest: string | null;
  kind: AssetKind;
  score: number;
  reason: string;
  reason_i18n?: Message[];
}

export interface VerificationInfo {
  kind: VerificationKind;
  expected_sha256: string | null;
  checksum_asset_name: string | null;
  checksum_asset_name_i18n?: Message | null;
  warning: string | null;
  warning_i18n?: Message | null;
}

export interface UpdatePlanItem {
  app_id: string;
  app_name: string;
  from_version: string | null;
  to_version: string | null;
  management: ManagementChannel;
  method: UpdateMethod;
  winget_id: string | null;
  winget_source: string | null;
  release_url?: string | null;
  command?: string | null;
  install_location?: string | null;
  selected_asset: AssetChoice | null;
  asset_candidates: AssetChoice[];
  needs_asset_selection: boolean;
  asset_version_detected?: string | null;
  asset_version_mismatch?: boolean;
  asset_version_not_newer?: boolean;
  asset_version_warning?: string | null;
  asset_version_warning_i18n?: Message | null;
  installer_format_warning?: string | null;
  installer_format_warning_i18n?: Message | null;
  block_code?: BlockCode | null;
  blocked_reason?: string | null;
  blocked_reason_i18n?: Message | null;
  verification: VerificationInfo;
  requires_admin: boolean;
  /** 드라이버를 설치하는 프로그램이라 확인을 거친다. */
  driver?: boolean;
  /** 설치한 뒤 실행 파일이 바뀐 winget 무설치 프로그램 */
  modified_portable?: { file: string; version?: string } | null;
  /** 새 버전에 지금 설치된 언어의 설치 파일이 없음 */
  locale_change?: { installed: string; new: string } | null;
  install_scope?: InstallScope;
  /** 다른 범위로도 설치되어 있어 이 범위만 업데이트함 */
  both_scopes?: boolean;
  scope_warning?: string | null;
  scope_warning_i18n?: Message | null;
  /** 설치 창의 클릭이나 관리자 권한 확인이 필요할 수 있어 먼저 실행한다. */
  needs_attention?: boolean;
  upgrade_behavior?: UpgradeBehavior | null;
  running_processes: string[];
  running_unknown?: boolean;
  close_block?: CloseBlock | null;
  /** 업데이트하는 동안 멈췄다가 다시 켤 서비스 */
  services?: { name: string; display_name: string; process: string }[];
  running?: RunningProcess[];
  can_rollback: boolean;
  owner_changed: boolean;
  owner_change_detail: string | null;
  owner_change_detail_i18n?: Message | null;
  /** 저장소의 지금 소유자를 확인하지 못함 */
  repo_warning?: string | null;
  repo_warning_i18n?: Message | null;
  /** 사용자가 고른 버전으로 바꾸는 항목 */
  switch?: { release: ReleaseInfo; downgrade: boolean; pin: boolean; cautions?: Caution[] } | null;
  is_recent: boolean;
  /** 배포판이 일부 PC부터 나누어 배포하고 있고 이 PC의 차례가 아님 */
  phased?: boolean;
  release_age_days: number | null;
  protected: boolean;
  modified_warning: string | null;
  modified_warning_i18n?: Message | null;
  update_risk?: UpdateRiskInfo;
  fingerprint: string;
}

export interface UpdatePlan {
  schema_version: string;
  plan_id: string;
  created_at: string;
  fullscreen_active: boolean;
  running_as_admin?: boolean;
  /** 관리자 권한으로 이어서 실행할 항목만 모은 계획 */
  for_admin?: boolean;
  other_account?: boolean;
  download?: DownloadEstimate;
  /** 고르지 않았는데 함께 바뀌거나 지워지는 apt 패키지. 지워지면 `to`가 없다. */
  also_changed?: { name: string; from: string | null; to: string | null }[];
  items: UpdatePlanItem[];
}

export type InstallScope = "machine" | "user" | "unknown";

/** 판정에 쓴 근거. 서로 다르면 `scope`는 `unknown`이다. */
export interface InstallScopeInfo {
  scope: InstallScope;
  evidence?: { source: "uninstall_entry" | "winget" | "file_location"; scope: InstallScope }[];
}

/** 실행하기 전에 알 수 있는 다운로드 크기와 모자라는 드라이브 */
export interface DownloadEstimate {
  known_bytes: number;
  unknown_items: number;
  shortages?: { app_id: string; app_name: string; drive: string; needed_bytes: number; free_bytes: number }[];
}

/** 프로그램 하나에 받은 확인 */
export interface ItemConsent {
  allow_unverified: boolean;
  allow_owner_change: boolean;
  allow_protected: boolean;
  allow_recent: boolean;
  allow_phased: boolean;
  allow_version_mismatch: boolean;
  allow_scope_change: boolean;
  allow_uninstall_previous: boolean;
  allow_stop_services: boolean;
  allow_driver_update: boolean;
  allow_overwrite_modified: boolean;
  allow_locale_change: boolean;
  allow_system_changes: boolean;
  allow_downgrade: boolean;
}

/** 프로그램 ID마다 따로 받은 확인. 없는 프로그램은 확인받지 않은 것이다. */
export type UpdateExecuteOptions = Record<string, ItemConsent>;

/** 끝난 항목의 결과별 개수 */
export type OutcomeCounts = Record<Exclude<HistoryOutcome, "rolled_back" | "uninstalled">, number> & {
  /** `failed` 가운데 프로그램이 삭제된 수 */
  removed?: number;
};

export interface UpdateProgressEvent {
  app_id: string;
  app_name: string;
  /** 계획에서 이 항목의 순서(1부터) */
  item_index: number;
  item_total: number;
  completed: OutcomeCounts;
  waiting_for: "installer_window" | "admin_approval" | "leftover_process" | "windows_prompt" | null;
  stage: string;
  /** `stage`를 묶은 단계 */
  phase?: "preparing" | "downloading" | "verifying" | "installing" | "finishing";
  cancellable: boolean;
  /** 앱을 다시 켠 뒤 이전 실행에서 받던 것을 이어받았으면 그때까지 받아 둔 크기 */
  resumed_from?: number | null;
  /** 이 항목에서 받은 크기와 전체 크기 */
  downloaded_bytes: number;
  total_bytes: number | null;
  /** 이번 실행의 모든 항목에서 받은 크기와 전체 크기. winget의 크기는 그 항목을 받기 시작하면 더한다. */
  run_downloaded_bytes?: number;
  run_total_bytes?: number;
  /** 크기를 아직 모르는 항목이 남아 있음 */
  run_total_incomplete?: boolean;
  /** 관리자 권한이 필요할 수 있는 항목. 지금 기다리는 중인지는 `waiting_for`로 구분한다. */
  elevation_needed?: boolean;
  /** winget의 다운로드가 거의 진행되지 않음 */
  download_slow?: boolean;
  stalled_secs?: number | null;
  downloader?: "delivery_optimization" | "wininet" | null;
  /** winget 설정의 `network.downloader`에 넣어 볼 값 */
  downloader_hint?: "wininet" | null;
  message: string;
  message_i18n?: Message | null;
}

export type SignerComparison =
  | { status: "matches"; signer: string }
  | { status: "mismatch"; old_signer: string; new_signer: string }
  | { status: "unsigned_new"; old_signer: string }
  | { status: "not_signed" }
  | { status: "skipped" };

export interface UpdateItemResult {
  app_id: string;
  app_name: string;
  method: UpdateMethod;
  from_version: string | null;
  to_version: string | null;
  verified_version: string | null;
  outcome: HistoryOutcome;
  scope_change?: {
    kind: "moved" | "added";
    from: InstallScope;
    to: InstallScope;
    message: string;
    message_i18n: Message;
  } | null;
  separate_install?: SeparateInstall | null;
  /** 실행 중이라 시작하지 못한 항목에서, 막은 프로세스 */
  blocking_processes?: RunningProcess[];
  /** 거짓이면 같은 이유로 다시 막히므로 다시 시도할 항목에 넣지 않는다. */
  retry_recommended?: boolean;
  /** 보관한 winget 로그 사본의 파일 이름 */
  winget_log?: string | null;
  install_state?: InstallState | null;
  exit_code?: number | null;
  installer_exit_code?: string | null;
  /** 종료 코드와 설치 로그에서 찾은 실패 이유 */
  failure?: InstallFailure | null;
  reinstall_command?: string | null;
  /** 업데이트하는 동안 멈춘 서비스를 되돌린 결과. 다시 켜져 있지 않은 것에만 `warning`이 있다. */
  services?: {
    name: string;
    display_name: string;
    restore: "running" | "gone" | "not_started";
    renamed_to?: string | null;
    warning?: string | null;
    warning_i18n?: Message | null;
  }[];
  block_code?: BlockCode | null;
  reason: string;
  reason_i18n?: Message | null;
  next_action: string | null;
  next_action_i18n?: Message | null;
  artifact_name: string | null;
  sha256: string | null;
  signer_comparison: SignerComparison;
  backup_id: string | null;
  can_rollback: boolean;
  preserved_config_files?: PreservedConfigFile[];
  /** 이전 업데이트에서 넣었지만 새 버전에는 없는 파일. 지우지 않았다. */
  leftover_files?: string[];
}

export interface UpdateRunSummary {
  schema_version: string;
  plan_id: string;
  total: number;
  succeeded: number;
  reboot_required: number;
  user_cancelled: number;
  needs_verification: number;
  failed: number;
  removed?: number;
  /** 멈춘 뒤 실행하지 않은 항목. 실패가 아니다. */
  not_run?: { app_id: string; app_name: string; reason: "stopped" | "cancelled" | "network_lost" }[];
  refresh_error?: string | null;
  refresh_error_i18n?: Message | null;
  history_warnings?: string[];
  history_warnings_i18n?: Message[];
  results: UpdateItemResult[];
}

export interface UpdateRunPayload extends CheckPayload {
  run: UpdateRunSummary;
}

export interface BackupRecord {
  backup_id: string;
  app_id: string;
  app_name: string;
  from_version: string | null;
  created_at: string;
  target_path: string;
  is_single_file: boolean;
  backup_dir: string;
  payload_dir: string;
  size_bytes: number;
  rolled_back_at?: string | null;
  /** npm · uv 도구를 되돌릴 때 다시 설치할 버전 */
  reinstall?: { manager: PackageManager; name: string; version: string; updated_to: string } | null;
}

/** 설정에 보여 주는 백업 하나 */
export interface StoredBackup {
  backup_id: string;
  app_id?: string;
  app_name: string;
  version: string | null;
  created_at: string | null;
  size_bytes: number;
  restorable: boolean;
  leftover: boolean;
}

export interface BackupList {
  total_bytes: number;
  keep_backups: boolean;
  max_count: number;
  max_mb: number;
  over_limit: boolean;
  /** 큰 것부터 */
  backups: StoredBackup[];
}

export interface RemovedBackups {
  removed: StoredBackup[];
  failed: { backup_id: string; app_name: string; message: string; message_i18n: Message }[];
}

export interface HistoryRecord {
  history_id: string;
  app_id: string;
  app_name: string;
  timestamp: string;
  method: string;
  from_version: string | null;
  to_version: string | null;
  artifact_name: string | null;
  sha256: string | null;
  outcome: HistoryOutcome;
  message: string;
  message_i18n?: Message | null;
  next_action: string | null;
  next_action_i18n?: Message | null;
  backup_id: string | null;
  can_rollback: boolean;
  install_state?: InstallState | null;
  reinstall_command?: string | null;
  /** 종료 코드와 설치 로그에서 찾은 실패 이유 */
  failure?: InstallFailure | null;
}

export interface HistoryPayload {
  entries: HistoryRecord[];
  backups_by_app: Record<string, BackupRecord[]>;
}

export interface RollbackPayload extends CheckPayload {
  backup: BackupRecord;
  history_warning?: string | null;
  history_warning_i18n?: Message | null;
}

export interface RegisterAppPayload extends CheckPayload {
  outcome: RegisterOutcome;
  app: AppEntry;
}

export interface WingetDescriptionUpdate {
  app_id: string;
  description: UntrustedText;
}

export interface QaPayload
  extends Pick<InitialPayload, "config" | "snapshot" | "summary">,
    Partial<Pick<InitialPayload, "running_as_admin" | "other_account" | "reports_open" | "build_label" | "platform">> {
  icons?: Record<string, string>;
  qaInstallProgress?: UpdateProgressEvent;
  qaSelfProgress?: UpdateProgressEvent;
  qaSettled?: SettledSelfUpdate;
  qaPlan?: UpdatePlan;
  qaProgress?: UpdateProgressEvent;
  qaRun?: UpdateRunSummary;
  qaHistory?: HistoryPayload;
  qaWinget?: WingetCandidateReport;
  qaUninstall?: Record<string, UninstallPlan>;
  qaClose?: Record<string, CloseView>;
  qaInterrupted?: Interruption;
  qaDiagnostics?: DiagnosticsPreview;
  qaBackups?: BackupList;
  qaBackupSizes?: Record<string, number>;
  qaCatalog?: CatalogView;
}

// 새 프로그램 설치

export type InstallForm = "installer" | "portable" | "deb";
/** `possible`은 설치 파일이 정하므로 실행하기 전에는 알 수 없다는 뜻이다. */
export type Elevation = "not_needed" | "possible" | "required";

/** `inspect_repo`와 `prepare_install_plan`에 보내는 값. `repo`는 GitHub 주소나 `owner/repo`이다. */
export interface InstallRequest {
  repo: string;
  tag?: string | null;
  package?: string | null;
  asset?: string | null;
  form?: InstallForm | null;
  include_prerelease?: boolean;
  /** 무설치 프로그램을 둘 새 폴더. `prepare_install_plan`에서만 쓴다. */
  dir?: string | null;
  /** 설치하는 이유. `prepare_install_plan`에서만 쓴다. */
  reason?: string | null;
  /** 찾기 화면에서 고른 저장소의 번호. 지금 GitHub에 있는 저장소와 다르면 설치하지 않는다. */
  expected_repo_id?: number | null;
  /** 설치한 뒤 그 버전에 고정한다. `prepare_install_plan`에서만 쓴다. */
  pin?: boolean;
}

export interface RepoFacts {
  full_name: string;
  html_url: string;
  /** 저장소 주인이 쓴 글 */
  description?: UntrustedText | null;
  stars: number;
  license: string | null;
  archived: boolean;
  disabled: boolean;
  fork: boolean;
  private: boolean;
  created_at: string | null;
  pushed_at: string | null;
  default_branch: string | null;
}

export type CautionCode =
  | "archived"
  | "disabled"
  | "fork"
  | "stale"
  | "moved"
  | "prerelease_only"
  | "prerelease"
  | "no_release"
  | "tag_not_found"
  | "choose_package"
  | "recent_release"
  | "no_asset"
  | "choose_asset"
  | "unverified"
  | "may_elevate"
  | "elevates"
  | "already_installed"
  | "same_name"
  | "same_repo"
  | "own_repo"
  | "repo_mismatch"
  | "downgrade"
  | "known_vulnerability"
  | "advisory_unread";

export interface Caution {
  code: CautionCode;
  message: string;
  message_i18n: Message;
}

/** 다음에 할 일. `command`는 CLI용이므로 화면에는 보여 주지 않는다. */
export interface NextStep {
  text: string;
  text_i18n: Message;
  command?: string;
}

export interface InspectedAsset {
  name: string;
  size: number;
  kind?: AssetKind;
  /** 이 PC에서 설치할 수 있음 */
  usable: boolean;
  recommended: boolean;
  elevation?: Elevation;
  sha256?: string;
}

export interface InstalledMatch {
  app_id: string;
  name: string;
  version: string | null;
  location: string | null;
  /** `same_repo`는 같은 저장소의 어느 패키지인지 모르는 것, `name`은 이름만 같은 것이라 다른 프로그램일 수 있다. */
  matched_by: "repo" | "same_repo" | "name";
  files_missing: boolean;
}

export interface RepoInspection {
  schema_version: string;
  inspected_at: string;
  repo: RepoFacts;
  release: ReleaseInfo | null;
  /** 사용자가 정한 태그. 이때 `release`는 최신 릴리스가 아닐 수 있다. */
  requested_tag?: string;
  latest_release?: ReleaseInfo;
  /** 확인한 패키지. 고르지 않았으면 릴리스 태그에서 읽은 이름이다. */
  package: string | null;
  packages: string[];
  is_recent: boolean;
  min_release_age_days: number;
  os: string;
  arch: string;
  assets: InspectedAsset[];
  recommended_asset: string | null;
  install_form: InstallForm | null;
  needs_asset_selection: boolean;
  verification: VerificationInfo | null;
  signature_files: string[];
  installed: InstalledMatch[];
  cautions: Caution[];
  installable: boolean;
  readme_url: string;
  next_command: string | null;
  next_steps: NextStep[];
}

export type ConsentKind = "recent" | "unverified" | "unsigned" | "elevated" | "system_changes";

export interface RequiredConsent {
  kind: ConsentKind;
  /** CLI 옵션 이름. 화면에서는 `kind`에 맞는 확인 상자를 보여 준다. */
  option: string;
  message: string;
  message_i18n: Message;
}

/** 사용자가 확인한 것. 이름은 `allow_` 뒤에 `ConsentKind`를 붙인 것이다. */
export interface InstallConsent {
  allow_recent?: boolean;
  allow_unverified?: boolean;
  allow_unsigned?: boolean;
  allow_elevated?: boolean;
  allow_system_changes?: boolean;
}

export type InstallBlock =
  | "already_installed"
  | "own_app"
  | "no_release"
  | "no_asset"
  | "asset_selection_required"
  | "package_selection_required"
  | "folder_not_empty"
  | "folder_not_allowed"
  | "confirmation_required"
  | "asset_is_installer"
  | "signature_invalid"
  | "asset_changed"
  | "no_program"
  | "disk_space_low"
  | "system_conflict"
  | "user_cancelled"
  | "elevation_missing"
  | "antivirus_blocked"
  | "repo_mismatch";

export interface InstallPlan {
  schema_version: string;
  plan_id: string;
  created_at: string;
  repo: string;
  repo_url: string;
  package: string | null;
  name: string;
  version: string | null;
  release: ReleaseInfo | null;
  /** 사용자가 정한 태그. 이때 `release`는 최신 릴리스가 아닐 수 있다. */
  requested_tag?: string;
  latest_release?: ReleaseInfo;
  pin?: boolean;
  include_prerelease?: boolean;
  repo_id?: number;
  form: InstallForm | null;
  asset: AssetChoice | null;
  asset_candidates: AssetChoice[];
  needs_asset_selection: boolean;
  verification: VerificationInfo | null;
  elevation: Elevation | null;
  target_dir: string | null;
  reason: string | null;
  cautions: Caution[];
  /** 실행하기 전에 반드시 확인받을 것 */
  required_options: RequiredConsent[];
  /** 파일을 받은 뒤에 추가로 확인이 필요할 수 있는 CLI 옵션 */
  possible_options: string[];
  installed: InstalledMatch[];
  block_code: InstallBlock | null;
  blocked_reason: string | null;
  blocked_reason_i18n: Message | null;
  next_action: string | null;
  next_action_i18n: Message | null;
  readme_url: string;
  next_command: string | null;
  next_steps: NextStep[];
}

export interface InstallResult {
  schema_version: string;
  plan_id: string;
  run_id: string;
  repo: string;
  name: string;
  version: string | null;
  outcome: HistoryOutcome;
  /**
   * `confirmation_required`이면 `required_options`를 확인받아 같은 계획을 다시 실행한다. 받은 파일은 남아 있다.
   * `asset_is_installer`이면 같은 파일을 설치 파일로 설치하는 계획을 새로 만들어 확인받는다. 이때도 다시 받지 않는다.
   */
  block_code: InstallBlock | null;
  required_options: RequiredConsent[];
  reason: string;
  reason_i18n: Message;
  next_action: string | null;
  next_action_i18n: Message | null;
  failure: InstallFailure | null;
  exit_code: number | null;
  artifact_name: string | null;
  sha256: string | null;
  signature: SignatureInfo | null;
  app_id: string | null;
  installed_version: string | null;
  location: string | null;
  executable_path: string | null;
  warnings: Message[];
  /** `asset_is_installer`일 때 같은 릴리스에서 대신 고를 수 있는 무설치 ZIP */
  portable_asset?: string;
  next_command: string | null;
  next_steps: NextStep[];
}

export interface InstallRunPayload {
  snapshot: InventorySnapshot | null;
  summary: ScanSummary | null;
  result: InstallResult;
}

export interface SetupStepInput {
  kind?: SetupKind;
  text: string;
  source_url?: string | null;
  how_to_revert?: string | null;
}

// 이 앱 자신의 업데이트

export type OwnForm = "windows_installer" | "windows_portable" | "deb" | "app_image";

export type SelfUpdateBlock =
  | "unknown_install"
  | "development_build"
  | "up_to_date"
  | "no_release"
  | "asset_missing"
  | "checksum_missing"
  | "checksum_conflict"
  | "confirmation_required"
  | "asset_changed"
  | "wrong_file"
  | "signature_invalid"
  | "app_running"
  | "folder_not_writable"
  | "recovery_needed"
  | "package_order"
  | "system_conflict"
  | "elevation_missing"
  | "user_cancelled";

export interface SelfUpdatePlan {
  schema_version: string;
  plan_id: string;
  created_at: string;
  form: OwnForm | null;
  location: string | null;
  current_version: string;
  latest_version: string | null;
  update_available: boolean;
  release: ReleaseInfo | null;
  asset: { name: string; size: number; download_url: string; sha256: string } | null;
  is_recent: boolean;
  required_options: RequiredConsent[];
  /** 없을 때만 실행할 수 있다. 최신 버전이면 `up_to_date`이다. */
  block_code: SelfUpdateBlock | null;
  blocked_reason: string | null;
  blocked_reason_i18n: Message | null;
  next_action: string | null;
  next_action_i18n: Message | null;
  next_command: string | null;
  next_steps: NextStep[];
}

export interface SelfUpdateResult {
  schema_version: string;
  plan_id: string;
  form: OwnForm | null;
  from_version: string;
  to_version: string | null;
  /** `updated`와 `ready_to_install`이면 사용자에게 물은 뒤 `finish_self_update`를 부른다. */
  outcome: "updated" | "ready_to_install" | "failed" | "user_cancelled";
  block_code: SelfUpdateBlock | null;
  required_options: RequiredConsent[];
  reason: string;
  reason_i18n: Message;
  next_action: string | null;
  next_action_i18n: Message | null;
  artifact_name: string | null;
  sha256: string | null;
  restart_required: boolean;
  next_command: string | null;
  next_steps: NextStep[];
}

/** 앱을 다시 시작한 뒤 확인한 지난번 자체 업데이트의 결과 */
export interface SettledSelfUpdate {
  from_version: string;
  to_version: string | null;
  updated: boolean;
  message: string;
  message_i18n: Message;
}

// 정해진 간격으로 확인하고 알림

export interface BackgroundCheck {
  enabled: boolean;
  /** 6~168 */
  interval_hours: number;
}

export interface BackgroundStatus extends BackgroundCheck {
  supported: boolean;
  unsupported_reason: string | null;
  unsupported_reason_i18n: Message | null;
  /** 운영체제에 등록되어 있음. `enabled`와 다르면 다시 켜거나 꺼야 한다. */
  registered: boolean;
  /** `unknown`은 권한이 없거나 명령이 실패해 확인하지 못한 것이다. */
  registration: "present" | "absent" | "unknown";
  /** 예약을 확인하거나 지우지 못한 까닭. 설정은 꺼져 있어도 있을 수 있다. */
  problem: string | null;
  problem_i18n: Message | null;
  /** 설정 파일이 손상되어 있어 고치지 않고 남겨 둔 까닭 */
  settings_error: string | null;
  settings_error_i18n: Message | null;
  app_moved: boolean;
  last_run_at: string | null;
  last_outcome: "disabled" | "too_soon" | "busy" | "nothing_new" | "notified" | "failed" | null;
}

// 찾기 화면의 목록. 무엇이 있는지 알려 줄 뿐이며, 설치할 때는 저장소 번호만 넘겨 GitHub에서 처음부터 다시 확인한다.

export type CatalogCategory = "productivity" | "developer" | "media" | "utilities" | "system" | "network" | "security" | "other";
export type CatalogPlatform = "windows-x64" | "windows-arm64" | "linux-x64" | "linux-arm64";
export type CatalogForm = "installer" | "portable" | "appimage" | "deb";
type ByLanguage = Partial<Record<Language, string>>;

export interface CatalogItem {
  repo_id: number;
  /** `owner/repo` */
  repo: string;
  name: string;
  description: string;
  blurbs: ByLanguage;
  category: CatalogCategory;
  kind: string;
  stars: number;
  stars_delta_7d?: number | null;
  created_at: string | null;
  latest_tag: string | null;
  latest_published_at: string | null;
  license?: string | null;
  platforms: CatalogPlatform[];
  forms: CatalogForm[];
  has_digest: boolean;
  localized_readmes: ByLanguage;
  homepage?: string | null;
  url: string;
  /** 만든 지 30일이 안 된 저장소 */
  is_new_repo: boolean;
  fits_this_pc: boolean;
  installed: { app_id: string; name: string; version: string | null } | null;
}

export interface CatalogView {
  schema_version: string;
  source: "downloaded" | "bundled";
  generated_at: string;
  expires_at: string;
  is_expired: boolean;
  refresh_error?: string | null;
  refresh_error_i18n?: Message | null;
  /** 저장소 번호를 순서대로 적은 목록 */
  feeds: { trending: number[]; new_releases: number[]; popular: number[] };
  removed_installed: { app_id: string; app_name: string; repo_id: number; repo: string; reason: string; removed_at: string | null }[];
  entries: CatalogItem[];
}
