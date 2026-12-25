/**
 * @file LinkRepoDialog.tsx
 * @brief GitHub 저장소 직접 연결·변경 네이티브 대화상자
 */
import { useEffect, useRef, useState } from "react";
import { t } from "../i18n.ts";

interface LinkRepoDialogProps {
  open: boolean;
  appName: string;
  initialRepo: string;
  busy: boolean;
  onClose: () => void;
  onSubmit: (repo: string) => Promise<void>;
}

export function LinkRepoDialog({
  open,
  appName,
  initialRepo,
  busy,
  onClose,
  onSubmit,
}: LinkRepoDialogProps) {
  const ref = useRef<HTMLDialogElement>(null);
  const [value, setValue] = useState(initialRepo);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    const dialog = ref.current;
    if (!dialog) return;
    if (open) {
      setValue(initialRepo);
      setError(null);
      if (!dialog.open) dialog.showModal();
    } else if (dialog.open) {
      dialog.close();
    }
  }, [open, initialRepo]);

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    const trimmed = value.trim();
    const ok =
      /^[A-Za-z0-9_-]+\/[A-Za-z0-9_.-]+$/.test(trimmed) ||
      /^https:\/\/github\.com\/[A-Za-z0-9_-]+\/[A-Za-z0-9_.-]+/.test(trimmed);
    if (!ok) {
      setError(t("common.repo_format"));
      return;
    }
    setError(null);
    await onSubmit(trimmed);
  };

  return (
    <dialog
      ref={ref}
      aria-labelledby="link-repo-title"
      onClose={onClose}
      className="w-full max-w-md rounded-lg p-5"
      style={{
        backgroundColor: "var(--a-surface)",
        border: "1px solid var(--a-border-strong)",
        color: "var(--a-ink)",
      }}
    >
      <h1 id="link-repo-title" className="m-0 font-semibold" style={{ fontSize: 16 }}>
        {t("link.title")}
      </h1>
      <p className="m-0 mt-1 mb-4" style={{ fontSize: 13, color: "var(--a-ink-muted)" }}>
        {appName}
      </p>

      <form onSubmit={(e) => void handleSubmit(e)} className="space-y-3">
        <div>
          <label
            htmlFor="repo-input"
            className="mb-1 block font-medium"
            style={{ fontSize: 13 }}
          >
            {t("link.address")}
          </label>
          <input
            id="repo-input"
            type="text"
            autoFocus
            value={value}
            aria-invalid={error ? "true" : undefined}
            aria-describedby={error ? "repo-input-error" : "repo-input-hint"}
            onChange={(e) => setValue(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter" && (e.nativeEvent.isComposing || e.keyCode === 229)) {
                e.preventDefault();
              }
            }}
            placeholder={t("common.repo_placeholder")}
            className="h-9 w-full rounded-md px-3 outline-none"
            style={{
              fontSize: 14,
              backgroundColor: "var(--a-bg)",
              border: `1px solid ${error ? "var(--a-check)" : "var(--a-border-strong)"}`,
              color: "var(--a-ink)",
            }}
          />
          <p
            id="repo-input-hint"
            className="m-0 mt-1"
            style={{ fontSize: 13, color: "var(--a-ink-subtle)" }}
          >
            {t("link.address_hint")}
          </p>
          {error && (
            <p
              id="repo-input-error"
              role="alert"
              className="m-0 mt-1"
              style={{ fontSize: 13, color: "var(--a-check)" }}
            >
              {error}
            </p>
          )}
        </div>

        <div className="flex justify-end gap-2 pt-2">
          <button
            type="button"
            onClick={onClose}
            className="h-8 cursor-pointer rounded-md px-3"
            style={{
              fontSize: 13,
              backgroundColor: "var(--a-surface)",
              border: "1px solid var(--a-border)",
              color: "var(--a-ink)",
            }}
          >
            {t("common.cancel")}
          </button>
          <button
            type="submit"
            disabled={busy}
            className="h-8 cursor-pointer rounded-md px-3 font-medium disabled:opacity-50"
            style={{
              fontSize: 13,
              backgroundColor: "var(--a-accent)",
              color: "var(--a-accent-text)",
              border: 0,
            }}
          >
            {busy ? t("common.checking") : t("link.submit")}
          </button>
        </div>
      </form>
    </dialog>
  );
}
