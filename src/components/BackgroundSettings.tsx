/**
 * @file BackgroundSettings.tsx
 * @brief 정해진 간격으로 확인하고 알리는 설정. 켜고 끄는 것은 바로 적용하고, 고친 간격은 설정 창을 저장할 때 적용한다.
 */
import { useEffect, useImperativeHandle, useState, type Ref } from "react";
import { backgroundStatus, isTauriRuntime, setBackgroundCheck } from "../api.ts";
import { formatDateTime } from "../format.ts";
import { errorText, messageText, t } from "../i18n.ts";
import { numberIn } from "../numberIn.ts";
import type { BackgroundStatus } from "../types.ts";
import { ActionButton } from "./DialogParts.tsx";
import { NumberField } from "./NumberField.tsx";

export interface BackgroundHandle {
  /** 고친 간격을 적용한다. 적용하지 못하면 그 이유를 돌려준다. */
  commit: () => Promise<string | null>;
}

export function BackgroundSettings({ open, ref }: { open: boolean; ref: Ref<BackgroundHandle> }) {
  const [status, setStatus] = useState<BackgroundStatus | null>(null);
  const [hours, setHours] = useState("24");
  const [working, setWorking] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const show = (next: BackgroundStatus) => {
    setStatus(next);
    setHours(String(next.interval_hours));
  };

  useEffect(() => {
    if (!open || !isTauriRuntime()) return;
    setError(null);
    backgroundStatus().then(show, (err) => setError(errorText(err)));
  }, [open]);

  const limits = { min: 6, max: 168, saved: status?.interval_hours ?? 24 };
  const apply = async (enabled: boolean) => {
    setWorking(true);
    setError(null);
    try {
      show(await setBackgroundCheck(enabled, numberIn(hours, limits)));
    } catch (err) {
      setError(errorText(err));
      // 실패한 뒤의 예약 상태를 다시 읽어 실제와 같은 값을 보여 준다.
      await backgroundStatus().then(show, () => {});
    } finally {
      setWorking(false);
    }
  };

  useImperativeHandle(ref, () => ({
    commit: async () => {
      if (!status?.enabled || numberIn(hours, limits) === status.interval_hours) return null;
      try {
        show(await setBackgroundCheck(true, numberIn(hours, limits)));
        return null;
      } catch (err) {
        // 고친 간격은 다시 저장할 수 있게 그대로 둔다.
        await backgroundStatus().then(setStatus, () => {});
        return errorText(err);
      }
    },
  }));

  if (!status && !error) return null;
  const missing = status?.enabled === true && status.registration === "absent";
  const moved = Boolean(status?.enabled && status.app_moved);
  const leftover = status?.enabled === false && status.registration !== "absent";
  const problems = status
    ? [messageText(status.problem_i18n, status.problem ?? ""), messageText(status.settings_error_i18n, status.settings_error ?? "")].filter(Boolean)
    : [];
  const note = { fontSize: 13, color: "var(--a-recent)" };

  return (
    <div data-testid="background" className="flex flex-col gap-2 pt-3" style={{ borderTop: "1px solid var(--a-border)" }}>
      <h2 className="m-0 font-medium" style={{ fontSize: 13 }}>
        {t("background.title")}
      </h2>
      <label className="flex cursor-pointer items-center justify-between gap-4">
        <span>{t("background.toggle")}</span>
        <input
          type="checkbox"
          data-testid="background-toggle"
          checked={status?.enabled ?? false}
          disabled={!status || working || (!status.supported && !status.enabled)}
          onChange={(e) => void apply(e.target.checked)}
        />
      </label>
      {status && !status.supported && (
        <p data-testid="background-unsupported" className="m-0 break-words" style={{ color: "var(--a-ink-muted)" }}>
          {messageText(status.unsupported_reason_i18n, status.unsupported_reason)}
        </p>
      )}
      {status?.enabled && (
        <NumberField id="background-interval" label={t("background.interval")} unit={t("background.hours")} limits={limits} text={hours} onText={setHours} />
      )}
      {(missing || moved) && (
        <div data-testid="background-warning" className="flex flex-wrap items-center justify-between gap-2">
          <span className="min-w-0 break-words" style={note}>
            {t(moved ? "background.moved" : "background.missing")}
          </span>
          <ActionButton small data-testid="background-repair" disabled={working} onClick={() => void apply(true)}>
            {t("background.turn_on_again")}
          </ActionButton>
        </div>
      )}
      {leftover && (
        <div data-testid="background-warning" className="flex flex-wrap items-center justify-between gap-2">
          <span className="min-w-0 break-words" style={note}>
            {t(status?.registration === "unknown" ? "background.unknown" : "background.leftover")}
          </span>
          <ActionButton small data-testid="background-repair" disabled={working} onClick={() => void apply(false)}>
            {t("background.remove_schedule")}
          </ActionButton>
        </div>
      )}
      {problems.map((text) => (
        <p key={text} role="alert" data-testid="background-problem" className="m-0 break-words" style={{ fontSize: 12, color: "var(--a-check)" }}>
          {text}
        </p>
      ))}
      {status?.last_run_at && (
        <p data-testid="background-last" className="m-0 tabular-nums" style={{ fontSize: 12, color: "var(--a-ink-subtle)" }}>
          {t("background.last_run", {
            time: formatDateTime(status.last_run_at),
            outcome: status.last_outcome ? t(`background_outcome.${status.last_outcome}`) : "—",
          })}
        </p>
      )}
      {error && (
        <p role="alert" data-testid="background-error" className="m-0 break-words" style={{ color: "var(--a-check)" }}>
          {error}
        </p>
      )}
    </div>
  );
}
