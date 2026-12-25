/**
 * @file DetailPane.tsx
 * @brief 선택한 프로그램 상세 패널(버전 비교, 소유자 변경 경고, 근거, 후보 확정, 제작자 원문)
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
  Link2,
  Search,
} from "lucide-react";
import { openExternalUrl } from "../api.ts";
import {
  STATUS_LABEL,
  describeEvidence,
  formatAgeDays,
  formatDateShort,
  formatRawVersionForUi,
  formatReasonForUi,
  formatTimeShort,
  managementLabel,
  safeHttpsUrl,
} from "../format.ts";
import type { AppEntry, AppStatus } from "../types.ts";
import { AppIcon } from "./AppIcon.tsx";
import { ReleaseNotesView } from "./ReleaseNotesView.tsx";

interface DetailPaneProps {
  app: AppEntry;
  iconUri?: string | null;
  busy: boolean;
  suggestLoading: boolean;
  onBack: () => void;
  onOpenLinkDialog: () => void;
  onSuggest: () => void;
  onConfirmCandidate: (repoFullName: string) => void;
  onUnlink: () => void;
  onToggleIgnore: () => void;
  onToggleSkip: () => void;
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
    case "ignored":
      return <EyeOff aria-hidden="true" size={size} style={{ color: "var(--a-ink-subtle)" }} />;
  }
}

export function DetailPane({
  app,
  iconUri,
  busy,
  suggestLoading,
  onBack,
  onOpenLinkDialog,
  onSuggest,
  onConfirmCandidate,
  onUnlink,
  onToggleIgnore,
  onToggleSkip,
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
          detail: "설치 정보와 실행 파일에서 GitHub 주소를 찾지 못함",
        };
  const hasLatest = Boolean(app.latest_version_raw);
  const installedRawText = formatRawVersionForUi(app.installed_version_raw);
  const latestRawText = hasLatest ? formatRawVersionForUi(app.latest_version_raw) : "확인 불가";
  const canSkip = Boolean(app.latest_version_display || app.latest_version_raw || app.skipped_version);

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
          <p className="m-0 mt-0.5 break-words" style={{ fontSize: 13, color: "var(--a-ink-muted)" }}>
            {[app.publisher, managementLabel(app.management)].filter(Boolean).join(" · ")}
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
          <div className="font-semibold" style={{ fontSize: 14 }}>
            <span style={{ color: "var(--a-ink-muted)", fontWeight: 400 }}>{installedRawText}</span>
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
            <div className="break-words">{app.check_meta.error ?? "확인 중 문제가 발생했습니다."}</div>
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

      {/* 주요 동작: 동작 없는 업데이트 버튼 없음, 릴리스 페이지 열기만 제공 */}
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
        {app.release?.published_at && (
          <>
            <dt style={{ color: "var(--a-ink-subtle)" }}>릴리스 날짜</dt>
            <dd className="m-0 tabular-nums" style={{ color: "var(--a-ink-muted)" }}>
              {formatDateShort(app.release.published_at)} ({formatAgeDays(app.release.age_days)})
            </dd>
          </>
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
        {app.install_location && (
          <>
            <dt style={{ color: "var(--a-ink-subtle)" }}>설치 위치</dt>
            <dd className="m-0 break-all" style={{ color: "var(--a-ink-muted)" }}>
              {app.install_location}
            </dd>
          </>
        )}
      </dl>

      {/* 미연결 프로그램 후보 찾기 및 한 번에 연결 확정 */}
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
            <ul className="m-0 list-none space-y-2 p-0">
              {app.candidates.map((cand) => (
                <li
                  key={cand.full_name}
                  className="flex items-center justify-between gap-3 pb-2.5"
                  style={{ borderBottom: "1px solid var(--a-border)" }}
                >
                  <div className="min-w-0">
                    <div className="truncate font-medium" style={{ fontSize: 13 }}>
                      {cand.full_name}
                    </div>
                    <div className="tabular-nums" style={{ fontSize: 13, color: "var(--a-ink-muted)" }}>
                      {cand.match_reason} · ★{cand.stars.toLocaleString()}
                    </div>
                  </div>
                  <button
                    type="button"
                    disabled={busy}
                    onClick={() => onConfirmCandidate(cand.full_name)}
                    className="ak-transition h-8 shrink-0 cursor-pointer rounded-md px-3 font-medium disabled:opacity-50"
                    style={{
                      fontSize: 13,
                      backgroundColor: "var(--a-accent-soft)",
                      color: "var(--a-accent)",
                      border: 0,
                    }}
                  >
                    연결 확정
                  </button>
                </li>
              ))}
            </ul>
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
