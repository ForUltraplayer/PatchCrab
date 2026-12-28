/**
 * @file SetupSection.tsx
 * @brief 상세의 설치 이유 · 설치 기록 · 설치한 뒤 바꾼 설정. 설정을 대신 바꾸지 않고 적어 두기만 한다.
 */
import { useState } from "react";
import { openExternalUrl } from "../api.ts";
import { formatDateShort, safeHttpsUrl } from "../format.ts";
import { errorText, t } from "../i18n.ts";
import type { AppEntry, SetupKind, SetupStepInput } from "../types.ts";
import { ActionButton, PathText } from "./DialogParts.tsx";
import { Facts } from "./FlowParts.tsx";

const KINDS: SetupKind[] = ["config", "environment", "startup", "command", "note"];
const FIELD = { backgroundColor: "var(--a-surface)", border: "1px solid var(--a-border-strong)", color: "var(--a-ink)" };

export interface SetupActions {
  /** 저장하지 못하면 거절한다. */
  record: (step: SetupStepInput) => Promise<void>;
  remove: (stepId: string) => Promise<void>;
  reason: (reason: string | null) => Promise<void>;
}

export function SetupSection({ app, busy, actions }: { app: AppEntry; busy: boolean; actions: SetupActions }) {
  const setup = app.setup;
  const [editing, setEditing] = useState<"reason" | "step" | null>(null);
  const [reason, setReason] = useState("");
  const [draft, setDraft] = useState<SetupStepInput>({ kind: "config", text: "" });
  const [confirmRemove, setConfirmRemove] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  /** 입력 칸에서 생긴 오류는 그 아래에, 목록에서 생긴 오류는 맨 아래에 둔다. */
  const [error, setError] = useState<{ at: "form" | "list"; text: string } | null>(null);

  const save = async (at: "form" | "list", work: () => Promise<void>) => {
    setSaving(true);
    setError(null);
    try {
      await work();
      if (at === "form") setEditing(null);
      setConfirmRemove(null);
    } catch (err) {
      setError({ at, text: errorText(err) });
    } finally {
      setSaving(false);
    }
  };

  const open = (next: "reason" | "step") => {
    setError(null);
    setReason(setup?.reason ?? "");
    setDraft({ kind: "config", text: "" });
    setEditing(next);
  };

  const cancel = () => {
    setError(null);
    setEditing(null);
  };

  const errorAt = (at: "form" | "list") =>
    error?.at === at && (
      <p role="alert" data-testid="setup-error" className="m-0 w-full break-words" style={{ color: "var(--a-check)" }}>
        {error.text}
      </p>
    );

  const installed = setup?.installed;
  const steps = setup?.steps ?? [];
  const repoHref = installed ? safeHttpsUrl(`https://github.com/${installed.repo}`) : null;
  const locked = busy || saving;

  return (
    <section data-testid="setup" aria-label={t("setup.title")} className="mt-5 pt-4" style={{ borderTop: "1px solid var(--a-border)", fontSize: 13 }}>
      <h3 className="m-0 mb-2 font-semibold" style={{ fontSize: 13 }}>
        {t("setup.title")}
      </h3>
      <div className="flex flex-col items-start gap-2.5">
        {editing === "reason" ? (
          <form
            className="flex w-full flex-wrap items-end gap-2"
            onSubmit={(e) => {
              e.preventDefault();
              void save("form", () => actions.reason(reason.trim() || null));
            }}
          >
            <label className="flex min-w-0 flex-1 basis-48 flex-col gap-1">
              <span className="font-medium">{t("setup.reason")}</span>
              <input type="text" data-testid="setup-reason-input" autoFocus value={reason} onChange={(e) => setReason(e.target.value)} className="h-8 w-full rounded-md px-2.5" style={FIELD} />
            </label>
            <ActionButton onClick={cancel}>{t("common.cancel")}</ActionButton>
            <ActionButton type="submit" data-testid="setup-reason-save" className="ak-run-btn" disabled={locked}>
              {t("common.save")}
            </ActionButton>
            {errorAt("form")}
          </form>
        ) : setup?.reason ? (
          <div data-testid="setup-reason" className="w-full">
            <div style={{ color: "var(--a-ink-subtle)" }}>{t("setup.reason")}</div>
            <span className="break-words">{setup.reason}</span>{" "}
            <button type="button" data-testid="setup-reason-edit" className="ak-link" disabled={locked} onClick={() => open("reason")}>
              {t("setup.edit")}
            </button>
          </div>
        ) : null}

        {installed && (
          <details data-testid="setup-installed" className="w-full">
            <summary className="min-h-6 cursor-pointer font-medium">
              {t("setup.installed_with")} · {formatDateShort(installed.installed_at)}
            </summary>
            <div className="mt-2">
              <Facts
                facts={[
                  {
                    label: t("install.repo"),
                    value: repoHref ? (
                      <button type="button" className="ak-link" onClick={() => void openExternalUrl(repoHref)}>
                        {installed.repo}
                      </button>
                    ) : (
                      installed.repo
                    ),
                  },
                  { label: t("setup.release"), value: installed.tag },
                  { label: t("install.file"), value: <PathText path={installed.asset} /> },
                  installed.location ? { label: t("install.folder"), value: <PathText path={installed.location} /> } : null,
                ]}
              />
            </div>
          </details>
        )}

        {steps.length > 0 && (
          <ul className="m-0 flex w-full list-none flex-col gap-2 p-0">
            {steps.map((step) => {
              const href = safeHttpsUrl(step.source_url);
              return (
                <li key={step.id} data-testid="setup-step" className="rounded-md px-3 py-2" style={{ backgroundColor: "var(--a-surface)", border: "1px solid var(--a-border)" }}>
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <span className="flex items-center gap-2">
                      <span className="ak-tag">{t(`setup_kind.${step.kind}`)}</span>
                      <span className="tabular-nums" style={{ fontSize: 12, color: "var(--a-ink-subtle)" }}>
                        {formatDateShort(step.recorded_at)}
                      </span>
                    </span>
                    <ActionButton
                      small
                      data-testid="setup-remove"
                      disabled={locked}
                      onClick={() => {
                        if (confirmRemove === step.id) void save("list", () => actions.remove(step.id));
                        else setConfirmRemove(step.id);
                      }}
                      onBlur={() => setConfirmRemove(null)}
                    >
                      {t(confirmRemove === step.id ? "setup.remove_confirm" : "setup.remove")}
                    </ActionButton>
                  </div>
                  <div className="mt-1 whitespace-pre-wrap break-words">{step.text}</div>
                  {step.how_to_revert && (
                    <div className="break-words" style={{ color: "var(--a-ink-muted)" }}>
                      {t("setup.undo", { text: step.how_to_revert })}
                    </div>
                  )}
                  {href && (
                    <button type="button" className="ak-link" title={href} onClick={() => void openExternalUrl(href)}>
                      {t("setup.source_link")}
                    </button>
                  )}
                </li>
              );
            })}
          </ul>
        )}

        {editing === "step" ? (
          <form
            data-testid="setup-form"
            className="flex w-full flex-col gap-2"
            onSubmit={(e) => {
              e.preventDefault();
              if (draft.text.trim()) void save("form", () => actions.record(draft));
            }}
          >
            <label className="flex flex-col gap-1">
              <span className="font-medium">{t("setup.kind")}</span>
              <select className="ak-select" value={draft.kind} onChange={(e) => setDraft({ ...draft, kind: e.target.value as SetupKind })}>
                {KINDS.map((kind) => (
                  <option key={kind} value={kind}>
                    {t(`setup_kind.${kind}`)}
                  </option>
                ))}
              </select>
            </label>
            <label className="flex flex-col gap-1">
              <span className="font-medium">{t("setup.text")}</span>
              <textarea data-testid="setup-text" autoFocus rows={3} value={draft.text} onChange={(e) => setDraft({ ...draft, text: e.target.value })} className="w-full rounded-md px-2.5 py-1.5" style={FIELD} />
            </label>
            <label className="flex flex-col gap-1">
              <span className="font-medium">{t("setup.revert")}</span>
              <input type="text" value={draft.how_to_revert ?? ""} onChange={(e) => setDraft({ ...draft, how_to_revert: e.target.value })} className="h-8 w-full rounded-md px-2.5" style={FIELD} />
            </label>
            <label className="flex flex-col gap-1">
              <span className="font-medium">{t("setup.source")}</span>
              <input type="url" value={draft.source_url ?? ""} onChange={(e) => setDraft({ ...draft, source_url: e.target.value })} placeholder="https://" className="h-8 w-full rounded-md px-2.5" style={FIELD} />
            </label>
            <div className="flex justify-end gap-2">
              <ActionButton onClick={cancel}>{t("common.cancel")}</ActionButton>
              <ActionButton type="submit" data-testid="setup-save" className="ak-run-btn" disabled={locked || !draft.text.trim()}>
                {t("common.save")}
              </ActionButton>
            </div>
            {errorAt("form")}
          </form>
        ) : (
          editing === null && (
            <div className="flex flex-wrap gap-2">
              <ActionButton small data-testid="setup-add" disabled={locked} onClick={() => open("step")}>
                {t("setup.add_step")}
              </ActionButton>
              {!setup?.reason && (
                <ActionButton small data-testid="setup-add-reason" disabled={locked} onClick={() => open("reason")}>
                  {t("setup.add_reason")}
                </ActionButton>
              )}
            </div>
          )
        )}

        {errorAt("list")}
      </div>
    </section>
  );
}
