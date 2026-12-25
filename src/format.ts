/**
 * @file format.ts
 * @brief 화면용 한국어 문구 변환(개발자용 내부 용어 제거, CLI JSON 원본 값 보존)
 */
import type {
  AppEntry,
  AppStatus,
  LinkEvidence,
  ManagementChannel,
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
