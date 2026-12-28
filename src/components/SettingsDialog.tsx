/**
 * @file SettingsDialog.tsx
 * @brief 표시 언어, 테마(시스템/밝음/어두움), 최소 경과일, 사전 릴리스, 백업, 무설치 탐색 폴더, 문제 해결 설정 대화상자
 */
import { useEffect, useRef, useState } from "react";
import { FolderPlus, Trash2 } from "lucide-react";
import { isTauriRuntime, listBackups, pickFolder, previewBackupLimits } from "../api.ts";
import { type NumberLimits, numberIn } from "../numberIn.ts";
import { LANGUAGES, errorText, t } from "../i18n.ts";
import type { AppConfig, BackupList, Language, LanguageSetting, StoredBackup } from "../types.ts";

export type ThemePreference = "system" | "light" | "dark";
import { BackgroundSettings, type BackgroundHandle } from "./BackgroundSettings.tsx";
import { BackupSettings } from "./BackupSettings.tsx";
import { ActionButton, CloseButton, DialogError, PathText } from "./DialogParts.tsx";
import { NumberField } from "./NumberField.tsx";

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
  onSelfUpdate: () => void;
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
  onSelfUpdate,
}: SettingsDialogProps) {
  const ref = useRef<HTMLDialogElement>(null);
  const diagnoseRef = useRef<HTMLButtonElement>(null);
  const backgroundRef = useRef<BackgroundHandle>(null);
  const ageLimits: NumberLimits = { min: 0, max: 90, saved: config.min_release_age_days };
  const countLimits: NumberLimits = { min: 1, max: 20, saved: config.backup_max_count ?? 3 };
  const mbLimits: NumberLimits = { min: 64, max: 51200, saved: config.backup_max_mb ?? 1024 };
  const [minAge, setMinAge] = useState(String(config.min_release_age_days));
  const [includePre, setIncludePre] = useState(config.include_prerelease);
  const [dirs, setDirs] = useState<string[]>(config.portable_dirs);
  const [newDir, setNewDir] = useState("");
  const [showArchives, setShowArchives] = useState(Boolean(config.show_download_archives));
  const [backupCount, setBackupCount] = useState(String(countLimits.saved));
  const [backupMb, setBackupMb] = useState(String(mbLimits.saved));
  const [keepBackups, setKeepBackups] = useState(config.keep_backups ?? true);
  const [backups, setBackups] = useState<BackupList | null>(null);
  const [overLimit, setOverLimit] = useState<StoredBackup[]>([]);
  const [language, setLanguage] = useState<LanguageSetting>(config.language ?? "system");
  const [listError, setListError] = useState<string | null>(null);
  const [failure, setFailure] = useState<string | null>(null);
  const workingRef = useRef(false);
  const [working, setWorking] = useState(false);

  /** 지우거나 저장하는 동안에는 값을 바꾸거나 창을 닫거나 다시 누를 수 없다. */
  const lock = async (work: () => Promise<void>) => {
    if (workingRef.current) return;
    workingRef.current = true;
    setWorking(true);
    setFailure(null);
    try {
      await work();
    } finally {
      workingRef.current = false;
      setWorking(false);
    }
  };

  const readsRef = useRef(0);
  /** 늦게 온 이전 답이 새 목록을 덮지 않게 마지막 요청의 답만 쓴다. */
  const readBackups = async () => {
    const read = ++readsRef.current;
    const show = (list: BackupList | null, reason: string | null) => {
      if (read !== readsRef.current) return;
      setBackups(list);
      setListError(reason);
    };
    await listBackups().then(
      (list) => show(list, null),
      (err) => show(null, errorText(err)),
    );
  };

  /** 값을 바꾸면 앞서 물은 내용이 맞지 않으므로 거둔다. */
  const changeLimits =
    <T,>(change: (value: T) => void) =>
    (value: T) => {
      setOverLimit([]);
      change(value);
    };

  const [age, count, mb] = [numberIn(minAge, ageLimits), numberIn(backupCount, countLimits), numberIn(backupMb, mbLimits)];
  const save = async () => {
    if (!ref.current?.open) return;
    const unsaved = await backgroundRef.current?.commit();
    if (unsaved) setFailure(unsaved);
    else await onSave(age, includePre, dirs, showArchives, count, mb, keepBackups, language);
  };

  const confirmAndSave = async () => {
    setMinAge(String(age));
    setBackupCount(String(count));
    setBackupMb(String(mb));
    const changed = count !== countLimits.saved || mb !== mbLimits.saved;
    // 지워질 백업을 보여 주지 못하면 저장하지 않는다. 저장하면 다음 업데이트에서 알리지 않고 지운다.
    const removed = keepBackups && changed ? await previewBackupLimits(count, mb).catch((err) => void setFailure(errorText(err))) : [];
    if (!removed) return;
    setOverLimit(removed);
    if (removed.length === 0) await save();
  };

  // 고친 값은 창을 처음 열 때만 채운다. 진단 창에서 돌아올 때 다시 채우면 저장하지 않은 값이 사라진다.
  useEffect(() => {
    if (!open) return;
    setMinAge(String(config.min_release_age_days));
    setIncludePre(config.include_prerelease);
    setDirs(config.portable_dirs);
    setNewDir("");
    setShowArchives(Boolean(config.show_download_archives));
    setBackupCount(String(config.backup_max_count ?? 3));
    setBackupMb(String(config.backup_max_mb ?? 1024));
    setKeepBackups(config.keep_backups ?? true);
    setOverLimit([]);
    setFailure(null);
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

  // 누른 버튼을 쓸 수 없게 되면 초점이 창 밖으로 나가므로 창이 아니라 화면 전체에서 막는다.
  useEffect(() => {
    if (!working) return;
    const keepOpen = (e: KeyboardEvent) => {
      if (e.key === "Escape") e.preventDefault();
    };
    window.addEventListener("keydown", keepOpen, true);
    return () => window.removeEventListener("keydown", keepOpen, true);
  }, [working]);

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
      onCancel={(e) => {
        if (workingRef.current) e.preventDefault();
      }}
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
      <DialogError
        error={failure ?? error}
        onDismiss={() => {
          setFailure(null);
          onDismissError();
        }}
        testId="settings-error"
      />

      <fieldset disabled={working} className="contents">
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
          <NumberField id="min-age-input" label={t("settings.min_age")} unit={t("settings.min_age_unit")} limits={ageLimits} text={minAge} onText={setMinAge} />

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
            listError={listError}
            keep={keepBackups}
            count={backupCount}
            countLimits={countLimits}
            mb={backupMb}
            mbLimits={mbLimits}
            busy={busy || working}
            overLimit={overLimit}
            onKeep={changeLimits(setKeepBackups)}
            onCount={changeLimits(setBackupCount)}
            onMb={changeLimits(setBackupMb)}
            onRemove={(ids) =>
              lock(async () => {
                await onRemoveBackups(ids);
                await readBackups();
              })
            }
            onRemoveAndSave={() =>
              lock(async () => {
                const done = await onRemoveBackups(overLimit.map((b) => b.backup_id));
                setOverLimit([]);
                if (done) await save();
                await readBackups();
              })
            }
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

          <BackgroundSettings open={open} ref={backgroundRef} />

          <div className="pt-3" style={{ borderTop: "1px solid var(--a-border)" }}>
            <h2 className="m-0 mb-2 font-medium" style={{ fontSize: 13 }}>
              {t("self.title")}
            </h2>
            <ActionButton data-testid="open-self-update" onClick={onSelfUpdate}>
              {t("self.check")}
            </ActionButton>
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
            disabled={busy || working}
            onClick={() => void lock(confirmAndSave)}
            className="ak-run-btn min-h-8 cursor-pointer rounded-md px-3 font-medium"
            style={{ fontSize: 13 }}
          >
            {t("common.save")}
          </button>
        </div>
      </fieldset>
    </dialog>
  );
}
