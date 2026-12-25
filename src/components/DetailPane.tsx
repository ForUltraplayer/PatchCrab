/**
 * @file DetailPane.tsx
 * @brief 선택한 프로그램 상세 패널(버전 비교, 소유자 변경, 날짜 미확인 안내, 후보 분리, 제작자 원문)
 */
import {
  AlertTriangle,
  ArrowLeft,
  ArrowUpCircle,
  CheckCircle2,
  Clock,
  ExternalLink,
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
} from "lucide-react";
import { openExternalUrl } from "../api.ts";
import {
  RISK_TIER_LABEL,
  STATUS_LABEL,
  describeEvidence,
  formatAgeDays,
  formatDateShort,
  formatRawVersionForUi,
  formatReasonForUi,
  formatTimeShort,
  getAppRisk,
  managementLabel,
  riskTierColors,
  safeHttpsUrl,
} from "../format.ts";
import type { AppEntry, AppStatus, RepoCandidate, UpdateRiskTier } from "../types.ts";
import { AppIcon } from "./AppIcon.tsx";
import { ReleaseNotesView } from "./ReleaseNotesView.tsx";

interface DetailPaneProps {
  app: AppEntry;
  iconUri?: string | null;
  minReleaseAgeDays: number;
  expandWeakCandidates?: boolean;
  busy: boolean;
  suggestLoading: boolean;
  hasBackup?: boolean;
  onBack: () => void;
  onOpenLinkDialog: () => void;
  onSuggest: () => void;
  onConfirmCandidate: (repoFullName: string) => void;
  onUnlink: () => void;
  onToggleIgnore: () => void;
  onToggleSkip: () => void;
  onToggleProtect?: () => void;
  onSetRiskOverride?: (tier: UpdateRiskTier | null) => void;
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
  onBack,
  onOpenLinkDialog,
  onSuggest,
  onConfirmCandidate,
  onUnlink,
  onToggleIgnore,
  onToggleSkip,
  onToggleProtect,
  onSetRiskOverride,
  onRollback,
}: DetailPaneProps) {
  const releaseHref = safeHttpsUrl(app.release?.html_url ?? app.github?.html_url);
  const repoHref = safeHttpsUrl(app.github?.html_url);
  const evidence = app.github
    ? describeEvidence(app.github.evidence)
    : app.winget
      ? {
          title: "Windows 패키지 목록",
          detail: app.winget.package_id || "로컬 설치 항목",
        }
      : {
          title: "출처 근거 없음",
          detail:
            app.status === "untracked"
              ? formatReasonForUi(app.status_reason)
              : "설치 정보와 실행 파일에서 GitHub 주소를 찾지 못함",
        };
  const hasLatest = Boolean(app.latest_version_raw);
  const installedRawText = formatRawVersionForUi(app.installed_version_raw);
  const latestRawText = hasLatest ? formatRawVersionForUi(app.latest_version_raw) : "확인 불가";
  const canSkip = Boolean(
    app.latest_version_display || app.latest_version_raw || app.skipped_version,
  );
  const isWingetNoDate = Boolean(app.winget && !app.release?.published_at);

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
            {formatReasonForUi(app.status_reason)}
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
        {onToggleProtect && (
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

      {/* 출처 및 연결 근거 */}
      <dl
        className="m-0 mt-5 grid grid-cols-[88px_minmax(0,1fr)] gap-x-3 gap-y-2.5"
        style={{ fontSize: 13 }}
      >
        <dt style={{ color: "var(--a-ink-subtle)" }}>연결 근거</dt>
        <dd className="m-0 min-w-0 break-all">
          <div className="font-medium">{evidence.title}</div>
          <div style={{ color: "var(--a-ink-muted)" }}>{evidence.detail}</div>
        </dd>
        {app.github && repoHref && (
          <>
            <dt style={{ color: "var(--a-ink-subtle)" }}>저장소</dt>
            <dd className="m-0 break-all">
              <a
                href={repoHref}
                onClick={(e) => {
                  e.preventDefault();
                  void openExternalUrl(repoHref);
                }}
                className="underline underline-offset-2"
                style={{ color: "var(--a-ink)" }}
              >
                {app.github.full_name}
              </a>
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
        {app.release?.published_at ? (
          <>
            <dt style={{ color: "var(--a-ink-subtle)" }}>릴리스 날짜</dt>
            <dd className="m-0 tabular-nums" style={{ color: "var(--a-ink-muted)" }}>
              {formatDateShort(app.release.published_at)} ({formatAgeDays(app.release.age_days)})
            </dd>
          </>
        ) : (
          isWingetNoDate && (
            <>
              <dt style={{ color: "var(--a-ink-subtle)" }}>릴리스 날짜</dt>
              <dd className="m-0" style={{ color: "var(--a-ink-muted)" }}>
                <div>날짜 확인 안 됨</div>
                <div style={{ color: "var(--a-ink-subtle)" }}>
                  배포 날짜 정보가 없어 최소 경과일({minReleaseAgeDays}일) 판정을 하지 못했습니다.
                </div>
              </dd>
            </>
          )
        )}
        {app.check_meta.checked_at && (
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

      {/* 미연결 프로그램 후보 찾기 및 유력/약한 후보 구분 */}
      {!app.github && (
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
