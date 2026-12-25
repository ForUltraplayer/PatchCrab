/**
 * @file App.tsx
 * @brief AppKeep 메인 화면(A안: 촘촘한 2단 목록 + 고정 상세, 좁은 창 단일 열 전환)
 */
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  AlertTriangle,
  ChevronDown,
  ChevronRight,
  RefreshCw,
  Search,
  Settings,
  WifiOff,
} from "lucide-react";
import {
  cancelBatchSuggest,
  getAppIcons,
  linkRepo,
  linkReposBatch,
  listenBatchSuggestProgress,
  loadInitialState,
  openExternalUrl,
  runBatchSuggest,
  runCheck,
  setIgnored,
  setSkippedVersion,
  suggestRepos,
  unlinkRepo,
  updateSettings,
} from "./api.ts";
import { AppIcon } from "./components/AppIcon.tsx";
import { BatchReviewDialog } from "./components/BatchReviewDialog.tsx";
import { DetailPane, StatusGlyph } from "./components/DetailPane.tsx";
import { LinkRepoDialog } from "./components/LinkRepoDialog.tsx";
import { SettingsDialog, type ThemePreference } from "./components/SettingsDialog.tsx";
import { VersionDiff } from "./components/VersionDiff.tsx";
import {
  GROUP_ORDER,
  STATUS_LABEL,
  formatAgeDays,
  formatTimeShort,
  managementLabel,
  repoChangeLabel,
  safeHttpsUrl,
} from "./format.ts";
import type {
  AppConfig,
  AppEntry,
  AppStatus,
  BatchLinkInput,
  BatchSuggestProgress,
  InventorySnapshot,
  ManagementChannel,
  ScanSummary,
} from "./types.ts";

type SourceFilter = "all" | ManagementChannel;

interface ContextMenuState {
  x: number;
  y: number;
  app: AppEntry;
}

const DEFAULT_CONFIG: AppConfig = {
  schema_version: "1.2",
  min_release_age_days: 3,
  include_prerelease: false,
  portable_dirs: [],
  links: {},
  unlinked: [],
  ignored: [],
  skipped_versions: {},
};

const SOURCE_TABS: Array<{ key: SourceFilter; label: string }> = [
  { key: "all", label: "전체" },
  { key: "github", label: "GitHub" },
  { key: "winget", label: "winget" },
  { key: "both", label: "함께 관리" },
  { key: "unmanaged", label: "미연결" },
];

function applyThemePreference(pref: ThemePreference) {
  const meta = document.querySelector('meta[name="color-scheme"]');
  if (!meta) return;
  if (pref === "system") {
    meta.setAttribute("content", "light dark");
    try {
      localStorage.removeItem("appkeep-color-scheme");
    } catch {
      // 저장소 비허용 환경에서는 현재 문서 상태만 유지함
    }
  } else {
    meta.setAttribute("content", pref);
    try {
      localStorage.setItem("appkeep-color-scheme", pref);
    } catch {
      // 저장소 비허용 환경에서는 현재 문서 상태만 유지함
    }
  }
}

export function App() {
  const params = useMemo(() => new URLSearchParams(window.location.search), []);
  const qaState = params.get("qaState");
  const initialSelectParam = params.get("select");
  const initialScrollParam = Number(params.get("scrollTop") ?? "0") || 0;
  const expandGroupParam = params.get("expandGroup") as AppStatus | null;
  const expandWeakParam = params.get("expandWeak") === "1";
  const openReviewParam = params.get("openReview") === "1";
  const qaBannerParam = params.get("qaBanner");

  const [config, setConfig] = useState<AppConfig>(DEFAULT_CONFIG);
  const [snapshot, setSnapshot] = useState<InventorySnapshot | null>(null);
  const [summary, setSummary] = useState<ScanSummary | null>(null);
  const [icons, setIcons] = useState<Record<string, string>>({});
  const [loading, setLoading] = useState(true);
  const [checking, setChecking] = useState(false);
  const [busy, setBusy] = useState(false);
  const [suggestLoading, setSuggestLoading] = useState(false);
  const [batchSuggesting, setBatchSuggesting] = useState(false);
  const [batchProgress, setBatchProgress] = useState<BatchSuggestProgress | null>(null);
  const [batchStatusNote, setBatchStatusNote] = useState<string | null>(null);
  const [reviewOpen, setReviewOpen] = useState(openReviewParam);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [offline, setOffline] = useState(
    typeof navigator !== "undefined" ? !navigator.onLine : false,
  );

  const [query, setQuery] = useState("");
  const [sourceFilter, setSourceFilter] = useState<SourceFilter>("all");
  const [selectedId, setSelectedId] = useState<string | null>(initialSelectParam);
  const [mobileDetailOpen, setMobileDetailOpen] = useState(Boolean(initialSelectParam));
  const [expandedGroups, setExpandedGroups] = useState<Record<AppStatus, boolean>>({
    outdated: true,
    recent: true,
    needs_check: true,
    up_to_date: false,
    untracked: expandGroupParam === "untracked",
    ignored: expandGroupParam === "ignored",
  });
  const [contextMenu, setContextMenu] = useState<ContextMenuState | null>(null);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [linkDialogApp, setLinkDialogApp] = useState<AppEntry | null>(null);
  const [theme, setTheme] = useState<ThemePreference>(() => {
    const t = params.get("theme");
    if (t === "light" || t === "dark") return t;
    try {
      const saved = localStorage.getItem("appkeep-color-scheme");
      return saved === "light" || saved === "dark" ? saved : "system";
    } catch {
      return "system";
    }
  });

  const searchRef = useRef<HTMLInputElement>(null);
  const listScrollRef = useRef<HTMLDivElement>(null);
  const keyboardNavRef = useRef(false);

  const flash = useCallback((msg: string) => {
    setNotice(msg);
    window.setTimeout(() => setNotice(null), 2600);
  }, []);

  useEffect(() => {
    const onOnline = () => setOffline(false);
    const onOffline = () => setOffline(true);
    window.addEventListener("online", onOnline);
    window.addEventListener("offline", onOffline);
    return () => {
      window.removeEventListener("online", onOnline);
      window.removeEventListener("offline", onOffline);
    };
  }, []);

  useEffect(() => {
    let active = true;
    const init = async () => {
      try {
        if (qaState === "loading") {
          setLoading(true);
          return;
        }
        const initial = await loadInitialState();
        if (!active) return;
        setConfig(initial.config);
        if (qaState === "empty") {
          setSnapshot(null);
          setSummary(null);
        } else {
          setSnapshot(initial.snapshot);
          setSummary(initial.summary);
          if (initial.snapshot?.apps.length) {
            const target = initialSelectParam
              ? initial.snapshot.apps.find((a) => a.id === initialSelectParam)
              : initial.snapshot.apps[0];
            if (target) {
              setSelectedId(target.id);
              if (
                target.status === "up_to_date" ||
                target.status === "untracked" ||
                target.status === "ignored"
              ) {
                setExpandedGroups((prev) => ({ ...prev, [target.status]: true }));
              }
            }
          }
        }
        if (qaState === "offline") setOffline(true);
      } catch (err) {
        if (active) setErrorMsg(err instanceof Error ? err.message : String(err));
      } finally {
        if (active && qaState !== "loading") setLoading(false);
      }
    };
    void init();
    return () => {
      active = false;
    };
  }, [qaState, initialSelectParam]);

  useEffect(() => {
    if (!loading && initialScrollParam > 0 && listScrollRef.current) {
      listScrollRef.current.scrollTop = initialScrollParam;
    }
  }, [loading, initialScrollParam]);

  useEffect(() => {
    let unlisten: (() => void) | undefined;
    void listenBatchSuggestProgress((p) => {
      setBatchProgress(p);
    }).then((fn) => {
      unlisten = fn;
    });
    return () => {
      unlisten?.();
    };
  }, []);

  const apps = snapshot?.apps ?? [];

  const strongReviewApps = useMemo(
    () =>
      apps.filter(
        (a) => !a.ignored && !a.github && a.candidates.some((c) => c.strong_match),
      ),
    [apps],
  );
  const suggestEligibleCount =
    summary?.suggest_eligible ?? apps.filter((a) => a.suggest_eligible).length;
  const suggestPendingCount =
    summary?.suggest_pending ??
    apps.filter((a) => a.suggest_eligible && !a.suggest_checked_at).length;
  const suggestDoneCount = Math.max(0, suggestEligibleCount - suggestPendingCount);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    return apps.filter((a) => {
      if (sourceFilter !== "all" && a.management !== sourceFilter) return false;
      if (!q) return true;
      return (
        a.name.toLowerCase().includes(q) ||
        (a.publisher?.toLowerCase().includes(q) ?? false) ||
        (a.github?.full_name.toLowerCase().includes(q) ?? false) ||
        (a.winget?.package_id.toLowerCase().includes(q) ?? false)
      );
    });
  }, [apps, query, sourceFilter]);

  const grouped = useMemo(
    () =>
      GROUP_ORDER.map((status) => ({
        status,
        items: filtered.filter((a) => a.status === status),
      })).filter((g) => g.items.length > 0),
    [filtered],
  );

  const visibleApps = useMemo(
    () => grouped.flatMap((g) => (expandedGroups[g.status] ? g.items : [])),
    [grouped, expandedGroups],
  );

  const selected = useMemo(
    () =>
      filtered.find((a) => a.id === selectedId) ??
      visibleApps[0] ??
      filtered[0] ??
      null,
    [filtered, visibleApps, selectedId],
  );

  // 현재 펼쳐진 묶음의 아이콘을 배치로 불러온다.
  const loadedIconIdsRef = useRef<Set<string>>(new Set());
  useEffect(() => {
    const missing = visibleApps
      .map((a) => a.id)
      .filter((id) => !loadedIconIdsRef.current.has(id))
      .slice(0, 120);
    if (missing.length === 0) return;
    missing.forEach((id) => loadedIconIdsRef.current.add(id));
    void getAppIcons(missing)
      .then((map) => {
        if (Object.keys(map).length > 0) {
          setIcons((prev) => ({ ...prev, ...map }));
        }
      })
      .catch(() => {
        // 아이콘 추출 실패 시 첫 글자 모노그램을 유지함
      });
  }, [visibleApps]);

  // 키보드 이동(또는 초기 ?select=) 시 선택된 행이 고정 머리글 아래에 가려지지 않도록 스크롤한다.
  useEffect(() => {
    if (!selected?.id || !listScrollRef.current) return;
    if (!keyboardNavRef.current && initialScrollParam > 0) return;
    keyboardNavRef.current = false;
    const escaped = CSS.escape(selected.id);
    const el = listScrollRef.current.querySelector<HTMLElement>(`[data-app-id="${escaped}"]`);
    el?.scrollIntoView({ block: "nearest" });
  }, [selected?.id, initialScrollParam]);

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      const target = e.target as HTMLElement | null;
      const inInput =
        target?.tagName === "INPUT" ||
        target?.tagName === "TEXTAREA" ||
        target?.tagName === "SELECT";
      if (e.key === "/" && !inInput) {
        e.preventDefault();
        searchRef.current?.focus();
        return;
      }
      if (e.key === "Escape") {
        setContextMenu(null);
        if (inInput && query) {
          setQuery("");
        } else if (window.innerWidth < 840 && mobileDetailOpen) {
          setMobileDetailOpen(false);
        }
        return;
      }
      if (!inInput && (e.key === "ArrowDown" || e.key === "ArrowUp")) {
        if (visibleApps.length === 0) return;
        e.preventDefault();
        const curIdx = selected ? visibleApps.findIndex((a) => a.id === selected.id) : -1;
        const nextIdx =
          e.key === "ArrowDown"
            ? Math.min(visibleApps.length - 1, curIdx + 1)
            : Math.max(0, curIdx - 1);
        keyboardNavRef.current = true;
        setSelectedId(visibleApps[nextIdx < 0 ? 0 : nextIdx].id);
        return;
      }
      if (!inInput && e.key === "Enter" && selected && target?.tagName !== "BUTTON" && target?.tagName !== "A") {
        if (window.innerWidth < 840) {
          setMobileDetailOpen(true);
        } else {
          const href = safeHttpsUrl(selected.release?.html_url ?? selected.github?.html_url);
          if (href) void openExternalUrl(href);
        }
      }
    };
    const closeMenu = () => setContextMenu(null);
    window.addEventListener("keydown", onKeyDown);
    window.addEventListener("click", closeMenu);
    return () => {
      window.removeEventListener("keydown", onKeyDown);
      window.removeEventListener("click", closeMenu);
    };
  }, [visibleApps, selected, query, mobileDetailOpen]);

  const handleRefresh = async () => {
    setChecking(true);
    setErrorMsg(null);
    try {
      const res = await runCheck(true, true);
      setSnapshot(res.snapshot);
      setSummary(res.summary);
      flash("최신 버전 확인을 마쳤습니다.");
    } catch (err) {
      setErrorMsg(err instanceof Error ? err.message : String(err));
    } finally {
      setChecking(false);
    }
  };

  const applyCheckResult = (res: { snapshot: InventorySnapshot; summary: ScanSummary }) => {
    setSnapshot(res.snapshot);
    setSummary(res.summary);
  };

  const handleSuggest = async (app: AppEntry) => {
    setSuggestLoading(true);
    setErrorMsg(null);
    try {
      const res = await suggestRepos(app.id);
      setSnapshot(res.snapshot);
      setSummary(res.summary);
      flash(
        res.candidates.length > 0
          ? `저장소 후보 ${res.candidates.length}건을 찾았습니다.`
          : "일치하는 후보가 없습니다.",
      );
    } catch (err) {
      setErrorMsg(err instanceof Error ? err.message : String(err));
    } finally {
      setSuggestLoading(false);
    }
  };

  const handleStartBatchSuggest = async (force: boolean) => {
    setBatchSuggesting(true);
    setBatchStatusNote(null);
    setBatchProgress(null);
    setErrorMsg(null);
    try {
      const res = await runBatchSuggest(force);
      setSnapshot(res.snapshot);
      setSummary(res.summary);
      if (res.report.cancelled) {
        setBatchStatusNote(
          `검색을 중단했습니다. 찾은 결과를 저장했으며 ${res.report.remaining}개가 남았습니다.`,
        );
      } else if (res.report.rate_limited) {
        setBatchStatusNote(
          `GitHub 검색 한도에 도달해 ${res.report.checked_now}개까지 저장했습니다. 나중에 이어서 찾을 수 있습니다.`,
        );
      } else {
        flash(
          res.report.strong_apps_found > 0
            ? `유력 저장소 후보 ${res.report.strong_apps_found}건을 찾았습니다.`
            : "새로 찾은 유력 저장소 후보가 없습니다.",
        );
      }
      if (res.report.strong_apps_found > 0) {
        setReviewOpen(true);
      }
    } catch (err) {
      setErrorMsg(err instanceof Error ? err.message : String(err));
    } finally {
      setBatchSuggesting(false);
      setBatchProgress(null);
    }
  };

  const handleCancelBatchSuggest = async () => {
    await cancelBatchSuggest();
  };

  const handleConfirmBatchLinks = async (links: BatchLinkInput[]) => {
    setBusy(true);
    setErrorMsg(null);
    try {
      const res = await linkReposBatch(links);
      applyCheckResult(res);
      setReviewOpen(false);
      flash(`${links.length}개 프로그램의 저장소를 연결했습니다.`);
    } catch (err) {
      setErrorMsg(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleLinkRepo = async (app: AppEntry, repo: string) => {
    setBusy(true);
    setErrorMsg(null);
    try {
      const res = await linkRepo(app.id, repo);
      applyCheckResult(res);
      setLinkDialogApp(null);
      flash(`${repo} 저장소와 연결했습니다.`);
    } catch (err) {
      setErrorMsg(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleUnlink = async (app: AppEntry) => {
    setBusy(true);
    setErrorMsg(null);
    try {
      const res = await unlinkRepo(app.id);
      applyCheckResult(res);
      flash("저장소 연결을 해제했습니다.");
    } catch (err) {
      setErrorMsg(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleToggleIgnore = async (app: AppEntry) => {
    setBusy(true);
    setErrorMsg(null);
    try {
      const res = await setIgnored(app.id, !app.ignored);
      applyCheckResult(res);
      flash(app.ignored ? "무시를 해제했습니다." : "이 프로그램을 무시했습니다.");
    } catch (err) {
      setErrorMsg(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleToggleSkip = async (app: AppEntry) => {
    setBusy(true);
    setErrorMsg(null);
    try {
      const next = app.skipped_version
        ? null
        : app.latest_version_display ?? app.latest_version_raw ?? null;
      const res = await setSkippedVersion(app.id, next);
      applyCheckResult(res);
      flash(next ? `${next} 버전을 건너뜁니다.` : "버전 건너뛰기를 해제했습니다.");
    } catch (err) {
      setErrorMsg(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleSaveSettings = async (
    minAgeDays: number,
    includePrerelease: boolean,
    portableDirs: string[],
  ) => {
    setBusy(true);
    setErrorMsg(null);
    try {
      const res = await updateSettings(minAgeDays, includePrerelease, portableDirs);
      setConfig(res.config);
      if (res.snapshot) setSnapshot(res.snapshot);
      if (res.summary) setSummary(res.summary);
      setSettingsOpen(false);
      flash("설정을 저장했습니다.");
    } catch (err) {
      setErrorMsg(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  const rateLimited =
    qaState === "ratelimit" || apps.some((a) => a.check_meta.stale_due_to_rate_limit);
  const wingetErrorText =
    qaState === "ratelimit"
      ? "winget 출력 형식이 예상과 다름: 구조화 항목 헤더를 찾지 못함"
      : snapshot?.winget_error ?? null;

  const outdatedCount = summary?.outdated ?? 0;
  const recentCount = summary?.recent ?? 0;
  const needsCheckCount = summary?.needs_check ?? 0;

  return (
    <div
      className="flex h-full flex-col"
      style={{ backgroundColor: "var(--a-bg)", color: "var(--a-ink)" }}
    >
      {/* 상단 바: 검색, 새로 확인, 설정만 유지 · 좁은 창/고배율에서 자연스럽게 줄바꿈 */}
      <header
        className="flex shrink-0 flex-wrap items-center justify-between gap-x-4 gap-y-2 px-4 py-2.5"
        style={{
          backgroundColor: "var(--a-surface)",
          borderBottom: "1px solid var(--a-border)",
        }}
      >
        <div className="flex min-w-0 flex-wrap items-baseline gap-x-3 gap-y-0.5">
          <h1
            className="m-0 shrink-0 font-semibold tracking-tight"
            style={{ fontSize: 16, letterSpacing: "-0.02em" }}
          >
            AppKeep
          </h1>
          {summary && (
            <p
              className="m-0 tabular-nums"
              style={{ fontSize: 13, color: "var(--a-ink-muted)" }}
            >
              업데이트{" "}
              <strong style={{ color: "var(--a-accent)", fontWeight: 600 }}>
                {outdatedCount}
              </strong>
              건 · 새로 나옴 {recentCount}건 · 확인 필요 {needsCheckCount}건 · 마지막 확인{" "}
              {formatTimeShort(snapshot?.checked_at ?? snapshot?.scanned_at)}
            </p>
          )}
        </div>

        <div className="flex shrink-0 items-center gap-2">
          <div className="relative flex items-center">
            <label htmlFor="appkeep-search" className="visually-hidden">
              프로그램 검색
            </label>
            <Search
              aria-hidden="true"
              size={14}
              className="pointer-events-none absolute left-2.5"
              style={{ color: "var(--a-ink-subtle)" }}
            />
            <input
              ref={searchRef}
              id="appkeep-search"
              type="search"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter" && (e.nativeEvent.isComposing || e.keyCode === 229)) {
                  e.preventDefault();
                }
              }}
              placeholder="검색 (/)"
              className="ak-transition h-8 w-44 rounded-md pl-8 pr-2.5 outline-none sm:w-52"
              style={{
                fontSize: 13,
                backgroundColor: "var(--a-surface-subtle)",
                border: "1px solid var(--a-border)",
                color: "var(--a-ink)",
              }}
            />
          </div>
          <button
            type="button"
            disabled={checking}
            onClick={() => void handleRefresh()}
            className="ak-transition inline-flex h-8 shrink-0 cursor-pointer items-center gap-1.5 rounded-md px-2.5 font-medium disabled:opacity-60"
            style={{
              fontSize: 13,
              backgroundColor: "var(--a-surface)",
              border: "1px solid var(--a-border)",
              color: "var(--a-ink)",
            }}
          >
            <RefreshCw
              aria-hidden="true"
              size={14}
              className={checking ? "animate-spin" : undefined}
            />
            <span>{checking ? "확인 중" : "새로 확인"}</span>
          </button>
          <button
            type="button"
            aria-label="설정 열기"
            onClick={() => setSettingsOpen(true)}
            className="ak-transition inline-flex h-8 w-8 shrink-0 cursor-pointer items-center justify-center rounded-md"
            style={{
              backgroundColor: "var(--a-surface)",
              border: "1px solid var(--a-border)",
              color: "var(--a-ink-muted)",
            }}
          >
            <Settings aria-hidden="true" size={15} />
          </button>
        </div>
      </header>

      {/* 상태 알림 배너 */}
      {(offline || rateLimited || wingetErrorText || errorMsg) && (
        <div className="shrink-0 space-y-px">
          {offline && (
            <div
              role="status"
              className="flex flex-wrap items-center justify-between gap-2 px-4 py-2"
              style={{
                backgroundColor: "var(--a-banner-bg)",
                borderBottom: "1px solid var(--a-banner-border)",
                fontSize: 13,
              }}
            >
              <span className="inline-flex items-center gap-2">
                <WifiOff aria-hidden="true" size={14} style={{ color: "var(--a-recent)" }} />
                <span>
                  오프라인 상태입니다. 마지막 확인 결과(
                  {formatTimeShort(snapshot?.checked_at ?? snapshot?.scanned_at)})를 표시합니다.
                </span>
              </span>
            </div>
          )}
          {rateLimited && (
            <div
              role="status"
              className="flex flex-wrap items-center gap-2 px-4 py-2"
              style={{
                backgroundColor: "var(--a-banner-bg)",
                borderBottom: "1px solid var(--a-banner-border)",
                fontSize: 13,
              }}
            >
              <AlertTriangle aria-hidden="true" size={14} style={{ color: "var(--a-recent)" }} />
              <span>
                GitHub 호출 한도에 도달했습니다. 마지막 확인 결과(
                {formatTimeShort(snapshot?.checked_at ?? snapshot?.scanned_at)})를 유지합니다.
              </span>
            </div>
          )}
          {wingetErrorText && (
            <div
              role="alert"
              className="flex flex-wrap items-center gap-2 px-4 py-2"
              style={{
                backgroundColor: "var(--a-error-bg)",
                borderBottom: "1px solid var(--a-error-border)",
                fontSize: 13,
              }}
            >
              <AlertTriangle aria-hidden="true" size={14} style={{ color: "var(--a-check)" }} />
              <span className="break-words">
                Windows 패키지 확인에 실패했습니다(최신으로 처리하지 않음): {wingetErrorText}
              </span>
            </div>
          )}
          {errorMsg && (
            <div
              role="alert"
              className="flex flex-wrap items-center justify-between gap-2 px-4 py-2"
              style={{
                backgroundColor: "var(--a-error-bg)",
                borderBottom: "1px solid var(--a-error-border)",
                fontSize: 13,
              }}
            >
              <span className="break-words">{errorMsg}</span>
              <button
                type="button"
                onClick={() => setErrorMsg(null)}
                className="cursor-pointer border-0 bg-transparent underline"
                style={{ fontSize: 13, color: "var(--a-check)" }}
              >
                닫기
              </button>
            </div>
          )}
        </div>
      )}

      {/* 불러오는 중 */}
      {loading ? (
        <main className="flex flex-1 flex-col items-center justify-center gap-3 p-6">
          <progress aria-label="프로그램 목록 불러오는 중" className="w-56" />
          <p className="m-0" style={{ fontSize: 14, color: "var(--a-ink-muted)" }}>
            설치된 프로그램 목록을 불러오는 중입니다...
          </p>
        </main>
      ) : !snapshot || snapshot.apps.length === 0 ? (
        <main className="flex flex-1 flex-col items-center justify-center gap-3 p-6 text-center">
          <h2 className="m-0 font-semibold" style={{ fontSize: 16 }}>
            아직 확인한 프로그램 목록이 없습니다
          </h2>
          <p className="m-0" style={{ fontSize: 14, color: "var(--a-ink-muted)" }}>
            새로 확인 버튼을 눌러 설치된 프로그램과 최신 버전을 조회하세요.
          </p>
          <button
            type="button"
            onClick={() => void handleRefresh()}
            className="mt-1 inline-flex h-9 cursor-pointer items-center gap-1.5 rounded-md px-4 font-medium"
            style={{
              fontSize: 14,
              backgroundColor: "var(--a-accent)",
              color: "var(--a-accent-text)",
              border: 0,
            }}
          >
            <RefreshCw aria-hidden="true" size={14} />
            <span>새로 확인</span>
          </button>
        </main>
      ) : (
        <main
          className="ak-workspace min-h-0 flex-1"
          data-detail-open={mobileDetailOpen ? "true" : "false"}
        >
          {/* 좌측: 출처 탭 + 고정 머리글 묶음 목록 */}
          <section
            aria-label="프로그램 목록"
            className="ak-list-pane flex min-h-0 flex-col"
            style={{ backgroundColor: "var(--a-surface)" }}
          >
            {/* 출처별 필터 탭 */}
            <div
              role="tablist"
              aria-label="출처 필터"
              className="flex shrink-0 items-center gap-1 overflow-x-auto px-3 py-1.5"
              style={{
                backgroundColor: "var(--a-surface)",
                borderBottom: "1px solid var(--a-border)",
              }}
            >
              {SOURCE_TABS.map((tab) => {
                const active = sourceFilter === tab.key;
                return (
                  <button
                    key={tab.key}
                    type="button"
                    role="tab"
                    aria-selected={active}
                    onClick={() => setSourceFilter(tab.key)}
                    className="ak-transition h-7 shrink-0 cursor-pointer rounded-md px-2.5 font-medium whitespace-nowrap"
                    style={{
                      fontSize: 13,
                      border: 0,
                      backgroundColor: active ? "var(--a-surface-subtle)" : "transparent",
                      color: active ? "var(--a-ink)" : "var(--a-ink-muted)",
                    }}
                  >
                    {tab.label}
                  </button>
                );
              })}
            </div>

            {/* 저장소 한꺼번에 찾기 안내 바 */}
            {(batchSuggesting ||
              qaBannerParam === "progress" ||
              suggestPendingCount > 0 ||
              strongReviewApps.length > 0 ||
              batchStatusNote) && (
              <div
                className="shrink-0 px-4 py-2.5"
                style={{
                  backgroundColor: "var(--a-surface-subtle)",
                  borderBottom: "1px solid var(--a-border)",
                  fontSize: 13,
                }}
              >
                {batchSuggesting || qaBannerParam === "progress" ? (
                  <div className="space-y-1.5">
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <span className="font-medium tabular-nums">
                        {batchProgress?.message ??
                          `저장소 검색 중 (${Math.max(1, suggestDoneCount)} / ${Math.max(1, suggestEligibleCount)})`}
                      </span>
                      <button
                        type="button"
                        onClick={() => void handleCancelBatchSuggest()}
                        className="h-7 shrink-0 cursor-pointer rounded-md px-2.5"
                        style={{
                          fontSize: 12,
                          backgroundColor: "var(--a-surface)",
                          border: "1px solid var(--a-border-strong)",
                          color: "var(--a-ink)",
                        }}
                      >
                        취소
                      </button>
                    </div>
                    <progress
                      value={
                        batchProgress
                          ? batchProgress.current
                          : Math.max(1, suggestDoneCount)
                      }
                      max={
                        batchProgress?.total ||
                        Math.max(1, suggestEligibleCount)
                      }
                      className="h-1.5 w-full"
                    />
                  </div>
                ) : suggestPendingCount > 0 ? (
                  <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-2">
                    <div className="min-w-0 flex-1">
                      <div className="font-semibold tabular-nums">
                        {suggestDoneCount > 0
                          ? `이어서 찾아볼 프로그램 ${suggestPendingCount}개`
                          : `저장소를 찾아볼 프로그램 ${suggestPendingCount}개`}
                      </div>
                      <p
                        className="m-0 mt-0.5 break-words"
                        style={{ fontSize: 12, color: "var(--a-ink-muted)" }}
                      >
                        누를 때만 검색하며, 프로그램 이름이 GitHub 검색에 전송됩니다. 자동으로 연결하지 않습니다.
                      </p>
                      {batchStatusNote && (
                        <p
                          className="m-0 mt-0.5"
                          style={{ fontSize: 12, color: "var(--a-recent)" }}
                        >
                          {batchStatusNote}
                        </p>
                      )}
                    </div>
                    <div className="flex shrink-0 items-center gap-1.5">
                      {strongReviewApps.length > 0 && (
                        <button
                          type="button"
                          onClick={() => setReviewOpen(true)}
                          className="h-8 shrink-0 cursor-pointer rounded-md px-2.5"
                          style={{
                            fontSize: 13,
                            backgroundColor: "var(--a-surface)",
                            border: "1px solid var(--a-border)",
                            color: "var(--a-ink)",
                          }}
                        >
                          후보 {strongReviewApps.length}개 검토
                        </button>
                      )}
                      <button
                        type="button"
                        disabled={busy || checking}
                        onClick={() => void handleStartBatchSuggest(false)}
                        className="h-8 shrink-0 cursor-pointer rounded-md px-3 font-medium disabled:opacity-50"
                        style={{
                          fontSize: 13,
                          backgroundColor: "var(--a-accent)",
                          color: "var(--a-accent-text)",
                          border: 0,
                        }}
                      >
                        {suggestDoneCount > 0 ? "이어서 찾기" : "한꺼번에 찾기"}
                      </button>
                    </div>
                  </div>
                ) : (
                  <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-2">
                    <div className="min-w-0 flex-1">
                      <div className="font-semibold tabular-nums">
                        검토할 유력 저장소 후보 {strongReviewApps.length}개
                      </div>
                      <p
                        className="m-0 mt-0.5"
                        style={{ fontSize: 12, color: "var(--a-ink-muted)" }}
                      >
                        체크한 프로그램만 연결합니다. 기본값은 모두 선택 해제입니다.
                      </p>
                    </div>
                    <div className="flex shrink-0 items-center gap-1.5">
                      <button
                        type="button"
                        disabled={busy || checking}
                        onClick={() => void handleStartBatchSuggest(true)}
                        className="h-8 shrink-0 cursor-pointer rounded-md px-2.5 disabled:opacity-50"
                        style={{
                          fontSize: 13,
                          backgroundColor: "var(--a-surface)",
                          border: "1px solid var(--a-border)",
                          color: "var(--a-ink-muted)",
                        }}
                      >
                        다시 찾기
                      </button>
                      <button
                        type="button"
                        onClick={() => setReviewOpen(true)}
                        className="h-8 shrink-0 cursor-pointer rounded-md px-3 font-medium"
                        style={{
                          fontSize: 13,
                          backgroundColor: "var(--a-accent)",
                          color: "var(--a-accent-text)",
                          border: 0,
                        }}
                      >
                        후보 검토
                      </button>
                    </div>
                  </div>
                )}
              </div>
            )}

            <div ref={listScrollRef} className="app-scroll min-h-0 flex-1 overflow-y-auto">
              {grouped.map((group) => {
                const isOpen = expandedGroups[group.status];
                return (
                  <div key={group.status}>
                    <button
                      type="button"
                      aria-expanded={isOpen}
                      onClick={() =>
                        setExpandedGroups((prev) => ({
                          ...prev,
                          [group.status]: !prev[group.status],
                        }))
                      }
                      className="ak-transition sticky top-0 z-10 flex h-9 w-full cursor-pointer items-center justify-between px-4 text-left"
                      style={{
                        backgroundColor: "var(--a-surface-subtle)",
                        borderTop: 0,
                        borderLeft: 0,
                        borderRight: 0,
                        borderBottom: "1px solid var(--a-border)",
                        color:
                          group.status === "outdated" ? "var(--a-ink)" : "var(--a-ink-muted)",
                        fontSize: 13,
                        fontWeight: 600,
                      }}
                    >
                      <span className="inline-flex items-center gap-1.5">
                        {isOpen ? (
                          <ChevronDown aria-hidden="true" size={14} />
                        ) : (
                          <ChevronRight aria-hidden="true" size={14} />
                        )}
                        <StatusGlyph status={group.status} />
                        <span>{STATUS_LABEL[group.status]}</span>
                        <span
                          className="tabular-nums font-normal"
                          style={{ color: "var(--a-ink-subtle)" }}
                        >
                          {group.items.length}
                        </span>
                      </span>
                      {!isOpen && (
                        <span
                          className="font-normal"
                          style={{ fontSize: 13, color: "var(--a-ink-subtle)" }}
                        >
                          펼치기
                        </span>
                      )}
                    </button>

                    {isOpen && (
                      <ul className="m-0 list-none p-0">
                        {group.items.map((item) => {
                          const active = selected?.id === item.id;
                          const changeLabel = repoChangeLabel(item);
                          return (
                            <li
                              key={item.id}
                              style={{ borderBottom: "1px solid var(--a-border)" }}
                            >
                              <button
                                type="button"
                                data-app-id={item.id}
                                data-active={active ? "true" : "false"}
                                onClick={() => {
                                  setSelectedId(item.id);
                                  if (window.innerWidth < 840) setMobileDetailOpen(true);
                                }}
                                onContextMenu={(e) => {
                                  e.preventDefault();
                                  setSelectedId(item.id);
                                  setContextMenu({ x: e.clientX, y: e.clientY, app: item });
                                }}
                                aria-current={active ? "true" : undefined}
                                className="ak-row ak-transition relative flex min-h-11 w-full cursor-pointer items-center gap-2.5 px-4 py-1.5 text-left"
                                style={{
                                  border: 0,
                                  color: "var(--a-ink)",
                                  backgroundColor: active ? undefined : "transparent",
                                }}
                              >
                                {active && (
                                  <span
                                    aria-hidden="true"
                                    className="absolute inset-y-0 left-0 w-[3px]"
                                    style={{
                                      backgroundColor:
                                        item.status === "outdated"
                                          ? "var(--a-accent)"
                                          : "var(--a-border-strong)",
                                    }}
                                  />
                                )}
                                <AppIcon name={item.name} dataUri={icons[item.id]} size={22} />
                                <span className="flex min-w-0 flex-1 items-center gap-2">
                                  <span
                                    className="min-w-0 truncate font-medium"
                                    style={{ fontSize: 14 }}
                                  >
                                    {item.name}
                                  </span>
                                  {item.disambiguator && (
                                    <span
                                      className="shrink-0 whitespace-nowrap"
                                      style={{ fontSize: 12, color: "var(--a-ink-subtle)" }}
                                    >
                                      {item.disambiguator}
                                    </span>
                                  )}
                                  {changeLabel && (
                                    <span
                                      className="inline-flex shrink-0 items-center gap-1 whitespace-nowrap font-medium"
                                      style={{ fontSize: 13, color: "var(--a-recent)" }}
                                    >
                                      <AlertTriangle aria-hidden="true" size={12} />
                                      <span>{changeLabel}</span>
                                    </span>
                                  )}
                                </span>
                                <span
                                  className="ak-col-source shrink-0 truncate text-right"
                                  style={{ fontSize: 13, color: "var(--a-ink-subtle)" }}
                                >
                                  {managementLabel(item.management)}
                                </span>
                                <VersionDiff
                                  installedRaw={item.installed_version_raw}
                                  installedDisplay={item.installed_version_display}
                                  latestRaw={item.latest_version_raw}
                                  latestDisplay={item.latest_version_display}
                                  status={item.status}
                                />
                                <span
                                  className="ak-col-age tabular-nums w-12 shrink-0 text-right whitespace-nowrap"
                                  style={{ fontSize: 13, color: "var(--a-ink-subtle)" }}
                                >
                                  {formatAgeDays(item.release?.age_days)}
                                </span>
                              </button>
                            </li>
                          );
                        })}
                      </ul>
                    )}
                  </div>
                );
              })}

              {grouped.length === 0 && (
                <div
                  className="flex h-48 flex-col items-center justify-center gap-2 p-4"
                  style={{ color: "var(--a-ink-muted)", fontSize: 14 }}
                >
                  <span>조건에 맞는 프로그램이 없습니다.</span>
                  <button
                    type="button"
                    onClick={() => {
                      setQuery("");
                      setSourceFilter("all");
                    }}
                    className="cursor-pointer border-0 bg-transparent underline underline-offset-2"
                    style={{ fontSize: 13, color: "var(--a-accent)" }}
                  >
                    필터 초기화
                  </button>
                </div>
              )}
            </div>

            <footer
              className="flex h-8 shrink-0 items-center justify-between gap-2 px-4"
              style={{
                backgroundColor: "var(--a-surface-subtle)",
                borderTop: "1px solid var(--a-border)",
                fontSize: 13,
                color: "var(--a-ink-subtle)",
              }}
            >
              <span className="truncate">↑↓ 이동 · / 검색 · Enter 열기 · 우클릭 메뉴</span>
              {notice && (
                <span className="shrink-0" style={{ color: "var(--a-ink)" }}>
                  {notice}
                </span>
              )}
            </footer>
          </section>

          {/* 우측: 선택 상세 패널 */}
          {selected ? (
            <DetailPane
              app={selected}
              iconUri={icons[selected.id]}
              minReleaseAgeDays={snapshot.min_release_age_days ?? config.min_release_age_days}
              expandWeakCandidates={expandWeakParam}
              busy={busy}
              suggestLoading={suggestLoading}
              onBack={() => setMobileDetailOpen(false)}
              onOpenLinkDialog={() => setLinkDialogApp(selected)}
              onSuggest={() => void handleSuggest(selected)}
              onConfirmCandidate={(repo) => void handleLinkRepo(selected, repo)}
              onUnlink={() => void handleUnlink(selected)}
              onToggleIgnore={() => void handleToggleIgnore(selected)}
              onToggleSkip={() => void handleToggleSkip(selected)}
            />
          ) : (
            <aside
              className="ak-detail-pane flex items-center justify-center p-6"
              style={{ backgroundColor: "var(--a-bg)", color: "var(--a-ink-muted)", fontSize: 14 }}
            >
              왼쪽 목록에서 프로그램을 선택하세요.
            </aside>
          )}
        </main>
      )}

      {/* 우클릭 메뉴 */}
      {contextMenu && (
        <div
          role="menu"
          className="fixed z-50 min-w-44 rounded-md py-1"
          style={{
            left: Math.min(contextMenu.x, window.innerWidth - 190),
            top: Math.min(contextMenu.y, window.innerHeight - 180),
            backgroundColor: "var(--a-surface)",
            border: "1px solid var(--a-border-strong)",
            fontSize: 13,
          }}
        >
          {safeHttpsUrl(contextMenu.app.release?.html_url ?? contextMenu.app.github?.html_url) && (
            <button
              type="button"
              role="menuitem"
              onClick={() => {
                const u = safeHttpsUrl(
                  contextMenu.app.release?.html_url ?? contextMenu.app.github?.html_url,
                );
                if (u) void openExternalUrl(u);
              }}
              className="flex h-8 w-full cursor-pointer items-center border-0 bg-transparent px-3 text-left"
              style={{ color: "var(--a-ink)" }}
            >
              릴리스 페이지 열기
            </button>
          )}
          <button
            type="button"
            role="menuitem"
            onClick={() => setLinkDialogApp(contextMenu.app)}
            className="flex h-8 w-full cursor-pointer items-center border-0 bg-transparent px-3 text-left"
            style={{ color: "var(--a-ink)" }}
          >
            {contextMenu.app.github ? "저장소 변경" : "저장소 직접 연결"}
          </button>
          {(contextMenu.app.latest_version_raw || contextMenu.app.skipped_version) && (
            <button
              type="button"
              role="menuitem"
              onClick={() => void handleToggleSkip(contextMenu.app)}
              className="flex h-8 w-full cursor-pointer items-center border-0 bg-transparent px-3 text-left"
              style={{ color: "var(--a-ink)" }}
            >
              {contextMenu.app.skipped_version ? "건너뛰기 해제" : "이 버전 건너뛰기"}
            </button>
          )}
          <button
            type="button"
            role="menuitem"
            onClick={() => void handleToggleIgnore(contextMenu.app)}
            className="flex h-8 w-full cursor-pointer items-center border-0 bg-transparent px-3 text-left"
            style={{ color: "var(--a-ink)" }}
          >
            {contextMenu.app.ignored ? "무시 해제" : "프로그램 무시"}
          </button>
        </div>
      )}

      <BatchReviewDialog
        open={reviewOpen}
        apps={strongReviewApps}
        remainingCount={suggestPendingCount}
        busy={busy}
        onClose={() => setReviewOpen(false)}
        onConfirmLinks={handleConfirmBatchLinks}
      />

      <LinkRepoDialog
        open={linkDialogApp !== null}
        appName={linkDialogApp?.name ?? ""}
        initialRepo={linkDialogApp?.github?.full_name ?? ""}
        busy={busy}
        onClose={() => setLinkDialogApp(null)}
        onSubmit={async (repo) => {
          if (linkDialogApp) await handleLinkRepo(linkDialogApp, repo);
        }}
      />

      <SettingsDialog
        open={settingsOpen}
        config={config}
        theme={theme}
        busy={busy}
        onThemeChange={(next) => {
          setTheme(next);
          applyThemePreference(next);
        }}
        onClose={() => setSettingsOpen(false)}
        onSave={handleSaveSettings}
      />
    </div>
  );
}
