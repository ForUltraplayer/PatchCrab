/**
 * @file DiscoverView.tsx
 * @brief 찾기 화면: GitHub 프로그램 목록을 종류, 분류, 운영체제로 거르고 설치 전 확인 창을 엶
 */
import { useEffect, useRef, useState, type ReactNode } from "react";
import { Link, RefreshCw, Star } from "lucide-react";
import { openCatalog, openExternalUrl } from "../api.ts";
import { DEFAULT_FILTER, SYSTEMS, activeFeed, blurb, findItems, shownFeeds, systemLabels, type DiscoverFilter, type System } from "../discover.ts";
import { formatDateShort, formatDateTime, safeHttpsUrl } from "../format.ts";
import { currentLanguage, errorText, messageText, removedReasonText, t } from "../i18n.ts";
import type { CatalogCategory, CatalogItem, CatalogView, InventorySnapshot } from "../types.ts";
import { ActionButton, Banner } from "./DialogParts.tsx";

function DiscoverCard({ item, onInstall, onShowApp }: { item: CatalogItem; onInstall: (item: CatalogItem) => void; onShowApp: (appId: string) => void }) {
  const language = currentLanguage();
  const translated = safeHttpsUrl(item.localized_readmes[language]);
  // 저장소 첫 화면의 README와 같은 파일이면 단추 하나로 충분하다.
  const localized = translated && !/\/blob\/[^/]+\/readme\.md$/i.test(translated) ? translated : null;
  const change = item.stars_delta_7d ?? 0;
  const link = (label: string, url: string, testId: string) => (
    <ActionButton small data-testid={testId} aria-label={`${label}: ${item.repo}`} onClick={() => void openExternalUrl(url)}>
      {label}
    </ActionButton>
  );
  return (
    <li className="ak-discover-card" data-testid="discover-card" data-repo={item.repo}>
      <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
        <h2 className="m-0 min-w-0 font-semibold [overflow-wrap:anywhere]" style={{ fontSize: 14 }}>
          {item.repo}
        </h2>
        {item.is_new_repo && (
          <span data-testid="new-repo" className="ak-tag" style={{ color: "var(--a-recent)", borderColor: "var(--a-banner-border)" }}>
            {t("discover.new_repo", { date: formatDateShort(item.created_at) })}
          </span>
        )}
      </div>
      <p className="m-0 break-words" style={{ color: "var(--a-ink-muted)" }}>
        {blurb(item, language)}
      </p>
      <p className="m-0 flex flex-wrap items-center gap-x-3 gap-y-0.5 tabular-nums" style={{ fontSize: 12, color: "var(--a-ink-subtle)" }}>
        <span className="inline-flex items-center gap-1 whitespace-nowrap">
          <Star aria-hidden="true" size={12} />
          {item.stars.toLocaleString(language)}
          {change !== 0 && ` (${t("discover.week", { change: `${change > 0 ? "+" : ""}${change.toLocaleString(language)}` })})`}
        </span>
        <span>{t(`category.${item.category}`)}</span>
        {item.latest_tag && (
          <span className="[overflow-wrap:anywhere]">
            {item.latest_tag} {formatDateShort(item.latest_published_at)}
          </span>
        )}
        {item.license && <span>{item.license}</span>}
      </p>
      <div className="flex flex-wrap gap-1">
        {[...systemLabels(item.platforms), ...item.forms.map((form) => t(`package_form.${form}`))].map((label) => (
          <span key={label} className="ak-tag">
            {label}
          </span>
        ))}
        {!item.fits_this_pc && (
          <span className="ak-tag" style={{ color: "var(--a-recent)" }}>
            {t("version_pick.no_file")}
          </span>
        )}
      </div>
      <div className="ak-discover-actions">
        {item.installed ? (
          <>
            <ActionButton small data-testid="discover-show" onClick={() => onShowApp(item.installed!.app_id)}>
              {t("install.show_in_list")}
            </ActionButton>
            <span data-testid="discover-installed" className="font-medium" style={{ fontSize: 12, color: "var(--a-accent)" }}>
              {t("install.installed")} {item.installed.version}
            </span>
          </>
        ) : (
          <ActionButton
            small
            data-testid="discover-review"
            aria-label={`${t("discover.review")}: ${item.repo}`}
            style={item.fits_this_pc ? { borderColor: "var(--a-accent)", color: "var(--a-accent)" } : undefined}
            onClick={() => onInstall(item)}
          >
            {t("discover.review")}
          </ActionButton>
        )}
        {localized && link(t("discover.readme_localized", { language: t(`language.${language}`) }), localized, "discover-localized")}
        {link(t(localized ? "discover.readme_original" : "discover.readme"), `https://github.com/${item.repo}#readme`, "discover-readme")}
      </div>
    </li>
  );
}

export function DiscoverView({
  snapshot,
  query,
  filter,
  onFilter,
  onClearQuery,
  onInstallLink,
  onInstall,
  onShowApp,
}: {
  /** 설치된 프로그램이 달라지면 설치 표시를 다시 맞춘다. */
  snapshot: InventorySnapshot | null;
  query: string;
  filter: DiscoverFilter;
  onFilter: (next: DiscoverFilter) => void;
  onClearQuery: () => void;
  /** 목록에 없는 저장소의 주소를 직접 넣어 설치 */
  onInstallLink: () => void;
  onInstall: (item: CatalogItem) => void;
  onShowApp: (appId: string) => void;
}) {
  const [view, setView] = useState<CatalogView | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const requestRef = useRef(0);
  const listRef = useRef<HTMLDivElement>(null);

  const load = async (refresh: boolean) => {
    const request = ++requestRef.current;
    setLoading(true);
    setError(null);
    try {
      const next = await openCatalog(refresh);
      if (request === requestRef.current) setView(next);
    } catch (err) {
      if (request === requestRef.current) setError(errorText(err));
    } finally {
      if (request === requestRef.current) setLoading(false);
    }
  };

  // 받아 둔 목록이 하루를 넘지 않았으면 인터넷을 쓰지 않는다.
  useEffect(() => {
    void load(false);
  }, [snapshot]);

  // 거르는 조건이 바뀌면 처음부터 보여 준다.
  useEffect(() => {
    listRef.current?.scrollTo({ top: 0 });
  }, [filter, query]);

  const refreshButton = (
    <ActionButton small data-testid="discover-refresh" disabled={loading} onClick={() => void load(true)}>
      <RefreshCw aria-hidden="true" size={12} className={loading ? "animate-spin" : undefined} />
      <span>{loading ? t("common.checking") : t("discover.refresh")}</span>
    </ActionButton>
  );

  // 목록을 받지 못해도 주소로 설치할 수 있게 항상 보여 준다.
  const installButton = (
    <ActionButton small data-testid="open-install" onClick={onInstallLink}>
      <Link aria-hidden="true" size={12} />
      <span>{t("discover.install_link")}</span>
    </ActionButton>
  );
  const toolbar = (children: ReactNode) => (
    <div className="ak-list-filters shrink-0" style={{ backgroundColor: "var(--a-surface)", borderBottom: "1px solid var(--a-border)" }}>
      {children}
    </div>
  );

  if (!view) {
    return (
      <main className="flex min-h-0 flex-1 flex-col" data-testid="discover-view">
        {toolbar(<span className="ak-discover-time">{installButton}</span>)}
        <div className="flex flex-1 flex-col items-center justify-center gap-3 p-6 text-center">
          {error ? (
            <>
              <p role="alert" className="m-0 break-words" style={{ color: "var(--a-check)" }}>
                {error}
              </p>
              {refreshButton}
            </>
          ) : (
            <>
              <progress aria-label={t("discover.loading")} className="ak-progress h-2 w-56" />
              <p role="status" className="m-0" style={{ color: "var(--a-ink-muted)" }}>
                {t("discover.loading")}
              </p>
            </>
          )}
        </div>
      </main>
    );
  }

  const feed = activeFeed(view, filter);
  const items = findItems(view, filter, query, currentLanguage());
  const categories = [...new Set(view.entries.map((entry) => entry.category))].sort((a, b) => t(`category.${a}`).localeCompare(t(`category.${b}`), currentLanguage()));
  const problem = error ?? messageText(view.refresh_error_i18n, view.refresh_error);
  return (
    <main className="flex min-h-0 flex-1 flex-col" data-testid="discover-view">
      {toolbar(
        <>
          <div role="group" aria-label={t("discover.feeds")} className="flex flex-wrap items-center gap-1">
            {shownFeeds(view).map((key) => (
              <button
                key={key}
                type="button"
                data-feed={key}
                aria-pressed={feed === key}
                onClick={() => onFilter({ ...filter, feed: key })}
                className="ak-transition inline-flex h-7 shrink-0 cursor-pointer items-center rounded-md px-2.5 font-medium whitespace-nowrap"
                style={{ fontSize: 13, border: 0, backgroundColor: feed === key ? "var(--a-surface-subtle)" : "transparent", color: feed === key ? "var(--a-ink)" : "var(--a-ink-muted)" }}
              >
                {t(`discover.feed.${key}`)}
              </button>
            ))}
          </div>
          <label className="ak-sort">
            <span style={{ color: "var(--a-ink-subtle)" }}>{t("discover.category")}</span>
            <select data-testid="discover-category" className="ak-select" value={filter.category} onChange={(e) => onFilter({ ...filter, category: e.target.value as CatalogCategory | "" })}>
              <option value="">{t("tab.all")}</option>
              {categories.map((category) => (
                <option key={category} value={category}>
                  {t(`category.${category}`)}
                </option>
              ))}
            </select>
          </label>
          <label className="ak-sort">
            <span style={{ color: "var(--a-ink-subtle)" }}>{t("discover.system")}</span>
            <select data-testid="discover-system" className="ak-select" value={filter.system} onChange={(e) => onFilter({ ...filter, system: e.target.value as System })}>
              {SYSTEMS.map((system) => (
                <option key={system} value={system}>
                  {system === "this_pc" ? t("discover.this_pc") : system === "all" ? t("tab.all") : system === "windows" ? "Windows" : "Linux"}
                </option>
              ))}
            </select>
          </label>
          <span role="status" data-testid="discover-count" className="tabular-nums" style={{ fontSize: 13, color: "var(--a-ink-muted)" }}>
            {t("sort.count", { count: items.length })}
          </span>
          <span className="ak-discover-time">
            <span data-testid="discover-time" className="tabular-nums" style={{ fontSize: 12, color: "var(--a-ink-subtle)" }}>
              {t("discover.updated", { time: formatDateTime(view.generated_at) })}
            </span>
            {refreshButton}
            {installButton}
          </span>
        </>,
      )}
      <div ref={listRef} className="app-scroll min-h-0 flex-1 overflow-y-auto px-4 py-3" style={{ fontSize: 13 }}>
        <div className="flex flex-col gap-2">
          {view.removed_installed.map((removed) => (
            <Banner
              key={removed.app_id}
              data-testid="discover-removed"
              actions={
                <ActionButton small onClick={() => onShowApp(removed.app_id)}>
                  {t("install.show_in_list")}
                </ActionButton>
              }
            >
              {t("discover.removed", { name: removed.app_name, repo: removed.repo, reason: removedReasonText(removed.reason) })}
            </Banner>
          ))}
          {view.is_expired && <Banner data-testid="discover-expired">{t("discover.expired")}</Banner>}
          {problem && (
            <Banner role="alert" tone="error" data-testid="discover-problem">
              {problem}
            </Banner>
          )}
          <p className="m-0" style={{ fontSize: 12, color: "var(--a-ink-muted)" }}>
            {t("discover.hint")}
          </p>
        </div>
        {items.length === 0 ? (
          <div className="flex h-48 flex-col items-center justify-center gap-2 text-center" style={{ color: "var(--a-ink-muted)" }}>
            <span>{t("discover.empty")}</span>
            <button
              type="button"
              data-testid="discover-reset"
              className="ak-link"
              onClick={() => {
                onFilter({ ...DEFAULT_FILTER, feed: "all", system: "all" });
                onClearQuery();
              }}
            >
              {t("list.reset_filter")}
            </button>
          </div>
        ) : (
          <ul className="ak-discover-grid" data-testid="discover-list">
            {items.map((item) => (
              <DiscoverCard key={item.repo_id} item={item} onInstall={onInstall} onShowApp={onShowApp} />
            ))}
          </ul>
        )}
      </div>
    </main>
  );
}
