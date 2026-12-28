/**
 * @file FlowParts.tsx
 * @brief 설치 창과 자체 업데이트 창이 함께 쓰는 틀 · 항목 표 · 확인 상자 · 진행 표시 · 실패 이유
 */
import { useEffect, useRef, type ReactNode } from "react";
import { openExternalUrl } from "../api.ts";
import { failureMessage, nextStep } from "../flow.ts";
import { safeHttpsUrl } from "../format.ts";
import { messageText, t } from "../i18n.ts";
import { stageKey } from "../updateRun.ts";
import type { ConsentKind, InstallFailure, Message, RequiredConsent, UpdateProgressEvent } from "../types.ts";
import { DialogError } from "./DialogParts.tsx";
import { formatBytes } from "./UpdateItemCard.tsx";

interface FlowDialogProps {
  open: boolean;
  title: string;
  testId: string;
  /** 실행하는 동안에는 Esc로 닫히지 않는다. */
  locked: boolean;
  error: string | null;
  onDismissError: () => void;
  onClose: () => void;
  footer: ReactNode;
  children: ReactNode;
}

export function FlowDialog({ open, title, testId, locked, error, onDismissError, onClose, footer, children }: FlowDialogProps) {
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const dialog = ref.current;
    if (!dialog) return;
    if (open && !dialog.open) dialog.showModal();
    else if (!open && dialog.open) dialog.close();
  }, [open]);

  // 누른 단추가 사라지면 초점이 창 밖으로 나가므로 창이 아니라 화면 전체에서 막는다.
  useEffect(() => {
    if (!open || !locked) return;
    const keepOpen = (e: KeyboardEvent) => {
      if (e.key === "Escape") e.preventDefault();
    };
    window.addEventListener("keydown", keepOpen, true);
    return () => window.removeEventListener("keydown", keepOpen, true);
  }, [open, locked]);

  return (
    <dialog
      ref={ref}
      aria-labelledby={`${testId}-title`}
      data-testid={testId}
      onCancel={(e) => {
        if (locked) e.preventDefault();
      }}
      onClose={() => {
        if (open) onClose();
      }}
      className="m-auto w-full max-w-lg max-h-[88vh] flex-col rounded-lg p-0"
      style={{
        display: open ? "flex" : undefined,
        backgroundColor: "var(--a-surface)",
        border: "1px solid var(--a-border-strong)",
        color: "var(--a-ink)",
      }}
    >
      <h1 id={`${testId}-title`} className="m-0 shrink-0 px-5 py-4 font-semibold break-words" style={{ fontSize: 16, borderBottom: "1px solid var(--a-border)" }}>
        {title}
      </h1>
      <DialogError error={error} onDismiss={onDismissError} testId={`${testId}-error`} />
      <div data-testid={`${testId}-body`} className="app-scroll relative flex min-h-0 flex-auto flex-col gap-3.5 overflow-y-auto px-5 py-4" style={{ fontSize: 13 }}>
        {children}
      </div>
      <div className="ak-dialog-foot justify-end">{footer}</div>
    </dialog>
  );
}

export interface Fact {
  label: string;
  value: ReactNode;
  /** 확인하지 못한 것처럼 눈여겨볼 값 */
  warn?: boolean;
  testId?: string;
}

export function Facts({ facts }: { facts: Array<Fact | false | null | undefined> }) {
  return (
    <dl className="ak-facts m-0">
      {facts.map(
        (fact) =>
          fact && (
            <div key={fact.label}>
              <dt>{fact.label}</dt>
              <dd data-testid={fact.testId} style={fact.warn ? { color: "var(--a-recent)" } : undefined}>
                {fact.value}
              </dd>
            </div>
          ),
      )}
    </dl>
  );
}

/** 확인 상자는 언제나 비워 둔 채로 보여 준다. */
export function ConsentChecks({
  title,
  required,
  ticked,
  disabled,
  onChange,
}: {
  title: string;
  required: RequiredConsent[];
  ticked: ReadonlySet<ConsentKind>;
  disabled: boolean;
  onChange: (next: Set<ConsentKind>) => void;
}) {
  if (required.length === 0) return null;
  return (
    <fieldset className="ak-checks border-0 p-0" data-testid="consents">
      <legend className="mb-1.5 font-semibold">{title}</legend>
      {required.map((item) => (
        <label key={item.kind} className="ak-check" data-severe={item.kind === "unverified" || item.kind === "unsigned" ? "" : undefined}>
          <input
            type="checkbox"
            data-consent={item.kind}
            disabled={disabled}
            checked={ticked.has(item.kind)}
            onChange={(e) => {
              const next = new Set(ticked);
              if (e.target.checked) next.add(item.kind);
              else next.delete(item.kind);
              onChange(next);
            }}
            className="mt-0.5 h-4 w-4 shrink-0 cursor-pointer"
          />
          <span className="min-w-0 break-words">{messageText(item.message_i18n, item.message)}</span>
        </label>
      ))}
    </fieldset>
  );
}

/** 받기와 설치의 진행. 받는 동안에만 크기를 알 수 있다. */
export function RunProgress({ title, progress }: { title: string; progress: UpdateProgressEvent | null }) {
  const downloading = progress?.stage === "download";
  const total = downloading ? progress.total_bytes : null;
  const done = progress?.downloaded_bytes ?? 0;
  const waiting = progress?.waiting_for;
  return (
    <div className="flex flex-col gap-2.5 py-2" data-testid="run-progress">
      <div role="status">
        <div className="font-semibold break-words" style={{ fontSize: 15 }}>
          {title}
        </div>
        <div className="break-words" style={{ color: "var(--a-ink-muted)" }}>
          {progress ? messageText(progress.message_i18n, progress.message) || t(stageKey(progress.stage)) : t("update.starting")}
        </div>
      </div>
      {waiting && (
        <p data-testid="run-waiting" className="m-0 font-medium" style={{ color: "var(--a-recent)" }}>
          {t(waiting === "admin_approval" ? "progress.admin_prompt" : `update.waiting.${waiting}`)}
        </p>
      )}
      <progress aria-label={title} value={total ? done : undefined} max={total ?? undefined} className="ak-progress h-2 w-full" />
      {downloading && done > 0 && (
        <div data-testid="item-bytes" className="tabular-nums" style={{ fontSize: 12, color: "var(--a-ink-muted)" }}>
          {total ? t("progress.bytes", { done: formatBytes(done), total: formatBytes(total) }) : formatBytes(done)}
        </div>
      )}
      {(progress?.resumed_from ?? 0) > 0 && (
        <div data-testid="resumed" className="tabular-nums" style={{ fontSize: 12, color: "var(--a-ink-muted)" }}>
          {t("progress.resumed", { size: formatBytes(progress?.resumed_from) })}
        </div>
      )}
    </div>
  );
}

/** `reason`은 같은 화면에 이미 적은 이유이다. 다음 조치는 `NextStep`이 적는다. */
export function FailureDetails({ failure, reason }: { failure: InstallFailure; reason?: Message | null }) {
  const message = failureMessage(failure, reason);
  const href = safeHttpsUrl(failure.component_url);
  if (!message && !failure.detail && !(failure.component && href)) return null;
  return (
    <div data-testid="failure" className="flex flex-col items-start gap-1" style={{ fontSize: 13 }}>
      {message && <div className="break-words">{messageText(message, failure.message)}</div>}
      {failure.component && href && (
        <button type="button" data-testid="failure-component" className="ak-link" onClick={() => void openExternalUrl(href)}>
          {t("failure.get", { component: failure.component })}
        </button>
      )}
      {failure.detail && (
        <div className="max-w-full [overflow-wrap:anywhere]" style={{ fontSize: 12, color: "var(--a-ink-subtle)" }}>
          {t("failure.log", { line: failure.detail })}
        </div>
      )}
    </div>
  );
}

/** 결과 하나에 다음 조치는 한 번만 적는다. */
export function NextStep({ result }: { result: Parameters<typeof nextStep>[0] }) {
  const next = nextStep(result);
  return next && (
    <div data-testid="next-step" className="break-words" style={{ fontSize: 13, color: "var(--a-ink-muted)" }}>
      {t("common.next_action", { action: messageText(next.message, next.text) })}
    </div>
  );
}
