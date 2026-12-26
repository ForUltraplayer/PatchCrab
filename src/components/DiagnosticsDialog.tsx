/**
 * @file DiagnosticsDialog.tsx
 * @brief 진단 파일에 들어갈 내용을 먼저 보여 주고 고른 위치에 저장하는 대화상자
 */
import { useEffect, useRef, useState } from "react";
import { openDiagnosticsFolder, previewDiagnostics, saveDiagnostics } from "../api.ts";
import { errorText, t } from "../i18n.ts";
import type { DiagnosticsPreview } from "../types.ts";
import { ActionButton, CloseButton, PathText } from "./DialogParts.tsx";

interface DiagnosticsDialogProps {
  /** `null`이면 닫혀 있음. `appId`가 없으면 최근에 실패한 프로그램의 자료를 넣는다. */
  target: { appId?: string } | null;
  onClose: () => void;
}

/** `winget/`에는 winget이 남긴 로그가 여러 개 들어갈 수 있다. */
const FILE_KINDS = ["system", "apps", "plan", "history", "log"] as const;

function describeFile(name: string): string {
  const kind = FILE_KINDS.find((k) => name.startsWith(`${k}.`));
  return t(kind ? `diagnostics.file.${kind}` : "diagnostics.file.winget");
}

export function DiagnosticsDialog({ target, onClose }: DiagnosticsDialogProps) {
  const ref = useRef<HTMLDialogElement>(null);
  /** 화면이 다시 그려지기 전에 또 눌러도 저장 창을 하나만 연다. */
  const savingRef = useRef(false);
  const [preview, setPreview] = useState<DiagnosticsPreview | null>(null);
  const [saved, setSaved] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    const dialog = ref.current;
    if (!target) {
      dialog?.close();
      return;
    }
    let active = true;
    setPreview(null);
    setSaved(null);
    setError(null);
    if (!dialog?.open) dialog?.showModal();
    previewDiagnostics(target.appId)
      .then((made) => active && setPreview(made))
      .catch((err) => active && setError(errorText(err)));
    return () => {
      active = false;
    };
  }, [target]);

  const save = async () => {
    if (savingRef.current) return;
    savingRef.current = true;
    setError(null);
    try {
      setSaved((await saveDiagnostics()) ?? saved);
    } catch (err) {
      setError(errorText(err));
    } finally {
      savingRef.current = false;
    }
  };

  return (
    <dialog
      ref={ref}
      aria-labelledby="diagnostics-title"
      onClose={onClose}
      className="m-auto w-[min(560px,95vw)] max-h-[88vh] flex-col rounded-lg p-0"
      style={{
        display: target ? "flex" : undefined,
        backgroundColor: "var(--a-surface)",
        border: "1px solid var(--a-border-strong)",
        color: "var(--a-ink)",
        fontSize: 13,
      }}
    >
      <div className="shrink-0 px-5 py-4" style={{ borderBottom: "1px solid var(--a-border)" }}>
        <h1 id="diagnostics-title" className="m-0 font-semibold" style={{ fontSize: 16 }}>
          {t("diagnostics.title")}
        </h1>
        <p className="m-0 mt-1" style={{ color: "var(--a-ink-muted)" }}>
          {t("diagnostics.intro")}
        </p>
      </div>
      <div className="app-scroll flex min-h-0 flex-auto flex-col gap-3 overflow-y-auto px-5 py-4">
        {error && (
          <div role="alert" className="break-words" style={{ color: "var(--a-check)" }}>
            {error}
          </div>
        )}
        {!preview && !error && <div role="status">{t("diagnostics.loading")}</div>}
        {preview && (
          <>
            <div className="break-words">
              {preview.apps.length > 0
                ? t("diagnostics.apps", { names: preview.apps.join(", ") })
                : t("diagnostics.no_apps")}
            </div>
            <table data-testid="diagnostics-files" className="w-full border-collapse">
              <caption className="pb-1 text-left font-medium">{t("diagnostics.files")}</caption>
              <tbody>
                {preview.files.map((file) => (
                  <tr key={file.name} style={{ borderTop: "1px solid var(--a-border)" }}>
                    <td className="py-1">
                      <div>{describeFile(file.name)}</div>
                      <div style={{ fontSize: 12, color: "var(--a-ink-subtle)" }}>
                        <PathText path={file.name} />
                      </div>
                    </td>
                    <td className="py-1 pl-3 text-right align-top whitespace-nowrap tabular-nums" style={{ color: "var(--a-ink-muted)" }}>
                      {(file.bytes / 1024).toFixed(1)} KB
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
            <div data-testid="diagnostics-redacted" className="tabular-nums">
              {t("diagnostics.redacted", { count: preview.redactions })}
            </div>
            <div style={{ color: "var(--a-ink-muted)" }}>{t("diagnostics.excluded")}</div>
          </>
        )}
        <div role="status">
          {saved && (
            <div data-testid="diagnostics-saved" className="break-words">
              <PathText path={t("diagnostics.saved", { path: saved })} />
            </div>
          )}
        </div>
      </div>
      <div
        className="flex shrink-0 flex-wrap justify-end gap-2 px-5 py-3"
        style={{ backgroundColor: "var(--a-surface-subtle)", borderTop: "1px solid var(--a-border)" }}
      >
        <CloseButton onClick={() => ref.current?.close()} />
        {saved && (
          <ActionButton data-testid="diagnostics-save-again" onClick={() => void save()}>
            {t("diagnostics.save_again")}
          </ActionButton>
        )}
        <button
          type="button"
          disabled={!preview}
          onClick={() => (saved ? openDiagnosticsFolder().catch((err) => setError(errorText(err))) : void save())}
          className="ak-run-btn min-h-8 cursor-pointer rounded-md px-3 font-medium"
          style={{ fontSize: 13 }}
        >
          {saved ? t("common.open_folder") : t("diagnostics.save")}
        </button>
      </div>
    </dialog>
  );
}
