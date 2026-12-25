/**
 * @file RegisterAppDialog.tsx
 * @brief 실행 파일 또는 폴더를 무설치 프로그램으로 직접 등록하는 네이티브 대화상자
 */
import { useEffect, useRef, useState } from "react";
import { FilePlus2, FolderPlus } from "lucide-react";
import { isTauriRuntime, pickExecutableFile, pickFolder } from "../api.ts";
import { t } from "../i18n.ts";

interface RegisterAppDialogProps {
  open: boolean;
  initialPath?: string;
  busy: boolean;
  onClose: () => void;
  onSubmit: (path: string, name: string | null, repo: string | null) => Promise<void>;
}

export function RegisterAppDialog({
  open,
  initialPath = "",
  busy,
  onClose,
  onSubmit,
}: RegisterAppDialogProps) {
  const ref = useRef<HTMLDialogElement>(null);
  const pathInputRef = useRef<HTMLInputElement>(null);
  const [pathValue, setPathValue] = useState(initialPath);
  const [nameValue, setNameValue] = useState("");
  const [repoValue, setRepoValue] = useState("");
  const [pathError, setPathError] = useState<string | null>(null);
  const [repoError, setRepoError] = useState<string | null>(null);

  useEffect(() => {
    const dialog = ref.current;
    if (!dialog) return;
    if (open) {
      setPathValue(initialPath);
      setNameValue("");
      setRepoValue("");
      setPathError(null);
      setRepoError(null);
      if (!dialog.open) dialog.showModal();
    } else if (dialog.open) {
      dialog.close();
    }
  }, [open, initialPath]);

  const handlePickExe = async () => {
    const picked = await pickExecutableFile();
    if (picked) {
      setPathValue(picked);
      setPathError(null);
    }
  };

  const handlePickFolder = async () => {
    const picked = await pickFolder();
    if (picked) {
      setPathValue(picked);
      setPathError(null);
    }
  };

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    const cleanedPath = pathValue.trim().replace(/^"|"$/g, "");
    const cleanedRepo = repoValue.trim();
    const cleanedName = nameValue.trim();
    let invalid = false;

    if (!cleanedPath) {
      setPathError(t("register.path_required"));
      invalid = true;
    } else {
      setPathError(null);
    }

    if (cleanedRepo) {
      const repoOk =
        /^[A-Za-z0-9_-]+\/[A-Za-z0-9_.-]+$/.test(cleanedRepo) ||
        /^https:\/\/github\.com\/[A-Za-z0-9_-]+\/[A-Za-z0-9_.-]+/.test(cleanedRepo);
      if (!repoOk) {
        setRepoError(t("common.repo_format"));
        invalid = true;
      } else {
        setRepoError(null);
      }
    } else {
      setRepoError(null);
    }

    if (invalid) {
      if (!cleanedPath) pathInputRef.current?.focus();
      return;
    }
    await onSubmit(cleanedPath, cleanedName || null, cleanedRepo || null);
  };

  return (
    <dialog
      ref={ref}
      aria-labelledby="register-app-title"
      onClose={onClose}
      className="w-full max-w-lg rounded-lg p-5"
      style={{
        backgroundColor: "var(--a-surface)",
        border: "1px solid var(--a-border-strong)",
        color: "var(--a-ink)",
      }}
    >
      <h1 id="register-app-title" className="m-0 font-semibold" style={{ fontSize: 16 }}>
        {t("register.title")}
      </h1>
      <p className="m-0 mt-1.5 mb-4" style={{ fontSize: 13, color: "var(--a-ink-muted)" }}>
        {t("register.hint")}
      </p>

      <form onSubmit={(e) => void handleSubmit(e)} className="space-y-3.5" style={{ fontSize: 13 }}>
        <div className="flex flex-wrap gap-2">
          <button
            type="button"
            disabled={!isTauriRuntime() || busy}
            onClick={() => void handlePickExe()}
            className="ak-transition inline-flex h-8 cursor-pointer items-center gap-1.5 rounded-md px-3 disabled:cursor-not-allowed disabled:opacity-50"
            style={{
              backgroundColor: "var(--a-bg)",
              border: "1px solid var(--a-border-strong)",
              color: "var(--a-ink)",
            }}
          >
            <FilePlus2 aria-hidden="true" size={14} />
            <span>{t("register.pick_exe")}</span>
          </button>
          <button
            type="button"
            disabled={!isTauriRuntime() || busy}
            onClick={() => void handlePickFolder()}
            className="ak-transition inline-flex h-8 cursor-pointer items-center gap-1.5 rounded-md px-3 disabled:cursor-not-allowed disabled:opacity-50"
            style={{
              backgroundColor: "var(--a-bg)",
              border: "1px solid var(--a-border-strong)",
              color: "var(--a-ink)",
            }}
          >
            <FolderPlus aria-hidden="true" size={14} />
            <span>{t("register.pick_folder")}</span>
          </button>
        </div>

        <div className="space-y-1">
          <label htmlFor="register-path-input" className="block font-medium">
            {t("register.path")} <span aria-hidden="true">*</span>
          </label>
          <input
            ref={pathInputRef}
            id="register-path-input"
            name="path"
            type="text"
            autoFocus
            required
            autoCorrect="off"
            autoCapitalize="none"
            spellCheck={false}
            value={pathValue}
            aria-invalid={pathError ? "true" : undefined}
            aria-describedby={pathError ? "register-path-error" : "register-path-hint"}
            onChange={(e) => {
              setPathValue(e.target.value);
              if (pathError) setPathError(null);
            }}
            onKeyDown={(e) => {
              if (e.key === "Enter" && (e.nativeEvent.isComposing || e.keyCode === 229)) {
                e.preventDefault();
              }
            }}
            placeholder={t("register.path_placeholder")}
            className="h-9 w-full rounded-md px-3 outline-none"
            style={{
              fontSize: 13,
              backgroundColor: "var(--a-bg)",
              border: `1px solid ${pathError ? "var(--a-check)" : "var(--a-border-strong)"}`,
              color: "var(--a-ink)",
            }}
          />
          <p id="register-path-hint" className="m-0" style={{ fontSize: 12, color: "var(--a-ink-subtle)" }}>
            {t("register.path_hint")}
          </p>
          {pathError && (
            <p id="register-path-error" role="alert" className="m-0" style={{ fontSize: 12, color: "var(--a-check)" }}>
              {pathError}
            </p>
          )}
        </div>

        <div className="space-y-1">
          <label htmlFor="register-name-input" className="block font-medium">
            {t("register.name")}
          </label>
          <input
            id="register-name-input"
            name="name"
            type="text"
            value={nameValue}
            onChange={(e) => setNameValue(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter" && (e.nativeEvent.isComposing || e.keyCode === 229)) {
                e.preventDefault();
              }
            }}
            placeholder={t("register.name_placeholder")}
            className="h-9 w-full rounded-md px-3 outline-none"
            style={{
              fontSize: 13,
              backgroundColor: "var(--a-bg)",
              border: "1px solid var(--a-border)",
              color: "var(--a-ink)",
            }}
          />
        </div>

        <div className="space-y-1">
          <label htmlFor="register-repo-input" className="block font-medium">
            {t("register.repo")}
          </label>
          <input
            id="register-repo-input"
            name="repo"
            type="text"
            autoCorrect="off"
            autoCapitalize="none"
            spellCheck={false}
            value={repoValue}
            aria-invalid={repoError ? "true" : undefined}
            aria-describedby={repoError ? "register-repo-error" : "register-repo-hint"}
            onChange={(e) => {
              setRepoValue(e.target.value);
              if (repoError) setRepoError(null);
            }}
            onKeyDown={(e) => {
              if (e.key === "Enter" && (e.nativeEvent.isComposing || e.keyCode === 229)) {
                e.preventDefault();
              }
            }}
            placeholder={t("common.repo_placeholder")}
            className="h-9 w-full rounded-md px-3 outline-none"
            style={{
              fontSize: 13,
              backgroundColor: "var(--a-bg)",
              border: `1px solid ${repoError ? "var(--a-check)" : "var(--a-border)"}`,
              color: "var(--a-ink)",
            }}
          />
          <p id="register-repo-hint" className="m-0" style={{ fontSize: 12, color: "var(--a-ink-subtle)" }}>
            {t("register.repo_hint")}
          </p>
          {repoError && (
            <p id="register-repo-error" role="alert" className="m-0" style={{ fontSize: 12, color: "var(--a-check)" }}>
              {repoError}
            </p>
          )}
        </div>

        <div className="flex justify-end gap-2 pt-2">
          <button
            type="button"
            onClick={onClose}
            className="h-8 cursor-pointer rounded-md px-3"
            style={{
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
              backgroundColor: "var(--a-accent)",
              color: "var(--a-accent-text)",
              border: 0,
            }}
          >
            {busy ? t("register.submitting") : t("register.submit")}
          </button>
        </div>
      </form>
    </dialog>
  );
}
