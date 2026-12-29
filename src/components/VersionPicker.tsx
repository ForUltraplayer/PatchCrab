/**
 * @file VersionPicker.tsx
 * @brief GitHub 릴리스에서 버전 고르기: 설치 창과 상세가 함께 쓰는 목록과, 설치된 프로그램을 고른 버전으로 바꾸는 영역
 */
import { useEffect, useState } from "react";
import { listReleases } from "../api.ts";
import { formatDateShort } from "../format.ts";
import { errorText, t } from "../i18n.ts";
import { canDowngrade } from "../selection.ts";
import type { AppEntry, ReleaseChoice, ReleaseListing, VersionRequest } from "../types.ts";
import { ActionButton, Banner } from "./DialogParts.tsx";

function optionText(choice: ReleaseChoice): string {
  return [
    choice.tag,
    formatDateShort(choice.published_at),
    choice.prerelease && t("version_pick.prerelease"),
    choice.relation && t(`relation.${choice.relation}`),
    !choice.usable && t("version_pick.no_file"),
  ]
    .filter(Boolean)
    .join(" · ");
}

/** 열 때 한 번, 시험판을 켜거나 더 볼 때마다 한 번 GitHub에 묻는다. */
export function VersionPicker({
  target,
  packageName,
  value,
  empty,
  disabled,
  onChange,
}: {
  /** `owner/repo`나 프로그램 ID */
  target: string;
  packageName: string | null;
  /** 고른 태그. 고르지 않았으면 빈 문자열이다. */
  value: string;
  /** 고르지 않았을 때의 이름 */
  empty: string;
  disabled: boolean;
  onChange: (tag: string, choice: ReleaseChoice | null) => void;
}) {
  const [prereleases, setPrereleases] = useState(false);
  const [page, setPage] = useState(1);
  const [listing, setListing] = useState<ReleaseListing | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let current = true;
    setError(null);
    listReleases(target, packageName, prereleases, page).then(
      (next) => current && setListing((shown) => (shown && page > 1 ? { ...next, releases: [...shown.releases, ...next.releases] } : next)),
      (err) => current && setError(errorText(err)),
    );
    return () => {
      current = false;
    };
  }, [target, packageName, prereleases, page]);

  const releases = listing?.releases ?? [];
  const loading = !error && listing?.page !== page;
  return (
    <div className="flex flex-col gap-1.5" data-testid="version-picker">
      <label className="flex flex-col gap-1">
        <span className="font-medium">{t("version_pick.label")}</span>
        <select
          data-testid="version-select"
          className="ak-select w-full"
          disabled={disabled}
          value={value}
          onChange={(e) => onChange(e.target.value, releases.find((r) => r.tag === e.target.value) ?? null)}
        >
          <option value="">{empty}</option>
          {/* 주소에 적힌 태그나 다른 쪽의 태그는 목록에 없을 수 있다. */}
          {value && !releases.some((r) => r.tag === value) && <option value={value}>{value}</option>}
          {releases.map((choice) => (
            <option key={choice.tag} value={choice.tag} disabled={!choice.usable || choice.relation === "installed"}>
              {optionText(choice)}
            </option>
          ))}
        </select>
      </label>
      <div className="flex flex-wrap items-center gap-x-4 gap-y-1" style={{ fontSize: 12 }}>
        <label className="inline-flex min-h-6 cursor-pointer items-center gap-1.5">
          <input
            type="checkbox"
            data-testid="version-prereleases"
            checked={prereleases}
            disabled={disabled}
            onChange={(e) => {
              setPage(1);
              setListing(null);
              setPrereleases(e.target.checked);
            }}
          />
          {t("version_pick.prereleases")}
        </label>
        {listing?.has_more && !loading && (
          <button type="button" data-testid="version-more" className="ak-link" disabled={disabled} onClick={() => setPage(page + 1)}>
            {t("version_pick.more")}
          </button>
        )}
        <span role="status" style={{ color: "var(--a-ink-muted)" }}>
          {loading ? t("common.checking") : !error && releases.length === 0 ? t("version_pick.empty") : ""}
        </span>
      </div>
      {error && (
        <p role="alert" data-testid="version-error" className="m-0 break-words" style={{ color: "var(--a-check)" }}>
          {t("version_pick.error", { detail: error })}
        </p>
      )}
    </div>
  );
}

/** `fixed`는 이미 고정되어 있어 새 버전에도 그대로 이어지는 것이다. */
export function PinCheck({ checked, fixed = false, disabled, onChange }: { checked: boolean; fixed?: boolean; disabled: boolean; onChange: (pin: boolean) => void }) {
  return (
    <label className="inline-flex min-h-6 cursor-pointer items-start gap-1.5">
      <input type="checkbox" data-testid="pin-check" className="mt-0.5 shrink-0" checked={checked || fixed} disabled={disabled || fixed} onChange={(e) => onChange(e.target.checked)} />
      <span>{t("pin.keep")}</span>
    </label>
  );
}

/** 설치된 프로그램을 다른 릴리스로 바꾼다. 여기에서는 고르기만 하고, 확인과 실행은 업데이트 창에서 한다. */
export function VersionSwitch({ app, busy, onReview }: { app: AppEntry; busy: boolean; onReview: (request: VersionRequest) => void }) {
  const [choice, setChoice] = useState<ReleaseChoice | null>(null);
  const [pin, setPin] = useState(false);
  // 앞뒤를 비교할 수 없는 버전도 이전 버전과 같게 다룬다.
  const blocked = choice !== null && choice.relation !== "newer" && !canDowngrade(app);
  return (
    <section
      aria-label={t("action.choose_version")}
      data-testid="version-switch"
      className="mt-4 flex flex-col gap-2.5 rounded-md px-3.5 py-3"
      style={{ backgroundColor: "var(--a-surface)", border: "1px solid var(--a-border)", fontSize: 13 }}
    >
      <VersionPicker
        target={app.id}
        packageName={app.github?.package ?? null}
        value={choice?.tag ?? ""}
        empty={t("install.pick")}
        disabled={busy}
        onChange={(_, next) => {
          setChoice(next);
          setPin(next !== null && next.tag !== app.release?.tag_name);
        }}
      />
      {blocked ? (
        <Banner data-testid="version-blocked">
          <div>{t("core.downgrade_unsupported")}</div>
          <div>{t("version_pick.reinstall")}</div>
        </Banner>
      ) : (
        choice && <PinCheck checked={pin} fixed={Boolean(app.pin)} disabled={busy} onChange={setPin} />
      )}
      <ActionButton data-testid="version-review" className="self-start" disabled={busy || !choice || blocked} onClick={() => choice && onReview({ tag: choice.tag, pin })}>
        {t("version_pick.review")}
      </ActionButton>
    </section>
  );
}
