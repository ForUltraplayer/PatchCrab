/**
 * @file BackupSettings.tsx
 * @brief 설정의 백업 칸: 전체 용량, 보관 여부와 한도, 백업 목록과 지우기 확인
 */
import { useEffect, useRef, useState } from "react";
import { Trash2 } from "lucide-react";
import { formatDateShort } from "../format.ts";
import { t } from "../i18n.ts";
import type { BackupList, StoredBackup } from "../types.ts";
import { lastBackups } from "../updateRun.ts";
import { ActionButton, Banner, MoreList } from "./DialogParts.tsx";
import { formatBytes } from "./UpdateItemCard.tsx";

const FIELD = { backgroundColor: "var(--a-bg)", border: "1px solid var(--a-border-strong)", color: "var(--a-ink)" };

function sizeOf(backups: readonly StoredBackup[]): string {
  const bytes = backups.reduce((sum, b) => sum + b.size_bytes, 0);
  return bytes > 0 ? formatBytes(bytes) : "0 MB";
}

interface BackupSettingsProps {
  list: BackupList | null;
  keep: boolean;
  count: number;
  mb: number;
  busy: boolean;
  /** 한도를 바꿔 저장하면 지워질 백업. 저장하기 전에 확인받는다. */
  overLimit: StoredBackup[];
  onKeep: (keep: boolean) => void;
  onCount: (count: number) => void;
  onMb: (mb: number) => void;
  onRemove: (backupIds: string[]) => Promise<void>;
  onRemoveAndSave: () => Promise<void>;
  onKeepLimits: () => void;
}

export function BackupSettings({ list, keep, count, mb, busy, overLimit, onKeep, onCount, onMb, onRemove, onRemoveAndSave, onKeepLimits }: BackupSettingsProps) {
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
  const askKey = toRemove.map((b) => b.backup_id).join();
  // 저장 버튼을 눌러 물을 때는 이 칸이 가려져 있을 수 있다.
  useEffect(() => {
    if (askKey) askRef.current?.focus();
  }, [askKey]);

  const finish = async (work: () => Promise<void> | void) => {
    await work();
    titleRef.current?.focus({ preventScroll: true });
  };
  const last = lastBackups(backups, toRemove.map((b) => b.backup_id));
  const selected = backups.filter((b) => chosen.includes(b.backup_id));
  const numbers = [
    { id: "backup-count-input", label: t("settings.backup_count"), unit: t("settings.backup_count_unit"), value: count, min: 1, max: 20, change: onCount },
    { id: "backup-mb-input", label: t("settings.backup_size"), unit: t("settings.backup_size_unit"), value: mb, min: 64, max: 51200, change: onMb },
  ];

  return (
    <section data-testid="backup-settings" className="flex flex-col gap-2 pt-3" style={{ borderTop: "1px solid var(--a-border)" }}>
      <h2 ref={titleRef} tabIndex={-1} className="m-0 font-semibold" style={{ fontSize: 13 }}>
        {t("backups.title", { size: list ? sizeOf(backups) : t("common.checking") })}
      </h2>
      <label className="flex cursor-pointer items-center justify-between gap-4">
        <span className="font-medium">{t("backups.keep")}</span>
        <input id="keep-backups-input" type="checkbox" checked={keep} onChange={(e) => onKeep(e.target.checked)} />
      </label>
      {keep ? (
        numbers.map((n) => (
          <div key={n.id} className="flex items-center justify-between gap-4">
            <label htmlFor={n.id} className="font-medium">
              {n.label}
            </label>
            <div className="ak-number">
              <input
                id={n.id}
                type="number"
                min={n.min}
                max={n.max}
                value={n.value}
                onChange={(e) => n.change(Math.max(n.min, Math.min(n.max, Number(e.target.value) || n.min)))}
                className="tabular-nums h-8 w-full rounded-md px-2 text-right"
                style={FIELD}
              />
              <span style={{ color: "var(--a-ink-muted)" }}>{n.unit}</span>
            </div>
          </div>
        ))
      ) : (
        <p data-testid="backups-off" className="m-0" style={{ color: "var(--a-ink-muted)" }}>
          {t("backups.no_rollback")}
        </p>
      )}
      {keep && list?.over_limit && (
        <p data-testid="backups-over-limit" className="m-0" style={{ color: "var(--a-check)" }}>
          {t("backups.over_limit")}
        </p>
      )}

      {toRemove.length > 0 && (
        <div ref={askRef} tabIndex={-1} role="group" aria-labelledby="backup-ask-title">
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
            <div>{toRemove.map((b) => (toRemove.length > 1 ? `${nameOf(b)} (${sizeOf([b])})` : nameOf(b))).join(", ")}</div>
            {last.length > 0 && <div data-testid="backup-last">{t("backups.last", { names: last.join(", ") })}</div>}
          </Banner>
        </div>
      )}

      {backups.length > 0 && (
        <MoreList data-testid="backup-list">
          {backups.map((b) => (
            <li key={b.backup_id} className="mb-1.5 flex items-center gap-2.5 rounded-md px-2.5 py-1.5" style={{ backgroundColor: "var(--a-bg)" }}>
              <input
                type="checkbox"
                aria-label={t("backups.select", { name: nameOf(b) })}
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
                aria-label={t("backups.delete_one", { name: nameOf(b) })}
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
