/**
 * @file UpdateItemCard.tsx
 * @brief 확인 창의 프로그램 하나: 방식 · 파일 · 검증 · 경고 · 확인란과 이번만 제외. 확인할 것이 없으면 한 줄로 접는다.
 */
import { useId, type ReactNode } from "react";
import { AlertTriangle, ChevronDown, ChevronRight, ExternalLink, Shield, ShieldAlert, XCircle } from "lucide-react";
import { openExternalUrl } from "../api.ts";
import { formatDisplayVersionForUi, getAppRisk, riskReasonText, riskTierColors, riskTierLabel, safeHttpsUrl } from "../format.ts";
import { messageText, t } from "../i18n.ts";
import { isSystemManager } from "../selection.ts";
import type { UpdatePlanItem } from "../types.ts";
import { SEVERE_CHECKS, isToolItem, removalRows, type StartBox } from "../updateRun.ts";
import { CloseControl, type Closer } from "./CloseRunning.tsx";
import { CommandText } from "./CopyCommand.tsx";
import { RiskGlyph } from "./DetailPane.tsx";
import { ActionButton, PathText } from "./DialogParts.tsx";

export function formatBytes(bytes: number | null | undefined): string {
  if (!bytes || bytes <= 0) return t("bytes.unknown");
  if (bytes >= 1024 ** 3) {
    return `${(bytes / 1024 ** 3).toFixed(1)} GB`;
  }
  if (bytes >= 1024 * 1024) {
    return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
  }
  return `${Math.max(1, Math.round(bytes / 1024))} KB`;
}

function verificationLabel(item: UpdatePlanItem): string {
  if (item.needs_asset_selection) return t("update.after_pick");
  if (isToolItem(item) || isSystemManager(item.method)) return t("update.tool_verified", { manager: item.method });
  const info = item.verification;
  const source = messageText(info.checksum_asset_name_i18n, info.checksum_asset_name);
  return info.kind === "checksum_file" && source
    ? t("verification.checksum_file_named", { source })
    : t(`verification.${info.kind}`);
}

function assetReason(asset: UpdatePlanItem["asset_candidates"][number]): string {
  return asset.reason_i18n?.length
    ? asset.reason_i18n.map((m) => messageText(m)).join(" · ")
    : asset.reason;
}

function targetText(item: UpdatePlanItem): ReactNode {
  if (item.command) return <CommandText command={item.command} />;
  if (item.method === "winget") {
    return item.winget_source
      ? t("update.winget_target", { id: item.winget_id ?? t("unknown"), source: item.winget_source })
      : item.winget_id ?? t("unknown");
  }
  if (item.needs_asset_selection) return <Alert>{t("update.excluded_pick_file")}</Alert>;
  if (!item.selected_asset) return t("update.no_file");
  return (
    <>
      <PathText path={item.selected_asset.name} /> ({formatBytes(item.selected_asset.size)})
    </>
  );
}

/** 표 안의 경고. `data-warning`은 접힌 줄에 경고가 숨지 않았는지 화면 점검에서 찾는 표시이다. */
function Alert({ children }: { children: ReactNode }) {
  return (
    <span data-warning className="font-medium break-words" style={{ color: "var(--a-check)" }}>
      {children}
    </span>
  );
}

function Warning({
  severe = false,
  icon,
  action,
  children,
  testId,
}: {
  severe?: boolean;
  icon?: ReactNode;
  action?: ReactNode;
  children: ReactNode;
  testId?: string;
}) {
  return (
    <div
      data-warning
      data-testid={testId}
      className="ak-banner rounded px-2.5 py-2"
      style={{
        fontSize: severe ? 13 : 12,
        backgroundColor: severe ? "var(--a-error-bg)" : "var(--a-banner-bg)",
        border: `1px solid ${severe ? "var(--a-error-border)" : "var(--a-banner-border)"}`,
      }}
    >
      <span className="ak-banner-text flex items-start gap-2">
        <span className="mt-0.5 shrink-0" style={{ color: severe ? "var(--a-check)" : "var(--a-recent)" }}>
          {icon ?? <AlertTriangle aria-hidden="true" size={14} />}
        </span>
        <span className="min-w-0 flex-1 break-words">{children}</span>
      </span>
      {action && <span className="ak-banner-actions">{action}</span>}
    </div>
  );
}

export function RiskBadge({ item }: { item: Pick<UpdatePlanItem, "update_risk"> }) {
  const { tier, unclassified } = getAppRisk(item);
  const { bg, fg } = riskTierColors(tier);
  return (
    <span
      className="inline-flex items-center gap-1 rounded px-2 py-0.5 font-medium whitespace-nowrap"
      style={{ fontSize: 12, backgroundColor: bg, color: fg }}
    >
      <RiskGlyph tier={tier} size={12} />
      <span>{riskTierLabel(tier, unclassified)}</span>
    </span>
  );
}

function VersionChange({ item }: { item: UpdatePlanItem }) {
  return (
    <span className="tabular-nums" style={{ fontSize: 13 }}>
      <span style={{ color: "var(--a-ink-muted)" }}>{formatDisplayVersionForUi(item.from_version)}</span>
      <span style={{ color: "var(--a-ink-subtle)" }}> → </span>
      <strong style={{ color: "var(--a-accent)" }}>{formatDisplayVersionForUi(item.to_version)}</strong>
    </span>
  );
}

export const cardId = (appId: string) => `update-item-${appId}`;

export interface CheckRowsProps {
  boxes: readonly StartBox[];
  checked: readonly string[];
  onCheck: (box: StartBox, value: boolean) => void;
  busy: boolean;
}

/** 카드 아래의 확인란. `describedBy`는 어느 프로그램의 확인란인지 읽어 줄 요소이다. */
export function CheckRows({ boxes, checked, onCheck, busy, describedBy }: CheckRowsProps & { describedBy: string }) {
  if (boxes.length === 0) return null;
  return (
    <div data-testid="start-checks" className="ak-checks">
      {boxes.map((box) => (
        <label key={box.id} data-severe={SEVERE_CHECKS.includes(box.check) || undefined} className="ak-check">
          <input
            type="checkbox"
            checked={checked.includes(box.id)}
            disabled={busy}
            aria-describedby={describedBy}
            onChange={(e) => onCheck(box, e.target.checked)}
            className="mt-0.5 shrink-0"
          />
          <span className="min-w-0 break-words">{t(`update.check.${box.check}`)}</span>
        </label>
      ))}
    </div>
  );
}

interface UpdateItemCardProps extends CheckRowsProps {
  item: UpdatePlanItem;
  /** 백업을 보관하면 되돌릴 수 있는데 보관하지 않는 설정이다. */
  rollbackOff: boolean;
  /** 만들 백업의 예상 크기. 창을 연 뒤에 알게 된다. */
  backupBytes: number | undefined;
  /** 막힌 이유를 짧게 적은 표시 */
  badge: string | null;
  /** 계획을 관리자 권한으로 실행한다. */
  elevated: boolean;
  /** 접을 수 있는 줄이면 펼친 상태와 바꾸는 함수. 없으면 항상 펼친다. */
  fold?: { open: boolean; toggle: () => void };
  closer: Closer;
  onPickAsset: (name: string) => void;
  onExclude: () => void;
  onProtect: () => void;
}

export function UpdateItemCard({ item, rollbackOff, backupBytes, badge, elevated, fold, busy, closer, boxes, checked, onCheck, onPickAsset, onExclude, onProtect }: UpdateItemCardProps) {
  const id = cardId(item.app_id);
  // 프로그램 ID에는 공백이 있을 수 있어 `aria-describedby`에 그대로 쓰지 않는다.
  const nameId = useId();
  const folded = fold !== undefined && !fold.open;
  const exclude = (
    <ActionButton small disabled={busy} aria-label={t("update.exclude_label", { name: item.app_name })} onClick={onExclude}>
      {t("update.exclude")}
    </ActionButton>
  );
  return (
    <li
      id={id}
      tabIndex={-1}
      aria-label={item.app_name}
      data-testid={fold ? "ready-item" : "review-item"}
      className={`ak-item ak-focus-shown ${fold ? "ak-item-row" : ""}`}
    >
      <div className="ak-item-head">
        {fold ? (
          <>
            <button type="button" aria-expanded={fold.open} aria-controls={`${id}-body`} onClick={fold.toggle} className="ak-item-toggle">
              {fold.open ? <ChevronDown aria-hidden="true" size={14} /> : <ChevronRight aria-hidden="true" size={14} />}
              <span className="min-w-0 break-words">{item.app_name}</span>
            </button>
            <RiskBadge item={item} />
          </>
        ) : (
          <div className="flex min-w-0 flex-1 flex-wrap items-center gap-2">
            <h3 id={nameId} className="m-0 min-w-0 font-semibold break-words" style={{ fontSize: 14 }}>
              {item.app_name}
            </h3>
            {badge && (
              <span data-testid="item-blocked-badge" data-warning className="ak-blocked-badge" data-tone={item.block_code === "admin_required" ? "admin" : undefined}>
                {badge}
              </span>
            )}
          </div>
        )}
        <span className="ak-item-side">
          <VersionChange item={item} />
          {exclude}
        </span>
      </div>
      {!folded && (
        <div id={`${id}-body`} className="flex flex-col gap-2.5">
          <ItemFacts item={item} boxes={boxes} rollbackOff={rollbackOff} backupBytes={backupBytes} elevated={elevated} busy={busy} closer={closer} />
          <ItemWarnings item={item} busy={busy} onPickAsset={onPickAsset} onProtect={onProtect} />
          <CheckRows boxes={boxes} checked={checked} onCheck={onCheck} busy={busy} describedBy={nameId} />
        </div>
      )}
    </li>
  );
}

function ItemFacts({ item, boxes, rollbackOff, backupBytes, elevated, busy, closer }: Pick<UpdateItemCardProps, "item" | "boxes" | "rollbackOff" | "backupBytes" | "elevated" | "busy" | "closer">) {
  const risk = getAppRisk(item);
  const removal = removalRows(item, boxes);
  const muted = { color: "var(--a-ink-muted)" };
  const behavior = item.upgrade_behavior && t(`upgrade_behavior.${item.upgrade_behavior}`);
  const facts: [string, ReactNode, string?][] = [
    [t("update.method"), t(`method.${item.method}`)],
    [
      t("update.risk"),
      <span className="flex flex-wrap items-center gap-2">
        <RiskBadge item={item} />
        {risk.source === "user" && <span className="ak-tag">{t("common.set_by_user")}</span>}
        {removal.riskReason && <span style={muted}>{riskReasonText(risk)}</span>}
      </span>,
    ],
    [item.command ? t("update.tool_command") : t("update.target"), targetText(item)],
    ...(isToolItem(item)
      ? [[t("update.tool_location"), <span style={muted}>{item.install_location ? <PathText path={item.install_location} /> : t("unknown")}</span>] as [string, ReactNode]]
      : []),
    [
      t("update.verification"),
      item.verification.kind === "none" && !item.needs_asset_selection && !isToolItem(item) && !isSystemManager(item.method) ? (
        <Alert>{verificationLabel(item)}</Alert>
      ) : (
        verificationLabel(item)
      ),
    ],
    [
      t("update.admin"),
      <span style={muted}>
        {item.block_code === "admin_required"
          ? t("update.admin_only")
          : elevated && !item.blocked_reason
            ? t("update.admin_runs")
            : item.requires_admin
              ? t("update.admin_maybe")
              : t("update.admin_no")}
      </span>,
    ],
    [
      t("update.install_scope"),
      <>
        <span style={muted}>{t(`install_scope.${item.install_scope ?? "unknown"}`)}</span>
        {item.both_scopes && !item.blocked_reason && item.install_scope !== "unknown" && (
          <div>
            <Alert>{t("update.both_scopes", { scope: t(`install_scope.${item.install_scope!}`) })}</Alert>
          </div>
        )}
      </>,
      "item-scope",
    ],
    ...(item.switch?.pin ? [[t("pin.section"), t("pin.after"), "item-pin"] as [string, ReactNode, string]] : []),
    ...(behavior && removal.behavior
      ? [[t("update.behavior"), item.upgrade_behavior === "install" ? <span style={muted}>{behavior}</span> : <Alert>{behavior}</Alert>] as [string, ReactNode]]
      : []),
    [
      t("update.running"),
      item.running_processes.length > 0 ? (
        <div className="flex flex-col items-stretch gap-1.5">
          <Alert>{t("update.running_yes", { processes: item.running_processes.join(", ") })}</Alert>
          <CloseControl target={item} closer={closer} label={t("close.with_update")} disabled={busy} />
        </div>
      ) : item.running_unknown ? (
        <Alert>{t("update.running_unknown")}</Alert>
      ) : (
        <span style={muted}>{t("update.running_no")}</span>
      ),
    ],
    ...((item.services?.length ?? 0) > 0
      ? [
          [
            t("update.services"),
            <span data-warning style={muted}>
              {t("update.services_stop", { services: item.services!.map((s) => s.display_name).join(", ") })}
            </span>,
            "item-services",
          ] as [string, ReactNode, string],
        ]
      : []),
    [
      t("common.roll_back"),
      <span style={muted}>
        {!item.can_rollback
          ? t(rollbackOff ? "update.rollback_off" : "update.rollback_no")
          : isToolItem(item)
            ? t("update.tool_rollback")
            : isSystemManager(item.method)
              ? t("update.system_rollback")
              : [t("update.rollback_yes"), backupBytes && formatBytes(backupBytes)].filter(Boolean).join(" · ")}
      </span>,
    ],
  ];
  return (
    <dl className="ak-facts">
      {facts.map(([label, value, testId]) => (
        <div key={label}>
          <dt>{label}</dt>
          <dd data-testid={testId}>{value}</dd>
        </div>
      ))}
    </dl>
  );
}

function ItemWarnings({
  item,
  busy,
  onPickAsset,
  onProtect,
}: Pick<UpdateItemCardProps, "item" | "busy" | "onPickAsset" | "onProtect">) {
  const releaseHref = safeHttpsUrl(item.release_url);
  const open = !item.blocked_reason;
  const selectId = `asset-select-${item.app_id}`;
  return (
    <>
      {item.asset_candidates.length > 1 && (
        <div
          data-warning={item.needs_asset_selection ? "" : undefined}
          className={item.needs_asset_selection ? "rounded px-2.5 py-2" : "pt-1"}
          style={item.needs_asset_selection ? { backgroundColor: "var(--a-error-bg)", border: "1px solid var(--a-error-border)" } : undefined}
        >
          <label
            htmlFor={selectId}
            className="mb-1 block font-medium"
            style={{ fontSize: 12, color: item.needs_asset_selection ? "var(--a-check)" : "var(--a-ink-muted)" }}
          >
            {item.needs_asset_selection ? t("update.pick_file") : t("update.other_file")}
          </label>
          <select
            id={selectId}
            // 점수가 같아 정하지 못했을 때도 첫 파일이 함께 오지만 정해진 것이 아니므로 비워 둔다. 고른 뒤에는 새 계획의 파일이 된다.
            value={item.needs_asset_selection ? "" : item.selected_asset?.name ?? ""}
            disabled={busy}
            onChange={(e) => onPickAsset(e.target.value)}
            className="ak-select w-full"
          >
            {item.needs_asset_selection && (
              <option value="" disabled>
                {t("update.pick_file_placeholder")}
              </option>
            )}
            {item.asset_candidates.map((c) => (
              <option key={c.name} value={c.name}>
                {c.name} ({formatBytes(c.size)} · {assetReason(c)})
              </option>
            ))}
          </select>
        </div>
      )}

      {item.blocked_reason && (
        // 관리자 권한으로 계속하면 되는 항목은 업데이트할 수 없는 항목처럼 보이지 않게 한다.
        <Warning
          severe={item.block_code !== "admin_required"}
          icon={item.block_code === "admin_required" ? <Shield aria-hidden="true" size={14} /> : <XCircle aria-hidden="true" size={14} />}
          action={
            releaseHref && (
              <ActionButton small onClick={() => void openExternalUrl(releaseHref)}>
                <ExternalLink aria-hidden="true" size={12} />
                <span>{t("common.open_release_page")}</span>
              </ActionButton>
            )
          }
        >
          {messageText(item.blocked_reason_i18n, item.blocked_reason)}
          {(item.block_code === "winget_upgrade_denied" || item.block_code === "winget_package_not_found") &&
            ` ${messageText({ code: "next_use_own_updater" })}`}
        </Warning>
      )}

      {open && item.modified_portable && (
        <Warning severe testId="modified-portable">
          {[
            t("update.modified_portable", { file: item.modified_portable.file }),
            item.modified_portable.version && t("update.modified_portable_version", { version: item.modified_portable.version }),
          ]
            .filter(Boolean)
            .join(" ")}
        </Warning>
      )}

      {open && item.locale_change && (
        <Warning severe testId="locale-change">
          {t("update.locale_change", { installed: item.locale_change.installed, new: item.locale_change.new })}
        </Warning>
      )}

      {open && item.asset_version_warning && <Warning>{messageText(item.asset_version_warning_i18n, item.asset_version_warning)}</Warning>}

      {item.installer_format_warning && (
        <Warning>{messageText(item.installer_format_warning_i18n, item.installer_format_warning)}</Warning>
      )}

      {open && item.scope_warning && (
        <Warning testId="scope-warning">{messageText(item.scope_warning_i18n, item.scope_warning)}</Warning>
      )}

      {item.owner_changed && (
        <Warning>
          {t("update.owner_changed", { detail: messageText(item.owner_change_detail_i18n, item.owner_change_detail) })}
        </Warning>
      )}

      {item.repo_warning && <Warning testId="repo-warning">{messageText(item.repo_warning_i18n, item.repo_warning)}</Warning>}

      {open &&
        item.switch?.cautions?.map((caution) => (
          <Warning key={caution.code} severe={caution.code === "downgrade" || caution.code === "known_vulnerability"} testId={`switch-${caution.code}`}>
            {messageText(caution.message_i18n, caution.message)}
          </Warning>
        ))}

      {(item.is_recent || item.phased) && (
        <Warning>{item.phased ? t("core.system_package_phased") : t("update.recent", { count: item.release_age_days ?? 0 })}</Warning>
      )}

      {item.modified_warning && (
        <Warning
          severe
          icon={<ShieldAlert aria-hidden="true" size={14} />}
          action={
            <ActionButton small onClick={onProtect}>
              <Shield aria-hidden="true" size={12} />
              <span>{t("common.set_dont_overwrite")}</span>
            </ActionButton>
          }
        >
          {messageText(item.modified_warning_i18n, item.modified_warning)}
        </Warning>
      )}
    </>
  );
}
