/**
 * @file SettingsDialog.tsx
 * @brief 표시 언어, 테마(시스템/밝음/어두움), 최소 경과일, 사전 릴리스, 무설치 탐색 폴더, 문제 해결 설정 대화상자
 */
import { useEffect, useRef, useState } from "react";
import { FolderPlus, Trash2 } from "lucide-react";
import { isTauriRuntime, pickFolder } from "../api.ts";
import { LANGUAGES, t } from "../i18n.ts";
import type { AppConfig, Language, LanguageSetting } from "../types.ts";

export type ThemePreference = "system" | "light" | "dark";

interface SettingsDialogProps {
  open: boolean;
  config: AppConfig;
  systemLanguage: Language;
  theme: ThemePreference;
  busy: boolean;
  logDir: string;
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
    language: LanguageSetting,
  ) => Promise<void>;
}

export function SettingsDialog({
  open,
  config,
  systemLanguage,
  theme,
  busy,
  logDir,
  onDiagnose,
  onThemeChange,
  onClose,
  onSave,
}: SettingsDialogProps) {
  const ref = useRef<HTMLDialogElement>(null);
  const [minAge, setMinAge] = useState(config.min_release_age_days);
  const [includePre, setIncludePre] = useState(config.include_prerelease);
  const [dirs, setDirs] = useState<string[]>(config.portable_dirs);
  const [newDir, setNewDir] = useState("");
  const [showArchives, setShowArchives] = useState(Boolean(config.show_download_archives));
  const [backupCount, setBackupCount] = useState(config.backup_max_count ?? 3);
  const [backupMb, setBackupMb] = useState(config.backup_max_mb ?? 1024);
  const [language, setLanguage] = useState<LanguageSetting>(config.language ?? "system");

  useEffect(() => {
    const dialog = ref.current;
    if (!dialog) return;
    if (open) {
      setMinAge(config.min_release_age_days);
      setIncludePre(config.include_prerelease);
      setDirs(config.portable_dirs);
      setNewDir("");
      setShowArchives(Boolean(config.show_download_archives));
      setBackupCount(config.backup_max_count ?? 3);
      setBackupMb(config.backup_max_mb ?? 1024);
      setLanguage(config.language ?? "system");
      if (!dialog.open) dialog.showModal();
    } else if (dialog.open) {
      dialog.close();
    }
  }, [open, config]);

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
      onClose={onClose}
      className="w-full max-w-lg rounded-lg p-5"
      style={{
        backgroundColor: "var(--a-surface)",
        border: "1px solid var(--a-border-strong)",
        color: "var(--a-ink)",
      }}
    >
      <h1 id="settings-dialog-title" className="m-0 mb-4 font-semibold" style={{ fontSize: 16 }}>
        {t("settings.title")}
      </h1>

      <div className="space-y-4" style={{ fontSize: 13 }}>
        {/* 표시 언어(저장한 뒤 적용) */}
        <div className="flex items-center justify-between gap-4">
          <label htmlFor="language-select" className="font-medium">
            {t("settings.language")}
          </label>
          <select
            id="language-select"
            value={language}
            onChange={(e) => setLanguage(e.target.value as LanguageSetting)}
            className="h-8 rounded-md px-2"
            style={{
              fontSize: 13,
              backgroundColor: "var(--a-bg)",
              border: "1px solid var(--a-border-strong)",
              color: "var(--a-ink)",
            }}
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
          <div className="flex items-center gap-2">
            <input
              id="min-age-input"
              type="number"
              min={0}
              max={90}
              value={minAge}
              onChange={(e) => setMinAge(Math.max(0, Math.min(90, Number(e.target.value) || 0)))}
              className="tabular-nums h-8 w-20 rounded-md px-2 text-right"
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

        {/* 무설치 백업 보관 기준 */}
        <div className="space-y-2 pt-2" style={{ borderTop: "1px solid var(--a-border)" }}>
          <div className="flex items-center justify-between gap-4">
            <label htmlFor="backup-count-input" className="font-medium">
              {t("settings.backup_count")}
            </label>
            <div className="flex items-center gap-2">
              <input
                id="backup-count-input"
                type="number"
                min={1}
                max={20}
                value={backupCount}
                onChange={(e) =>
                  setBackupCount(Math.max(1, Math.min(20, Number(e.target.value) || 1)))
                }
                className="tabular-nums h-8 w-20 rounded-md px-2 text-right"
                style={{
                  backgroundColor: "var(--a-bg)",
                  border: "1px solid var(--a-border-strong)",
                  color: "var(--a-ink)",
                }}
              />
              <span style={{ color: "var(--a-ink-muted)" }}>{t("settings.backup_count_unit")}</span>
            </div>
          </div>
          <div className="flex items-center justify-between gap-4">
            <label htmlFor="backup-mb-input" className="font-medium">
              {t("settings.backup_size")}
            </label>
            <div className="flex items-center gap-2">
              <input
                id="backup-mb-input"
                type="number"
                min={64}
                max={51200}
                value={backupMb}
                onChange={(e) =>
                  setBackupMb(Math.max(64, Math.min(51200, Number(e.target.value) || 64)))
                }
                className="tabular-nums h-8 w-24 rounded-md px-2 text-right"
                style={{
                  backgroundColor: "var(--a-bg)",
                  border: "1px solid var(--a-border-strong)",
                  color: "var(--a-ink)",
                }}
              />
              <span style={{ color: "var(--a-ink-muted)" }}>{t("settings.backup_size_unit")}</span>
            </div>
          </div>
        </div>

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
                  <span className="min-w-0 break-words">{d}</span>
                  <button
                    type="button"
                    aria-label={t("settings.remove_dir", { path: d })}
                    onClick={() => setDirs((prev) => prev.filter((item) => item !== d))}
                    className="cursor-pointer border-0 bg-transparent p-1"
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
          <button
            type="button"
            data-testid="open-diagnostics"
            onClick={onDiagnose}
            className="h-8 cursor-pointer rounded-md px-3"
            style={{
              fontSize: 13,
              backgroundColor: "var(--a-surface)",
              border: "1px solid var(--a-border-strong)",
              color: "var(--a-ink)",
            }}
          >
            {t("diagnostics.title")}
          </button>
        </div>
      </div>

      <div className="mt-5 flex justify-end gap-2">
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
          {t("common.close")}
        </button>
        <button
          type="button"
          disabled={busy}
          onClick={() =>
            void onSave(minAge, includePre, dirs, showArchives, backupCount, backupMb, language)
          }
          className="h-8 cursor-pointer rounded-md px-3 font-medium disabled:opacity-50"
          style={{
            fontSize: 13,
            backgroundColor: "var(--a-accent)",
            color: "var(--a-accent-text)",
            border: 0,
          }}
        >
          {t("common.save")}
        </button>
      </div>
    </dialog>
  );
}
