/**
 * @file SettingsDialog.tsx
 * @brief 테마(시스템/밝음/어두움), 최소 경과일, 사전 릴리스, 무설치 탐색 폴더 설정 대화상자
 */
import { useEffect, useRef, useState } from "react";
import { FolderPlus, Trash2 } from "lucide-react";
import { isTauriRuntime, pickFolder } from "../api.ts";
import type { AppConfig } from "../types.ts";

export type ThemePreference = "system" | "light" | "dark";

interface SettingsDialogProps {
  open: boolean;
  config: AppConfig;
  theme: ThemePreference;
  busy: boolean;
  onThemeChange: (next: ThemePreference) => void;
  onClose: () => void;
  onSave: (
    minAgeDays: number,
    includePrerelease: boolean,
    portableDirs: string[],
    showDownloadArchives: boolean,
    backupMaxCount: number,
    backupMaxMb: number,
  ) => Promise<void>;
}

export function SettingsDialog({
  open,
  config,
  theme,
  busy,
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
      if (!dialog.open) dialog.showModal();
    } else if (dialog.open) {
      dialog.close();
    }
  }, [open, config]);

  const systemScheme =
    typeof window !== "undefined" &&
    window.matchMedia("(prefers-color-scheme: dark)").matches
      ? "어두움"
      : "밝음";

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
        설정
      </h1>

      <div className="space-y-4" style={{ fontSize: 13 }}>
        {/* 3상태 테마 선택 */}
        <fieldset className="m-0 border-0 p-0">
          <legend className="mb-1.5 font-medium">화면 테마</legend>
          <div className="flex flex-wrap gap-2">
            {(
              [
                ["system", `시스템 설정 (${systemScheme})`],
                ["light", "밝은 테마"],
                ["dark", "어두운 테마"],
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
            최소 릴리스 경과일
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
            <span style={{ color: "var(--a-ink-muted)" }}>일 미만은 새로 나옴</span>
          </div>
        </div>

        {/* 사전 릴리스 포함 */}
        <label className="flex cursor-pointer items-center justify-between gap-4">
          <span className="font-medium">사전 릴리스(베타·미리 보기) 포함</span>
          <input
            type="checkbox"
            checked={includePre}
            onChange={(e) => setIncludePre(e.target.checked)}
          />
        </label>

        {/* 다운로드 보관함 표시 */}
        <label className="flex cursor-pointer items-center justify-between gap-4">
          <span className="font-medium">다운로드 보관함 표시 (설치 위치 미확인 압축 파일)</span>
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
              무설치 백업 최대 보관 개수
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
              <span style={{ color: "var(--a-ink-muted)" }}>개 (앱별)</span>
            </div>
          </div>
          <div className="flex items-center justify-between gap-4">
            <label htmlFor="backup-mb-input" className="font-medium">
              무설치 백업 최대 용량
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
              <span style={{ color: "var(--a-ink-muted)" }}>MB (전체)</span>
            </div>
          </div>
        </div>

        {/* 무설치 탐색 폴더 */}
        <div className="pt-2" style={{ borderTop: "1px solid var(--a-border)" }}>
          <div className="mb-2 flex items-center justify-between gap-2">
            <span className="font-medium">무설치 프로그램 탐색 폴더</span>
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
              <span>폴더 추가</span>
            </button>
          </div>
          {!isTauriRuntime() && (
            <div className="mb-2 flex gap-2">
              <label htmlFor="portable-dir-input" className="visually-hidden">
                탐색 폴더 경로
              </label>
              <input
                id="portable-dir-input"
                type="text"
                value={newDir}
                onChange={(e) => setNewDir(e.target.value)}
                placeholder="폴더 경로 입력"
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
              추가된 폴더 없음 (기본 사용자 프로그램 폴더는 자동 탐색됨)
            </p>
          ) : (
            <ul className="m-0 list-none space-y-1.5 p-0">
              {dirs.map((d) => (
                <li
                  key={d}
                  className="flex items-center justify-between gap-2 rounded-md px-2.5 py-1.5"
                  style={{ backgroundColor: "var(--a-bg)" }}
                >
                  <span className="min-w-0 truncate">{d}</span>
                  <button
                    type="button"
                    aria-label={`${d} 제거`}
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
          닫기
        </button>
        <button
          type="button"
          disabled={busy}
          onClick={() =>
            void onSave(minAge, includePre, dirs, showArchives, backupCount, backupMb)
          }
          className="h-8 cursor-pointer rounded-md px-3 font-medium disabled:opacity-50"
          style={{
            fontSize: 13,
            backgroundColor: "var(--a-accent)",
            color: "var(--a-accent-text)",
            border: 0,
          }}
        >
          저장
        </button>
      </div>
    </dialog>
  );
}
