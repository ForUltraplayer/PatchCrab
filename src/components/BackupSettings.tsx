/**
 * @file BackupSettings.tsx
 * @brief 설정의 백업 칸: 전체 용량, 보관 여부와 한도, 백업 목록과 지우기 확인
 */
import { useEffect, useRef, useState } from "react";
import { Trash2 } from "lucide-react";
import { formatDateShort, formatDateTime } from "../format.ts";
import type { NumberLimits } from "../numberIn.ts";
import { t } from "../i18n.ts";
import type { BackupList, StoredBackup } from "../types.ts";
import { lastBackups } from "../updateRun.ts";
import { ActionButton, Banner, MoreList } from "./DialogParts.tsx";
import { NumberField } from "./NumberField.tsx";
import { formatBytes } from "./UpdateItemCard.tsx";

function sizeOf(backups: readonly StoredBackup[]): string {
  const bytes = backups.reduce((sum, b) => sum + b.size_bytes, 0);
  return bytes > 0 ? formatBytes(bytes) : "0 MB";
}

interface BackupSettingsProps {
  list: BackupList | null;
  /** 목록을 읽지 못한 이유 */
  listError: string | null;
  keep: boolean;
  count: string;
  countLimits: NumberLimits;
  mb: string;
  mbLimits: NumberLimits;
  busy: boolean;
  /** 한도를 바꿔 저장하면 지워질 백업. 저장하기 전에 확인받는다. */
  overLimit: StoredBackup[];
  onKeep: (keep: boolean) => void;
  onCount: (count: string) => void;
  onMb: (mb: string) => void;
  onRemove: (backupIds: string[]) => Promise<void>;
  onRemoveAndSave: () => Promise<void>;
  onKeepLimits: () => void;
}

export function BackupSettings({
  list,
  listError,
  keep,
  count,
  countLimits,
  mb,
  mbLimits,
  busy,
  overLimit,
  onKeep,
  onCount,
  onMb,
  onRemove,
  onRemoveAndSave,
  onKeepLimits,
}: BackupSettingsProps) {
  const titleRef = useRef<HTMLHeadingElement>(null);
  const askRef = useRef<HTMLDivElement>(null);
  const [chosen, setChosen] = useState<string[]>([]);
  const [asking, setAsking] = useState<string[]>([]);
  const backups = list?.backups ?? [];

  // 목록을 다시 읽으면 없는 백업을 가리키지 않게 한다.
  useEffect(() => {
    setChosen([]);
    setAsking([]);
  }, [list]);

  const limits = overLimit.length > 0;
  const toRemove = limits ? overLimit : backups.filter((b) => asking.includes(b.backup_id));
  // 저장 버튼을 눌러 물을 때는 이 칸이 가려져 있을 수 있다. 같은 백업을 다시 물을 때도 확인으로 옮긴다.
  useEffect(() => {
    askRef.current?.focus();
    askRef.current?.scrollIntoView({ block: "nearest" });
  }, [overLimit, asking]);

  const finish = async (work: () => Promise<void> | void) => {
    await work();
    titleRef.current?.focus({ preventScroll: true });
  };
  const last = lastBackups(backups, toRemove.map((b) => b.backup_id));
  const selected = backups.filter((b) => chosen.includes(b.backup_id));

  return (
    <section data-testid="backup-settings" className="flex flex-col gap-2 pt-3" style={{ borderTop: "1px solid var(--a-border)" }}>
      <h2 ref={titleRef} tabIndex={-1} className="m-0 font-semibold" style={{ fontSize: 13 }}>
        {t("backups.title", { size: list ? sizeOf(backups) : t(listError ? "bytes.unknown" : "common.checking") })}
      </h2>
      {listError && (
        <p role="alert" data-testid="backups-error" className="m-0 break-words" style={{ color: "var(--a-check)" }}>
          {listError}
        </p>
      )}
      <div>
        <label className="flex cursor-pointer items-center justify-between gap-4">
          <span className="font-medium">{t("backups.keep")}</span>
          <input id="keep-backups-input" type="checkbox" checked={keep} onChange={(e) => onKeep(e.target.checked)} />
        </label>
        {/* 끄자마자 화면 읽기 프로그램이 읽도록 자리는 늘 둔다. */}
        <div role="status">
          {!keep && (
            <p data-testid="backups-off" className="m-0 mt-2" style={{ color: "var(--a-ink-muted)" }}>
              {t("backups.no_rollback")}
            </p>
          )}
        </div>
      </div>
      {keep && (
        <>
          <NumberField id="backup-count-input" label={t("settings.backup_count")} unit={t("settings.backup_count_unit")} limits={countLimits} text={count} onText={onCount} />
          <NumberField id="backup-mb-input" label={t("settings.backup_size")} unit={t("settings.backup_size_unit")} limits={mbLimits} text={mb} onText={onMb} />
        </>
      )}
      {keep && list?.over_limit && (
        <p data-testid="backups-over-limit" className="m-0" style={{ color: "var(--a-check)" }}>
          {t("backups.over_limit")}
        </p>
      )}

      {toRemove.length > 0 && (
        <div ref={askRef} tabIndex={-1} role="group" aria-labelledby="backup-ask-title" aria-describedby="backup-ask-list">
          <Banner
            data-testid="backup-ask"
            actions={
              <>
                <ActionButton small disabled={busy} data-testid="backup-ask-yes" onClick={() => void finish(limits ? onRemoveAndSave : () => onRemove(asking))}>
                  {t(limits ? "backups.delete_and_save" : "backups.delete")}
                </ActionButton>
                <ActionButton small disabled={busy} onClick={() => void finish(limits ? onKeepLimits : () => setAsking([]))}>
                  {t("common.cancel")}
                </ActionButton>
              </>
            }
          >
            <div id="backup-ask-title" className="font-medium">
              {t(limits ? "backups.limit_confirm" : "backups.delete_confirm", { count: toRemove.length, size: sizeOf(toRemove) })}
            </div>
            <div id="backup-ask-list">
              <div>{toRemove.map((b) => (toRemove.length > 1 ? `${nameOf(b)} (${sizeOf([b])})` : nameOf(b))).join(", ")}</div>
              {last.length > 0 && <div data-testid="backup-last">{t("backups.last", { names: last.join(", ") })}</div>}
            </div>
          </Banner>
        </div>
      )}

      {backups.length > 0 && (
        <MoreList data-testid="backup-list">
          {backups.map((b) => (
            <li key={b.backup_id} className="mb-1.5 flex items-center gap-2.5 rounded-md px-2.5 py-1.5" style={{ backgroundColor: "var(--a-bg)" }}>
              <input
                type="checkbox"
                aria-label={t("backups.select", { name: spokenName(b) })}
                checked={chosen.includes(b.backup_id)}
                onChange={(e) => setChosen((prev) => (e.target.checked ? [...prev, b.backup_id] : prev.filter((id) => id !== b.backup_id)))}
              />
              <span className="min-w-0 flex-1 break-words">
                {nameOf(b)}
                <span className="block" style={{ fontSize: 12, color: "var(--a-ink-muted)" }}>
                  {[formatDateShort(b.created_at), b.leftover ? t("backups.leftover") : !b.restorable && t("outcome.rolled_back")].filter(Boolean).join(" · ")}
                </span>
              </span>
              <span className="tabular-nums shrink-0">{sizeOf([b])}</span>
              <button
                type="button"
                disabled={busy}
                aria-label={t("backups.delete_one", { name: spokenName(b) })}
                title={t("backups.delete")}
                onClick={() => {
                  onKeepLimits();
                  setAsking([b.backup_id]);
                }}
                className="cursor-pointer border-0 bg-transparent p-1.5"
                style={{ color: "var(--a-ink-subtle)" }}
              >
                <Trash2 aria-hidden="true" size={14} />
              </button>
            </li>
          ))}
        </MoreList>
      )}
      {selected.length > 0 && (
        <ActionButton
          small
          className="self-start"
          disabled={busy}
          data-testid="backup-delete-selected"
          onClick={() => {
            onKeepLimits();
            setAsking(chosen);
          }}
        >
          {t("backups.delete_selected", { count: selected.length, size: sizeOf(selected) })}
        </ActionButton>
      )}
    </section>
  );
}

function nameOf(b: StoredBackup): string {
  return [b.app_name, b.version].filter(Boolean).join(" ");
}

/** 화면을 보지 않고도 이름과 버전이 같은 백업을 구분할 수 있게 만든 시각까지 읽는다. */
function spokenName(b: StoredBackup): string {
  return [nameOf(b), formatDateTime(b.created_at)].filter(Boolean).join(", ");
}
