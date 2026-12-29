/**
 * @file PinNotice.tsx
 * @brief 버전 고정 표시: 목록의 이름표와 상세의 안내. 고정해도 보안 수정은 눈에 띄게 알림
 */
import { AlertTriangle, Pin, ShieldAlert } from "lucide-react";
import { formatVersionForUi } from "../format.ts";
import { t } from "../i18n.ts";
import type { AppEntry } from "../types.ts";
import { ActionButton, Banner } from "./DialogParts.tsx";

export function PinTag({ app }: { app: AppEntry }) {
  if (!app.pin) return null;
  const { state } = app.pin;
  const severe = state === "security_fix";
  // 새 버전은 버전 칸에 있으므로 이름표에는 적지 않는다.
  const [head, detail] = t(`pin_state.${state === "update_available" ? "current" : state}`).split(" — ");
  const Icon = severe ? ShieldAlert : state === "mismatch" ? AlertTriangle : Pin;
  return (
    <span
      data-testid="pin-tag"
      data-state={state}
      className="ak-tag inline-flex items-start gap-1 text-left leading-snug"
      style={
        severe
          ? { backgroundColor: "var(--a-error-bg)", borderColor: "var(--a-error-border)", color: "var(--a-check)", fontWeight: 500, whiteSpace: "normal" }
          : state === "mismatch"
            ? { color: "var(--a-recent)", borderColor: "var(--a-banner-border)", whiteSpace: "normal" }
            : undefined
      }
    >
      <Icon aria-hidden="true" size={11} className="mt-[2px] shrink-0" />
      <span className="min-w-0">
        {head}
        {detail && (
          <>
            {" — "}
            {/* 좁으면 줄표 뒤에서만 줄을 바꾼다. */}
            <span className="inline-block">{detail}</span>
          </>
        )}
      </span>
    </span>
  );
}

export function PinNotice({ app, busy, onSetPinned }: { app: AppEntry; busy: boolean; onSetPinned: (pinned: boolean) => void }) {
  if (!app.pin) return null;
  const { state, version, reason, matches } = app.pin;
  const severe = state === "security_fix";
  const installed = formatVersionForUi(app.installed_version_raw, app.installed_version_display);
  const latest = formatVersionForUi(app.latest_version_raw, app.latest_version_display);
  const pinned = formatVersionForUi(version);
  return (
    <Banner
      data-testid="pin-notice"
      data-state={state}
      className="mt-4"
      role={severe ? "alert" : undefined}
      tone={severe ? "error" : matches ? "plain" : "warning"}
      icon={severe ? <ShieldAlert aria-hidden="true" size={15} /> : matches ? <Pin aria-hidden="true" size={15} /> : undefined}
      actions={
        <>
          {!matches && (
            <ActionButton small data-testid="pin-again" disabled={busy} onClick={() => onSetPinned(true)}>
              {t("pin.repin", { installed })}
            </ActionButton>
          )}
          <ActionButton small data-testid="unpin" disabled={busy} onClick={() => onSetPinned(false)}>
            {t("action.unpin")}
          </ActionButton>
        </>
      }
    >
      <div className="font-semibold">{matches && !severe ? t("core.pin_held", { version: pinned }) : t(`pin_state.${state}`)}</div>
      {!matches && <div>{t("pin.mismatch", { version: pinned, installed })}</div>}
      {severe && <div>{t("pin.security", { latest })}</div>}
      {state === "update_available" && <div>{t("pin.update", { latest })}</div>}
      {reason && <div style={{ color: "var(--a-ink-muted)" }}>{t("pin.reason", { text: reason })}</div>}
    </Banner>
  );
}
