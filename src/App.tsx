/**
 * @file App.tsx
 * @brief AppKeep 메인 화면(A안: 촘촘한 2단 목록 + 고정 상세, 좁은 창 단일 열 전환)
 */
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  AlertTriangle,
  Archive,
  ChevronDown,
  ChevronRight,
  ExternalLink,
  FolderPlus,
  History,
  RefreshCw,
  Search,
  Settings,
  Shield,
  ShieldAlert,
  WifiOff,
} from "lucide-react";
import {
  cancelBatchSuggest,
  cancelUpdateRun,
  executeUpdatePlan,
  fetchWingetDescription,
  getAppIcons,
  getQaExtras,
  isTauriRuntime,
  linkRepo,
  linkReposBatch,
  listenBatchSuggestProgress,
  listenFileDrop,
  listenUpdateProgress,
  loadInitialState,
  loadUpdateHistory,
  openExternalUrl,
  prepareUpdatePlan,
  registerManualApp,
  rollbackApp,
  runBatchSuggest,
  runCheck,
  setAppNote,
  setIgnored,
  setOriginHidden,
  setProtected,
  setRiskOverride,
  setSkippedVersion,
  suggestRepos,
  unlinkRepo,
  unregisterManualApp,
  updateSettings,
} from "./api.ts";
import { AppIcon } from "./components/AppIcon.tsx";
import { BatchReviewDialog } from "./components/BatchReviewDialog.tsx";
import { DetailPane, RiskGlyph, StatusGlyph } from "./components/DetailPane.tsx";
import { HistoryDialog } from "./components/HistoryDialog.tsx";
import { LinkRepoDialog } from "./components/LinkRepoDialog.tsx";
import { RegisterAppDialog } from "./components/RegisterAppDialog.tsx";
import { SettingsDialog, type ThemePreference } from "./components/SettingsDialog.tsx";
import { UpdateModal, type UpdateModalStage } from "./components/UpdateModal.tsx";
import { VersionDiff } from "./components/VersionDiff.tsx";
import {
  GROUP_ORDER,
  RISK_TIER_LABEL,
  STATUS_LABEL,
  formatAgeDays,
  formatSignatureStatus,
  formatTimeShort,
  formatToolScanError,
  formatUnknownOriginExclusion,
  getAppRisk,
  managementLabel,
  repoChangeLabel,
  riskTierColors,
  safeHttpsUrl,
  signatureSortRank,
} from "./format.ts";
import type {
  AppConfig,
  AppEntry,
  AppStatus,
  BackupRecord,
  BatchLinkInput,
  BatchSuggestProgress,
  HistoryRecord,
  InventorySnapshot,
  ManagementChannel,
  ScanSummary,
  UnknownOriginExclusion,
  UpdateExecuteOptions,
  UpdatePlan,
  UpdateProgressEvent,
  UpdateRiskTier,
  UpdateRunSummary,
} from "./types.ts";

type SourceFilter = "all" | "github" | "winget" | "tools" | "unmanaged" | "unknown_origin";

function matchesSourceFilter(management: ManagementChannel, filter: SourceFilter): boolean {
  if (filter === "all") return true;
  if (filter === "github") return management === "github" || management === "both";
  if (filter === "winget") return management === "winget" || management === "both";
  if (filter === "tools") return management === "npm" || management === "uv";
  return management === "unmanaged";
}

/** 앱에서 업데이트를 실행할 수 있는 항목. npm · uv 도구는 명령만 안내한다. */
function canRunUpdate(app: AppEntry): boolean {
  return app.management !== "npm" && app.management !== "uv";
}

interface ContextMenuState {
  x: number;
  y: number;
  app: AppEntry;
}

const DEFAULT_CONFIG: AppConfig = {
  schema_version: "2.0",
  min_release_age_days: 3,
  include_prerelease: false,
  portable_dirs: [],
  links: {},
  unlinked: [],
  ignored: [],
  skipped_versions: {},
  protected: [],
  show_download_archives: false,
  backup_max_count: 3,
  backup_max_mb: 1024,
  risk_overrides: {},
  notes: {},
  origin_hidden: [],
  manual_apps: [],
};

const SOURCE_TABS: Array<{ key: SourceFilter; label: string }> = [
  { key: "all", label: "전체" },
  { key: "github", label: "GitHub" },
  { key: "winget", label: "winget" },
  { key: "tools", label: "npm · uv" },
  { key: "unmanaged", label: "미연결" },
  { key: "unknown_origin", label: "출처 모름" },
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
  const qaUpdateParam = params.get("qaUpdate") as UpdateModalStage | null;
  const qaHistoryParam = params.get("qaHistory") === "1";
  const qaSelectCount = Number(params.get("qaSelect") ?? "0") || 0;
  const qaShowArchivesParam = params.get("qaShowArchives") === "1";
  const initialTabParam = params.get("tab") as SourceFilter | null;
  const qaRegisterParam = params.get("qaRegister") === "1";
  const expandExcludedParam = params.get("expandExcluded") === "1";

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
  const [selectedUpdateIds, setSelectedUpdateIds] = useState<string[]>([]);
  const [updateModalOpen, setUpdateModalOpen] = useState(Boolean(qaUpdateParam));
  const [updateStage, setUpdateStage] = useState<UpdateModalStage>(qaUpdateParam ?? "confirm");
  const [updatePlan, setUpdatePlan] = useState<UpdatePlan | null>(null);
  const [confirmBaseIds, setConfirmBaseIds] = useState<string[]>([]);
  const [confirmExcludedIds, setConfirmExcludedIds] = useState<string[]>([]);
  const [confirmItemCache, setConfirmItemCache] = useState<Record<string, UpdatePlan["items"][number]>>({});
  const qaPlanRevRef = useRef(1);
  const [updateProgress, setUpdateProgress] = useState<UpdateProgressEvent | null>(null);
  const [updateRunResult, setUpdateRunResult] = useState<UpdateRunSummary | null>(null);
  const [historyOpen, setHistoryOpen] = useState(qaHistoryParam);
  const [historyEntries, setHistoryEntries] = useState<HistoryRecord[]>([]);
  const [backupsByApp, setBackupsByApp] = useState<Record<string, BackupRecord[]>>({});
  const [archivesExpanded, setArchivesExpanded] = useState(qaShowArchivesParam);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [offline, setOffline] = useState(
    typeof navigator !== "undefined" ? !navigator.onLine : false,
  );

  const [query, setQuery] = useState("");
  const [sourceFilter, setSourceFilter] = useState<SourceFilter>(
    initialTabParam &&
      ["all", "github", "winget", "tools", "unmanaged", "unknown_origin"].includes(initialTabParam)
      ? initialTabParam
      : "all",
  );
  const [selectedId, setSelectedId] = useState<string | null>(initialSelectParam);
  const [mobileDetailOpen, setMobileDetailOpen] = useState(Boolean(initialSelectParam));
  const [registerOpen, setRegisterOpen] = useState(qaRegisterParam);
  const [registerInitialPath, setRegisterInitialPath] = useState("");
  const [dragHover, setDragHover] = useState(false);
  const [focusNoteSignal, setFocusNoteSignal] = useState(0);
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
          const extras = getQaExtras();
          if (extras.qaPlan) {
            setUpdatePlan(extras.qaPlan);
            setConfirmBaseIds(extras.qaPlan.items.map((i) => i.app_id));
            setConfirmExcludedIds([]);
            setConfirmItemCache(
              Object.fromEntries(extras.qaPlan.items.map((i) => [i.app_id, i])),
            );
          }
          if (extras.qaProgress) setUpdateProgress(extras.qaProgress);
          if (extras.qaRun) setUpdateRunResult(extras.qaRun);
          if (extras.qaHistory) {
            setHistoryEntries(extras.qaHistory.entries);
            setBackupsByApp(extras.qaHistory.backups_by_app);
          }
          if (qaSelectCount > 0 && initial.snapshot?.apps.length) {
            const pick = initial.snapshot.apps
              .filter(
                (a) =>
                  a.status === "outdated" &&
                  !a.protected &&
                  canRunUpdate(a) &&
                  !a.github?.owner_changed,
              )
              .slice(0, qaSelectCount)
              .map((a) => a.id);
            setSelectedUpdateIds(pick);
          }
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
    let unlistenBatch: (() => void) | undefined;
    let unlistenUpdate: (() => void) | undefined;
    let unlistenDrop: (() => void) | undefined;
    void listenBatchSuggestProgress((p) => {
      setBatchProgress(p);
    }).then((fn) => {
      unlistenBatch = fn;
    });
    void listenUpdateProgress((p) => {
      setUpdateProgress(p);
    }).then((fn) => {
      unlistenUpdate = fn;
    });
    void listenFileDrop((ev) => {
      if (ev.type === "enter" || ev.type === "over") {
        setDragHover(true);
      } else if (ev.type === "leave") {
        setDragHover(false);
      } else if (ev.type === "drop") {
        setDragHover(false);
        const firstPath = ev.paths[0];
        if (firstPath) {
          setRegisterInitialPath(firstPath);
          setRegisterOpen(true);
        }
      }
    }).then((fn) => {
      unlistenDrop = fn;
    });
    void loadUpdateHistory(undefined, 50)
      .then((hist) => {
        setHistoryEntries(hist.entries);
        setBackupsByApp(hist.backups_by_app);
      })
      .catch(() => {
        // 이력 조회 실패는 초기 화면을 막지 않음
      });
    return () => {
      unlistenBatch?.();
      unlistenUpdate?.();
      unlistenDrop?.();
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

  const unknownOriginData = useMemo(() => {
    const shown: AppEntry[] = [];
    const excluded: Array<{ app: AppEntry; reason: UnknownOriginExclusion }> = [];
    const counts = { game: 0, driver: 0, system_component: 0, hidden_by_user: 0 };
    let unsigned = 0;
    let unchecked = 0;
    let signed = 0;

    for (const a of apps) {
      if (a.management !== "unmanaged" || a.ignored) continue;
      const reason = a.unknown_origin_exclusion ?? null;
      if (reason) {
        counts[reason] += 1;
        excluded.push({ app: a, reason });
        continue;
      }
      const st = a.signature?.status;
      if (st === "unsigned") unsigned += 1;
      else if (st === "valid") signed += 1;
      else unchecked += 1;
      shown.push(a);
    }

    shown.sort((a, b) => {
      const diff = signatureSortRank(a) - signatureSortRank(b);
      if (diff !== 0) return diff;
      const nameCmp = a.name.toLowerCase().localeCompare(b.name.toLowerCase());
      return nameCmp !== 0 ? nameCmp : a.id.localeCompare(b.id);
    });
    const reasonRank: Record<string, number> = {
      game: 0,
      driver: 1,
      system_component: 2,
      hidden_by_user: 3,
    };
    excluded.sort((a, b) => {
      const rankDiff =
        (reasonRank[a.reason ?? "hidden_by_user"] ?? 9) -
        (reasonRank[b.reason ?? "hidden_by_user"] ?? 9);
      return rankDiff !== 0
        ? rankDiff
        : a.app.name.toLowerCase().localeCompare(b.app.name.toLowerCase());
    });
    const hiddenItems = excluded.filter((e) => e.reason === "hidden_by_user");
    const ruleExcludedItems = excluded.filter((e) => e.reason !== "hidden_by_user");
    return {
      shown,
      counts,
      unsigned,
      unchecked,
      signed,
      hiddenItems,
      ruleExcludedItems,
    };
  }, [apps]);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    const base =
      sourceFilter === "unknown_origin"
        ? unknownOriginData.shown
        : apps.filter((a) => matchesSourceFilter(a.management, sourceFilter));
    return base.filter((a) => {
      if (!q) return true;
      return (
        a.name.toLowerCase().includes(q) ||
        (a.publisher?.toLowerCase().includes(q) ?? false) ||
        (a.github?.full_name.toLowerCase().includes(q) ?? false) ||
        (a.winget?.package_id.toLowerCase().includes(q) ?? false) ||
        a.package?.manager === q ||
        (a.package?.name.toLowerCase().includes(q) ?? false) ||
        (a.note?.toLowerCase().includes(q) ?? false)
      );
    });
  }, [apps, query, sourceFilter, unknownOriginData.shown]);

  const grouped = useMemo(
    () =>
      GROUP_ORDER.map((status) => ({
        status,
        items: filtered.filter((a) => a.status === status),
      })).filter((g) => g.items.length > 0),
    [filtered],
  );

  const visibleApps = useMemo(
    () =>
      sourceFilter === "unknown_origin"
        ? filtered
        : grouped.flatMap((g) => (expandedGroups[g.status] ? g.items : [])),
    [sourceFilter, filtered, grouped, expandedGroups],
  );

  const selected = useMemo(
    () =>
      apps.find((a) => a.id === selectedId) ??
      visibleApps[0] ??
      filtered[0] ??
      null,
    [apps, visibleApps, filtered, selectedId],
  );

  // 선택된 winget 항목에 패키지 설명이 없으면 캐시 우선 백그라운드 조회를 1회 수행한다.
  const queriedWingetDescRef = useRef<Set<string>>(new Set());
  useEffect(() => {
    if (!selected || !isTauriRuntime()) return;
    if (!selected.winget?.package_id) return;
    if (selected.descriptions?.some((d) => d.source === "winget_package_description")) return;
    if (queriedWingetDescRef.current.has(selected.id)) return;
    queriedWingetDescRef.current.add(selected.id);
    void fetchWingetDescription(selected.id)
      .then((res) => {
        if (!res) return;
        setSnapshot((prev) => {
          if (!prev) return prev;
          let changed = false;
          const nextApps = prev.apps.map((it) => {
            if (it.id !== res.app_id) return it;
            changed = true;
            const current = it.descriptions ?? [];
            const idx = current.findIndex((d) => d.source === res.description.source);
            const descriptions =
              idx >= 0
                ? current.map((d, i) => (i === idx ? res.description : d))
                : [...current, res.description];
            return { ...it, descriptions };
          });
          return changed ? { ...prev, apps: nextApps } : prev;
        });
      })
      .catch(() => {
        // 설명 조회 실패는 화면 사용을 막지 않음
      });
  }, [selected]);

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

  const handleSaveNote = async (app: AppEntry, nextNote: string | null) => {
    setErrorMsg(null);
    if (!isTauriRuntime()) {
      setSnapshot((prev) =>
        prev
          ? {
              ...prev,
              apps: prev.apps.map((it) =>
                it.id === app.id ? { ...it, note: nextNote } : it,
              ),
            }
          : prev,
      );
      flash(nextNote ? "메모를 저장했습니다." : "메모를 삭제했습니다.");
      return;
    }
    setBusy(true);
    try {
      const res = await setAppNote(app.id, nextNote);
      applyCheckResult(res);
      flash(nextNote ? "메모를 저장했습니다." : "메모를 삭제했습니다.");
    } catch (err) {
      setErrorMsg(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleToggleOriginHidden = async (app: AppEntry) => {
    const nextHidden = !app.origin_hidden;
    setErrorMsg(null);
    if (!isTauriRuntime()) {
      setSnapshot((prev) =>
        prev
          ? {
              ...prev,
              apps: prev.apps.map((it) =>
                it.id === app.id
                  ? {
                      ...it,
                      origin_hidden: nextHidden,
                      unknown_origin_exclusion: nextHidden
                        ? (it.unknown_origin_exclusion ?? "hidden_by_user")
                        : it.unknown_origin_exclusion === "hidden_by_user"
                          ? null
                          : it.unknown_origin_exclusion,
                    }
                  : it,
              ),
            }
          : prev,
      );
      flash(nextHidden ? "출처 모름 묶음에서 숨겼습니다." : "출처 모름 묶음에 다시 표시합니다.");
      return;
    }
    setBusy(true);
    try {
      const res = await setOriginHidden(app.id, nextHidden);
      applyCheckResult(res);
      flash(nextHidden ? "출처 모름 묶음에서 숨겼습니다." : "출처 모름 묶음에 다시 표시합니다.");
    } catch (err) {
      setErrorMsg(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleRegisterManual = async (
    path: string,
    name: string | null,
    repo: string | null,
  ) => {
    if (!isTauriRuntime()) {
      setRegisterOpen(false);
      flash("데스크톱 앱에서 실제 등록이 저장됩니다.");
      return;
    }
    setBusy(true);
    setErrorMsg(null);
    try {
      const res = await registerManualApp(path, name, repo);
      applyCheckResult(res);
      setRegisterOpen(false);
      setRegisterInitialPath("");
      setSelectedId(res.app.id);
      if (window.innerWidth < 840) setMobileDetailOpen(true);
      flash(
        res.outcome === "already_exists"
          ? "이미 목록에 있는 프로그램이어서 해당 항목을 열었습니다."
          : "무설치 프로그램을 등록했습니다.",
      );
    } catch (err) {
      setErrorMsg(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleUnregisterManual = async (app: AppEntry) => {
    setErrorMsg(null);
    if (!isTauriRuntime()) {
      flash("데스크톱 앱에서 등록을 해제할 수 있습니다.");
      return;
    }
    setBusy(true);
    try {
      const res = await unregisterManualApp(app.id);
      applyCheckResult(res);
      flash("등록을 해제했습니다(파일은 삭제되지 않음).");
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
    showDownloadArchives: boolean,
    backupMaxCount: number,
    backupMaxMb: number,
  ) => {
    setBusy(true);
    setErrorMsg(null);
    try {
      const res = await updateSettings(
        minAgeDays,
        includePrerelease,
        portableDirs,
        showDownloadArchives,
        backupMaxCount,
        backupMaxMb,
      );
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

  const refreshHistory = async () => {
    try {
      const hist = await loadUpdateHistory(undefined, 100);
      setHistoryEntries(hist.entries);
      setBackupsByApp(hist.backups_by_app);
    } catch {
      // 무시
    }
  };

  const toggleUpdateSelection = (appId: string) => {
    setSelectedUpdateIds((prev) =>
      prev.includes(appId) ? prev.filter((id) => id !== appId) : [...prev, appId],
    );
  };

  const handleSetRiskOverride = async (app: AppEntry, tier: UpdateRiskTier | null) => {
    setErrorMsg(null);
    if (!isTauriRuntime()) {
      setSnapshot((prev) => {
        if (!prev) return prev;
        return {
          ...prev,
          apps: prev.apps.map((item) => {
            if (item.id !== app.id) return item;
            const current = getAppRisk(item);
            const autoTier = current.auto_tier ?? current.tier;
            const autoReason = current.auto_reason ?? current.reason;
            if (tier === null) {
              return {
                ...item,
                update_risk: {
                  tier: autoTier,
                  reason: autoReason,
                  source: "auto",
                },
              };
            }
            return {
              ...item,
              update_risk: {
                tier,
                reason: `사용자 직접 지정 (자동 판정: ${RISK_TIER_LABEL[autoTier]})`,
                source: "user",
                auto_tier: autoTier,
                auto_reason: autoReason,
              },
            };
          }),
        };
      });
      flash(tier === null ? "자동 판정으로 되돌렸습니다." : "업데이트 구분을 변경했습니다.");
      return;
    }

    setBusy(true);
    try {
      const res = await setRiskOverride(app.id, tier);
      setSnapshot(res.snapshot);
      setSummary(res.summary);
      flash(tier === null ? "자동 판정으로 되돌렸습니다." : "업데이트 구분을 변경했습니다.");
    } catch (err) {
      setErrorMsg(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleOpenUpdateConfirm = async (assetOverrides: Record<string, string> = {}) => {
    if (selectedUpdateIds.length === 0) return;
    setBusy(true);
    setErrorMsg(null);
    try {
      const plan = await prepareUpdatePlan(selectedUpdateIds, assetOverrides);
      setUpdatePlan(plan);
      setConfirmBaseIds(plan.items.map((i) => i.app_id));
      setConfirmExcludedIds([]);
      setConfirmItemCache(Object.fromEntries(plan.items.map((i) => [i.app_id, i])));
      setUpdateStage("confirm");
      setUpdateRunResult(null);
      setUpdateProgress(null);
      setUpdateModalOpen(true);
    } catch (err) {
      setErrorMsg(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  const applyConfirmSelection = async (
    nextExcluded: string[],
    assetOverrides: Record<string, string> = {},
  ) => {
    const baseIds =
      confirmBaseIds.length > 0
        ? confirmBaseIds
        : updatePlan?.items.map((i) => i.app_id) ?? selectedUpdateIds;
    const activeIds = baseIds.filter((id) => !nextExcluded.includes(id));
    setConfirmExcludedIds(nextExcluded);

    if (activeIds.length === 0) {
      setUpdatePlan((prev) => (prev ? { ...prev, items: [] } : null));
      return;
    }

    setBusy(true);
    setErrorMsg(null);
    try {
      if (isTauriRuntime()) {
        const plan = await prepareUpdatePlan(activeIds, assetOverrides);
        setUpdatePlan(plan);
        setConfirmItemCache((prev) => {
          const next = { ...prev };
          plan.items.forEach((it) => {
            next[it.app_id] = it;
          });
          return next;
        });
      } else {
        // 비-Tauri QA 미리 보기에서도 실제 제외/재포함 및 새 plan_id 재설정 경로를 검증한다.
        const rev = qaPlanRevRef.current++;
        const sourceItems = Object.values(confirmItemCache);
        const filteredItems = activeIds
          .map((id) => confirmItemCache[id] ?? sourceItems.find((i) => i.app_id === id))
          .filter((it): it is UpdatePlan["items"][number] => Boolean(it));
        setUpdatePlan((prev) =>
          prev
            ? {
                ...prev,
                plan_id: `${prev.plan_id.replace(/-r\d+$/, "")}-r${rev}`,
                items: filteredItems,
              }
            : null,
        );
      }
    } catch (err) {
      setErrorMsg(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleRefreshUpdatePlan = async (assetOverrides: Record<string, string> = {}) => {
    await applyConfirmSelection(confirmExcludedIds, assetOverrides);
  };

  const handleExcludeConfirmItems = async (
    appIds: string[],
    assetOverrides: Record<string, string> = {},
  ) => {
    const next = Array.from(new Set([...confirmExcludedIds, ...appIds]));
    await applyConfirmSelection(next, assetOverrides);
  };

  const handleIncludeConfirmItem = async (
    appId: string,
    assetOverrides: Record<string, string> = {},
  ) => {
    const next = confirmExcludedIds.filter((id) => id !== appId);
    await applyConfirmSelection(next, assetOverrides);
  };

  const handleExecuteUpdate = async (options: UpdateExecuteOptions) => {
    if (!updatePlan) return;
    setUpdateStage("running");
    setUpdateProgress(null);
    setErrorMsg(null);
    try {
      const res = await executeUpdatePlan(updatePlan.plan_id, options);
      applyCheckResult(res);
      setUpdateRunResult(res.run);
      setUpdateStage("result");
      setSelectedUpdateIds([]);
      await refreshHistory();
    } catch (err) {
      setErrorMsg(err instanceof Error ? err.message : String(err));
      setUpdateStage("confirm");
    }
  };

  const handleToggleProtect = async (app: AppEntry) => {
    setBusy(true);
    setErrorMsg(null);
    try {
      const res = await setProtected(app.id, !app.protected);
      applyCheckResult(res);
      if (!app.protected) {
        setSelectedUpdateIds((prev) => prev.filter((id) => id !== app.id));
      }
      flash(
        app.protected
          ? "덮어쓰지 않음 보호를 해제했습니다."
          : "덮어쓰지 않음으로 보호했습니다.",
      );
      if (updateModalOpen && updateStage === "confirm") {
        await handleRefreshUpdatePlan();
      }
    } catch (err) {
      setErrorMsg(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleRollback = async (appId: string, backupId?: string) => {
    setBusy(true);
    setErrorMsg(null);
    try {
      const res = await rollbackApp(appId, backupId);
      applyCheckResult(res);
      await refreshHistory();
      if (res.history_warning) {
        setErrorMsg(res.history_warning);
      } else {
        flash("이전 버전으로 되돌렸습니다.");
      }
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
  const toolErrorText = (snapshot?.tool_scan_errors ?? []).map(formatToolScanError).join(" · ");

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
            onClick={() => {
              setRegisterInitialPath("");
              setRegisterOpen(true);
            }}
            className="ak-transition inline-flex h-8 shrink-0 cursor-pointer items-center gap-1.5 rounded-md px-2.5"
            style={{
              fontSize: 13,
              backgroundColor: "var(--a-surface)",
              border: "1px solid var(--a-border)",
              color: "var(--a-ink)",
            }}
          >
            <FolderPlus aria-hidden="true" size={14} />
            <span>직접 등록</span>
          </button>
          <button
            type="button"
            onClick={() => {
              void refreshHistory();
              setHistoryOpen(true);
            }}
            className="ak-transition inline-flex h-8 shrink-0 cursor-pointer items-center gap-1.5 rounded-md px-2.5"
            style={{
              fontSize: 13,
              backgroundColor: "var(--a-surface)",
              border: "1px solid var(--a-border)",
              color: "var(--a-ink-muted)",
            }}
          >
            <History aria-hidden="true" size={14} />
            <span>기록</span>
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
      {(offline || rateLimited || wingetErrorText || toolErrorText || errorMsg) && (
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
          {toolErrorText && (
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
              <span>{toolErrorText}</span>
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
                const badgeCount =
                  tab.key === "unknown_origin" ? unknownOriginData.shown.length : null;
                return (
                  <button
                    key={tab.key}
                    type="button"
                    role="tab"
                    aria-selected={active}
                    onClick={() => setSourceFilter(tab.key)}
                    className="ak-transition inline-flex h-7 shrink-0 cursor-pointer items-center gap-1 rounded-md px-2.5 font-medium whitespace-nowrap"
                    style={{
                      fontSize: 13,
                      border: 0,
                      backgroundColor: active ? "var(--a-surface-subtle)" : "transparent",
                      color: active ? "var(--a-ink)" : "var(--a-ink-muted)",
                    }}
                  >
                    <span>{tab.label}</span>
                    {badgeCount !== null && (
                      <span
                        className="tabular-nums font-normal"
                        style={{ fontSize: 12, color: "var(--a-ink-subtle)" }}
                      >
                        {badgeCount}
                      </span>
                    )}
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
                        연결할 프로그램을 골라 주세요.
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
              {sourceFilter === "unknown_origin" ? (
                <div>
                  <div
                    className="px-4 py-2.5"
                    style={{
                      backgroundColor: "var(--a-surface-subtle)",
                      borderBottom: "1px solid var(--a-border)",
                      fontSize: 13,
                    }}
                  >
                    <div className="tabular-nums font-semibold">
                      출처 모름 {unknownOriginData.shown.length}개
                    </div>
                    <p
                      className="m-0 mt-0.5 tabular-nums"
                      style={{ fontSize: 12, color: "var(--a-ink-muted)" }}
                    >
                      서명 없음 {unknownOriginData.unsigned} · 확인하지 못함{" "}
                      {unknownOriginData.unchecked} · 서명 있음 {unknownOriginData.signed} (유효 서명은 제외하지 않고 아래에 정렬)
                    </p>
                  </div>

                  {filtered.length > 0 ? (
                    <ul className="m-0 list-none p-0">
                      {filtered.map((item) => {
                        const active = selected?.id === item.id;
                        const sig = formatSignatureStatus(item.signature);
                        const hasCand = (item.origin_candidates?.length ?? 0) > 0;
                        return (
                          <li
                            key={item.id}
                            className="ak-row px-4 py-2.5"
                            data-active={active ? "true" : "false"}
                            style={{ borderBottom: "1px solid var(--a-border)" }}
                          >
                            <div className="flex flex-wrap items-start justify-between gap-2">
                              <button
                                type="button"
                                data-app-id={item.id}
                                onClick={() => {
                                  setSelectedId(item.id);
                                  if (window.innerWidth < 840) setMobileDetailOpen(true);
                                }}
                                className="flex min-w-0 flex-1 cursor-pointer items-start gap-2.5 border-0 bg-transparent p-0 text-left"
                                style={{ color: "var(--a-ink)" }}
                              >
                                <AppIcon name={item.name} dataUri={icons[item.id]} size={24} />
                                <div className="min-w-0 flex-1 space-y-0.5">
                                  <div className="flex flex-wrap items-center gap-1.5">
                                    <span className="truncate font-medium" style={{ fontSize: 14 }}>
                                      {item.name}
                                    </span>
                                    <span
                                      className="rounded px-1.5 py-0.5 font-medium whitespace-nowrap"
                                      style={{
                                        fontSize: 11,
                                        backgroundColor:
                                          sig.status === "unsigned"
                                            ? "var(--a-banner-bg)"
                                            : "var(--a-surface-subtle)",
                                        color:
                                          sig.status === "unsigned"
                                            ? "var(--a-recent)"
                                            : sig.status === "valid"
                                              ? "var(--a-ink)"
                                              : "var(--a-ink-muted)",
                                        border: "1px solid var(--a-border)",
                                      }}
                                    >
                                      {sig.label}
                                    </span>
                                    {hasCand && (
                                      <span
                                        className="rounded px-1.5 py-0.5 font-medium whitespace-nowrap"
                                        style={{
                                          fontSize: 11,
                                          backgroundColor: "var(--a-accent-soft)",
                                          color: "var(--a-accent)",
                                        }}
                                      >
                                        후보 있음
                                      </span>
                                    )}
                                  </div>
                                  <div
                                    className="truncate"
                                    style={{ fontSize: 12, color: "var(--a-ink-muted)" }}
                                  >
                                    {item.publisher || "게시자 확인 안 됨"}
                                    {item.note ? ` · 메모: ${item.note}` : ""}
                                  </div>
                                </div>
                              </button>
                              <div className="flex shrink-0 flex-wrap items-center gap-1.5">
                                <button
                                  type="button"
                                  disabled={busy}
                                  onClick={() => setLinkDialogApp(item)}
                                  className="ak-transition h-7 cursor-pointer rounded-md px-2 font-medium disabled:opacity-50"
                                  style={{
                                    fontSize: 12,
                                    backgroundColor: "var(--a-accent-soft)",
                                    border: 0,
                                    color: "var(--a-accent)",
                                  }}
                                >
                                  저장소 연결
                                </button>
                                <button
                                  type="button"
                                  disabled={busy}
                                  onClick={() => {
                                    setSelectedId(item.id);
                                    setFocusNoteSignal((n) => n + 1);
                                    if (window.innerWidth < 840) setMobileDetailOpen(true);
                                  }}
                                  className="ak-transition h-7 cursor-pointer rounded-md px-2 disabled:opacity-50"
                                  style={{
                                    fontSize: 12,
                                    backgroundColor: "var(--a-surface)",
                                    border: "1px solid var(--a-border)",
                                    color: "var(--a-ink)",
                                  }}
                                >
                                  메모
                                </button>
                                <button
                                  type="button"
                                  disabled={busy}
                                  onClick={() => void handleToggleOriginHidden(item)}
                                  className="ak-transition h-7 cursor-pointer rounded-md px-2 disabled:opacity-50"
                                  style={{
                                    fontSize: 12,
                                    backgroundColor: "transparent",
                                    border: "1px solid var(--a-border)",
                                    color: "var(--a-ink-muted)",
                                  }}
                                >
                                  출처를 찾지 않음
                                </button>
                              </div>
                            </div>
                          </li>
                        );
                      })}
                    </ul>
                  ) : (
                    <div
                      className="flex h-32 items-center justify-center p-4"
                      style={{ fontSize: 13, color: "var(--a-ink-muted)" }}
                    >
                      표시할 출처 모름 항목이 없습니다.
                    </div>
                  )}

                  {unknownOriginData.ruleExcludedItems.length > 0 && (
                    <details
                      open={expandExcludedParam}
                      style={{ borderBottom: "1px solid var(--a-border)" }}
                    >
                      <summary
                        className="cursor-pointer px-4 py-2.5 font-medium tabular-nums"
                        style={{
                          fontSize: 13,
                          backgroundColor: "var(--a-surface-subtle)",
                          color: "var(--a-ink-muted)",
                        }}
                      >
                        제외됨 {unknownOriginData.ruleExcludedItems.length}개 (게임{" "}
                        {unknownOriginData.counts.game} · 드라이버{" "}
                        {unknownOriginData.counts.driver} · 시스템 구성 요소{" "}
                        {unknownOriginData.counts.system_component})
                      </summary>
                      <ul className="m-0 list-none p-0">
                        {unknownOriginData.ruleExcludedItems.map(({ app: ex, reason }) => (
                          <li
                            key={ex.id}
                            className="flex items-center justify-between gap-2 px-4 py-2"
                            style={{ borderTop: "1px solid var(--a-border)", fontSize: 13 }}
                          >
                            <div className="min-w-0 flex-1">
                              <div className="truncate">{ex.name}</div>
                              <div
                                className="truncate"
                                style={{ fontSize: 12, color: "var(--a-ink-subtle)" }}
                              >
                                {ex.publisher || "게시자 확인 안 됨"}
                              </div>
                            </div>
                            <span
                              className="shrink-0 rounded px-1.5 py-0.5 whitespace-nowrap"
                              style={{
                                fontSize: 11,
                                backgroundColor: "var(--a-surface-subtle)",
                                color: "var(--a-ink-muted)",
                              }}
                            >
                              {reason ? formatUnknownOriginExclusion(reason) : ""}
                            </span>
                          </li>
                        ))}
                      </ul>
                    </details>
                  )}

                  {unknownOriginData.hiddenItems.length > 0 && (
                    <details style={{ borderBottom: "1px solid var(--a-border)" }}>
                      <summary
                        className="cursor-pointer px-4 py-2.5 font-medium tabular-nums"
                        style={{
                          fontSize: 13,
                          backgroundColor: "var(--a-surface-subtle)",
                          color: "var(--a-ink-muted)",
                        }}
                      >
                        출처를 찾지 않음 {unknownOriginData.hiddenItems.length}개
                      </summary>
                      <ul className="m-0 list-none p-0">
                        {unknownOriginData.hiddenItems.map(({ app: hd }) => (
                          <li
                            key={hd.id}
                            className="flex items-center justify-between gap-2 px-4 py-2"
                            style={{ borderTop: "1px solid var(--a-border)", fontSize: 13 }}
                          >
                            <span className="min-w-0 flex-1 truncate">{hd.name}</span>
                            <button
                              type="button"
                              disabled={busy}
                              onClick={() => void handleToggleOriginHidden(hd)}
                              className="h-7 shrink-0 cursor-pointer rounded-md px-2 disabled:opacity-50"
                              style={{
                                fontSize: 12,
                                backgroundColor: "var(--a-surface)",
                                border: "1px solid var(--a-border)",
                                color: "var(--a-accent)",
                              }}
                            >
                              되돌리기
                            </button>
                          </li>
                        ))}
                      </ul>
                    </details>
                  )}
                </div>
              ) : (
                <>
              {grouped.map((group) => {
                const isOpen = expandedGroups[group.status];
                const isSelectableGroup =
                  group.status === "outdated" || group.status === "recent";
                const bulkCandidates =
                  group.status === "outdated"
                    ? group.items.filter(
                        (a) =>
                          !a.protected &&
                          canRunUpdate(a) &&
                          !a.github?.owner_changed &&
                          getAppRisk(a).tier !== "when_needed",
                      )
                    : [];
                const excludedWhenNeededCount =
                  group.status === "outdated"
                    ? group.items.filter(
                        (a) =>
                          !a.protected &&
                          canRunUpdate(a) &&
                          !a.github?.owner_changed &&
                          getAppRisk(a).tier === "when_needed",
                      ).length
                    : 0;
                const allBulkSelected =
                  bulkCandidates.length > 0 &&
                  bulkCandidates.every((a) => selectedUpdateIds.includes(a.id));
                return (
                  <div key={group.status}>
                    <div
                      className="sticky top-0 z-10 flex h-9 w-full items-center justify-between px-4"
                      style={{
                        backgroundColor: "var(--a-surface-subtle)",
                        borderBottom: "1px solid var(--a-border)",
                      }}
                    >
                      <button
                        type="button"
                        aria-expanded={isOpen}
                        onClick={() =>
                          setExpandedGroups((prev) => ({
                            ...prev,
                            [group.status]: !prev[group.status],
                          }))
                        }
                        className="ak-transition flex min-w-0 flex-1 cursor-pointer items-center gap-1.5 border-0 bg-transparent p-0 text-left"
                        style={{
                          color:
                            group.status === "outdated" ? "var(--a-ink)" : "var(--a-ink-muted)",
                          fontSize: 13,
                          fontWeight: 600,
                        }}
                      >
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
                        {!isOpen && (
                          <span
                            className="ml-auto font-normal"
                            style={{ fontSize: 13, color: "var(--a-ink-subtle)" }}
                          >
                            펼치기
                          </span>
                        )}
                      </button>
                      {group.status === "outdated" &&
                        isOpen &&
                        (bulkCandidates.length > 0 || excludedWhenNeededCount > 0) && (
                          <div className="flex shrink-0 items-center gap-2">
                            {excludedWhenNeededCount > 0 && (
                              <span
                                data-testid="when-needed-excluded-note"
                                className="tabular-nums whitespace-nowrap font-normal"
                                style={{ fontSize: 12, color: "var(--a-ink-subtle)" }}
                              >
                                필요할 때만 {excludedWhenNeededCount}개 제외
                              </span>
                            )}
                            {bulkCandidates.length > 0 && (
                              <button
                                type="button"
                                onClick={() => {
                                  if (allBulkSelected) {
                                    const drop = new Set(bulkCandidates.map((a) => a.id));
                                    setSelectedUpdateIds((prev) =>
                                      prev.filter((id) => !drop.has(id)),
                                    );
                                  } else {
                                    setSelectedUpdateIds((prev) => {
                                      const next = new Set(prev);
                                      bulkCandidates.forEach((a) => next.add(a.id));
                                      return Array.from(next);
                                    });
                                  }
                                }}
                                className="shrink-0 cursor-pointer border-0 bg-transparent px-1.5 py-0.5 font-normal whitespace-nowrap"
                                style={{ fontSize: 12, color: "var(--a-accent)" }}
                              >
                                {allBulkSelected ? "묶음 해제" : "모두 선택"}
                              </button>
                            )}
                          </div>
                        )}
                    </div>

                    {isOpen && (
                      <ul className="m-0 list-none p-0">
                        {group.items.map((item) => {
                          const active = selected?.id === item.id;
                          const changeLabel = repoChangeLabel(item);
                          const isChecked = selectedUpdateIds.includes(item.id);
                          const isProtected = Boolean(item.protected);
                          const showRisk =
                            item.status === "outdated" ||
                            item.status === "recent" ||
                            item.status === "needs_check" ||
                            item.status === "up_to_date";
                          const riskInfo = getAppRisk(item);
                          const riskColors = riskTierColors(riskInfo.tier);
                          return (
                            <li
                              key={item.id}
                              className="ak-row relative flex min-h-11 items-center"
                              data-active={active ? "true" : "false"}
                              style={{ borderBottom: "1px solid var(--a-border)" }}
                            >
                              {isSelectableGroup && (
                                <div className="flex shrink-0 items-center pl-3.5 pr-1">
                                  <input
                                    type="checkbox"
                                    checked={isChecked}
                                    disabled={isProtected || !canRunUpdate(item)}
                                    aria-label={
                                      canRunUpdate(item)
                                        ? `${item.name} 업데이트 선택`
                                        : `${item.name} 업데이트 선택 불가, 상세의 명령을 복사해 실행`
                                    }
                                    title={
                                      canRunUpdate(item)
                                        ? undefined
                                        : "앱에서 실행하지 않는 도구입니다. 상세의 명령을 복사해 실행하세요."
                                    }
                                    onChange={() => toggleUpdateSelection(item.id)}
                                    className="h-4 w-4 cursor-pointer disabled:cursor-not-allowed disabled:opacity-40"
                                  />
                                </div>
                              )}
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
                                className={`ak-transition ak-row-btn relative min-h-11 min-w-0 flex-1 cursor-pointer py-1.5 pr-4 text-left ${isSelectableGroup ? "pl-1.5" : "pl-4"}`}
                                style={{
                                  border: 0,
                                  color: "var(--a-ink)",
                                  backgroundColor: "transparent",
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
                                <span
                                  className={`flex min-w-0 items-center gap-x-1.5 gap-y-0.5 ${item.security?.fixed_by_update ? "flex-wrap" : ""}`}
                                >
                                  <span
                                    className="max-w-full min-w-0 truncate font-medium"
                                    style={{ fontSize: 14 }}
                                  >
                                    {item.name}
                                  </span>
                                  {item.security?.fixed_by_update && (
                                    <span
                                      data-testid="security-fix-badge"
                                      className="inline-flex shrink-0 items-center gap-0.5 whitespace-nowrap rounded px-1.5 py-0.5 font-medium"
                                      style={{
                                        fontSize: 11,
                                        backgroundColor: "var(--a-error-bg)",
                                        color: "var(--a-check)",
                                      }}
                                    >
                                      <ShieldAlert aria-hidden="true" size={11} />
                                      <span>보안 수정</span>
                                    </span>
                                  )}
                                  {isProtected && (
                                    <span
                                      className="inline-flex shrink-0 items-center gap-0.5 whitespace-nowrap rounded px-1.5 py-0.5"
                                      style={{
                                        fontSize: 11,
                                        backgroundColor: "var(--a-surface-subtle)",
                                        color: "var(--a-ink-muted)",
                                      }}
                                    >
                                      <Shield aria-hidden="true" size={11} />
                                      <span>보호됨</span>
                                    </span>
                                  )}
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
                                <span data-col="risk" className="ak-col-risk">
                                  {showRisk && (
                                    <span
                                      className="inline-flex max-w-full items-center gap-1 rounded px-1.5 py-0.5 font-medium whitespace-nowrap"
                                      style={{
                                        fontSize: 11,
                                        backgroundColor: riskColors.bg,
                                        color: riskColors.fg,
                                      }}
                                      title={riskInfo.reason}
                                    >
                                      <RiskGlyph tier={riskInfo.tier} size={11} />
                                      <span className="truncate">{RISK_TIER_LABEL[riskInfo.tier]}</span>
                                      {riskInfo.source === "user" && <span>· 직접</span>}
                                    </span>
                                  )}
                                </span>
                                <span
                                  data-col="source"
                                  className="ak-col-source"
                                  style={{ fontSize: 13, color: "var(--a-ink-subtle)" }}
                                >
                                  {managementLabel(item.management)}
                                </span>
                                <span data-col="version" className="ak-col-ver">
                                  <VersionDiff
                                    installedRaw={item.installed_version_raw}
                                    installedDisplay={item.installed_version_display}
                                    latestRaw={item.latest_version_raw}
                                    latestDisplay={item.latest_version_display}
                                    status={item.status}
                                  />
                                </span>
                                <span
                                  data-col="age"
                                  className="ak-col-age tabular-nums"
                                  style={{ fontSize: 13, color: "var(--a-ink-subtle)" }}
                                >
                                  {formatAgeDays(item.release?.age_days ?? item.package?.age_days)}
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

              {/* 다운로드 보관함 (설정을 켠 경우에만 기본 접힘으로 표시) */}
              {(config.show_download_archives || qaShowArchivesParam) &&
                (snapshot.download_archives?.length ?? 0) > 0 && (
                  <div>
                    <button
                      type="button"
                      aria-expanded={archivesExpanded}
                      onClick={() => setArchivesExpanded((prev) => !prev)}
                      className="ak-transition sticky top-0 z-10 flex h-9 w-full cursor-pointer items-center justify-between px-4 text-left"
                      style={{
                        backgroundColor: "var(--a-surface-subtle)",
                        borderTop: 0,
                        borderLeft: 0,
                        borderRight: 0,
                        borderBottom: "1px solid var(--a-border)",
                        color: "var(--a-ink-muted)",
                        fontSize: 13,
                        fontWeight: 600,
                      }}
                    >
                      <span className="inline-flex items-center gap-1.5">
                        {archivesExpanded ? (
                          <ChevronDown aria-hidden="true" size={14} />
                        ) : (
                          <ChevronRight aria-hidden="true" size={14} />
                        )}
                        <Archive aria-hidden="true" size={14} />
                        <span>다운로드 보관함</span>
                        <span
                          className="tabular-nums font-normal"
                          style={{ color: "var(--a-ink-subtle)" }}
                        >
                          {snapshot.download_archives?.length ?? 0}
                        </span>
                      </span>
                      {!archivesExpanded && (
                        <span
                          className="font-normal"
                          style={{ fontSize: 13, color: "var(--a-ink-subtle)" }}
                        >
                          펼치기
                        </span>
                      )}
                    </button>
                    {archivesExpanded && (
                      <ul className="m-0 list-none p-0">
                        {snapshot.download_archives?.map((arch) => {
                          const href = safeHttpsUrl(arch.latest_release_url ?? arch.source_url);
                          return (
                            <li
                              key={arch.id}
                              className="flex flex-wrap items-center justify-between gap-2 px-4 py-2.5"
                              style={{ borderBottom: "1px solid var(--a-border)", fontSize: 13 }}
                            >
                              <div className="min-w-0 flex-1">
                                <div className="truncate font-medium">{arch.file_name}</div>
                                <div style={{ fontSize: 12, color: "var(--a-ink-subtle)" }}>
                                  {arch.github_full_name}
                                  {arch.extracted_version ? ` · ${arch.extracted_version}` : ""}
                                  {arch.latest_version ? ` → ${arch.latest_version}` : ""}
                                </div>
                              </div>
                              {href && (
                                <button
                                  type="button"
                                  onClick={() => void openExternalUrl(href)}
                                  className="inline-flex h-7 shrink-0 cursor-pointer items-center gap-1 rounded px-2"
                                  style={{
                                    fontSize: 12,
                                    backgroundColor: "var(--a-surface-subtle)",
                                    border: "1px solid var(--a-border)",
                                    color: "var(--a-ink)",
                                  }}
                                >
                                  <ExternalLink aria-hidden="true" size={12} />
                                  <span>릴리스 열기</span>
                                </button>
                              )}
                            </li>
                          );
                        })}
                      </ul>
                    )}
                  </div>
                )}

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
                </>
              )}
            </div>

            {/* 선택한 항목이 있을 때만 표시되는 하단 실행 막대 */}
            {selectedUpdateIds.length > 0 && (
              <div
                className="flex shrink-0 flex-wrap items-center justify-between gap-2 px-4 py-2.5"
                style={{
                  backgroundColor: "var(--a-row-active)",
                  borderTop: "1px solid var(--a-accent)",
                  fontSize: 13,
                }}
              >
                <div className="flex items-center gap-3">
                  <span className="tabular-nums font-semibold">
                    선택한 프로그램 {selectedUpdateIds.length}개
                  </span>
                  <button
                    type="button"
                    onClick={() => setSelectedUpdateIds([])}
                    className="cursor-pointer border-0 bg-transparent underline underline-offset-2"
                    style={{ fontSize: 13, color: "var(--a-ink-muted)" }}
                  >
                    선택 해제
                  </button>
                </div>
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => void handleOpenUpdateConfirm()}
                  className="h-8 cursor-pointer rounded-md px-3.5 font-medium disabled:opacity-50"
                  style={{
                    fontSize: 13,
                    backgroundColor: "var(--a-accent)",
                    color: "var(--a-accent-text)",
                    border: 0,
                  }}
                >
                  {busy ? "확인 중..." : "업데이트 확인"}
                </button>
              </div>
            )}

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
              hasBackup={(backupsByApp[selected.id]?.length ?? 0) > 0}
              focusNoteSignal={focusNoteSignal}
              onBack={() => setMobileDetailOpen(false)}
              onOpenLinkDialog={() => setLinkDialogApp(selected)}
              onSuggest={() => void handleSuggest(selected)}
              onConfirmCandidate={(repo) => void handleLinkRepo(selected, repo)}
              onUnlink={() => void handleUnlink(selected)}
              onToggleIgnore={() => void handleToggleIgnore(selected)}
              onToggleSkip={() => void handleToggleSkip(selected)}
              onToggleProtect={() => void handleToggleProtect(selected)}
              onSetRiskOverride={(tier) => void handleSetRiskOverride(selected, tier)}
              onSaveNote={(note) => handleSaveNote(selected, note)}
              onToggleOriginHidden={() => void handleToggleOriginHidden(selected)}
              onUnregisterManual={() => void handleUnregisterManual(selected)}
              onRollback={() => void handleRollback(selected.id)}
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
          {canRunUpdate(contextMenu.app) && (
            <button
              type="button"
              role="menuitem"
              onClick={() => setLinkDialogApp(contextMenu.app)}
              className="flex h-8 w-full cursor-pointer items-center border-0 bg-transparent px-3 text-left"
              style={{ color: "var(--a-ink)" }}
            >
              {contextMenu.app.github ? "저장소 변경" : "저장소 직접 연결"}
            </button>
          )}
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

      <UpdateModal
        open={updateModalOpen}
        stage={updateStage}
        plan={updatePlan}
        excludedItems={confirmExcludedIds
          .map((id) => confirmItemCache[id])
          .filter((it): it is UpdatePlan["items"][number] => Boolean(it))}
        progress={updateProgress}
        runResult={updateRunResult}
        busy={busy}
        onClose={() => {
          setUpdateModalOpen(false);
          setUpdateStage("confirm");
          setConfirmExcludedIds([]);
        }}
        onRefreshPlan={handleRefreshUpdatePlan}
        onExcludeItems={handleExcludeConfirmItems}
        onIncludeItem={handleIncludeConfirmItem}
        onProtectApp={async (appId) => {
          const target = apps.find((a) => a.id === appId);
          if (target) await handleToggleProtect(target);
        }}
        onExecute={handleExecuteUpdate}
        onCancelRun={async () => {
          await cancelUpdateRun();
        }}
        onRollback={handleRollback}
      />

      <HistoryDialog
        open={historyOpen}
        entries={historyEntries}
        backupsByApp={backupsByApp}
        busy={busy}
        onClose={() => setHistoryOpen(false)}
        onRollback={handleRollback}
      />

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
        initialRepo={
          linkDialogApp?.github?.full_name ??
          linkDialogApp?.origin_candidates?.find((c) => c.github_repo)?.github_repo ??
          ""
        }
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

      <RegisterAppDialog
        open={registerOpen}
        initialPath={registerInitialPath}
        busy={busy}
        onClose={() => {
          setRegisterOpen(false);
          setRegisterInitialPath("");
        }}
        onSubmit={handleRegisterManual}
      />

      {dragHover && (
        <div
          aria-hidden="true"
          className="pointer-events-none fixed inset-0 z-50 flex items-center justify-center p-6"
          style={{
            backgroundColor: "color-mix(in srgb, var(--a-bg) 82%, transparent)",
            border: "3px dashed var(--a-accent)",
          }}
        >
          <div
            className="rounded-lg px-6 py-4 font-semibold"
            style={{
              fontSize: 16,
              backgroundColor: "var(--a-surface)",
              border: "1px solid var(--a-border-strong)",
              color: "var(--a-ink)",
            }}
          >
            여기에 실행 파일(.exe)이나 폴더를 놓으면 무설치 프로그램으로 등록합니다
          </div>
        </div>
      )}
    </div>
  );
}
