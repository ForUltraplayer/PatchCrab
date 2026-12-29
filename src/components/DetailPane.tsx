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
  Pin,
  RotateCcw,
  Search,
  Shield,
  ShieldAlert,
  Sparkles,
  Trash2,
} from "lucide-react";
import { openExternalUrl } from "../api.ts";
import {
  fileBasedVersion,
  describeEvidence,
  formatAgeDays,
  formatArchivedStatus,
  formatDateShort,
  formatDateTime,
  formatDescriptionSource,
  formatOriginEvidence,
  formatOriginMatchReason,
  formatPackageOrigin,
  formatSignatureStatus,
  formatStatusReason,
  formatTimeShort,
  getAppRisk,
  isConfirmedVulnerable,
  formatVersionForUi,
  riskReasonText,
  riskTierColors,
  riskTierLabel,
  runtimeCount,
  safeHttpsUrl,
} from "../format.ts";
import { sameVersion } from "../version.ts";
import { currentLanguage, messageText, t } from "../i18n.ts";
import { canChooseVersion, canPin, canSkipVersion, filesMissing, isRuntimeBundle, isSystemManager, needsOwnUpdate, wingetActions, type SelectBlock } from "../selection.ts";
import type { AppEntry, AppStatus, RepoCandidate, UpdateRiskTier, VersionRequest } from "../types.ts";
import { AppIcon } from "./AppIcon.tsx";
import { PackageCommand } from "./PackageCommand.tsx";
import { PinNotice } from "./PinNotice.tsx";
import { ReceivedFiles } from "./ReceivedFiles.tsx";
import { CopyValue } from "./CopyCommand.tsx";
import { ActionButton, PathText } from "./DialogParts.tsx";
import { ReleaseNotesView } from "./ReleaseNotesView.tsx";
import { SecurityNotice } from "./SecurityNotice.tsx";
import { UninstallAction } from "./UninstallDialog.tsx";
import { VersionSwitch } from "./VersionPicker.tsx";
import { SetupSection, type SetupActions } from "./SetupSection.tsx";
import { WingetLink, canLinkWinget } from "./WingetLink.tsx";

const MAX_NOTE_LENGTH = 200;
/** flatpak의 64자 커밋은 앞부분만 보여 준다. */
const REVISION_LENGTH = 12;

interface DetailPaneProps {
  app: AppEntry;
  iconUri?: string | null;
  minReleaseAgeDays: number;
  expandWeakCandidates?: boolean;
  busy: boolean;
  checking: boolean;
  /** 이번에 목록을 읽지 못해 이전 값을 보여 주는 항목 */
  previousValue: boolean;
  /** 이 프로그램만 담은 확인 창을 연다. 업데이트할 수 없으면 `null`이다. */
  onUpdate: (() => void) | null;
  setupActions: SetupActions;
  /** 새 버전이 있지만 앱에서 업데이트할 수 없는 이유 */
  block: SelectBlock | null;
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
  onSetPinned: (pinned: boolean) => void;
  /** 고른 버전으로 바꾸는 확인 창을 연다. */
  onSwitchVersion: (request: VersionRequest) => void;
  onSetRiskOverride?: (tier: UpdateRiskTier | null) => void;
  onSaveNote?: (note: string | null) => Promise<void>;
  onToggleOriginHidden?: () => void;
  onUnregisterManual?: () => void;
  onRollback?: () => void;
  /** 받은 파일에서 꺼내 둔 항목 */
  receivedShown: boolean;
  onSetReceivedShown: (shown: boolean) => void;
  onOpenProgram: (id: string) => void;
  onSetLinkPackage: (packageName: string | null) => void;
  onSetWingetId: (packageId: string | null) => void;
  onRefreshIndex: () => void;
  onUninstall: () => void;
  /** 새 버전이 따로 설치된 항목. 목록에 없으면 `null`이다. */
  newer: AppEntry | null;
  qaFindWinget?: boolean;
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
  const owner = cand.owner || cand.full_name.split("/")[0] || t("candidate.unknown_owner");
  const repoHref = safeHttpsUrl(cand.html_url);
  const relDate = cand.latest_release_date
    ? t("candidate.latest_release", {
        release: [cand.latest_release_tag, formatDateShort(cand.latest_release_date)]
          .filter(Boolean)
          .join(" · "),
      })
    : t("candidate.no_release");

  return (
    <li
      className="flex flex-wrap items-center justify-between gap-3 pb-2.5"
      style={{ borderBottom: "1px solid var(--a-border)" }}
    >
      <div className="min-w-0 flex-[1_1_15rem] space-y-0.5">
        <div className="break-words font-medium" style={{ fontSize: 13 }}>
          {cand.full_name}
        </div>
        <div
          className="tabular-nums flex flex-wrap items-center gap-x-2.5 gap-y-0.5"
          style={{ fontSize: 13, color: "var(--a-ink-muted)" }}
        >
          <span className="whitespace-nowrap">{t("candidate.owner", { owner })}</span>
          <span className="whitespace-nowrap">★{cand.stars.toLocaleString(currentLanguage())}</span>
          <span className="whitespace-nowrap">{relDate}</span>
        </div>
        <div style={{ fontSize: 13, color: "var(--a-ink-subtle)" }}>{messageText(cand.match_reason_i18n, cand.match_reason)}</div>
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
            <span>{weak ? t("candidate.open_to_check") : t("detail.open_repo")}</span>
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
          {weak ? t("candidate.link_after_check") : t("common.confirm_link")}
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
  checking,
  previousValue,
  onUpdate,
  setupActions,
  block,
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
  onSetPinned,
  onSwitchVersion,
  onSetRiskOverride,
  onSaveNote,
  onToggleOriginHidden,
  onUnregisterManual,
  onRollback,
  receivedShown,
  onSetReceivedShown,
  onOpenProgram,
  onSetLinkPackage,
  onSetWingetId,
  onRefreshIndex,
  onUninstall,
  qaFindWinget,
  newer,
}: DetailPaneProps) {
  const noteInputRef = useRef<HTMLInputElement>(null);
  const [noteDraft, setNoteDraft] = useState(app.note ?? "");
  const [noteError, setNoteError] = useState<string | null>(null);
  // 저장소나 패키지를 바꾸면 이전 릴리스 목록에서 고른 것이 맞지 않으므로, 어느 저장소에서 고르는 중인지 함께 기억한다.
  const releaseSource = [app.id, app.github?.full_name, app.github?.package].join("|");
  const [choosingFrom, setChoosingFrom] = useState<string | null>(null);
  const choosing = choosingFrom === releaseSource;

  useEffect(() => setChoosingFrom(null), [releaseSource]);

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
  // 업데이트를 맡은 관리자가 따로 있어 저장소를 연결해도 쓰이지 않는다.
  const isPackaged = app.management === "npm" || app.management === "uv" || isSystemManager(app.management);
  const systemPackage = app.system_package;
  const securityFirst = Boolean(app.security && isConfirmedVulnerable(app.security));
  const evidence = app.github
    ? describeEvidence(app.github.evidence)
    : app.winget && app.winget.package_id
      ? {
          title: t("detail.winget_package"),
          detail: app.winget.package_id,
        }
      : app.package
        ? {
            title: app.package.name,
            detail: `${formatPackageOrigin(app.package)} · ${formatOriginEvidence(app.package.manager === "npm" ? "npm_global_folder" : "uv_tool_receipt")}`,
          }
      : systemPackage
        ? {
            title: `${systemPackage.manager} · ${systemPackage.name}`,
            detail: formatOriginEvidence("system_package"),
          }
      : app.origin_site
        ? {
            title: formatOriginEvidence(app.origin?.evidence_code),
            detail: `${app.origin_site.host} (${app.origin_site.url})`,
          }
        : {
            title: t("common.no_record"),
            detail: app.origin_candidates?.length ? t("detail.no_origin_with_candidates") : null,
          };
  const sigDisplay = formatSignatureStatus(app.signature);
  const archivedText = formatArchivedStatus(app.github?.archived);
  const originCandidates = app.origin_candidates ?? [];
  const descriptions = app.descriptions ?? [];
  const hasLatest = Boolean(app.latest_version_raw);
  const installedRawText = formatVersionForUi(app.installed_version_raw, app.own_version ? app.installed_version_display : null);
  const fileVersion = fileBasedVersion(app);
  const latestRawText = hasLatest ? formatVersionForUi(app.latest_version_raw) : t("version.latest_unknown");
  const canSkip = canSkipVersion(app);
  const bundle = isRuntimeBundle(app);
  const isWingetNoDate = Boolean(app.winget && !app.release?.published_at);
  const isUnmanaged = app.management === "unmanaged";
  const noteChars = [...noteDraft].length;

  const handleNoteSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!onSaveNote) return;
    const single = noteDraft.replace(/\r\n/g, " ").replace(/[\r\n]/g, " ").trim();
    if ([...single].length > MAX_NOTE_LENGTH) {
      setNoteError(t("detail.note_too_long", { max: MAX_NOTE_LENGTH }));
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
      aria-label={t("detail.label")}
      className="ak-detail-pane app-scroll min-h-0 overflow-y-auto px-6 py-5"
      style={{ backgroundColor: "var(--a-bg)" }}
    >
      {/* 좁은 창에서는 위에 고정되어, 아래로 내려가도 어느 프로그램인지 알고 목록으로 돌아갈 수 있다. */}
      <div data-testid="detail-head" className="ak-detail-head">
        <ActionButton onClick={onBack} aria-label={t("detail.back")} className="ak-back-btn">
          <ArrowLeft aria-hidden="true" size={14} />
          <span>{t("detail.back_short")}</span>
        </ActionButton>
        <span className="ak-detail-icon">
          <AppIcon name={app.name} dataUri={iconUri} size={40} />
        </span>
        <div className="min-w-0 flex-1">
          <h2 className="m-0 font-semibold leading-snug break-words" style={{ fontSize: 16, letterSpacing: "-0.015em" }}>
            {app.name}
          </h2>
          <p className="m-0 mt-0.5 break-words" style={{ fontSize: 13, color: "var(--a-ink-muted)" }}>
            {[
              app.publisher,
              messageText(app.disambiguator_i18n, app.disambiguator),
              t(`management.${app.management}`),
            ]
              .filter(Boolean)
              .join(" · ")}
          </p>
        </div>
        {onUpdate && (
          <button
            type="button"
            data-testid="update-this"
            disabled={busy || checking}
            onClick={onUpdate}
            className="ak-run-btn min-h-8 shrink-0 cursor-pointer rounded-md px-3.5 font-medium"
            style={{ fontSize: 13 }}
          >
            {t("detail.update_this")}
          </button>
        )}
      </div>

      {securityFirst && <SecurityNotice app={app} />}

      {/* 상태 및 원문 버전 비교 */}
      <div className="ak-version-box mt-5">
        <div className="min-w-0 space-y-1">
          <div className="flex items-center gap-1.5" style={{ fontSize: 13, fontWeight: 600 }}>
            <StatusGlyph status={app.status} />
            <span>{t(`status.${app.status}`)}</span>
            {filesMissing(app) && (
              <span data-testid="detail-missing-files" className="ak-tag" style={{ color: "var(--a-check)", borderColor: "var(--a-error-border)" }}>
                {t("row.badge.missing_files")}
              </span>
            )}
          </div>
          <p className="m-0" style={{ fontSize: 13, color: "var(--a-ink-muted)" }}>
            {formatStatusReason(app)}
          </p>
          {newer && (
            <ActionButton small data-testid="open-newer" onClick={() => onOpenProgram(newer.id)}>
              {t("detail.open_newer")}
            </ActionButton>
          )}
          {app.earlier_result_at && (
            <p data-testid="earlier-result" className="m-0" style={{ fontSize: 13, color: "var(--a-recent)" }}>
              {t("earlier_result_detail", { time: formatDateTime(app.earlier_result_at) })}
            </p>
          )}
          {previousValue && (
            <p data-testid="previous-value" className="m-0" style={{ fontSize: 13, color: "var(--a-recent)" }}>
              {t("detail.previous_value", { manager: app.management })}
            </p>
          )}
        </div>
        <div data-testid="detail-version" className="ak-version-values tabular-nums">
          {bundle ? (
            <>
              <div style={{ fontSize: 13, color: "var(--a-ink-subtle)" }}>{t("detail.runtimes")}</div>
              <div style={{ fontSize: 14, color: "var(--a-ink-muted)" }}>{runtimeCount(app)}</div>
            </>
          ) : (
          <>
          <div style={{ fontSize: 13, color: "var(--a-ink-subtle)" }}>{t("detail.raw_version")}</div>
          <div className="font-semibold break-all" style={{ fontSize: 14 }}>
            <span style={{ color: "var(--a-ink-muted)", fontWeight: 400 }}>{fileVersion ?? installedRawText}</span>
            {fileVersion && (
              <div style={{ fontSize: 12, fontWeight: 400, color: "var(--a-ink-subtle)" }}>
                {t("version.from_file")}
              </div>
            )}
            {app.status !== "untracked" && !fileVersion && !sameVersion(installedRawText, latestRawText) && (
              <>
                <span style={{ color: "var(--a-ink-subtle)" }}> → </span>
                <span
                  style={{
                    color: block !== null && block !== "protected"
                      ? "var(--a-ink-muted)"
                      : app.status === "outdated"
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
          </>
          )}
        </div>
      </div>

      {/* 파일이 없는 항목은 할 수 있는 일이 삭제라서 위에 둔다. */}
      {filesMissing(app) && !app.received_file && <UninstallAction app={app} busy={busy} onOpen={onUninstall} bare />}

      <PinNotice app={app} busy={busy} onSetPinned={onSetPinned} />

      {/* PatchCrab 자신은 위의 단추로 업데이트하고, 고정한 것은 바로 위에 적었다. */}
      {block && block !== "itself" && block !== "pinned" && (
        <div
          data-testid="detail-block"
          className="mt-4 flex items-start gap-2.5 py-2.5 pl-3 pr-3"
          style={{ borderLeft: "3px solid var(--a-recent)", backgroundColor: "var(--a-surface)", fontSize: 13 }}
        >
          <AlertTriangle aria-hidden="true" size={15} className="mt-0.5 shrink-0" style={{ color: "var(--a-recent)" }} />
          <div className="min-w-0">
            {needsOwnUpdate(block) && <div className="font-semibold">{t("row.badge.manual")}</div>}
            <div className="break-words">{t(`row.block.${block}`)}</div>
          </div>
        </div>
      )}

      {app.own_version && (
        <p data-testid="own-version" className="m-0 mt-2 break-words" style={{ fontSize: 12, color: "var(--a-ink-muted)" }}>
          {t("version.own", { version: formatVersionForUi(app.own_version) })}
        </p>
      )}

      {app.version_evidence && (
        <p className="m-0 mt-2 break-words" style={{ fontSize: 12, color: "var(--a-ink-muted)" }}>
          {t("version_evidence.release_digest", {
            repo: app.version_evidence.repo,
            tag: app.version_evidence.tag,
            file: app.version_evidence.file_name,
          })}
        </p>
      )}

      {app.package && <PackageCommand key={`package-${app.id}`} pkg={app.package} />}

      {app.received_file && (
        <ReceivedFiles app={app} busy={busy} onSetShown={onSetReceivedShown} onOpenProgram={onOpenProgram} />
      )}

      {/* 한 저장소에 패키지가 여럿이면 고른 패키지의 릴리스만 비교한다. */}
      {app.github && ((app.github.packages?.length ?? 0) > 1 || app.github.package) && (
        <div
          className="mt-4 rounded-md px-3.5 py-3"
          style={{
            backgroundColor: "var(--a-surface)",
            border: "1px solid var(--a-border)",
            fontSize: 13,
          }}
        >
          <label htmlFor="tag-package-select" className="font-semibold">
            {t("detail.tag_package")}
          </label>
          <p id="tag-package-hint" className="m-0 mt-1" style={{ color: "var(--a-ink-muted)" }}>
            {t("detail.tag_package_hint")}
          </p>
          <select
            id="tag-package-select"
            aria-describedby="tag-package-hint"
            disabled={busy}
            value={app.github.package ?? ""}
            onChange={(e) => onSetLinkPackage(e.target.value || null)}
            className="ak-select mt-2 w-full"
          >
            <option value="">{t("detail.tag_package_pick")}</option>
            {[...new Set([...(app.github.packages ?? []), ...(app.github.package ? [app.github.package] : [])])].map(
              (name) => (
                <option key={name} value={name}>
                  {name}
                </option>
              ),
            )}
          </select>
        </div>
      )}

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
              {app.github.owner_changed ? t("detail.owner_changed") : t("detail.repo_renamed")}
            </div>
            <div className="break-all" style={{ color: "var(--a-ink-muted)" }}>
              {app.github.repo_replaced
                ? t("core.owner_change_replaced", { repo: app.github.full_name })
                : `${app.github.original_full_name} → ${app.github.full_name}`}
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
            <span>{messageText(app.modified_warning_i18n, app.modified_warning)}</span>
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
              {t("common.set_dont_overwrite")}
            </button>
          )}
        </div>
      )}

      {/* 요청 한도 / 개별 확인 오류 안내 */}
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
              {messageText(app.check_meta.error_i18n, app.check_meta.error) || t("detail.check_problem")}
            </div>
            {app.check_meta.checked_at && (
              <div className="tabular-nums" style={{ color: "var(--a-ink-muted)" }}>
                {t("detail.last_checked", { time: formatDateTime(app.check_meta.checked_at) })}
                {app.check_meta.rate_limit_reset_at
                  ? ` · ${t("detail.reset_at", { time: formatTimeShort(app.check_meta.rate_limit_reset_at) })}`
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
              ...(onUpdate
                ? { backgroundColor: "var(--a-surface)", color: "var(--a-ink)", border: "1px solid var(--a-border)" }
                : { backgroundColor: "var(--a-accent)", color: "var(--a-accent-text)", border: 0 }),
            }}
          >
            <ExternalLink aria-hidden="true" size={14} />
            <span>{t("common.open_release_page")}</span>
          </button>
        )}
        {!isPackaged && (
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
            <span>{app.github ? t("action.change_repo") : t("action.link_repo")}</span>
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
            {app.skipped_version ? t("action.unskip") : t("action.skip")}
          </button>
        )}
        {onToggleProtect && !app.received_file && (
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
            <span>{app.protected ? t("action.unprotect") : t("common.dont_overwrite")}</span>
          </button>
        )}
        {canPin(app) && (
          <ActionButton data-testid="pin" disabled={busy} style={{ borderColor: "var(--a-border)", color: "var(--a-ink-muted)", fontWeight: 400 }} onClick={() => onSetPinned(true)}>
            <Pin aria-hidden="true" size={13} />
            <span>{t("action.pin")}</span>
          </ActionButton>
        )}
        {canChooseVersion(app) && (
          <ActionButton data-testid="choose-version" disabled={busy} style={{ borderColor: "var(--a-border)", fontWeight: 400 }} aria-expanded={choosing} onClick={() => setChoosingFrom(choosing ? null : releaseSource)}>
            {t("action.choose_version")}
          </ActionButton>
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
            <span>{t("action.rollback_previous")}</span>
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
          {app.ignored ? t("action.unignore") : t("action.ignore")}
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
            <span>{app.origin_hidden ? t("action.show_unknown") : t("unknown_origin.hide")}</span>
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
            <span>{t("action.unregister")}</span>
          </button>
        )}
        {receivedShown && (
          <button
            type="button"
            disabled={busy}
            onClick={() => onSetReceivedShown(false)}
            className="ak-transition inline-flex h-8 cursor-pointer items-center rounded-md px-2.5 disabled:opacity-50"
            style={{
              fontSize: 13,
              backgroundColor: "var(--a-surface)",
              border: "1px solid var(--a-border)",
              color: "var(--a-ink-muted)",
            }}
          >
            {t("received.put_back")}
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
            {t("action.unlink")}
          </button>
        )}
      </div>

      {/* 같은 부모 아래의 key가 겹치면 React가 이전 칸을 지우지 못해 다시 그릴 때마다 쌓인다. */}
      {choosing && canChooseVersion(app) && <VersionSwitch key={`version-${releaseSource}`} app={app} busy={busy || checking} onReview={onSwitchVersion} />}

      {/* 업데이트 영향 및 직접 변경. 여러 런타임을 묶은 항목에는 하나의 영향을 말할 수 없다. */}
      {!bundle && <div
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
              <span>{riskTierLabel(riskInfo.tier, riskInfo.unclassified)}</span>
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
                {t("common.set_by_user")}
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
              {t("detail.risk_reset")}
            </button>
          )}
        </div>
        <p id="risk-tier-reason" className="m-0" style={{ color: "var(--a-ink-muted)" }}>
          {riskReasonText(riskInfo)}
        </p>
        {onSetRiskOverride && (
          <div className="flex flex-wrap items-center gap-2">
            <label
              htmlFor="risk-tier-select"
              style={{ fontSize: 12, color: "var(--a-ink-subtle)" }}
            >
              {t("detail.risk_change")}
            </label>
            <select
              id="risk-tier-select"
              aria-describedby="risk-tier-reason"
              disabled={busy}
              value={riskInfo.tier}
              onChange={(e) => onSetRiskOverride(e.target.value as UpdateRiskTier)}
              className="ak-select"
            >
              {(["easy", "one_by_one", "when_needed"] as const).map((tier) => (
                <option key={tier} value={tier}>
                  {riskTierLabel(tier, tier === riskInfo.tier && riskInfo.unclassified)}
                </option>
              ))}
            </select>
          </div>
        )}
      </div>}

      {!securityFirst && <SecurityNotice app={app} />}

      {/* 출처 칸 */}
      <section aria-label={t("detail.source_section")} className="mt-5">
        <h3 className="m-0 mb-2.5 font-semibold" style={{ fontSize: 13 }}>
          {t("detail.source")}
        </h3>
        <dl
          className="m-0 grid grid-cols-[124px_minmax(0,1fr)] gap-x-3 gap-y-2.5"
          style={{ fontSize: 13 }}
        >
          <dt style={{ color: "var(--a-ink-subtle)" }}>{t("detail.source_evidence")}</dt>
          <dd className="m-0 min-w-0 break-words">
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
                  {t("detail.unconfirmed")}
                </span>
              )}
            </div>
            {evidence.detail && (
              <div style={{ color: "var(--a-ink-muted)" }}>
                {app.github ? `${evidence.title} · ${evidence.detail}` : evidence.detail}
              </div>
            )}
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
                  {t("detail.open_package")}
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
                  {t("detail.open_repo")}
                </a>
              </div>
            )}
          </dd>

          {!isPackaged && (
            <>
              <dt style={{ color: "var(--a-ink-subtle)" }}>{t("detail.signer")}</dt>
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
              </dd>
            </>
          )}

          <dt style={{ color: "var(--a-ink-subtle)" }}>{t("detail.installed_at")}</dt>
          <dd className="m-0 tabular-nums" style={{ color: "var(--a-ink-muted)" }}>
            {app.installed_at ? formatDateShort(app.installed_at) : t("unknown")}
          </dd>

          <dt style={{ color: "var(--a-ink-subtle)" }}>{t("detail.first_seen")}</dt>
          <dd className="m-0 tabular-nums" style={{ color: "var(--a-ink-muted)" }}>
            {app.first_seen_at
              ? formatDateShort(app.first_seen_at)
              : t("common.no_record")}
          </dd>

          {descriptions.length > 0 && (
            <>
              <dt style={{ color: "var(--a-ink-subtle)" }}>{t("detail.description")}</dt>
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
              <dt style={{ color: "var(--a-ink-subtle)" }}>{t("detail.repo_status")}</dt>
              <dd className="m-0 tabular-nums space-y-0.5" style={{ color: "var(--a-ink-muted)" }}>
                {app.release?.published_at && (
                  <div>
                    {t("detail.last_release", {
                      date: formatDateShort(app.release.published_at),
                      age: formatAgeDays(app.release.age_days),
                    })}
                  </div>
                )}
                {archivedText && (
                  <div
                    style={{
                      color: app.github.archived ? "var(--a-recent)" : "var(--a-ink-muted)",
                      fontWeight: app.github.archived ? 600 : 400,
                    }}
                  >
                    {t("detail.archived", { status: archivedText })}
                  </div>
                )}
              </dd>
            </>
          )}

          {app.winget && app.winget.package_id && (
            <>
              <dt style={{ color: "var(--a-ink-subtle)" }}>{t("detail.package_id")}</dt>
              <dd className="m-0 tabular-nums break-all" style={{ color: "var(--a-ink-muted)" }}>
                {app.winget.package_id}
              </dd>
            </>
          )}

          {!app.github && isWingetNoDate && (
            <>
              <dt style={{ color: "var(--a-ink-subtle)" }}>{t("detail.release_date")}</dt>
              <dd className="m-0" style={{ color: "var(--a-ink-muted)" }}>
                <div>{t("unknown")}</div>
                {/* 최신이거나 대기 기간이 없으면 확인할 것이 없다. */}
                {app.status !== "up_to_date" && minReleaseAgeDays > 0 && (
                  <div style={{ color: "var(--a-ink-subtle)" }}>
                    {t("detail.release_date_reason", { count: minReleaseAgeDays })}
                  </div>
                )}
              </dd>
            </>
          )}

          {app.package?.published_at && (
            <>
              <dt style={{ color: "var(--a-ink-subtle)" }}>{t("detail.package_published")}</dt>
              <dd className="m-0 tabular-nums" style={{ color: "var(--a-ink-muted)" }}>
                {formatDateShort(app.package.published_at)} ({formatAgeDays(app.package.age_days)})
              </dd>
            </>
          )}

          {app.package?.checked_at && (
            <>
              <dt style={{ color: "var(--a-ink-subtle)" }}>{t("detail.checked_at")}</dt>
              <dd className="m-0 tabular-nums" style={{ color: "var(--a-ink-muted)" }}>
                {formatDateTime(app.package.checked_at)}
              </dd>
            </>
          )}

          {systemPackage && (
            <>
              <dt style={{ color: "var(--a-ink-subtle)" }}>{t("detail.system_origin")}</dt>
              <dd className="m-0 min-w-0 break-words" style={{ color: "var(--a-ink-muted)" }}>
                {systemPackage.local ? t("detail.system_local") : systemPackage.origin ?? t("unknown")}
              </dd>
              {systemPackage.revision && !bundle && (
                <>
                  <dt style={{ color: "var(--a-ink-subtle)" }}>{t("detail.revision")}</dt>
                  <dd className="m-0 break-all tabular-nums" style={{ color: "var(--a-ink-muted)" }}>
                    {systemPackage.revision.length > REVISION_LENGTH ? (
                      <CopyValue value={systemPackage.revision} shown={systemPackage.revision.slice(0, REVISION_LENGTH)} />
                    ) : (
                      systemPackage.revision
                    )}
                  </dd>
                </>
              )}
              {(systemPackage.held || systemPackage.auto_update) && (
                <>
                  <dt style={{ color: "var(--a-ink-subtle)" }}>{t("detail.auto_update")}</dt>
                  <dd className="m-0" style={{ color: "var(--a-ink-muted)" }}>
                    {systemPackage.held ? t("detail.held", { manager: systemPackage.manager }) : t("detail.auto_update_on")}
                  </dd>
                </>
              )}
              {systemPackage.manager === "apt" && (
                <>
                  <dt style={{ color: "var(--a-ink-subtle)" }}>{t("detail.index_time")}</dt>
                  <dd className="m-0" style={{ color: "var(--a-ink-muted)" }}>
                    <div className="tabular-nums">
                      {systemPackage.index_time ? formatDateShort(systemPackage.index_time) : t("common.no_record")}
                    </div>
                    <button
                      type="button"
                      disabled={busy || checking}
                      onClick={onRefreshIndex}
                      className="mt-1 h-7 cursor-pointer rounded-md px-2 disabled:opacity-50"
                      style={{
                        fontSize: 12,
                        backgroundColor: "var(--a-surface)",
                        border: "1px solid var(--a-border)",
                        color: "var(--a-ink)",
                      }}
                    >
                      {t("action.refresh_index")}
                    </button>
                  </dd>
                </>
              )}
            </>
          )}

          {!app.package && app.check_meta.checked_at && (
            <>
              <dt style={{ color: "var(--a-ink-subtle)" }}>{t("detail.checked_at")}</dt>
              <dd className="m-0 tabular-nums" style={{ color: "var(--a-ink-muted)" }}>
                {formatDateTime(app.check_meta.checked_at)}
                {app.check_meta.from_cache || previousValue ? ` · ${t("detail.from_cache")}` : ""}
              </dd>
            </>
          )}

          {app.install_scope && (
            <>
              <dt style={{ color: "var(--a-ink-subtle)" }}>{t("detail.install_scope")}</dt>
              <dd data-testid="install-scope" className="m-0 break-words" style={{ color: "var(--a-ink-muted)" }}>
                {app.install_scope.scope === "unknown" && app.install_scope.evidence?.length ? (
                  <details>
                    <summary className="min-h-6 cursor-pointer">{t("detail.scope_conflict")}</summary>
                    <ul className="m-0 list-disc pl-4" style={{ fontSize: 12 }}>
                      {app.install_scope.evidence.map((e) => (
                        <li key={e.source}>
                          {t(`scope_source.${e.source}`)}: {t(`install_scope.${e.scope}`)}
                        </li>
                      ))}
                    </ul>
                  </details>
                ) : (
                  t(`install_scope.${app.install_scope.scope}`)
                )}
              </dd>
            </>
          )}

          {app.install_location ? (
            <>
              <dt style={{ color: "var(--a-ink-subtle)" }}>{t("detail.install_location")}</dt>
              <dd className="m-0" style={{ color: "var(--a-ink-muted)" }}>
                <PathText path={app.install_location} />
              </dd>
            </>
          ) : (
            <>
              {app.found_location && (
                <>
                  <dt style={{ color: "var(--a-ink-subtle)" }}>{t("detail.install_location")}</dt>
                  <dd data-testid="found-location" className="m-0" style={{ color: "var(--a-ink-muted)" }}>
                    <PathText path={app.found_location.path} />
                    <div style={{ fontSize: 12, color: "var(--a-ink-subtle)" }}>{t(`found_from.${app.found_location.source}`)}</div>
                  </dd>
                </>
              )}
              {app.executable_path && (
                <>
                  <dt style={{ color: "var(--a-ink-subtle)" }}>{t("detail.executable")}</dt>
                  <dd className="m-0" style={{ color: "var(--a-ink-muted)" }}>
                    <PathText path={app.executable_path} />
                  </dd>
                </>
              )}
            </>
          )}
        </dl>
      </section>

      {!app.received_file && <SetupSection key={`setup-${app.id}`} app={app} busy={busy} actions={setupActions} />}

      {!app.received_file && (
        <ReceivedFiles app={app} busy={busy} onSetShown={onSetReceivedShown} onOpenProgram={onOpenProgram} />
      )}

      {(canLinkWinget(app) || wingetActions(app).linked || wingetActions(app).restore) && (
        <WingetLink key={`winget-${app.id}`} app={app} busy={busy} autoFind={qaFindWinget} onSetWingetId={onSetWingetId} />
      )}

      {/* 다운로드 기록 기반 출처 후보 (미확정) */}
      {!app.github && originCandidates.length > 0 && (
        <section
          aria-label={t("detail.origin_candidates_label")}
          className="mt-5 pt-4"
          style={{ borderTop: "1px solid var(--a-border)" }}
        >
          <div className="mb-2 flex items-center gap-2">
            <h3 className="m-0 font-semibold" style={{ fontSize: 13 }}>
              {t("detail.origin_candidates")}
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
              {t("detail.origin_candidate_badge")}
            </span>
          </div>
          <p className="m-0 mb-2.5" style={{ fontSize: 12, color: "var(--a-ink-subtle)" }}>
            {t("detail.origin_candidates_hint")}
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
                        {t("detail.record_file", { file: cand.file_name })} ·{" "}
                        <span className="whitespace-nowrap">
                          {t("detail.found_at", { date: formatDateShort(cand.first_seen_at) })}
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
                          <span>{t("detail.open_to_check")}</span>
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
                          {t("common.confirm_link")}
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
          aria-label={t("detail.note")}
          className="mt-5 pt-4"
          style={{ borderTop: "1px solid var(--a-border)" }}
        >
          <form onSubmit={(e) => void handleNoteSubmit(e)} className="space-y-2" style={{ fontSize: 13 }}>
            <div className="flex items-center justify-between gap-2">
              <label htmlFor="detail-note-input" className="font-semibold">
                {t("detail.note")}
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
                aria-describedby={noteError ? "detail-note-error" : undefined}
                onChange={(e) => {
                  setNoteDraft(e.target.value);
                  if (noteError) setNoteError(null);
                }}
                onKeyDown={(e) => {
                  if (e.key === "Enter" && (e.nativeEvent.isComposing || e.keyCode === 229)) {
                    e.preventDefault();
                  }
                }}
                placeholder={t("detail.note_placeholder")}
                className="h-8 min-w-0 flex-1 rounded-md px-2.5 outline-none"
                style={{
                  fontSize: 13,
                  backgroundColor: "var(--a-surface)",
                  border: `1px solid ${noteError ? "var(--a-check)" : "var(--a-border-strong)"}`,
                  color: "var(--a-ink)",
                }}
              />
              {/* 바꾼 것이 없으면 저장할 것도 없다. */}
              <ActionButton type="submit" disabled={busy || noteDraft.trim() === (app.note ?? "")}>
                {t("common.save")}
              </ActionButton>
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
                  {t("common.delete")}
                </button>
              )}
            </div>
            {noteError && (
              <p id="detail-note-error" role="alert" className="m-0" style={{ fontSize: 12, color: "var(--a-check)" }}>
                {noteError}
              </p>
            )}
          </form>
        </section>
      )}

      {/* 미연결 프로그램 후보 찾기 및 유력/약한 후보 구분 */}
      {!app.github && !isPackaged && !app.received_file && (
        <div className="mt-5 pt-4" style={{ borderTop: "1px solid var(--a-border)" }}>
          <div className="mb-2.5 flex items-center justify-between gap-2">
            <h3 className="m-0 font-semibold" style={{ fontSize: 13 }}>
              {t("detail.repo_candidates")}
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
              <span>{suggestLoading ? t("detail.searching") : t("detail.find_candidates")}</span>
            </button>
          </div>
          {app.candidates.length > 0 && (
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
                    {t("detail.weak_candidates", { count: weakCandidates.length })}
                  </summary>
                  <ul className="m-0 mt-1 flex list-none flex-col gap-2.5 p-0">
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
          <h3 className="m-0 mb-2 font-semibold" style={{ fontSize: 13 }}>
            {t("detail.release_notes")}
          </h3>
          <ReleaseNotesView text={app.release.release_notes?.content} />
        </div>
      )}

      {!app.received_file && !filesMissing(app) && <UninstallAction app={app} busy={busy} onOpen={onUninstall} />}
    </aside>
  );
}
