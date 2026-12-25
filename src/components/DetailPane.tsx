/**
 * @file DetailPane.tsx
 * @brief 선택한 프로그램 상세 패널(버전 비교, 소유자 변경, 날짜 미확인 안내, 후보 분리, 제작자 원문)
 */
import { useEffect, useRef, useState } from "react";
import {
  AlertTriangle,
  ArrowLeft,
  ArrowUpCircle,
  CheckCircle2,
  Clock,
  ExternalLink,
  Eye,
  EyeOff,
  HelpCircle,
  Layers,
  Link2,
  MinusCircle,
  RotateCcw,
  Search,
  Shield,
  ShieldAlert,
  Sparkles,
  Trash2,
} from "lucide-react";
import { openExternalUrl } from "../api.ts";
import {
  RISK_TIER_LABEL,
  SIGNATURE_EXPLANATION,
  STATUS_LABEL,
  describeEvidence,
  formatAgeDays,
  formatArchivedStatus,
  formatDateShort,
  formatDescriptionSource,
  formatOriginEvidence,
  formatOriginMatchReason,
  formatRawVersionForUi,
  formatPackageOrigin,
  formatSignatureStatus,
  formatStatusReason,
  formatTimeShort,
  getAppRisk,
  isConfirmedVulnerable,
  managementLabel,
  riskTierColors,
  safeHttpsUrl,
} from "../format.ts";
import type { AppEntry, AppStatus, RepoCandidate, UpdateRiskTier } from "../types.ts";
import { AppIcon } from "./AppIcon.tsx";
import { PackageCommand } from "./PackageCommand.tsx";
import { ReleaseNotesView } from "./ReleaseNotesView.tsx";
import { SecurityNotice } from "./SecurityNotice.tsx";

const MAX_NOTE_LENGTH = 200;

interface DetailPaneProps {
  app: AppEntry;
  iconUri?: string | null;
  minReleaseAgeDays: number;
  expandWeakCandidates?: boolean;
  busy: boolean;
  suggestLoading: boolean;
  hasBackup?: boolean;
  focusNoteSignal?: number;
  onBack: () => void;
  onOpenLinkDialog: () => void;
  onSuggest: () => void;
  onConfirmCandidate: (repoFullName: string) => void;
  onUnlink: () => void;
  onToggleIgnore: () => void;
  onToggleSkip: () => void;
  onToggleProtect?: () => void;
  onSetRiskOverride?: (tier: UpdateRiskTier | null) => void;
  onSaveNote?: (note: string | null) => Promise<void>;
  onToggleOriginHidden?: () => void;
  onUnregisterManual?: () => void;
  onRollback?: () => void;
}

export function RiskGlyph({ tier, size = 12 }: { tier: UpdateRiskTier; size?: number }) {
  switch (tier) {
    case "easy":
      return <Sparkles aria-hidden="true" size={size} />;
    case "one_by_one":
      return <Layers aria-hidden="true" size={size} />;
    case "when_needed":
      return <AlertTriangle aria-hidden="true" size={size} />;
  }
}

export function StatusGlyph({ status, size = 14 }: { status: AppStatus; size?: number }) {
  switch (status) {
    case "outdated":
      return <ArrowUpCircle aria-hidden="true" size={size} style={{ color: "var(--a-accent)" }} />;
    case "recent":
      return <Clock aria-hidden="true" size={size} style={{ color: "var(--a-recent)" }} />;
    case "needs_check":
      return <HelpCircle aria-hidden="true" size={size} style={{ color: "var(--a-check)" }} />;
    case "up_to_date":
      return (
        <CheckCircle2 aria-hidden="true" size={size} style={{ color: "var(--a-ink-subtle)" }} />
      );
    case "untracked":
      return (
        <MinusCircle aria-hidden="true" size={size} style={{ color: "var(--a-ink-subtle)" }} />
      );
    case "ignored":
      return <EyeOff aria-hidden="true" size={size} style={{ color: "var(--a-ink-subtle)" }} />;
  }
}

function CandidateRow({
  cand,
  weak,
  busy,
  onConfirm,
}: {
  cand: RepoCandidate;
  weak: boolean;
  busy: boolean;
  onConfirm: (fullName: string) => void;
}) {
  const owner = cand.owner || cand.full_name.split("/")[0] || "알 수 없음";
  const repoHref = safeHttpsUrl(cand.html_url);
  const relDate = cand.latest_release_date
    ? `최근 릴리스 ${cand.latest_release_tag ? `${cand.latest_release_tag} · ` : ""}${formatDateShort(cand.latest_release_date)}`
    : "릴리스 기록 없음";

  return (
    <li
      className="flex flex-wrap items-center justify-between gap-3 pb-2.5"
      style={{ borderBottom: "1px solid var(--a-border)" }}
    >
      <div className="min-w-0 flex-1 space-y-0.5">
        <div className="truncate font-medium" style={{ fontSize: 13 }}>
          {cand.full_name}
        </div>
        <div
          className="tabular-nums flex flex-wrap items-center gap-x-2.5 gap-y-0.5"
          style={{ fontSize: 13, color: "var(--a-ink-muted)" }}
        >
          <span className="whitespace-nowrap">소유자 {owner}</span>
          <span className="whitespace-nowrap">★{cand.stars.toLocaleString()}</span>
          <span className="whitespace-nowrap">{relDate}</span>
        </div>
        <div style={{ fontSize: 13, color: "var(--a-ink-subtle)" }}>{cand.match_reason}</div>
      </div>
      <div className="flex shrink-0 items-center gap-1.5">
        {repoHref && (
          <button
            type="button"
            onClick={() => void openExternalUrl(repoHref)}
            className="ak-transition inline-flex h-8 cursor-pointer items-center gap-1 rounded-md px-2.5"
            style={{
              fontSize: 13,
              backgroundColor: weak ? "var(--a-accent-soft)" : "var(--a-surface)",
              border: weak ? 0 : "1px solid var(--a-border)",
              color: weak ? "var(--a-accent)" : "var(--a-ink)",
            }}
          >
            <ExternalLink aria-hidden="true" size={13} />
            <span>{weak ? "저장소 열어 확인" : "저장소 열기"}</span>
          </button>
        )}
        <button
          type="button"
          disabled={busy}
          onClick={() => onConfirm(cand.full_name)}
          className="ak-transition h-8 cursor-pointer rounded-md px-2.5 font-medium disabled:opacity-50"
          style={{
            fontSize: 13,
            backgroundColor: weak ? "var(--a-surface)" : "var(--a-accent-soft)",
            border: weak ? "1px solid var(--a-border)" : 0,
            color: weak ? "var(--a-ink-muted)" : "var(--a-accent)",
          }}
        >
          {weak ? "확인 후 연결" : "연결 확정"}
        </button>
      </div>
    </li>
  );
}

export function DetailPane({
  app,
  iconUri,
  minReleaseAgeDays,
  expandWeakCandidates = false,
  busy,
  suggestLoading,
  hasBackup = false,
  focusNoteSignal = 0,
  onBack,
  onOpenLinkDialog,
  onSuggest,
  onConfirmCandidate,
  onUnlink,
  onToggleIgnore,
  onToggleSkip,
  onToggleProtect,
  onSetRiskOverride,
  onSaveNote,
  onToggleOriginHidden,
  onUnregisterManual,
  onRollback,
}: DetailPaneProps) {
  const noteInputRef = useRef<HTMLInputElement>(null);
  const [noteDraft, setNoteDraft] = useState(app.note ?? "");
  const [noteError, setNoteError] = useState<string | null>(null);

  useEffect(() => {
    setNoteDraft(app.note ?? "");
    setNoteError(null);
  }, [app.id, app.note]);

  useEffect(() => {
    if (focusNoteSignal > 0) {
      noteInputRef.current?.focus();
    }
  }, [focusNoteSignal]);

  const releaseHref = safeHttpsUrl(app.release?.html_url ?? app.github?.html_url);
  const repoHref = safeHttpsUrl(app.github?.html_url);
  const packageHref = app.package ? safeHttpsUrl(app.origin?.url) : null;
  const isTool = app.management === "npm" || app.management === "uv";
  const securityFirst = Boolean(app.security && isConfirmedVulnerable(app.security));
  const evidence = app.github
    ? describeEvidence(app.github.evidence)
    : app.winget && app.winget.package_id
      ? {
          title: "winget 패키지",
          detail: app.winget.package_id,
        }
      : app.package
        ? {
            title: app.package.name,
            detail: `${formatPackageOrigin(app.package)} · ${formatOriginEvidence(app.package.manager === "npm" ? "npm_global_folder" : "uv_tool_receipt")}`,
          }
      : app.origin_site
        ? {
            title: formatOriginEvidence(app.origin?.evidence_code),
            detail: `${app.origin_site.host} (${app.origin_site.url})`,
          }
        : {
            title: "기록 없음",
            detail:
              app.origin_candidates && app.origin_candidates.length > 0
                ? "아래 출처 후보를 확인해 직접 연결하세요."
                : "설치 정보와 실행 파일에서 확인된 출처 기록이 없음",
          };
  const sigDisplay = formatSignatureStatus(app.signature);
  const archivedText = formatArchivedStatus(app.github?.archived);
  const originCandidates = app.origin_candidates ?? [];
  const descriptions = app.descriptions ?? [];
  const hasLatest = Boolean(app.latest_version_raw);
  const installedRawText = formatRawVersionForUi(app.installed_version_raw);
  const latestRawText = hasLatest ? formatRawVersionForUi(app.latest_version_raw) : "확인 불가";
  const canSkip = Boolean(
    app.latest_version_display || app.latest_version_raw || app.skipped_version,
  );
  const isWingetNoDate = Boolean(app.winget && !app.release?.published_at);
  const isUnmanaged = app.management === "unmanaged";
  const noteChars = [...noteDraft].length;

  const handleNoteSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!onSaveNote) return;
    const single = noteDraft.replace(/\r\n/g, " ").replace(/[\r\n]/g, " ").trim();
    if ([...single].length > MAX_NOTE_LENGTH) {
      setNoteError(`메모는 ${MAX_NOTE_LENGTH}자 이하만 저장할 수 있습니다.`);
      return;
    }
    setNoteError(null);
    await onSaveNote(single || null);
  };

  const strongCandidates = app.candidates.filter((c) => c.strong_match);
  const weakCandidates = app.candidates.filter((c) => !c.strong_match);
  const riskInfo = getAppRisk(app);
  const riskColors = riskTierColors(riskInfo.tier);

  return (
    <aside
      aria-label="선택한 프로그램 상세"
      className="ak-detail-pane app-scroll min-h-0 overflow-y-auto px-6 py-5"
      style={{ backgroundColor: "var(--a-bg)" }}
    >
      <button
        type="button"
        onClick={onBack}
        className="ak-back-btn ak-transition mb-4 h-8 cursor-pointer items-center gap-1.5 rounded-md px-2.5"
        style={{
          fontSize: 13,
          backgroundColor: "var(--a-surface)",
          border: "1px solid var(--a-border)",
          color: "var(--a-ink)",
        }}
      >
        <ArrowLeft aria-hidden="true" size={14} />
        <span>목록으로</span>
      </button>

      <div className="flex items-start gap-3.5">
        <AppIcon name={app.name} dataUri={iconUri} size={40} />
        <div className="min-w-0 flex-1">
          <h2
            className="m-0 font-semibold leading-snug break-words"
            style={{ fontSize: 16, letterSpacing: "-0.015em" }}
          >
            {app.name}
          </h2>
          <p
            className="m-0 mt-0.5 break-words"
            style={{ fontSize: 13, color: "var(--a-ink-muted)" }}
          >
            {[app.publisher, app.disambiguator, managementLabel(app.management)]
              .filter(Boolean)
              .join(" · ")}
          </p>
        </div>
      </div>

      {securityFirst && <SecurityNotice app={app} />}

      {/* 상태 및 원문 버전 비교 */}
      <div
        className="mt-5 flex flex-wrap items-center justify-between gap-3 py-3.5"
        style={{
          borderTop: "1px solid var(--a-border)",
          borderBottom: "1px solid var(--a-border)",
        }}
      >
        <div className="space-y-1">
          <div className="flex items-center gap-1.5" style={{ fontSize: 13, fontWeight: 600 }}>
            <StatusGlyph status={app.status} />
            <span>{STATUS_LABEL[app.status]}</span>
          </div>
          <p className="m-0" style={{ fontSize: 13, color: "var(--a-ink-muted)" }}>
            {formatStatusReason(app)}
          </p>
        </div>
        <div className="tabular-nums text-right">
          <div style={{ fontSize: 13, color: "var(--a-ink-subtle)" }}>버전(원문 표기)</div>
          <div className="font-semibold break-all" style={{ fontSize: 14 }}>
            <span style={{ color: "var(--a-ink-muted)", fontWeight: 400 }}>{installedRawText}</span>
            {app.status !== "untracked" && (
              <>
                <span style={{ color: "var(--a-ink-subtle)" }}> → </span>
                <span
                  style={{
                    color:
                      app.status === "outdated"
                        ? "var(--a-accent)"
                        : app.status === "recent"
                          ? "var(--a-recent)"
                          : app.status === "needs_check"
                            ? "var(--a-check)"
                            : "var(--a-ink)",
                  }}
                >
                  {latestRawText}
                </span>
              </>
            )}
          </div>
        </div>
      </div>

      {app.package && <PackageCommand key={app.id} pkg={app.package} />}

      {/* 소유자/이름 변경 경고 */}
      {(app.github?.owner_changed || app.github?.repo_renamed) && (
        <div
          className="mt-4 flex items-start gap-2.5 py-2.5 pl-3 pr-3"
          style={{
            borderLeft: "3px solid var(--a-recent)",
            backgroundColor: "var(--a-surface)",
            fontSize: 13,
          }}
        >
          <AlertTriangle
            aria-hidden="true"
            size={15}
            className="mt-0.5 shrink-0"
            style={{ color: "var(--a-recent)" }}
          />
          <div className="min-w-0">
            <div className="font-semibold">
              {app.github.owner_changed ? "소유자 변경됨" : "저장소 이름 변경됨"}
            </div>
            <div className="break-all" style={{ color: "var(--a-ink-muted)" }}>
              {app.github.original_full_name} → {app.github.full_name}
            </div>
          </div>
        </div>
      )}

      {/* 직접 수정 감지 경고 및 보호 제안 */}
      {app.modified_warning && !app.protected && (
        <div
          className="mt-4 flex flex-wrap items-center justify-between gap-2.5 py-2.5 pl-3 pr-3"
          style={{
            borderLeft: "3px solid var(--a-check)",
            backgroundColor: "var(--a-error-bg)",
            fontSize: 13,
          }}
        >
          <span className="inline-flex min-w-0 flex-1 items-start gap-2">
            <ShieldAlert
              aria-hidden="true"
              size={15}
              className="mt-0.5 shrink-0"
              style={{ color: "var(--a-check)" }}
            />
            <span>{app.modified_warning}</span>
          </span>
          {onToggleProtect && (
            <button
              type="button"
              disabled={busy}
              onClick={onToggleProtect}
              className="h-7 shrink-0 cursor-pointer rounded-md px-2.5 font-medium disabled:opacity-50"
              style={{
                fontSize: 12,
                backgroundColor: "var(--a-surface)",
                border: "1px solid var(--a-border-strong)",
                color: "var(--a-ink)",
              }}
            >
              덮어쓰지 않음으로 보호
            </button>
          )}
        </div>
      )}

      {/* 호출 한도 / 개별 확인 오류 안내 */}
      {(app.check_meta.stale_due_to_rate_limit || app.check_meta.error) && (
        <div
          className="mt-4 flex items-start gap-2.5 py-2.5 pl-3 pr-3"
          style={{
            borderLeft: app.check_meta.stale_due_to_rate_limit
              ? "3px solid var(--a-recent)"
              : "3px solid var(--a-check)",
            backgroundColor: app.check_meta.stale_due_to_rate_limit
              ? "var(--a-banner-bg)"
              : "var(--a-error-bg)",
            fontSize: 13,
          }}
        >
          <AlertTriangle
            aria-hidden="true"
            size={15}
            className="mt-0.5 shrink-0"
            style={{
              color: app.check_meta.stale_due_to_rate_limit
                ? "var(--a-recent)"
                : "var(--a-check)",
            }}
          />
          <div className="min-w-0 space-y-0.5">
            <div className="break-words">
              {app.check_meta.error ?? "확인 중 문제가 발생했습니다."}
            </div>
            {app.check_meta.checked_at && (
              <div className="tabular-nums" style={{ color: "var(--a-ink-muted)" }}>
                마지막 확인: {formatDateShort(app.check_meta.checked_at)}{" "}
                {formatTimeShort(app.check_meta.checked_at)}
                {app.check_meta.rate_limit_reset_at
                  ? ` · 초기화 예정: ${formatTimeShort(app.check_meta.rate_limit_reset_at)}`
                  : ""}
              </div>
            )}
          </div>
        </div>
      )}

      {/* 주요 동작 */}
      <div className="mt-4 flex flex-wrap items-center gap-2">
        {releaseHref && (
          <button
            type="button"
            onClick={() => void openExternalUrl(releaseHref)}
            className="ak-transition inline-flex h-8 cursor-pointer items-center gap-1.5 rounded-md px-3 font-medium"
            style={{
              fontSize: 13,
              backgroundColor: "var(--a-accent)",
              color: "var(--a-accent-text)",
              border: 0,
            }}
          >
            <ExternalLink aria-hidden="true" size={14} />
            <span>릴리스 페이지 열기</span>
          </button>
        )}
        {!isTool && (
          <button
            type="button"
            disabled={busy}
            onClick={onOpenLinkDialog}
            className="ak-transition inline-flex h-8 cursor-pointer items-center gap-1.5 rounded-md px-2.5 disabled:opacity-50"
            style={{
              fontSize: 13,
              backgroundColor: "var(--a-surface)",
              border: "1px solid var(--a-border)",
              color: "var(--a-ink)",
            }}
          >
            <Link2 aria-hidden="true" size={14} />
            <span>{app.github ? "저장소 변경" : "저장소 직접 연결"}</span>
          </button>
        )}
        {canSkip && (
          <button
            type="button"
            disabled={busy}
            onClick={onToggleSkip}
            className="ak-transition inline-flex h-8 cursor-pointer items-center rounded-md px-2.5 disabled:opacity-50"
            style={{
              fontSize: 13,
              backgroundColor: "var(--a-surface)",
              border: "1px solid var(--a-border)",
              color: "var(--a-ink-muted)",
            }}
          >
            {app.skipped_version ? "건너뛰기 해제" : "이 버전 건너뛰기"}
          </button>
        )}
        {!isTool && onToggleProtect && (
          <button
            type="button"
            disabled={busy}
            onClick={onToggleProtect}
            className="ak-transition inline-flex h-8 cursor-pointer items-center gap-1 rounded-md px-2.5 disabled:opacity-50"
            style={{
              fontSize: 13,
              backgroundColor: app.protected ? "var(--a-accent-soft)" : "var(--a-surface)",
              border: app.protected ? "1px solid var(--a-accent)" : "1px solid var(--a-border)",
              color: app.protected ? "var(--a-accent)" : "var(--a-ink-muted)",
            }}
          >
            <Shield aria-hidden="true" size={13} />
            <span>{app.protected ? "보호 해제" : "덮어쓰지 않음"}</span>
          </button>
        )}
        {hasBackup && onRollback && (
          <button
            type="button"
            disabled={busy}
            onClick={onRollback}
            className="ak-transition inline-flex h-8 cursor-pointer items-center gap-1 rounded-md px-2.5 disabled:opacity-50"
            style={{
              fontSize: 13,
              backgroundColor: "var(--a-surface)",
              border: "1px solid var(--a-border)",
              color: "var(--a-ink)",
            }}
          >
            <RotateCcw aria-hidden="true" size={13} />
            <span>이전 버전으로 되돌리기</span>
          </button>
        )}
        <button
          type="button"
          disabled={busy}
          onClick={onToggleIgnore}
          className="ak-transition inline-flex h-8 cursor-pointer items-center rounded-md px-2.5 disabled:opacity-50"
          style={{
            fontSize: 13,
            backgroundColor: "var(--a-surface)",
            border: "1px solid var(--a-border)",
            color: "var(--a-ink-muted)",
          }}
        >
          {app.ignored ? "무시 해제" : "무시"}
        </button>
        {isUnmanaged && onToggleOriginHidden && (
          <button
            type="button"
            disabled={busy}
            onClick={onToggleOriginHidden}
            className="ak-transition inline-flex h-8 cursor-pointer items-center gap-1 rounded-md px-2.5 disabled:opacity-50"
            style={{
              fontSize: 13,
              backgroundColor: app.origin_hidden ? "var(--a-surface-subtle)" : "var(--a-surface)",
              border: "1px solid var(--a-border)",
              color: "var(--a-ink-muted)",
            }}
          >
            {app.origin_hidden ? <Eye aria-hidden="true" size={13} /> : <EyeOff aria-hidden="true" size={13} />}
            <span>{app.origin_hidden ? "출처 모름에 다시 표시" : "출처를 찾지 않음"}</span>
          </button>
        )}
        {app.manual_registered && onUnregisterManual && (
          <button
            type="button"
            disabled={busy}
            onClick={onUnregisterManual}
            className="ak-transition inline-flex h-8 cursor-pointer items-center gap-1 rounded-md px-2.5 disabled:opacity-50"
            style={{
              fontSize: 13,
              backgroundColor: "transparent",
              border: "1px solid var(--a-border)",
              color: "var(--a-check)",
            }}
          >
            <Trash2 aria-hidden="true" size={13} />
            <span>등록 해제</span>
          </button>
        )}
        {app.github && (
          <button
            type="button"
            disabled={busy}
            onClick={onUnlink}
            className="ak-transition inline-flex h-8 cursor-pointer items-center rounded-md px-2.5 disabled:opacity-50"
            style={{
              fontSize: 13,
              backgroundColor: "transparent",
              border: "1px solid var(--a-border)",
              color: "var(--a-ink-subtle)",
            }}
          >
            연결 해제
          </button>
        )}
      </div>

      {/* 업데이트 구분 및 직접 변경 */}
      <div
        className="mt-4 flex flex-col gap-2.5 rounded-md px-3.5 py-3"
        style={{
          backgroundColor: "var(--a-surface)",
          border: "1px solid var(--a-border)",
          fontSize: 13,
        }}
      >
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex flex-wrap items-center gap-2">
            <span
              className="inline-flex items-center gap-1 rounded px-2 py-0.5 font-medium whitespace-nowrap"
              style={{
                fontSize: 12,
                backgroundColor: riskColors.bg,
                color: riskColors.fg,
              }}
            >
              <RiskGlyph tier={riskInfo.tier} size={12} />
              <span>{RISK_TIER_LABEL[riskInfo.tier]}</span>
            </span>
            {riskInfo.source === "user" && (
              <span
                className="rounded px-1.5 py-0.5 font-medium whitespace-nowrap"
                style={{
                  fontSize: 11,
                  backgroundColor: "var(--a-surface-subtle)",
                  color: "var(--a-ink-muted)",
                  border: "1px solid var(--a-border)",
                }}
              >
                직접 지정
              </span>
            )}
          </div>
          {riskInfo.source === "user" && onSetRiskOverride && (
            <button
              type="button"
              disabled={busy}
              onClick={() => onSetRiskOverride(null)}
              className="h-7 cursor-pointer rounded px-2 font-medium disabled:opacity-50"
              style={{
                fontSize: 12,
                backgroundColor: "transparent",
                border: "1px solid var(--a-border)",
                color: "var(--a-accent)",
              }}
            >
              자동 판정으로 되돌리기
            </button>
          )}
        </div>
        <p id="risk-tier-reason" className="m-0" style={{ color: "var(--a-ink-muted)" }}>
          {riskInfo.reason}
        </p>
        {onSetRiskOverride && (
          <div className="flex flex-wrap items-center gap-2">
            <label
              htmlFor="risk-tier-select"
              style={{ fontSize: 12, color: "var(--a-ink-subtle)" }}
            >
              업데이트 구분 변경
            </label>
            <select
              id="risk-tier-select"
              aria-describedby="risk-tier-reason"
              disabled={busy}
              value={riskInfo.tier}
              onChange={(e) => onSetRiskOverride(e.target.value as UpdateRiskTier)}
              className="h-7 rounded px-2 disabled:opacity-50"
              style={{
                fontSize: 12,
                backgroundColor: "var(--a-bg)",
                border: "1px solid var(--a-border-strong)",
                color: "var(--a-ink)",
              }}
            >
              <option value="easy">편하게</option>
              <option value="one_by_one">하나씩</option>
              <option value="when_needed">필요할 때만</option>
            </select>
          </div>
        )}
      </div>

      {!securityFirst && <SecurityNotice app={app} />}

      {/* 출처 칸 */}
      <section aria-label="출처 정보" className="mt-5">
        <h3 className="m-0 mb-2.5 font-semibold" style={{ fontSize: 13 }}>
          출처
        </h3>
        <dl
          className="m-0 grid grid-cols-[108px_minmax(0,1fr)] gap-x-3 gap-y-2.5"
          style={{ fontSize: 13 }}
        >
          <dt style={{ color: "var(--a-ink-subtle)" }}>받은 곳 · 근거</dt>
          <dd className="m-0 min-w-0 break-all">
            <div className="flex flex-wrap items-center gap-1.5 font-medium">
              <span>{app.github ? app.github.full_name : evidence.title}</span>
              {app.origin?.confirmed === false && app.origin_site && (
                <span
                  className="rounded px-1.5 py-0.5 font-medium whitespace-nowrap"
                  style={{
                    fontSize: 11,
                    backgroundColor: "var(--a-surface-subtle)",
                    color: "var(--a-ink-muted)",
                    border: "1px solid var(--a-border)",
                  }}
                >
                  미확정
                </span>
              )}
            </div>
            <div style={{ color: "var(--a-ink-muted)" }}>
              {app.github ? `${evidence.title} · ${evidence.detail}` : evidence.detail}
            </div>
            {!app.github && packageHref && (
              <div className="mt-0.5">
                <a
                  href={packageHref}
                  onClick={(e) => {
                    e.preventDefault();
                    void openExternalUrl(packageHref);
                  }}
                  className="underline underline-offset-2"
                  style={{ color: "var(--a-ink)" }}
                >
                  패키지 페이지 열기
                </a>
              </div>
            )}
            {app.github && repoHref && (
              <div className="mt-0.5">
                <a
                  href={repoHref}
                  onClick={(e) => {
                    e.preventDefault();
                    void openExternalUrl(repoHref);
                  }}
                  className="underline underline-offset-2"
                  style={{ color: "var(--a-ink)" }}
                >
                  저장소 열기
                </a>
              </div>
            )}
          </dd>

          {!isTool && (
            <>
              <dt style={{ color: "var(--a-ink-subtle)" }}>서명한 회사</dt>
              <dd className="m-0 min-w-0 break-words">
                <div className="flex flex-wrap items-center gap-1.5">
                  <span
                    className="font-medium"
                    style={{
                      color:
                        sigDisplay.status === "unsigned"
                          ? "var(--a-recent)"
                          : sigDisplay.status === "valid"
                            ? "var(--a-ink)"
                            : "var(--a-ink-muted)",
                    }}
                  >
                    {sigDisplay.label}
                  </span>
                  {sigDisplay.detail && (
                    <span style={{ fontSize: 12, color: "var(--a-ink-subtle)" }}>
                      ({sigDisplay.detail})
                    </span>
                  )}
                </div>
                <div style={{ fontSize: 12, color: "var(--a-ink-subtle)" }}>
                  {SIGNATURE_EXPLANATION}
                </div>
              </dd>
            </>
          )}

          <dt style={{ color: "var(--a-ink-subtle)" }}>설치 날짜</dt>
          <dd className="m-0 tabular-nums" style={{ color: "var(--a-ink-muted)" }}>
            {app.installed_at ? formatDateShort(app.installed_at) : "확인 안 됨"}
          </dd>

          <dt style={{ color: "var(--a-ink-subtle)" }}>처음 발견</dt>
          <dd className="m-0 tabular-nums" style={{ color: "var(--a-ink-muted)" }}>
            {app.first_seen_at
              ? formatDateShort(app.first_seen_at)
              : "이 기능이 생긴 뒤부터 기록"}
          </dd>

          {descriptions.length > 0 && (
            <>
              <dt style={{ color: "var(--a-ink-subtle)" }}>소개</dt>
              <dd className="m-0 min-w-0 space-y-2">
                {descriptions.map((desc) => (
                  <div
                    key={desc.source}
                    className="rounded-md px-2.5 py-2"
                    style={{
                      backgroundColor: "var(--a-surface)",
                      border: "1px solid var(--a-border)",
                    }}
                  >
                    <div style={{ fontSize: 11, color: "var(--a-ink-subtle)" }}>
                      {formatDescriptionSource(desc.source)}
                    </div>
                    <p className="m-0 mt-1 whitespace-pre-wrap break-words" style={{ fontSize: 13 }}>
                      {desc.content}
                    </p>
                  </div>
                ))}
              </dd>
            </>
          )}

          {app.github && (app.release?.published_at || archivedText) && (
            <>
              <dt style={{ color: "var(--a-ink-subtle)" }}>저장소 상태</dt>
              <dd className="m-0 tabular-nums space-y-0.5" style={{ color: "var(--a-ink-muted)" }}>
                {app.release?.published_at && (
                  <div>
                    마지막 릴리스 {formatDateShort(app.release.published_at)} (
                    {formatAgeDays(app.release.age_days)})
                  </div>
                )}
                {archivedText && (
                  <div
                    style={{
                      color: app.github.archived ? "var(--a-recent)" : "var(--a-ink-muted)",
                      fontWeight: app.github.archived ? 600 : 400,
                    }}
                  >
                    보관 여부: {archivedText}
                  </div>
                )}
              </dd>
            </>
          )}

          {app.winget && app.winget.package_id && (
            <>
              <dt style={{ color: "var(--a-ink-subtle)" }}>패키지 ID</dt>
              <dd className="m-0 tabular-nums break-all" style={{ color: "var(--a-ink-muted)" }}>
                {app.winget.package_id}
              </dd>
            </>
          )}

          {!app.github && isWingetNoDate && (
            <>
              <dt style={{ color: "var(--a-ink-subtle)" }}>릴리스 날짜</dt>
              <dd className="m-0" style={{ color: "var(--a-ink-muted)" }}>
                <div>날짜 확인 안 됨</div>
                <div style={{ color: "var(--a-ink-subtle)" }}>
                  배포 날짜 정보가 없어 최소 경과일({minReleaseAgeDays}일) 판정을 하지 못했습니다.
                </div>
              </dd>
            </>
          )}

          {app.package?.published_at && (
            <>
              <dt style={{ color: "var(--a-ink-subtle)" }}>최신 버전 배포</dt>
              <dd className="m-0 tabular-nums" style={{ color: "var(--a-ink-muted)" }}>
                {formatDateShort(app.package.published_at)} ({formatAgeDays(app.package.age_days)})
              </dd>
            </>
          )}

          {app.package?.checked_at && (
            <>
              <dt style={{ color: "var(--a-ink-subtle)" }}>확인 시각</dt>
              <dd className="m-0 tabular-nums" style={{ color: "var(--a-ink-muted)" }}>
                {formatDateShort(app.package.checked_at)} {formatTimeShort(app.package.checked_at)}
              </dd>
            </>
          )}

          {!app.package && app.check_meta.checked_at && (
            <>
              <dt style={{ color: "var(--a-ink-subtle)" }}>확인 시각</dt>
              <dd className="m-0 tabular-nums" style={{ color: "var(--a-ink-muted)" }}>
                {formatDateShort(app.check_meta.checked_at)}{" "}
                {formatTimeShort(app.check_meta.checked_at)}
                {app.check_meta.from_cache ? " · 저장된 결과" : ""}
              </dd>
            </>
          )}

          {app.install_location ? (
            <>
              <dt style={{ color: "var(--a-ink-subtle)" }}>설치 위치</dt>
              <dd className="m-0 break-all" style={{ color: "var(--a-ink-muted)" }}>
                {app.install_location}
              </dd>
            </>
          ) : (
            app.executable_path && (
              <>
                <dt style={{ color: "var(--a-ink-subtle)" }}>실행 파일</dt>
                <dd className="m-0 break-all" style={{ color: "var(--a-ink-muted)" }}>
                  {app.executable_path}
                </dd>
              </>
            )
          )}
        </dl>
      </section>

      {/* 다운로드 기록 기반 출처 후보 (미확정) */}
      {!app.github && originCandidates.length > 0 && (
        <section
          aria-label="다운로드 기록 출처 후보"
          className="mt-5 pt-4"
          style={{ borderTop: "1px solid var(--a-border)" }}
        >
          <div className="mb-2 flex items-center gap-2">
            <h3 className="m-0 font-semibold" style={{ fontSize: 13 }}>
              다운로드 기록에서 찾은 후보
            </h3>
            <span
              className="rounded px-1.5 py-0.5 font-medium whitespace-nowrap"
              style={{
                fontSize: 11,
                backgroundColor: "var(--a-banner-bg)",
                color: "var(--a-recent)",
                border: "1px solid var(--a-banner-border)",
              }}
            >
              후보 · 미확정
            </span>
          </div>
          <p className="m-0 mb-2.5" style={{ fontSize: 12, color: "var(--a-ink-subtle)" }}>
            해시가 아닌 파일 이름 · 내부 실행 파일 이름 · 버전으로 찾았습니다. 확정하기 전에는 업데이트에 사용하지 않습니다.
          </p>
          <ul className="m-0 list-none space-y-2.5 p-0">
            {originCandidates.map((cand) => {
              const targetHref = safeHttpsUrl(cand.referrer_url ?? cand.download_url);
              return (
                <li
                  key={`${cand.file_name}-${cand.github_repo ?? cand.download_site ?? ""}`}
                  className="rounded-md px-3 py-2.5"
                  style={{
                    backgroundColor: "var(--a-surface)",
                    border: "1px solid var(--a-border)",
                    fontSize: 13,
                  }}
                >
                  <div className="flex flex-wrap items-start justify-between gap-2">
                    <div className="min-w-0 flex-1 space-y-0.5">
                      <div className="font-medium break-all">
                        {cand.github_repo ?? cand.download_site ?? cand.file_name}
                      </div>
                      <div style={{ fontSize: 12, color: "var(--a-ink-muted)" }}>
                        기록 파일: {cand.file_name} ·{" "}
                        <span className="whitespace-nowrap">
                          발견 {formatDateShort(cand.first_seen_at)}
                        </span>
                      </div>
                      <ul className="m-0 list-disc pl-4" style={{ fontSize: 12, color: "var(--a-ink-subtle)" }}>
                        {cand.reasons.map((r, idx) => (
                          <li key={idx}>{formatOriginMatchReason(r)}</li>
                        ))}
                      </ul>
                    </div>
                    <div className="flex shrink-0 items-center gap-1.5">
                      {targetHref && (
                        <button
                          type="button"
                          onClick={() => void openExternalUrl(targetHref)}
                          className="ak-transition inline-flex h-8 cursor-pointer items-center gap-1 rounded-md px-2.5"
                          style={{
                            fontSize: 12,
                            backgroundColor: "var(--a-bg)",
                            border: "1px solid var(--a-border)",
                            color: "var(--a-ink)",
                          }}
                        >
                          <ExternalLink aria-hidden="true" size={12} />
                          <span>열어 확인</span>
                        </button>
                      )}
                      {cand.github_repo && (
                        <button
                          type="button"
                          disabled={busy}
                          onClick={() => onConfirmCandidate(cand.github_repo!)}
                          className="ak-transition h-8 cursor-pointer rounded-md px-2.5 font-medium disabled:opacity-50"
                          style={{
                            fontSize: 12,
                            backgroundColor: "var(--a-accent-soft)",
                            border: 0,
                            color: "var(--a-accent)",
                          }}
                        >
                          연결 확정
                        </button>
                      )}
                    </div>
                  </div>
                </li>
              );
            })}
          </ul>
        </section>
      )}

      {/* 한 줄 메모 */}
      {onSaveNote && (
        <section
          aria-label="한 줄 메모"
          className="mt-5 pt-4"
          style={{ borderTop: "1px solid var(--a-border)" }}
        >
          <form onSubmit={(e) => void handleNoteSubmit(e)} className="space-y-2" style={{ fontSize: 13 }}>
            <div className="flex items-center justify-between gap-2">
              <label htmlFor="detail-note-input" className="font-semibold">
                한 줄 메모
              </label>
              <span className="tabular-nums" style={{ fontSize: 12, color: "var(--a-ink-subtle)" }}>
                {noteChars}/{MAX_NOTE_LENGTH}
              </span>
            </div>
            <div className="flex flex-wrap gap-2">
              <input
                ref={noteInputRef}
                id="detail-note-input"
                name="note"
                type="text"
                maxLength={MAX_NOTE_LENGTH}
                value={noteDraft}
                aria-invalid={noteError ? "true" : undefined}
                aria-describedby={noteError ? "detail-note-error" : "detail-note-hint"}
                onChange={(e) => {
                  setNoteDraft(e.target.value);
                  if (noteError) setNoteError(null);
                }}
                onKeyDown={(e) => {
                  if (e.key === "Enter" && (e.nativeEvent.isComposing || e.keyCode === 229)) {
                    e.preventDefault();
                  }
                }}
                placeholder="왜 받았는지 한 줄로 기록 (검색에 포함됨)"
                className="h-8 min-w-0 flex-1 rounded-md px-2.5 outline-none"
                style={{
                  fontSize: 13,
                  backgroundColor: "var(--a-surface)",
                  border: `1px solid ${noteError ? "var(--a-check)" : "var(--a-border-strong)"}`,
                  color: "var(--a-ink)",
                }}
              />
              <button
                type="submit"
                disabled={busy}
                className="h-8 shrink-0 cursor-pointer rounded-md px-3 font-medium disabled:opacity-50"
                style={{
                  fontSize: 13,
                  backgroundColor: "var(--a-accent-soft)",
                  border: 0,
                  color: "var(--a-accent)",
                }}
              >
                저장
              </button>
              {app.note && (
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => void onSaveNote(null)}
                  className="h-8 shrink-0 cursor-pointer rounded-md px-2.5 disabled:opacity-50"
                  style={{
                    fontSize: 13,
                    backgroundColor: "transparent",
                    border: "1px solid var(--a-border)",
                    color: "var(--a-ink-muted)",
                  }}
                >
                  삭제
                </button>
              )}
            </div>
            <p id="detail-note-hint" className="m-0" style={{ fontSize: 12, color: "var(--a-ink-subtle)" }}>
              목록 검색에서 메모 내용도 함께 찾습니다.
            </p>
            {noteError && (
              <p id="detail-note-error" role="alert" className="m-0" style={{ fontSize: 12, color: "var(--a-check)" }}>
                {noteError}
              </p>
            )}
          </form>
        </section>
      )}

      {/* 미연결 프로그램 후보 찾기 및 유력/약한 후보 구분 */}
      {!app.github && !isTool && (
        <div className="mt-5 pt-4" style={{ borderTop: "1px solid var(--a-border)" }}>
          <div className="mb-2.5 flex items-center justify-between gap-2">
            <h3 className="m-0 font-semibold" style={{ fontSize: 13 }}>
              GitHub 저장소 후보
            </h3>
            <button
              type="button"
              disabled={suggestLoading || busy}
              onClick={onSuggest}
              className="ak-transition inline-flex h-8 cursor-pointer items-center gap-1.5 rounded-md px-2.5 disabled:opacity-50"
              style={{
                fontSize: 13,
                backgroundColor: "var(--a-surface)",
                border: "1px solid var(--a-border)",
                color: "var(--a-ink)",
              }}
            >
              <Search aria-hidden="true" size={13} />
              <span>{suggestLoading ? "찾는 중..." : "후보 찾기"}</span>
            </button>
          </div>
          {app.candidates.length === 0 ? (
            <p className="m-0" style={{ fontSize: 13, color: "var(--a-ink-muted)" }}>
              후보 찾기를 눌러 저장소를 검색하거나 직접 연결할 수 있습니다.
            </p>
          ) : (
            <div className="flex flex-col gap-3">
              {strongCandidates.length > 0 && (
                <ul className="m-0 flex list-none flex-col gap-2.5 p-0">
                  {strongCandidates.map((cand) => (
                    <CandidateRow
                      key={cand.full_name}
                      cand={cand}
                      weak={false}
                      busy={busy}
                      onConfirm={onConfirmCandidate}
                    />
                  ))}
                </ul>
              )}
              {weakCandidates.length > 0 && (
                <details
                  open={expandWeakCandidates}
                  className="pt-1"
                  style={{
                    borderTop:
                      strongCandidates.length > 0 ? "1px solid var(--a-border)" : "none",
                  }}
                >
                  <summary
                    className="cursor-pointer py-1.5 font-medium"
                    style={{ fontSize: 13, color: "var(--a-ink-muted)" }}
                  >
                    부분 일치·별 수가 적은 후보 {weakCandidates.length}건
                  </summary>
                  <p
                    className="m-0 mt-1 mb-2.5"
                    style={{ fontSize: 13, color: "var(--a-ink-subtle)" }}
                  >
                    저장소 이름이 일부만 일치하거나 별 수가 적습니다. 저장소를 먼저 열어 확인한 뒤 연결하세요.
                  </p>
                  <ul className="m-0 flex list-none flex-col gap-2.5 p-0">
                    {weakCandidates.map((cand) => (
                      <CandidateRow
                        key={cand.full_name}
                        cand={cand}
                        weak
                        busy={busy}
                        onConfirm={onConfirmCandidate}
                      />
                    ))}
                  </ul>
                </details>
              )}
            </div>
          )}
        </div>
      )}

      {/* 제작자 릴리스 노트 원문 */}
      {app.release && (
        <div className="mt-5 pt-4" style={{ borderTop: "1px solid var(--a-border)" }}>
          <div className="mb-2 flex items-baseline justify-between gap-2">
            <h3 className="m-0 font-semibold" style={{ fontSize: 13 }}>
              릴리스 노트
            </h3>
            <span style={{ fontSize: 13, color: "var(--a-ink-subtle)" }}>제작자가 쓴 원문</span>
          </div>
          <ReleaseNotesView text={app.release.release_notes?.content} />
        </div>
      )}
    </aside>
  );
}
