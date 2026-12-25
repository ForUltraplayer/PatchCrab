/**
 * @file types.ts
 * @brief appkeep-core JSON 출력과 1:1 대응하는 프런트엔드 타입 정의
 */

export type AppStatus =
  | "outdated"
  | "recent"
  | "needs_check"
  | "up_to_date"
  | "untracked"
  | "ignored";
export type SourceKind = "registry" | "winget" | "portable";
export type ManagementChannel = "github" | "winget" | "both" | "unmanaged";

export type LinkEvidence =
  | { kind: "user_manual" }
  | { kind: "registry_url"; field: string; url: string }
  | { kind: "registry_owner_url"; field: string; url: string }
  | { kind: "zone_identifier"; file_path: string; url: string }
  | { kind: "downloads_zone_identifier"; archive_path: string; url: string };

export interface RepoLink {
  owner: string;
  repo: string;
  full_name: string;
  html_url: string;
  original_full_name: string | null;
  owner_changed: boolean;
  repo_renamed: boolean;
  evidence: LinkEvidence;
}

export interface UntrustedText {
  untrusted: boolean;
  warning: string;
  source: string;
  content: string;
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
}

export interface WingetInfo {
  package_id: string;
  installed_version: string | null;
  available_version: string | null;
  source: string | null;
  local_identifier: string | null;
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
  confidence: number;
}

export interface CheckMeta {
  checked_at: string | null;
  from_cache: boolean;
  stale_due_to_rate_limit: boolean;
  rate_limit_reset_at: string | null;
  error: string | null;
}

export interface AppEntry {
  id: string;
  canonical_key: string;
  name: string;
  publisher: string | null;
  installed_version_raw: string | null;
  installed_version_display: string | null;
  latest_version_raw: string | null;
  latest_version_display: string | null;
  status: AppStatus;
  status_reason: string;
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
  check_meta: CheckMeta;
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
}

export interface InventorySnapshot {
  schema_version: string;
  scanned_at: string;
  checked_at: string | null;
  min_release_age_days: number;
  winget_error: string | null;
  warnings: string[];
  apps: AppEntry[];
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
}

export interface InitialPayload {
  config: AppConfig;
  snapshot: InventorySnapshot | null;
  summary: ScanSummary | null;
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
  waiting_secs: number | null;
  strong_found: number;
}

export interface BatchSuggestErrorItem {
  app_id: string;
  app_name: string;
  error: string;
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

export interface QaPayload extends InitialPayload {
  icons?: Record<string, string>;
}
