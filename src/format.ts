/**
 * @file format.ts
 * @brief 코드와 원시 값을 현재 언어의 화면 문구로 바꾸는 함수
 */
import { currentLanguage, messageText, t } from "./i18n.ts";
import type {
  AppEntry,
  AppStatus,
  HistoryOutcome,
  LinkEvidence,
  OriginEvidenceCode,
  OriginMatchReason,
  PackageInfo,
  SecurityInfo,
  SecurityLookup,
  SignatureInfo,
  SignatureStatus,
  SystemScanError,
  ToolScanError,
  UpdateRiskInfo,
  UpdateRiskTier,
} from "./types.ts";

const DEFAULT_RISK_INFO: UpdateRiskInfo = {
  tier: "one_by_one",
  unclassified: true,
  reason: "",
  source: "auto",
};

export function getAppRisk(app: { update_risk?: UpdateRiskInfo | null }): UpdateRiskInfo {
  return app.update_risk ?? DEFAULT_RISK_INFO;
}

export function riskTierLabel(tier: UpdateRiskTier, unclassified?: boolean): string {
  switch (tier) {
    case "easy":
      return t("core.risk_easy");
    case "one_by_one":
      return unclassified ? t("core.risk_unknown") : t("core.risk_one_by_one");
    case "when_needed":
      return t("core.risk_when_needed");
  }
}

export function riskReasonText(info: UpdateRiskInfo): string {
  return messageText(info.reason_i18n, info.reason) || t("core.risk_unclassified");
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

/** 결과 이름표와 색. 업데이트 결과 창과 기록 창이 함께 쓴다. */
export function outcomeLabel(outcome: HistoryOutcome): { label: string; color: string } {
  const color = {
    succeeded: "var(--a-accent)",
    reboot_required: "var(--a-recent)",
    user_cancelled: "var(--a-ink-muted)",
    needs_verification: "var(--a-recent)",
    rolled_back: "var(--a-ink-muted)",
    uninstalled: "var(--a-accent)",
    failed: "var(--a-check)",
  }[outcome];
  return { label: t(`outcome.${outcome}`), color };
}

/** 실행 파일의 버전으로 최신임을 판정한 항목이면 그 버전, 아니면 `null` */
export function fileBasedVersion(app: AppEntry): string | null {
  return app.status === "up_to_date" && app.status_reason_i18n?.code === "executable_up_to_date"
    ? formatDisplayVersionForUi(app.executable_version?.version)
    : null;
}

function isUnknownVersion(candidate: string): boolean {
  return !candidate || ["unknown", "n/a"].includes(candidate.toLowerCase());
}

export function formatVersionForUi(raw: string | null | undefined, display?: string | null): string {
  const candidate = (display ?? raw ?? "").trim();
  return isUnknownVersion(candidate) ? t("version.unknown") : candidate;
}

/** 화면 표시용 버전(앞의 `v`, `v.`, `release-` 등 접두사 제거, JSON 원문은 유지). */
export function formatDisplayVersionForUi(raw: string | null | undefined): string {
  const candidate = (raw ?? "").trim();
  if (isUnknownVersion(candidate)) return t("version.unknown");
  const stripped = candidate
    .replace(/^(?:version[\s._-]*|ver\.?\s*|release[_-]|rel[_-]|tag[_-]|v\.)(?=\d)/i, "")
    .replace(/^v(?=\d)/i, "");
  return stripped || candidate;
}

export function describeEvidence(evidence: LinkEvidence): { title: string; detail: string } {
  return {
    title: t(`origin_evidence.${evidence.kind}`),
    detail: evidence.kind === "user_manual" ? t("detail.linked_by_user") : evidence.url,
  };
}

export function formatAgeDays(ageDays: number | null | undefined): string {
  if (ageDays === null || ageDays === undefined) {
    return "—";
  }
  return ageDays <= 0 ? t("age.today") : t("age.days_ago", { count: ageDays });
}

export function formatDateShort(iso: string | null | undefined): string {
  if (!iso) return "";
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso.slice(0, 10);
  if (currentLanguage() !== "ko") {
    return d.toLocaleDateString(currentLanguage(), {
      year: "numeric",
      month: currentLanguage() === "en" ? "short" : "2-digit",
      day: currentLanguage() === "en" ? "numeric" : "2-digit",
    });
  }
  const y = d.getFullYear();
  const m = String(d.getMonth() + 1).padStart(2, "0");
  const day = String(d.getDate()).padStart(2, "0");
  return `${y}-${m}-${day}`;
}

export function formatTimeShort(iso: string | null | undefined): string {
  if (!iso) return t("time.unknown");
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  return currentLanguage() === "en"
    ? d.toLocaleTimeString("en", { hour: "numeric", minute: "2-digit" })
    : d.toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" });
}

export function formatDateTime(iso: string | null | undefined): string {
  return [formatDateShort(iso), formatTimeShort(iso)].filter(Boolean).join(" ");
}

export function repoChangeLabel(app: AppEntry): string | null {
  if (app.github?.owner_changed) return t("row.owner_changed");
  if (app.github?.repo_renamed) return t("row.repo_renamed");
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

export function formatSignatureStatus(sig?: SignatureInfo | null): {
  status: SignatureStatus;
  label: string;
  detail: string | null;
} {
  const status = sig?.status ?? "unchecked";
  return {
    status,
    label: (status === "valid" && sig?.signer?.trim()) || t(`signature.${status}`),
    detail:
      status === "unchecked" && sig?.reason_code ? t(`signature_reason.${sig.reason_code}`) : null,
  };
}

export function formatOriginEvidence(code: OriginEvidenceCode = "none"): string {
  return t(`origin_evidence.${code}`);
}

export function formatOriginMatchReason(reason: OriginMatchReason): string {
  return t(`origin_match.${reason.code}`, { ...reason });
}

export function formatDescriptionSource(source: string): string {
  switch (source) {
    case "github_repo_description":
    case "winget_package_description":
    case "system_package_description":
      return t(`description_source.${source}`);
    default:
      return t("description_source.other");
  }
}

export function formatArchivedStatus(archived?: boolean | null): string | null {
  if (archived === true) return t("archived.yes");
  if (archived === false) return t("archived.no");
  return null;
}

export function signatureSortRank(app: AppEntry): number {
  const st = app.signature?.status;
  if (st === "unsigned") return 0;
  if (st === "valid") return 2;
  return 1;
}

export function formatPackageOrigin({ manager, origin }: PackageInfo): string {
  return t(`package_origin.${origin}`, { registry: t(`registry.${manager}`) });
}

/** 상태 코드가 있으면 코드로 문장을 만들고, 없으면 `status_reason`의 코드나 저장된 문장을 쓴다. */
export function formatStatusReason(app: AppEntry): string {
  const stored = messageText(app.status_reason_i18n, app.status_reason);
  switch (app.status_code) {
    case null:
    case undefined:
      return stored;
    case "package_update_available":
      return stored || t("status_code.package_update_available");
    case "package_recent":
      return t("status_code.package_recent", { count: app.package?.age_days ?? 0 });
    case "package_not_public":
      return app.package ? formatPackageOrigin(app.package) : "";
    case "package_check_failed":
      return app.package?.lookup_error
        ? t("status_code.package_check_failed_reason", {
            reason: t(`lookup_error.${app.package.lookup_error}`),
          })
        : t("status_code.package_check_failed");
    default:
      return t(`status_code.${app.status_code}`);
  }
}

/** 런타임을 묶은 항목은 모든 런타임의 이름과 커밋이 쉼표로 이어져 있어 개수만 보여 준다. */
export function runtimeCount(app: AppEntry): string {
  return t("detail.runtime_count", { count: app.system_package?.revision?.split(", ").length ?? 0 });
}

export function formatToolScanError({ manager, code }: ToolScanError): string {
  return t("tool_scan_failed", { manager, reason: t(`tool_scan_error.${code}`) });
}

export function formatSystemScanError({ manager, code }: SystemScanError): string {
  return t("system_scan_failed", { manager, reason: t(`tool_scan_error.${code}`) });
}

export function isConfirmedVulnerable(info: SecurityInfo): boolean {
  return info.level === "known_exploited" || info.level === "vulnerable";
}

/** 상세 화면의 보안 안내 제목과 이유. */
export function describeSecurity(app: AppEntry): { title: string; reasons: string[] } {
  const info = app.security;
  if (!info) {
    return {
      title: t("security.no_information_title"),
      reasons: [t("security.no_information.not_covered")],
    };
  }
  const affected = info.findings.filter((f) => f.applicability === "affected");
  const unsolved = affected.filter((f) => f.fix_state !== "fixed_by_update");
  const maker = info.maker_statement;
  const makerLine = maker
    ? t(
        maker.mentioned_ids.length > 0
          ? "security.maker_statement_ids"
          : "security.maker_statement",
        { version: maker.version, ids: maker.mentioned_ids.join(", ") },
      )
    : null;
  if (isConfirmedVulnerable(info)) {
    return {
      title: info.fixed_by_update
        ? t("security.title_fix_available")
        : affected.some((f) => f.fix_state === "not_fixed_by_update")
          ? t("security.title_not_fixed")
          : t("security.title_vulnerable"),
      reasons: [
        [
          t("security.affected", {
            count: affected.length,
            severity: t(`severity.${info.severity}`),
          }),
          info.level === "known_exploited" ? t("security.exploited_included") : null,
        ]
          .filter(Boolean)
          .join(currentLanguage() === "ja" ? "" : " "),
        info.fixed_by_update && unsolved.length > 0
          ? t("security.unsolved", { count: unsolved.length })
          : null,
        makerLine,
      ].filter((line): line is string => Boolean(line)),
    };
  }
  if (info.level === "maker_stated_fix") {
    return { title: t("security.title_maker"), reasons: makerLine ? [makerLine] : [] };
  }
  if (info.level === "advisory_needs_check") {
    return { title: t("security.title_advisory"), reasons: [t("security.advisory_reason")] };
  }
  return {
    title: t("security.no_information_title"),
    reasons: [t(`security.no_information.${info.no_information_reason ?? "not_covered"}`)],
  };
}

export function formatSecurityLookup(l: SecurityLookup): string {
  const time = l.checked_at ? formatDateTime(l.checked_at) : null;
  return [
    `${t(`security_source.${l.source}`)}: ${t(`lookup_status.${l.status}`)}`,
    time ? t(l.stale ? "security.stale_at" : "security.checked_at", { time }) : null,
    l.error ? t("security.last_lookup_failed", { reason: t(`lookup_error.${l.error}`) }) : null,
    l.remaining ? t("security.lookup_remaining", { count: l.remaining }) : null,
  ]
    .filter(Boolean)
    .join(" · ");
}
