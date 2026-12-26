/**
 * @file SettingsDialog.tsx
 * @brief 표시 언어, 테마(시스템/밝음/어두움), 최소 경과일, 사전 릴리스, 백업, 무설치 탐색 폴더, 문제 해결 설정 대화상자
 */
import { useEffect, useRef, useState } from "react";
import { FolderPlus, Trash2 } from "lucide-react";
import { isTauriRuntime, listBackups, pickFolder, previewBackupLimits } from "../api.ts";
import { LANGUAGES, t } from "../i18n.ts";
import type { AppConfig, BackupList, Language, LanguageSetting, StoredBackup } from "../types.ts";

export type ThemePreference = "system" | "light" | "dark";
import { BackupSettings } from "./BackupSettings.tsx";
import { ActionButton, CloseButton, DialogError, PathText } from "./DialogParts.tsx";

interface SettingsDialogProps {
  open: boolean;
  config: AppConfig;
  systemLanguage: Language;
  theme: ThemePreference;
  busy: boolean;
  logDir: string;
  /** 진단 창을 여는 동안 감춘다. 고친 값은 그대로 둔다. */
  hidden: boolean;
  error: string | null;
  onDismissError: () => void;
  onDiagnose: () => void;
  onThemeChange: (next: ThemePreference) => void;
  onClose: () => void;
  onSave: (
    minAgeDays: number,
    includePrerelease: boolean,
    portableDirs: string[],
    showDownloadArchives: boolean,
    backupMaxCount: number,
    backupMaxMb: number,
    keepBackups: boolean,
    language: LanguageSetting,
  ) => Promise<void>;
  /** 모두 지웠는지 돌려준다. 지우지 못한 이유는 `error`로 온다. */
  onRemoveBackups: (backupIds: string[]) => Promise<boolean>;
}

export function SettingsDialog({
  open,
  config,
  systemLanguage,
  theme,
  busy,
  logDir,
  hidden,
  error,
  onDismissError,
  onDiagnose,
  onThemeChange,
  onClose,
  onSave,
  onRemoveBackups,
}: SettingsDialogProps) {
  const ref = useRef<HTMLDialogElement>(null);
  const diagnoseRef = useRef<HTMLButtonElement>(null);
  const [minAge, setMinAge] = useState(config.min_release_age_days);
  const [includePre, setIncludePre] = useState(config.include_prerelease);
  const [dirs, setDirs] = useState<string[]>(config.portable_dirs);
  const [newDir, setNewDir] = useState("");
  const [showArchives, setShowArchives] = useState(Boolean(config.show_download_archives));
  const [backupCount, setBackupCount] = useState(config.backup_max_count ?? 3);
  const [backupMb, setBackupMb] = useState(config.backup_max_mb ?? 1024);
  const [keepBackups, setKeepBackups] = useState(config.keep_backups ?? true);
  const [backups, setBackups] = useState<BackupList | null>(null);
  const [overLimit, setOverLimit] = useState<StoredBackup[]>([]);
  const [language, setLanguage] = useState<LanguageSetting>(config.language ?? "system");

  const readBackups = () => listBackups().then(setBackups, () => setBackups(null));

  /** 값을 바꾸면 앞서 물은 내용이 맞지 않으므로 거둔다. */
  const changeLimits =
    <T,>(change: (value: T) => void) =>
    (value: T) => {
      setOverLimit([]);
      change(value);
    };

  const save = () => onSave(minAge, includePre, dirs, showArchives, backupCount, backupMb, keepBackups, language);

  const confirmAndSave = async () => {
    const changed = backupCount !== (config.backup_max_count ?? 3) || backupMb !== (config.backup_max_mb ?? 1024);
    const removed = keepBackups && changed ? await previewBackupLimits(backupCount, backupMb).catch(() => []) : [];
    setOverLimit(removed);
    if (removed.length === 0) await save();
  };

  // 고친 값은 창을 처음 열 때만 채운다. 진단 창에서 돌아올 때 다시 채우면 저장하지 않은 값이 사라진다.
  useEffect(() => {
    if (!open) return;
    setMinAge(config.min_release_age_days);
    setIncludePre(config.include_prerelease);
    setDirs(config.portable_dirs);
    setNewDir("");
    setShowArchives(Boolean(config.show_download_archives));
    setBackupCount(config.backup_max_count ?? 3);
    setBackupMb(config.backup_max_mb ?? 1024);
    setKeepBackups(config.keep_backups ?? true);
    setOverLimit([]);
    void readBackups();
    setLanguage(config.language ?? "system");
  }, [open, config]);

  const shown = open && !hidden;
  const wasHiddenRef = useRef(false);
  useEffect(() => {
    const dialog = ref.current;
    if (!dialog) return;
    if (shown) {
      if (!dialog.open) dialog.showModal();
      if (wasHiddenRef.current) diagnoseRef.current?.focus();
    } else if (dialog.open) {
      dialog.close();
    }
    wasHiddenRef.current = open && hidden;
  }, [shown, open, hidden]);

  const systemScheme =
    typeof window !== "undefined" &&
    window.matchMedia("(prefers-color-scheme: dark)").matches
      ? t("settings.scheme_dark")
      : t("settings.scheme_light");

  const addDir = async () => {
    if (isTauriRuntime()) {
      const picked = await pickFolder();
      if (picked && !dirs.some((d) => d.toLowerCase() === picked.toLowerCase())) {
        setDirs((prev) => [...prev, picked]);
      }
      return;
    }
    const trimmed = newDir.trim();
    if (trimmed && !dirs.some((d) => d.toLowerCase() === trimmed.toLowerCase())) {
      setDirs((prev) => [...prev, trimmed]);
      setNewDir("");
    }
  };

  return (
    <dialog
      ref={ref}
      aria-labelledby="settings-dialog-title"
      // 감추려고 닫은 것은 사용자가 닫은 것이 아니다. close 이벤트는 닫은 뒤에 온다.
      onClose={() => {
        if (!wasHiddenRef.current) onClose();
      }}
      className="m-auto w-full max-w-lg max-h-[88vh] flex-col rounded-lg p-0"
      style={{
        display: shown ? "flex" : undefined,
        backgroundColor: "var(--a-surface)",
        border: "1px solid var(--a-border-strong)",
        color: "var(--a-ink)",
      }}
    >
      <h1
        id="settings-dialog-title"
        className="m-0 shrink-0 px-5 py-4 font-semibold"
        style={{ fontSize: 16, borderBottom: "1px solid var(--a-border)" }}
      >
        {t("settings.title")}
      </h1>
      <DialogError error={error} onDismiss={onDismissError} testId="settings-error" />

      <div data-testid="settings-body" className="app-scroll relative min-h-0 flex-auto space-y-4 overflow-y-auto px-5 py-4" style={{ fontSize: 13 }}>
        {/* 표시 언어(저장한 뒤 적용) */}
        <div className="flex items-center justify-between gap-4">
          <label htmlFor="language-select" className="font-medium">
            {t("settings.language")}
          </label>
          <select
            id="language-select"
            value={language}
            onChange={(e) => setLanguage(e.target.value as LanguageSetting)}
            className="ak-select"
          >
            <option value="system">
              {t("settings.language_system", { language: t(`language.${systemLanguage}`) })}
            </option>
            {LANGUAGES.map((l) => (
              <option key={l} value={l} lang={l}>
                {t(`language.${l}`)}
              </option>
            ))}
          </select>
        </div>

        {/* 3상태 테마 선택 */}
        <fieldset className="border-0 p-0">
          <legend className="mb-1.5 font-medium">{t("settings.theme")}</legend>
          <div className="flex flex-wrap gap-2">
            {(
              [
                ["system", t("settings.theme_system", { scheme: systemScheme })],
                ["light", t("settings.theme_light")],
                ["dark", t("settings.theme_dark")],
              ] as const
            ).map(([key, label]) => (
              <label
                key={key}
                className="inline-flex h-8 cursor-pointer items-center gap-1.5 rounded-md px-3"
                style={{
                  backgroundColor:
                    theme === key ? "var(--a-accent-soft)" : "var(--a-bg)",
                  border: `1px solid ${theme === key ? "var(--a-accent)" : "var(--a-border)"}`,
                }}
              >
                <input
                  type="radio"
                  name="theme-pref"
                  checked={theme === key}
                  onChange={() => onThemeChange(key)}
                />
                <span>{label}</span>
              </label>
            ))}
          </div>
        </fieldset>

        {/* 최소 경과일 */}
        <div className="flex items-center justify-between gap-4">
          <label htmlFor="min-age-input" className="font-medium">
            {t("settings.min_age")}
          </label>
          <div className="ak-number">
            <input
              id="min-age-input"
              type="number"
              min={0}
              max={90}
              value={minAge}
              onChange={(e) => setMinAge(Math.max(0, Math.min(90, Number(e.target.value) || 0)))}
              className="tabular-nums h-8 w-full rounded-md px-2 text-right"
              style={{
                backgroundColor: "var(--a-bg)",
                border: "1px solid var(--a-border-strong)",
                color: "var(--a-ink)",
              }}
            />
            <span style={{ color: "var(--a-ink-muted)" }}>{t("settings.min_age_unit")}</span>
          </div>
        </div>

        {/* 사전 릴리스 포함 */}
        <label className="flex cursor-pointer items-center justify-between gap-4">
          <span className="font-medium">{t("settings.prerelease")}</span>
          <input
            type="checkbox"
            checked={includePre}
            onChange={(e) => setIncludePre(e.target.checked)}
          />
        </label>

        {/* 다운로드 보관함 표시 */}
        <label className="flex cursor-pointer items-center justify-between gap-4">
          <span className="font-medium">{t("settings.archives")}</span>
          <input
            type="checkbox"
            checked={showArchives}
            onChange={(e) => setShowArchives(e.target.checked)}
          />
        </label>

        <BackupSettings
          list={backups}
          keep={keepBackups}
          count={backupCount}
          mb={backupMb}
          busy={busy}
          overLimit={overLimit}
          onKeep={changeLimits(setKeepBackups)}
          onCount={changeLimits(setBackupCount)}
          onMb={changeLimits(setBackupMb)}
          onRemove={async (ids) => {
            await onRemoveBackups(ids);
            await readBackups();
          }}
          onRemoveAndSave={async () => {
            const done = await onRemoveBackups(overLimit.map((b) => b.backup_id));
            setOverLimit([]);
            if (done) await save();
            await readBackups();
          }}
          onKeepLimits={() => setOverLimit([])}
        />

        {/* 무설치 탐색 폴더 */}
        <div className="pt-2" style={{ borderTop: "1px solid var(--a-border)" }}>
          <div className="mb-2 flex items-center justify-between gap-2">
            <span className="font-medium">{t("settings.portable_dirs")}</span>
            <button
              type="button"
              onClick={() => void addDir()}
              className="inline-flex h-8 cursor-pointer items-center gap-1.5 rounded-md px-2.5"
              style={{
                backgroundColor: "var(--a-bg)",
                border: "1px solid var(--a-border)",
                color: "var(--a-ink)",
              }}
            >
              <FolderPlus aria-hidden="true" size={14} />
              <span>{t("settings.add_dir")}</span>
            </button>
          </div>
          {!isTauriRuntime() && (
            <div className="mb-2 flex gap-2">
              <label htmlFor="portable-dir-input" className="visually-hidden">
                {t("settings.dir_label")}
              </label>
              <input
                id="portable-dir-input"
                type="text"
                value={newDir}
                onChange={(e) => setNewDir(e.target.value)}
                placeholder={t("settings.dir_placeholder")}
                className="h-8 flex-1 rounded-md px-2.5"
                style={{
                  backgroundColor: "var(--a-bg)",
                  border: "1px solid var(--a-border)",
                  color: "var(--a-ink)",
                }}
              />
            </div>
          )}
          {dirs.length === 0 ? (
            <p className="m-0" style={{ color: "var(--a-ink-muted)" }}>
              {t("settings.no_dirs")}
            </p>
          ) : (
            <ul className="m-0 list-none space-y-1.5 p-0">
              {dirs.map((d) => (
                <li
                  key={d}
                  className="flex items-center justify-between gap-2 rounded-md px-2.5 py-1.5"
                  style={{ backgroundColor: "var(--a-bg)" }}
                >
                  <PathText path={d} />
                  <button
                    type="button"
                    aria-label={t("settings.remove_dir", { path: d })}
                    onClick={() => setDirs((prev) => prev.filter((item) => item !== d))}
                    className="cursor-pointer border-0 bg-transparent p-1.5"
                    style={{ color: "var(--a-ink-subtle)" }}
                  >
                    <Trash2 aria-hidden="true" size={14} />
                  </button>
                </li>
              ))}
            </ul>
          )}
        </div>

        <div className="pt-1" style={{ borderTop: "1px solid var(--a-border)" }}>
          <h2 className="m-0 mt-3 font-medium" style={{ fontSize: 13 }}>
            {t("settings.trouble")}
          </h2>
          <p className="m-0 mt-1 mb-2 break-words" style={{ fontSize: 12, color: "var(--a-ink-muted)" }}>
            {t("settings.trouble_hint", { path: logDir })}
          </p>
          <ActionButton ref={diagnoseRef} data-testid="open-diagnostics" onClick={onDiagnose}>
            {t("diagnostics.title")}
          </ActionButton>
        </div>
      </div>

      <div className="ak-dialog-foot justify-end">
        <CloseButton onClick={onClose} />
        <button
          type="button"
          disabled={busy}
          onClick={() => void confirmAndSave()}
          className="ak-run-btn min-h-8 cursor-pointer rounded-md px-3 font-medium"
          style={{ fontSize: 13 }}
        >
          {t("common.save")}
        </button>
      </div>
    </dialog>
  );
}
