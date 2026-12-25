/**
 * @file format.ts
 * @brief 화면용 한국어 문구 변환(개발자용 내부 용어 제거, CLI JSON 원본 값 보존)
 */
import type {
  AppEntry,
  AppStatus,
  Applicability,
  CommandUnavailable,
  FixState,
  LinkEvidence,
  LookupError,
  ManagementChannel,
  NeedsCheckReason,
  NoInformationReason,
  OriginEvidenceCode,
  OriginMatchReason,
  PackageInfo,
  PackageManager,
  SecurityInfo,
  SecurityLookup,
  SecuritySource,
  Severity,
  SignatureInfo,
  SignatureStatus,
  ToolScanError,
  UnknownOriginExclusion,
  UpdateRiskInfo,
  UpdateRiskTier,
} from "./types.ts";

export const RISK_TIER_LABEL: Record<UpdateRiskTier, string> = {
  easy: "편하게",
  one_by_one: "하나씩",
  when_needed: "필요할 때만",
};

export const DEFAULT_RISK_INFO: UpdateRiskInfo = {
  tier: "one_by_one",
  reason: "분류 정보 없음",
  source: "auto",
};

export function getAppRisk(app: { update_risk?: UpdateRiskInfo | null }): UpdateRiskInfo {
  const info = app.update_risk;
  if (!info) return DEFAULT_RISK_INFO;
  return {
    ...info,
    reason: info.reason || "분류 정보 없음",
  };
}

export function riskTierColors(tier: UpdateRiskTier): { fg: string; bg: string } {
  switch (tier) {
    case "easy":
      return { fg: "var(--a-risk-easy-fg)", bg: "var(--a-risk-easy-bg)" };
    case "one_by_one":
      return { fg: "var(--a-risk-one-fg)", bg: "var(--a-risk-one-bg)" };
    case "when_needed":
      return { fg: "var(--a-risk-when-fg)", bg: "var(--a-risk-when-bg)" };
  }
}

export const GROUP_ORDER: AppStatus[] = [
  "outdated",
  "recent",
  "needs_check",
  "up_to_date",
  "untracked",
  "ignored",
];

export const STATUS_LABEL: Record<AppStatus, string> = {
  outdated: "업데이트 있음",
  recent: "새로 나옴",
  needs_check: "확인 필요",
  up_to_date: "최신",
  untracked: "추적하지 않음",
  ignored: "무시",
};

export function managementLabel(m: ManagementChannel): string {
  switch (m) {
    case "both":
      return "GitHub · winget";
    case "github":
      return "GitHub";
    case "winget":
      return "winget";
    case "unmanaged":
      return "미연결";
    case "npm":
      return "npm";
    case "uv":
      return "uv";
  }
}

export function formatVersionForUi(raw: string | null | undefined, display?: string | null): string {
  const candidate = (display ?? raw ?? "").trim();
  if (!candidate || candidate.toLowerCase() === "unknown" || candidate.toLowerCase() === "n/a") {
    return "버전 확인 안 됨";
  }
  return candidate;
}

export function formatRawVersionForUi(raw: string | null | undefined): string {
  const candidate = (raw ?? "").trim();
  if (!candidate || candidate.toLowerCase() === "unknown" || candidate.toLowerCase() === "n/a") {
    return "버전 확인 안 됨";
  }
  return candidate;
}

/** 화면 표시용 버전(앞의 `v`, `v.`, `release-` 등 접두사 제거, JSON 원문은 유지). */
export function formatDisplayVersionForUi(raw: string | null | undefined): string {
  const candidate = (raw ?? "").trim();
  if (!candidate || candidate.toLowerCase() === "unknown" || candidate.toLowerCase() === "n/a") {
    return "버전 확인 안 됨";
  }
  const stripped = candidate
    .replace(/^(?:version[\s._-]*|ver\.?\s*|release[_-]|rel[_-]|tag[_-]|v\.)(?=\d)/i, "")
    .replace(/^v(?=\d)/i, "");
  return stripped || candidate;
}

export function formatReasonForUi(reason: string): string {
  return reason
    .replace(/\bUnknown\b/gi, "버전 확인 안 됨")
    .replace(/설치 버전 버전 미확인/g, "현재 버전 확인 안 됨")
    .replace(/최신 버전 버전 미확인/g, "최신 버전 확인 안 됨")
    .replace(/버전 비교 불가 \(/g, "버전 비교 불가: ")
    .replace(/\)$/, (m) => (reason.includes("버전 비교 불가 (") ? "" : m));
}

export function describeEvidence(evidence: LinkEvidence): { title: string; detail: string } {
  switch (evidence.kind) {
    case "registry_url":
      return {
        title: "설치 정보에 적힌 주소",
        detail: evidence.url,
      };
    case "registry_owner_url":
      return {
        title: "설치 정보에 적힌 제작자 주소",
        detail: evidence.url,
      };
    case "zone_identifier":
      return {
        title: "실행 파일 다운로드 출처",
        detail: evidence.url,
      };
    case "downloads_zone_identifier":
      return {
        title: "다운로드 파일 출처",
        detail: evidence.url,
      };
    case "user_manual":
      return {
        title: "직접 연결한 저장소",
        detail: "사용자가 저장소를 직접 지정함",
      };
  }
}

export function formatAgeDays(ageDays: number | null | undefined): string {
  if (ageDays === null || ageDays === undefined) {
    return "—";
  }
  if (ageDays <= 0) {
    return "오늘";
  }
  return `${ageDays}일 전`;
}

export function formatDateShort(iso: string | null | undefined): string {
  if (!iso) return "";
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso.slice(0, 10);
  const y = d.getFullYear();
  const m = String(d.getMonth() + 1).padStart(2, "0");
  const day = String(d.getDate()).padStart(2, "0");
  return `${y}-${m}-${day}`;
}

export function formatTimeShort(iso: string | null | undefined): string {
  if (!iso) return "미확인";
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  const hh = String(d.getHours()).padStart(2, "0");
  const mm = String(d.getMinutes()).padStart(2, "0");
  return `${hh}:${mm}`;
}

export function repoChangeLabel(app: AppEntry): string | null {
  if (app.github?.owner_changed) return "소유자 변경됨";
  if (app.github?.repo_renamed) return "이름 변경됨";
  return null;
}

export function safeHttpsUrl(raw: string | null | undefined): string | null {
  if (!raw) return null;
  const trimmed = raw.trim();
  if (!trimmed.startsWith("https://")) return null;
  try {
    const parsed = new URL(trimmed);
    return parsed.protocol === "https:" ? parsed.toString() : null;
  } catch {
    return null;
  }
}

export const SIGNATURE_EXPLANATION = "서명은 만든 곳을 확인하는 정보입니다.";

export function formatSignatureStatus(sig?: SignatureInfo | null): {
  status: SignatureStatus;
  label: string;
  detail: string | null;
} {
  if (!sig) {
    return { status: "unchecked", label: "확인하지 못함", detail: null };
  }
  if (sig.status === "valid") {
    return {
      status: "valid",
      label: sig.signer?.trim() || "서명 있음",
      detail: null,
    };
  }
  if (sig.status === "unsigned") {
    return { status: "unsigned", label: "서명 없음", detail: null };
  }
  const detailMap: Record<string, string> = {
    no_executable: "확인할 실행 파일 경로 없음",
    file_missing: "실행 파일을 찾지 못함",
    signature_not_valid: "서명 상태를 확인하지 못함",
    verify_error: "검증 중 오류 발생",
    unsupported_platform: "이 환경에서는 서명 확인 미지원",
  };
  return {
    status: "unchecked",
    label: "확인하지 못함",
    detail: sig.reason_code ? detailMap[sig.reason_code] ?? null : null,
  };
}

export function formatOriginEvidence(code?: OriginEvidenceCode): string {
  switch (code) {
    case "user_manual":
      return "직접 연결한 저장소";
    case "registry_url":
      return "설치 정보에 적힌 주소";
    case "registry_owner_url":
      return "설치 정보에 적힌 제작자 주소";
    case "zone_identifier":
      return "실행 파일 다운로드 출처";
    case "downloads_zone_identifier":
      return "다운로드 파일 출처";
    case "winget_package":
      return "winget 패키지 목록";
    case "npm_global_folder":
      return "npm 전역 설치 폴더";
    case "uv_tool_receipt":
      return "uv 도구 설치 기록";
    case "site_zone_identifier":
      return "다운로드 파일에 남은 사이트 주소 (미확정)";
    case "site_registry_url":
      return "설치 정보에 적힌 사이트 주소 (미확정)";
    case "origin_record_candidate":
      return "저장된 다운로드 기록 후보 (미확정)";
    default:
      return "기록 없음";
  }
}

export function formatOriginMatchReason(reason: OriginMatchReason): string {
  switch (reason.code) {
    case "archive_inner_exe_and_version":
      return `${reason.file_name} 내부 실행 파일(${reason.inner_exe}) 및 버전(${reason.version}) 일치`;
    case "archive_inner_exe":
      return `${reason.file_name} 내부 실행 파일(${reason.inner_exe}) 일치`;
    case "folder_name_exact":
      return `설치 폴더(${reason.folder_name})와 파일 이름(${reason.file_name}) 일치`;
    case "file_name_and_version":
      return `파일 이름(${reason.file_name}) 및 버전(${reason.version}) 일치`;
    case "file_name_normalized":
      return `파일 이름(${reason.file_name}) 일치`;
  }
}

export function formatDescriptionSource(source: string): string {
  switch (source) {
    case "github_repo_description":
      return "GitHub 저장소 소개 (외부 원문)";
    case "winget_package_description":
      return "winget 패키지 설명 (외부 원문)";
    default:
      return "외부 원문";
  }
}

export function formatUnknownOriginExclusion(reason: UnknownOriginExclusion): string {
  switch (reason) {
    case "game":
      return "게임";
    case "driver":
      return "드라이버";
    case "system_component":
      return "시스템 구성 요소";
    case "hidden_by_user":
      return "출처를 찾지 않음";
  }
}

export function formatArchivedStatus(archived?: boolean | null): string | null {
  if (archived === true) return "보관됨 (archived)";
  if (archived === false) return "보관 안 됨";
  return null;
}

export function signatureSortRank(app: AppEntry): number {
  const st = app.signature?.status;
  if (st === "unsigned") return 0;
  if (st === "valid") return 2;
  return 1;
}

const LOOKUP_ERROR_LABEL: Record<LookupError, string> = {
  network: "네트워크 오류",
  timeout: "응답 시간 초과",
  rate_limited: "호출 한도 초과",
  http_error: "서버 오류 응답",
  not_found: "대상 없음",
  invalid_response: "응답 형식 오류",
  too_large: "응답 크기 초과",
};

const REGISTRY_LABEL: Record<PackageManager, string> = {
  npm: "npm 공개 저장소",
  uv: "PyPI",
};

export function formatPackageOrigin({ manager, origin }: PackageInfo): string {
  const registry = REGISTRY_LABEL[manager];
  switch (origin) {
    case "public_registry":
      return registry;
    case "unconfirmed":
      return `${registry} (설치 버전 확인 전)`;
    case "git":
      return `출처가 ${registry}가 아님 (git)`;
    case "local_path":
      return `출처가 ${registry}가 아님 (로컬 폴더)`;
    case "direct_url":
      return `출처가 ${registry}가 아님 (파일 주소)`;
    case "other_index":
      return `출처가 ${registry}가 아님 (다른 저장소)`;
    case "version_not_found":
      return `출처가 ${registry}가 아님 (설치 버전이 저장소에 없음)`;
    case "unreadable":
      return `출처가 ${registry}인지 확인할 수 없음`;
  }
}

/** 상태 코드가 있으면 코드로 문장을 만들고, 없으면 기존 `status_reason`을 쓴다. */
export function formatStatusReason(app: AppEntry): string {
  switch (app.status_code) {
    case "security_fix_no_wait":
      return "새 버전 있음 · 보안 수정이라 기다리지 않는 편이 나음";
    case "package_update_available":
      return app.status_reason ? formatReasonForUi(app.status_reason) : "새 버전 있음";
    case "package_recent":
      return `출시 후 ${app.package?.age_days ?? 0}일 경과`;
    case "package_up_to_date":
      return "최신";
    case "package_not_public":
      return app.package ? formatPackageOrigin(app.package) : "";
    case "package_not_checked":
      return "최신 버전을 아직 확인하지 않음";
    case "package_check_failed":
      return `최신 버전 조회 실패${app.package?.lookup_error ? ` (${LOOKUP_ERROR_LABEL[app.package.lookup_error]})` : ""}`;
    case "package_version_unreadable":
      return "버전 비교 불가";
    default:
      return formatReasonForUi(app.status_reason);
  }
}

export const COMMAND_UNAVAILABLE_LABEL: Record<CommandUnavailable, string> = {
  custom_install_options: "설치할 때 쓴 옵션을 옮길 수 없어 업데이트 명령을 만들지 않았습니다.",
  unsafe_text: "이름이나 버전에 명령으로 쓸 수 없는 문자가 있어 업데이트 명령을 만들지 않았습니다.",
};

export function formatToolScanError({ manager, code }: ToolScanError): string {
  const reason = {
    command_failed: "명령 실행 실패",
    timeout: "응답 시간 초과",
    invalid_output: "출력 형식 오류",
  }[code];
  return `${manager} 전역 도구 목록을 읽지 못함 (${reason})`;
}

export const SEVERITY_LABEL: Record<Severity, string> = {
  critical: "심각",
  high: "높음",
  medium: "보통",
  low: "낮음",
  unknown: "정보 없음",
};

export const SECURITY_SOURCE_LABEL: Record<SecuritySource, string> = {
  npm_advisory: "npm 보안 공지",
  pypi: "PyPI 취약점 정보",
  github_advisory: "GitHub 저장소 보안 공지",
  cisa_kev: "CISA KEV",
  nvd: "NVD",
};

export const APPLICABILITY_LABEL: Record<Applicability, string> = {
  affected: "설치 버전 해당",
  needs_check: "해당 여부 확인 필요",
};

export const FIX_STATE_LABEL: Record<FixState, string> = {
  fixed_by_update: "최신 버전으로 업데이트하면 취약한 버전에서 벗어남",
  not_fixed_by_update: "업데이트로 해결되지 않음",
  unknown: "업데이트로 해결되는지 확인되지 않음",
};

export const NEEDS_CHECK_LABEL: Record<NeedsCheckReason, string> = {
  range_unreadable: "취약한 버전 표기를 정확히 해석할 수 없음",
  installed_version_unreadable: "설치 버전을 비교할 수 없음",
  other_package: "공지가 다른 패키지를 가리킴",
  no_version_data: "자료에 버전 범위가 없음",
};

const NO_INFORMATION_LABEL: Record<NoInformationReason, string> = {
  not_covered: "이 프로그램은 보안 자료를 조회하지 않습니다.",
  no_data: "조회한 자료에 이 버전에 해당하는 내용이 없습니다. 취약점이 없다는 뜻은 아닙니다.",
  failed: "보안 자료를 조회하지 못했습니다.",
  pending: "아직 조회하지 않은 자료가 있습니다. 다음 확인에서 이어서 조회합니다.",
};

export function isConfirmedVulnerable(info: SecurityInfo): boolean {
  return info.level === "known_exploited" || info.level === "vulnerable";
}

/** 상세 화면의 보안 안내 제목과 이유. */
export function describeSecurity(app: AppEntry): { title: string; reasons: string[] } {
  const info = app.security;
  if (!info) return { title: "보안 정보 없음", reasons: [NO_INFORMATION_LABEL.not_covered] };
  const affected = info.findings.filter((f) => f.applicability === "affected");
  const unsolved = affected.filter((f) => f.fix_state !== "fixed_by_update");
  const makerLine = info.maker_statement
    ? `제작자가 ${info.maker_statement.version} 릴리스 노트에 보안 수정이라고 적었습니다${
        info.maker_statement.mentioned_ids.length > 0
          ? ` (${info.maker_statement.mentioned_ids.join(", ")})`
          : ""
      }. 확인된 취약점과는 별개입니다.`
    : null;
  if (isConfirmedVulnerable(info)) {
    const exploited = info.level === "known_exploited";
    return {
      title: info.fixed_by_update
        ? "취약점 수정이 있으니 업데이트하세요"
        : affected.some((f) => f.fix_state === "not_fixed_by_update")
          ? "설치 버전이 취약하지만 업데이트로 해결되지 않음"
          : "설치 버전이 취약함",
      reasons: [
        `설치 버전에 해당하는 취약점이 ${affected.length}건 있고, 가장 높은 심각도는 '${SEVERITY_LABEL[info.severity]}'입니다.${
          exploited ? " 실제 공격에 쓰인 취약점이 포함되어 있습니다." : ""
        }`,
        info.fixed_by_update && unsolved.length > 0
          ? `이 가운데 ${unsolved.length}건은 업데이트로 해결되지 않거나 해결되는지 확인되지 않았습니다.`
          : null,
        makerLine,
      ].filter((line): line is string => Boolean(line)),
    };
  }
  if (info.level === "maker_stated_fix") {
    return { title: "새 버전에 보안 수정이 있다고 제작자가 적음", reasons: makerLine ? [makerLine] : [] };
  }
  if (info.level === "advisory_needs_check") {
    return {
      title: "보안 공지 있음",
      reasons: ["설치 버전이 해당하는지 확인되지 않았습니다. 근거의 원문을 확인하세요."],
    };
  }
  return {
    title: "보안 정보 없음",
    reasons: [NO_INFORMATION_LABEL[info.no_information_reason ?? "not_covered"]],
  };
}

export function formatSecurityLookup(l: SecurityLookup): string {
  const status = {
    found: "해당 자료 있음",
    no_data: "해당 자료 없음",
    failed: "조회 실패",
    pending: "아직 조회하지 않음",
  }[l.status];
  return [
    `${SECURITY_SOURCE_LABEL[l.source]}: ${status}`,
    l.checked_at
      ? `${formatDateShort(l.checked_at)} ${formatTimeShort(l.checked_at)} ${l.stale ? "이전 자료" : "확인"}`
      : null,
    l.error ? `마지막 조회 실패 (${LOOKUP_ERROR_LABEL[l.error]})` : null,
    l.remaining ? `다음 확인에서 ${l.remaining}건 이어서 조회` : null,
  ]
    .filter(Boolean)
    .join(" · ");
}
