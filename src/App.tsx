/**
 * @file App.tsx
 * @brief PatchCrab 메인 화면(A안: 촘촘한 2단 목록 + 고정 상세, 좁은 창 단일 열 전환)
 */
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  AlertTriangle,
  AppWindow,
  Archive,
  Ban,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Download,
  ExternalLink,
  FileX2,
  FolderDown,
  FolderPlus,
  History,
  Pin,
  RefreshCw,
  Search,
  SearchX,
  Settings,
  Shield,
  ShieldAlert,
  Terminal,
  WifiOff,
} from "lucide-react";
import {
  cancelBatchSuggest,
  cancelUpdateRun,
  executeUninstall,
  executeAdminPlan,
  executeUpdatePlan,
  fetchWingetDescription,
  getAppIcons,
  getQaExtras,
  isTauriRuntime,
  linkRepo,
  linkReposBatch,
  listenBatchSuggestProgress,
  listenFileDrop,
  listenInterrupted,
  listenUpdateProgress,
  loadInitialState,
  onInstallProgress,
  onSelfUpdateProgress,
  recordSetupStep,
  removeSetupStep,
  setInstallReason,
  takeSettledSelfUpdate,
  onInventoryChanged,
  loadUpdateHistory,
  openExternalUrl,
  prepareAdminPlan,
  prepareUpdatePlan,
  recoverInterrupted,
  reloadInventory,
  registerManualApp,
  removeBackups,
  rollbackApp,
  runBatchSuggest,
  runCheck,
  setAppNote,
  setIgnored,
  setLinkPackage,
  setOriginHidden,
  setPinned,
  setProtected,
  setReceivedShown,
  setRiskOverride,
  setSkippedVersion,
  setWingetId,
  suggestRepos,
  unlinkRepo,
  unregisterManualApp,
  refreshPackageIndex,
  updateSettings,
} from "./api.ts";
import { AppIcon } from "./components/AppIcon.tsx";
import { BatchReviewDialog } from "./components/BatchReviewDialog.tsx";
import { DetailPane, RiskGlyph, StatusGlyph } from "./components/DetailPane.tsx";
import { DiagnosticsDialog } from "./components/DiagnosticsDialog.tsx";
import { DiscoverView } from "./components/DiscoverView.tsx";
import { HistoryDialog } from "./components/HistoryDialog.tsx";
import { InstallDialog } from "./components/InstallDialog.tsx";
import { SelfUpdateDialog } from "./components/SelfUpdateDialog.tsx";
import { ImpactFilter, impactLabel } from "./components/ImpactFilter.tsx";
import { LinkRepoDialog } from "./components/LinkRepoDialog.tsx";
import { PinTag } from "./components/PinNotice.tsx";
import { RegisterAppDialog } from "./components/RegisterAppDialog.tsx";
import { SettingsDialog, type ThemePreference } from "./components/SettingsDialog.tsx";
import { UninstallDialog } from "./components/UninstallDialog.tsx";
import { ActionButton } from "./components/DialogParts.tsx";
import { UpdateModal, type UpdateModalStage } from "./components/UpdateModal.tsx";
import { VersionDiff } from "./components/VersionDiff.tsx";
import { DEFAULT_FILTER } from "./discover.ts";
import {
  GROUP_ORDER,
  fileBasedVersion,
  formatAgeDays,
  formatDateShort,
  formatSignatureStatus,
  formatDateTime,
  formatTimeShort,
  formatSystemScanError,
  formatToolScanError,
  formatVersionForUi,
  getAppRisk,
  repoChangeLabel,
  riskReasonText,
  riskTierColors,
  riskTierLabel,
  runtimeCount,
  safeHttpsUrl,
  signatureSortRank,
} from "./format.ts";
import {
  currentLanguage,
  errorText,
  messageText,
  setCurrentLanguage,
  setPlatform,
  t,
  tNodes,
  type TextKey,
} from "./i18n.ts";
import {
  IMPACTS,
  canSkipVersion,
  canUpdate,
  countHidden,
  countImpacts,
  isRuntimeBundle,
  isSystemManager,
  isUpdateRow,
  filesMissing,
  keepSelectable,
  matchesImpact,
  needsOwnUpdate,
  newerEntry,
  pickDetail,
  removesPrevious,
  runBarHint,
  selectAllState,
  selectAllTargets,
  selectBlock,
  selectionAfterRun,
  toggleSelectAll,
  type CheckState,
  type Impact,
} from "./selection.ts";
import { SORT_KEYS, parseSort, sortApps, type SortKey } from "./sort.ts";
import { adminOnly, type Rollbacks, type RollbackState } from "./updateRun.ts";
import type {
  AppConfig,
  AppEntry,
  AppStatus,
  BackupRecord,
  BatchLinkInput,
  BatchSuggestProgress,
  HistoryRecord,
  InterruptedPayload,
  Interruption,
  InventorySnapshot,
  Language,
  LanguageSetting,
  ManagementChannel,
  ScanSummary,
  SettledSelfUpdate,
  UnknownOriginExclusion,
  UpdateExecuteOptions,
  UpdatePlan,
  UpdateProgressEvent,
  UpdateRiskTier,
  UpdateRunSummary,
  VersionRequest,
} from "./types.ts";

type SourceFilter = "all" | "github" | "winget" | "system" | "tools" | "unmanaged" | "unknown_origin";

/** 공식 릴리스가 아닌 빌드의 표시 */
function BuildBadge({ label }: { label: string }) {
  return (
    <span
      data-testid="build-badge"
      className="shrink-0 rounded px-1.5 whitespace-nowrap tabular-nums"
      style={{ fontSize: 11, lineHeight: "18px", border: "1px solid var(--a-border)", color: "var(--a-ink-subtle)" }}
    >
      {label}
    </span>
  );
}

function matchesSourceFilter(management: ManagementChannel, filter: SourceFilter): boolean {
  if (filter === "all") return true;
  if (filter === "github") return management === "github" || management === "both";
  if (filter === "winget") return management === "winget" || management === "both";
  if (filter === "system") return isSystemManager(management);
  if (filter === "tools") return management === "npm" || management === "uv";
  return management === "unmanaged";
}

const BLOCK_ICONS = {
  itself: AppWindow,
  protected: Shield,
  pinned: Pin,
  tool: Terminal,
  no_file: FileX2,
  upgrade_denied: Ban,
  not_found: SearchX,
};

/** 체크할 수 없는 행의 체크 칸 자리에 이유를 나타내는 아이콘을 둔다. */
function SelectCell({
  app,
  checked,
  onToggle,
}: {
  app: AppEntry;
  checked: boolean;
  onToggle: () => void;
}) {
  const block = selectBlock(app);
  if (!block) {
    return (
      <label className="ak-row-check cursor-pointer">
        <input
          type="checkbox"
          checked={checked}
          aria-label={t("row.select", { name: app.name })}
          onChange={onToggle}
          className="h-4 w-4 cursor-pointer"
        />
      </label>
    );
  }
  const Icon = BLOCK_ICONS[block];
  const reason = t(`row.block.${block}`);
  return (
    <span
      role="img"
      aria-label={reason}
      title={reason}
      data-select-block={block}
      className="ak-row-check"
      style={{ color: "var(--a-ink-subtle)" }}
    >
      <Icon aria-hidden="true" size={14} />
    </span>
  );
}

/** "업데이트 있음" 머리글의 전체 체크 칸. 일부만 골랐으면 중간 상태로 표시한다. */
function SelectAllBox({ state, count, onToggle }: { state: CheckState; count: number; onToggle: () => void }) {
  return (
    <label
      className="inline-flex h-full shrink-0 cursor-pointer items-center gap-2 whitespace-nowrap"
      style={{ fontSize: 13 }}
    >
      <input
        ref={(el) => {
          if (el) el.indeterminate = state === "some";
        }}
        type="checkbox"
        data-testid="select-all"
        checked={state === "all"}
        onChange={onToggle}
        className="h-4 w-4 cursor-pointer"
      />
      <span>{t("group.select_all", { count })}</span>
    </label>
  );
}

interface ContextMenuState {
  x: number;
  y: number;
  app: AppEntry;
}

/** 화면 검증 주소의 `impact=high,low` */
function parseImpacts(raw: string | null): Impact[] {
  return IMPACTS.filter((impact) => raw?.split(",").includes(impact));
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
  keep_backups: true,
  risk_overrides: {},
  notes: {},
  origin_hidden: [],
  manual_apps: [],
  winget_ids: {},
  link_packages: {},
  received_shown: [],
};

const SOURCE_TABS: Array<{ key: SourceFilter; label: TextKey }> = [
  { key: "all", label: "tab.all" },
  { key: "github", label: "management.github" },
  { key: "winget", label: "management.winget" },
  { key: "system", label: "tab.system" },
  { key: "tools", label: "tab.tools" },
  { key: "unmanaged", label: "tab.unmanaged" },
  { key: "unknown_origin", label: "tab.unknown_origin" },
];

function applyThemePreference(pref: ThemePreference) {
  const meta = document.querySelector('meta[name="color-scheme"]');
  if (!meta) return;
  if (pref === "system") {
    meta.setAttribute("content", "light dark");
    try {
      localStorage.removeItem("patchcrab-color-scheme");
    } catch {
      // 저장소 비허용 환경에서는 현재 문서 상태만 유지함
    }
  } else {
    meta.setAttribute("content", pref);
    try {
      localStorage.setItem("patchcrab-color-scheme", pref);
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
  /** 업데이트, 되돌리기, 설정 저장처럼 목록을 바꾸는 요청을 보낸 뒤. 화면이 다시 그려지기 전에 한 번 더 누르면 상태 값은 아직 바뀌지 않았다. */
  const changingRef = useRef(false);
  const [suggestLoading, setSuggestLoading] = useState(false);
  const [batchSuggesting, setBatchSuggesting] = useState(false);
  const [batchProgress, setBatchProgress] = useState<BatchSuggestProgress | null>(null);
  const [batchStatusNote, setBatchStatusNote] = useState<string | null>(null);
  const [reviewOpen, setReviewOpen] = useState(openReviewParam);
  const [selectedUpdateIds, setSelectedUpdateIds] = useState<string[]>([]);
  const [updateModalOpen, setUpdateModalOpen] = useState(Boolean(qaUpdateParam));
  /** 업데이트할 수 있는 프로그램이 달라지는 실행 권한 */
  const [privilege, setPrivilege] = useState<"admin" | "other_account" | null>(null);
  const [interruption, setInterruption] = useState<Interruption | null>(null);
  const [diagnosticsTarget, setDiagnosticsTarget] = useState<{ appId?: string } | null>(null);
  const [reportsOpen, setReportsOpen] = useState(false);
  const [logDir, setLogDir] = useState("");
  const [buildLabel, setBuildLabel] = useState("");
  const [updateStage, setUpdateStage] = useState<UpdateModalStage>(qaUpdateParam ?? "confirm");
  const [updatePlan, setUpdatePlan] = useState<UpdatePlan | null>(null);
  const [confirmBaseIds, setConfirmBaseIds] = useState<string[]>([]);
  const [confirmExcludedIds, setConfirmExcludedIds] = useState<string[]>([]);
  const [confirmItemCache, setConfirmItemCache] = useState<Record<string, UpdatePlan["items"][number]>>({});
  /** 관리자 권한 항목을 먼저 실행하느라 남겨 둔 항목 */
  const [updateRestIds, setUpdateRestIds] = useState<string[]>([]);
  const qaPlanRevRef = useRef(1);
  /** 확인 창이 `관리자 권한으로 계속`에서 열렸는지 */
  const explicitAdminRef = useRef(false);
  /** 확인 창에서 다시 확인하거나 관리자 권한으로 이어 갈 때도 고른 버전을 지킨다. */
  const versionRef = useRef<{ appId: string; request: VersionRequest } | null>(null);
  const [updateProgress, setUpdateProgress] = useState<UpdateProgressEvent | null>(null);
  const [updateRunResult, setUpdateRunResult] = useState<UpdateRunSummary | null>(null);
  const [historyOpen, setHistoryOpen] = useState(qaHistoryParam);
  const [historyEntries, setHistoryEntries] = useState<HistoryRecord[]>([]);
  const [backupsByApp, setBackupsByApp] = useState<Record<string, BackupRecord[]>>({});
  const [rollbacks, setRollbacks] = useState<Rollbacks>({});
  const [archivesExpanded, setArchivesExpanded] = useState(qaShowArchivesParam);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [linux, setLinux] = useState(false);
  const [offline, setOffline] = useState(
    typeof navigator !== "undefined" ? !navigator.onLine : false,
  );

  const [view, setViewState] = useState<"apps" | "discover">(params.get("view") === "discover" ? "discover" : "apps");
  const [discoverQuery, setDiscoverQuery] = useState("");
  const [discoverFilter, setDiscoverFilter] = useState(DEFAULT_FILTER);
  const [query, setQuery] = useState(params.get("query") ?? "");
  const searching = query.trim() !== "";
  /** 검색하는 동안 접은 묶음. 평소의 접힘 상태는 바꾸지 않아 검색을 지우면 그대로 돌아온다. */
  const [closedInSearch, setClosedInSearch] = useState<string[]>([]);
  // 새로 확인해도 유지하고, 앱을 다시 켜면 전체로 시작한다.
  const [impactFilter, setImpactFilter] = useState<Impact[]>(() => parseImpacts(params.get("impact")));
  const [receivedExpanded, setReceivedExpanded] = useState(params.get("qaReceived") === "1");
  const [uninstallApp, setUninstallApp] = useState<AppEntry | null>(null);
  const [sourceFilter, setSourceFilter] = useState<SourceFilter>(
    initialTabParam &&
      ["all", "github", "winget", "system", "tools", "unmanaged", "unknown_origin"].includes(initialTabParam)
      ? initialTabParam
      : "all",
  );
  const [selectedId, setSelectedId] = useState<string | null>(initialSelectParam);
  const [mobileDetailOpen, setMobileDetailOpen] = useState(Boolean(initialSelectParam));
  const [registerOpen, setRegisterOpen] = useState(qaRegisterParam);
  const [registerInitialPath, setRegisterInitialPath] = useState("");
  const [dragHover, setDragHover] = useState(false);
  const [installOpen, setInstallOpen] = useState(false);
  /** 찾기 화면에서 고른 저장소 */
  const [installPreset, setInstallPreset] = useState<{ repo: string; repoId: number } | null>(null);
  const [installProgress, setInstallProgress] = useState<UpdateProgressEvent | null>(null);
  const [selfOpen, setSelfOpen] = useState(false);
  const [selfProgress, setSelfProgress] = useState<UpdateProgressEvent | null>(null);
  /** 지난번 자체 업데이트의 결과. 시작할 때 한 번만 받는다. */
  const [settled, setSettled] = useState<SettledSelfUpdate | null>(null);
  const [sortKey, setSortKey] = useState<SortKey>(() => {
    let saved: string | null = null;
    try {
      saved = localStorage.getItem("patchcrab-list-sort");
    } catch {
      // 저장소 비허용 환경에서는 상태순으로 시작한다.
    }
    return parseSort(params.get("sort") ?? saved);
  });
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
  const [settingsOpen, setSettingsOpen] = useState(params.get("qaSettings") === "1");
  const [, setLanguage] = useState<Language>(currentLanguage());
  const [systemLanguage, setSystemLanguage] = useState<Language>(currentLanguage());
  const [linkDialogApp, setLinkDialogApp] = useState<AppEntry | null>(null);
  const [theme, setTheme] = useState<ThemePreference>(() => {
    const t = params.get("theme");
    if (t === "light" || t === "dark") return t;
    try {
      const saved = localStorage.getItem("patchcrab-color-scheme");
      return saved === "light" || saved === "dark" ? saved : "system";
    } catch {
      return "system";
    }
  });

  useEffect(() => setClosedInSearch([]), [query]);

  const toggleGroup = (key: AppStatus | "received") => {
    if (searching) setClosedInSearch((prev) => (prev.includes(key) ? prev.filter((k) => k !== key) : [...prev, key]));
    else if (key === "received") setReceivedExpanded((prev) => !prev);
    else setExpandedGroups((prev) => ({ ...prev, [key]: !prev[key] }));
  };

  const searchRef = useRef<HTMLInputElement>(null);
  const listScrollRef = useRef<HTMLDivElement>(null);
  const keyboardNavRef = useRef(false);

  // 문구 함수는 모듈의 현재 언어를 쓰므로 상태도 바꿔 화면 전체를 다시 그린다.
  const applyLanguage = useCallback((next: Language) => {
    setCurrentLanguage(next);
    setLanguage(next);
  }, []);

  /** 도중에 꺼진 업데이트나 삭제를 확인한 결과를 배너로 알린다. */
  const showInterrupted = useCallback((found: InterruptedPayload) => {
    setInterruption(found.interruption);
    if (found.snapshot) {
      setSnapshot(found.snapshot);
      setSummary(found.summary);
    }
  }, []);

  const noticeInterrupted = useCallback(async () => {
    const found = await recoverInterrupted();
    if (found) showInterrupted(found);
  }, [showInterrupted]);

  // `pcrab`이나 AI 에이전트가 설치하거나 기록한 내용을 앱을 다시 열지 않아도 보이게 한다.
  useEffect(() => {
    const listening = onInventoryChanged(() => {
      reloadInventory().then(
        (res) => {
          setSnapshot(res.snapshot);
          setSummary(res.summary);
        },
        // 저장하는 중에 읽었으면 다음 알림에서 다시 읽는다.
        () => {},
      );
    });
    return () => void listening.then((stop) => stop());
  }, []);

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
        setPlatform(initial.platform);
        setLinux(initial.platform === "linux");
        applyLanguage(initial.language);
        setSystemLanguage(initial.system_language);
        setPrivilege(initial.other_account ? "other_account" : initial.running_as_admin ? "admin" : null);
        setReportsOpen(initial.reports_open);
        setLogDir(initial.log_dir);
        setBuildLabel(initial.is_official_release ? "" : initial.build_label);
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
          if (extras.qaInstallProgress) setInstallProgress(extras.qaInstallProgress);
          if (extras.qaSelfProgress) setSelfProgress(extras.qaSelfProgress);
          if (extras.qaSettled) setSettled(extras.qaSettled);
          if (extras.qaRun) setUpdateRunResult(extras.qaRun);
          if (extras.qaInterrupted) setInterruption(extras.qaInterrupted);
          if (extras.qaHistory) {
            setHistoryEntries(extras.qaHistory.entries);
            setBackupsByApp(extras.qaHistory.backups_by_app);
          }
          if (qaSelectCount > 0 && initial.snapshot?.apps.length) {
            const pick = initial.snapshot.apps
              .filter(
                (a) =>
                  a.status === "outdated" && selectBlock(a) === null && !a.github?.owner_changed,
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
              if (params.get("qaUninstall") === "1") setUninstallApp(target);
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
        void noticeInterrupted();
        takeSettledSelfUpdate().then(
          (found) => found && setSettled(found),
          () => {},
        );
      } catch (err) {
        if (active) setErrorMsg(errorText(err));
      } finally {
        if (active && qaState !== "loading") setLoading(false);
      }
    };
    void init();
    return () => {
      active = false;
    };
  }, [qaState, initialSelectParam, applyLanguage, noticeInterrupted]);

  useEffect(() => {
    if (!loading && initialScrollParam > 0 && listScrollRef.current) {
      listScrollRef.current.scrollTop = initialScrollParam;
    }
  }, [loading, initialScrollParam]);

  useEffect(() => {
    let unlistenBatch: (() => void) | undefined;
    let unlistenUpdate: (() => void) | undefined;
    let unlistenDrop: (() => void) | undefined;
    let unlistenInterrupted: (() => void) | undefined;
    let unlistenInstall: (() => void) | undefined;
    let unlistenSelf: (() => void) | undefined;
    void onInstallProgress(setInstallProgress).then((fn) => {
      unlistenInstall = fn;
    });
    void onSelfUpdateProgress(setSelfProgress).then((fn) => {
      unlistenSelf = fn;
    });
    void listenInterrupted(showInterrupted).then((fn) => {
      unlistenInterrupted = fn;
    });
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
      unlistenInterrupted?.();
      unlistenInstall?.();
      unlistenSelf?.();
    };
  }, [showInterrupted]);

  const apps = snapshot?.apps ?? [];

  const strongReviewApps = useMemo(
    () =>
      apps.filter(
        (a) =>
          !a.ignored && !a.github && !a.received_file && a.candidates.some((c) => c.strong_match),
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
      if (a.management !== "unmanaged" || a.ignored || a.received_file) continue;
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

  /** 출처 탭과 검색어만 적용한 항목. 영향 필터의 개수는 이 목록에서 센다. */
  const searched = useMemo(() => {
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
        a.system_package?.manager === q ||
        (a.system_package?.name.toLowerCase().includes(q) ?? false) ||
        (a.note?.toLowerCase().includes(q) ?? false)
      );
    });
  }, [apps, query, sourceFilter, unknownOriginData.shown]);

  const programs = useMemo(() => searched.filter((a) => !a.received_file), [searched]);
  const impactCounts = useMemo(() => countImpacts(programs), [programs]);
  // 출처 모름 탭에는 영향 필터가 없으므로 다른 탭에서 켠 필터를 적용하지 않는다.
  const activeImpacts = useMemo(
    () => (sourceFilter === "unknown_origin" ? [] : impactFilter),
    [sourceFilter, impactFilter],
  );
  const filtered = useMemo(
    () => programs.filter((a) => matchesImpact(a, activeImpacts)),
    [programs, activeImpacts],
  );
  const received = useMemo(
    () =>
      sourceFilter === "unknown_origin" || activeImpacts.length > 0
        ? []
        : searched.filter((a) => a.received_file),
    [searched, sourceFilter, activeImpacts],
  );

  /** 상태순이 아니면 상태 묶음 없이 한 줄 목록(`flat`)으로 보여 준다. */
  const grouped = useMemo(
    (): Array<{ status: AppStatus | "flat"; items: AppEntry[] }> =>
      (sortKey === "status"
        ? GROUP_ORDER.map((status) => ({ status, items: filtered.filter((a) => a.status === status) }))
        : [{ status: "flat" as const, items: sortApps(filtered, sortKey, currentLanguage()) }]
      ).filter((g) => g.items.length > 0),
    [filtered, sortKey],
  );

  /** 접힌 묶음에 찾는 프로그램이 숨지 않도록 검색하는 동안에는 모두 펼친다. */
  const isGroupOpen = useCallback(
    (status: AppStatus) => (searching ? !closedInSearch.includes(status) : expandedGroups[status]),
    [searching, closedInSearch, expandedGroups],
  );
  const receivedOpen = searching ? !closedInSearch.includes("received") : receivedExpanded;

  const visibleApps = useMemo(
    () =>
      sourceFilter === "unknown_origin"
        ? filtered
        : [
            ...grouped.flatMap((g) => (g.status === "flat" || isGroupOpen(g.status) ? g.items : [])),
            ...(receivedOpen ? received : []),
          ],
    [sourceFilter, filtered, grouped, isGroupOpen, received, receivedOpen],
  );

  const selected = useMemo(
    () => pickDetail(selectedId, [...filtered, ...received], visibleApps),
    [filtered, received, visibleApps, selectedId],
  );
  const hiddenSelectedCount = countHidden(selectedUpdateIds, visibleApps);

  // 좁은 창에서 보던 항목이 없어지면 다른 프로그램의 상세를 보여 주지 않고 목록으로 돌아간다.
  useEffect(() => {
    if (!loading && mobileDetailOpen && selectedId && selected?.id !== selectedId) {
      setMobileDetailOpen(false);
    }
  }, [loading, mobileDetailOpen, selectedId, selected?.id]);

  // 업데이트했거나 막힌 항목의 선택이 남지 않게 한다.
  useEffect(() => {
    setSelectedUpdateIds((prev) => {
      const next = keepSelectable(prev, apps);
      return next.length === prev.length ? prev : next;
    });
  }, [apps]);

  /** 탭과 필터에 가려져 있어도 이 프로그램을 목록에서 보이게 한다. */
  const revealApp = useCallback((app: AppEntry) => {
    setViewState("apps");
    setQuery("");
    setSourceFilter("all");
    setImpactFilter([]);
    if (app.received_file) setReceivedExpanded(true);
    else setExpandedGroups((prev) => ({ ...prev, [app.status]: true }));
    keyboardNavRef.current = true;
    setSelectedId(app.id);
  }, []);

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
    const moved = keyboardNavRef.current;
    keyboardNavRef.current = false;
    const escaped = CSS.escape(selected.id);
    const el = listScrollRef.current.querySelector<HTMLElement>(`[data-app-id="${escaped}"]`);
    el?.scrollIntoView({ block: "nearest" });
    // 화면 읽기 프로그램과 Space, Enter도 이동한 행을 따르게 한다.
    if (moved) el?.focus({ preventScroll: true });
  }, [selected?.id, initialScrollParam]);

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      // 창이 열려 있으면 뒤의 목록을 움직이지 않는다.
      if (document.querySelector("dialog[open]")) return;
      const target = e.target as HTMLElement | null;
      const discovering = view === "discover";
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
        if (inInput && (discovering ? discoverQuery : query)) {
          (discovering ? setDiscoverQuery : setQuery)("");
        } else if (window.innerWidth < 840 && mobileDetailOpen) {
          setMobileDetailOpen(false);
        }
        return;
      }
      // 찾기 화면에서는 보이지 않는 프로그램 목록을 움직이지 않는다.
      if (discovering) return;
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
      const onSelectedRow = target?.dataset.appId === selected?.id;
      if (!inInput && e.key === "Enter" && selected && (onSelectedRow || (target?.tagName !== "BUTTON" && target?.tagName !== "A"))) {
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
  }, [visibleApps, selected, query, mobileDetailOpen, view, discoverQuery]);

  const handleRefresh = async () => {
    setChecking(true);
    setErrorMsg(null);
    try {
      await noticeInterrupted();
      const res = await runCheck(true, true);
      setSnapshot(res.snapshot);
      setSummary(res.summary);
      flash(t("flash.checked"));
    } catch (err) {
      setErrorMsg(errorText(err));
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
          ? t("flash.candidates_found", { count: res.candidates.length })
          : t("flash.candidates_none"),
      );
    } catch (err) {
      setErrorMsg(errorText(err));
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
          t("flash.suggest_cancelled", { count: res.report.remaining }),
        );
      } else if (res.report.rate_limited) {
        setBatchStatusNote(
          t("flash.suggest_limited", { count: res.report.checked_now }),
        );
      } else {
        flash(
          res.report.strong_apps_found > 0
            ? t("flash.strong_found", { count: res.report.strong_apps_found })
            : t("flash.strong_none"),
        );
      }
      if (res.report.strong_apps_found > 0) {
        setReviewOpen(true);
      }
    } catch (err) {
      setErrorMsg(errorText(err));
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
      flash(t("flash.linked_batch", { count: links.length }));
    } catch (err) {
      setErrorMsg(errorText(err));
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
      flash(t("flash.linked", { repo }));
    } catch (err) {
      setErrorMsg(errorText(err));
    } finally {
      setBusy(false);
    }
  };

  /** 저장한 뒤 목록을 다시 받아 반영하는 공통 처리 */
  const runChange = async (
    change: () => Promise<{ snapshot: InventorySnapshot; summary: ScanSummary }>,
    done: string,
  ) => {
    // 단추가 꺼진 모습으로 다시 그려지기 전에 한 번 더 눌러도 두 번 실행하지 않는다.
    if (changingRef.current) return false;
    changingRef.current = true;
    setBusy(true);
    setErrorMsg(null);
    try {
      applyCheckResult(await change());
      flash(done);
      return true;
    } catch (err) {
      setErrorMsg(errorText(err));
      return false;
    } finally {
      changingRef.current = false;
      setBusy(false);
    }
  };

  /** 관리자 권한을 요청하므로 사용자가 눌렀을 때만 부른다. */
  const handleRefreshIndex = () => runChange(refreshPackageIndex, t("flash.index_refreshed"));

  const handleSetReceivedShown = async (app: AppEntry, shown: boolean) => {
    const done = shown ? t("flash.received_shown") : t("flash.received_hidden");
    if (await runChange(() => setReceivedShown(app.id, shown), done)) {
      const others = (config.received_shown ?? []).filter((key) => key !== app.canonical_key);
      setConfig({ ...config, received_shown: shown ? [...others, app.canonical_key] : others });
      if (shown) revealApp({ ...app, received_file: null });
    }
  };

  const handleUninstall = async (app: AppEntry, planId: string) => {
    const res = await executeUninstall(app.id, planId);
    applyCheckResult(res);
    await refreshHistory();
    return res.result;
  };

  const handleUnlink = async (app: AppEntry) => {
    setBusy(true);
    setErrorMsg(null);
    try {
      const res = await unlinkRepo(app.id);
      applyCheckResult(res);
      flash(t("flash.unlinked"));
    } catch (err) {
      setErrorMsg(errorText(err));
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
      flash(app.ignored ? t("flash.unignored") : t("flash.ignored"));
    } catch (err) {
      setErrorMsg(errorText(err));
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
      flash(next ? t("flash.skipped", { version: next }) : t("flash.unskipped"));
    } catch (err) {
      setErrorMsg(errorText(err));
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
      flash(nextNote ? t("flash.note_saved") : t("flash.note_deleted"));
      return;
    }
    setBusy(true);
    try {
      const res = await setAppNote(app.id, nextNote);
      applyCheckResult(res);
      flash(nextNote ? t("flash.note_saved") : t("flash.note_deleted"));
    } catch (err) {
      setErrorMsg(errorText(err));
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
      flash(nextHidden ? t("flash.origin_hidden") : t("flash.origin_shown"));
      return;
    }
    setBusy(true);
    try {
      const res = await setOriginHidden(app.id, nextHidden);
      applyCheckResult(res);
      flash(nextHidden ? t("flash.origin_hidden") : t("flash.origin_shown"));
    } catch (err) {
      setErrorMsg(errorText(err));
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
      flash(t("desktop_only.check"));
      return;
    }
    setBusy(true);
    setErrorMsg(null);
    try {
      const res = await registerManualApp(path, name, repo);
      applyCheckResult(res);
      setRegisterOpen(false);
      setRegisterInitialPath("");
      revealApp(res.app);
      if (window.innerWidth < 840) setMobileDetailOpen(true);
      flash(
        res.outcome === "already_exists"
          ? t("flash.register_exists")
          : t("flash.registered"),
      );
    } catch (err) {
      setErrorMsg(errorText(err));
    } finally {
      setBusy(false);
    }
  };

  const handleUnregisterManual = async (app: AppEntry) => {
    setErrorMsg(null);
    if (!isTauriRuntime()) {
      flash(t("desktop_only.check"));
      return;
    }
    setBusy(true);
    try {
      const res = await unregisterManualApp(app.id);
      applyCheckResult(res);
      flash(t("flash.unregistered"));
    } catch (err) {
      setErrorMsg(errorText(err));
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
    keepBackups: boolean,
    languageSetting: LanguageSetting,
  ) => {
    if (changingRef.current) return;
    changingRef.current = true;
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
        keepBackups,
        languageSetting,
      );
      applyLanguage(res.language);
      setConfig(res.config);
      if (res.snapshot) setSnapshot(res.snapshot);
      if (res.summary) setSummary(res.summary);
      setSettingsOpen(false);
      flash(t("flash.settings_saved"));
      // 백업을 보관하지 않으면 되돌리기 버튼도 없앤다.
      await refreshHistory();
    } catch (err) {
      setErrorMsg(errorText(err));
    } finally {
      changingRef.current = false;
      setBusy(false);
    }
  };

  const handleRemoveBackups = async (backupIds: string[]) => {
    if (changingRef.current) return false;
    changingRef.current = true;
    setBusy(true);
    setErrorMsg(null);
    try {
      const { failed } = await removeBackups(backupIds);
      if (failed.length > 0) {
        setErrorMsg(failed.map((f) => t("backups.remove_failed", { name: f.app_name, message: messageText(f.message_i18n, f.message) })).join(" "));
      }
      return failed.length === 0;
    } catch (err) {
      setErrorMsg(errorText(err));
      return false;
    } finally {
      await refreshHistory();
      changingRef.current = false;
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
            const autoReasonCode = current.auto_reason_i18n ?? current.reason_i18n;
            if (tier === null) {
              return {
                ...item,
                update_risk: {
                  tier: autoTier,
                  reason: autoReason,
                  reason_i18n: autoReasonCode,
                  source: "auto",
                },
              };
            }
            return {
              ...item,
              update_risk: {
                tier,
                reason: "",
                reason_i18n: {
                  code: "risk_user_set",
                  params: { tier: { code: `risk_${autoTier}` } },
                },
                source: "user",
                auto_tier: autoTier,
                auto_reason: autoReason,
                auto_reason_i18n: autoReasonCode,
              },
            };
          }),
        };
      });
      flash(tier === null ? t("flash.risk_reset") : t("flash.risk_set"));
      return;
    }

    setBusy(true);
    try {
      const res = await setRiskOverride(app.id, tier);
      setSnapshot(res.snapshot);
      setSummary(res.summary);
      flash(tier === null ? t("flash.risk_reset") : t("flash.risk_set"));
    } catch (err) {
      setErrorMsg(errorText(err));
    } finally {
      setBusy(false);
    }
  };

  const versionFor = (appIds: string[]) => (appIds.length === 1 && appIds[0] === versionRef.current?.appId ? versionRef.current.request : undefined);

  /** 모두 관리자 권한을 기다리면 같은 목록을 두 번 확인받지 않고 관리자 권한 계획을 바로 보여 준다. */
  const prepareConfirmPlan = async (appIds: string[], assetOverrides: Record<string, string>) => {
    const plan = await prepareUpdatePlan(appIds, assetOverrides, versionFor(appIds));
    return adminOnly(linux, plan) ? prepareAdminPlan(appIds, assetOverrides, versionFor(appIds)) : plan;
  };

  const handleOpenUpdateConfirm = async (
    assetOverrides: Record<string, string> = {},
    appIds: string[] = selectedUpdateIds,
    { forAdmin = false, restIds = [], version }: { forAdmin?: boolean; restIds?: string[]; version?: VersionRequest } = {},
  ) => {
    if (appIds.length === 0) return;
    versionRef.current = version ? { appId: appIds[0], request: version } : null;
    setBusy(true);
    setErrorMsg(null);
    try {
      explicitAdminRef.current = forAdmin;
      const plan = await (forAdmin ? prepareAdminPlan(appIds, assetOverrides, version) : prepareConfirmPlan(appIds, assetOverrides));
      setUpdateRestIds(restIds);
      setUpdatePlan(plan);
      setConfirmBaseIds(plan.items.map((i) => i.app_id));
      setConfirmExcludedIds([]);
      setConfirmItemCache(Object.fromEntries(plan.items.map((i) => [i.app_id, i])));
      setUpdateStage("confirm");
      setUpdateRunResult(null);
      setUpdateProgress(null);
      setUpdateModalOpen(true);
    } catch (err) {
      setErrorMsg(errorText(err));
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

    // 제외 목록은 계획과 함께 바꾼다. 다시 확인하지 못하면 둘 다 그대로 둔다.
    if (activeIds.length === 0) {
      setConfirmExcludedIds(nextExcluded);
      setUpdatePlan((prev) => (prev ? { ...prev, items: [] } : null));
      return;
    }

    setBusy(true);
    setErrorMsg(null);
    try {
      if (isTauriRuntime()) {
        // 바로 만든 관리자 권한 계획은 다시 판정한다. 제외했던 일반 권한 항목을 되돌려도 관리자 권한으로 실행하지 않는다.
        const plan = await (explicitAdminRef.current ? prepareAdminPlan(activeIds, assetOverrides, versionFor(activeIds)) : prepareConfirmPlan(activeIds, assetOverrides));
        setConfirmExcludedIds(nextExcluded);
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
        setConfirmExcludedIds(nextExcluded);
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
      setErrorMsg(errorText(err));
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
    if (!updatePlan || changingRef.current) return;
    changingRef.current = true;
    setUpdateStage("running");
    setUpdateProgress(null);
    setErrorMsg(null);
    try {
      const res = await (updatePlan.for_admin ? executeAdminPlan : executeUpdatePlan)(updatePlan.plan_id, options);
      applyCheckResult(res);
      setUpdateRunResult(res.run);
      setUpdateStage("result");
      setSelectedUpdateIds((prev) =>
        keepSelectable(
          selectionAfterRun(
            prev,
            confirmBaseIds,
            (res.run.not_run ?? []).map((n) => n.app_id),
          ),
          res.snapshot.apps,
        ),
      );
      await refreshHistory();
    } catch (err) {
      setErrorMsg(errorText(err));
      setUpdateStage("confirm");
    } finally {
      changingRef.current = false;
    }
  };

  const handleToggleProtect = async (app: AppEntry, assetOverrides: Record<string, string> = {}) => {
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
          ? t("flash.unprotected")
          : t("flash.protected"),
      );
      if (updateModalOpen && updateStage === "confirm") {
        await handleRefreshUpdatePlan(assetOverrides);
      }
    } catch (err) {
      setErrorMsg(errorText(err));
    } finally {
      setBusy(false);
    }
  };

  const handleRollback = async (appId: string, backupId?: string) => {
    if (changingRef.current) return;
    changingRef.current = true;
    setBusy(true);
    setErrorMsg(null);
    // 창이 열려 있으면 상태 줄이 가려지므로 결과 창과 기록 창이 이 값으로 진행과 결과를 보여 준다.
    const mark = (state?: RollbackState) => backupId && setRollbacks((prev) => ({ ...prev, [backupId]: state }));
    mark("running");
    try {
      const res = await rollbackApp(appId, backupId);
      mark("done");
      applyCheckResult(res);
      await refreshHistory();
      if (res.history_warning) {
        setErrorMsg(messageText(res.history_warning_i18n, res.history_warning));
      } else {
        flash(t("flash.rolled_back"));
      }
    } catch (err) {
      mark();
      setErrorMsg(errorText(err));
    } finally {
      changingRef.current = false;
      setBusy(false);
    }
  };

  const showApp = (id: string) => {
    const program = apps.find((a) => a.id === id);
    if (!program) return;
    revealApp(program);
    setMobileDetailOpen(true);
  };

  const changeSort = (next: SortKey) => {
    setSortKey(next);
    try {
      localStorage.setItem("patchcrab-list-sort", next);
    } catch {
      // 저장소 비허용 환경에서는 이번 실행에서만 유지한다.
    }
  };

  /** 설정 기록은 실패 이유를 상세 안에 보여 주도록 거절을 그대로 넘긴다. */
  const setupActions = (app: AppEntry) => ({
    record: async (step: Parameters<typeof recordSetupStep>[1]) => applyCheckResult(await recordSetupStep(app.id, step)),
    remove: async (stepId: string) => applyCheckResult(await removeSetupStep(app.id, stepId)),
    reason: async (reason: string | null) => applyCheckResult(await setInstallReason(app.id, reason)),
  });

  const limited = apps.filter((a) => a.check_meta.stale_due_to_rate_limit);
  const rateLimited = qaState === "ratelimit" || limited.length > 0;
  const wingetErrorText =
    qaState === "ratelimit"
      ? messageText({ code: "winget_header_missing" })
      : messageText(snapshot?.winget_error_i18n, snapshot?.winget_error);
  // 요청 한도 때문에 이전 결과를 쓰는 항목은 요청 한도 안내에서 따로 알린다.
  const earlierTimes = apps
    .filter((a) => !a.check_meta.stale_due_to_rate_limit)
    .flatMap((a) => a.earlier_result_at ?? [])
    .sort();
  const earlierText = earlierTimes.length > 0 ? t("banner.earlier_results", { count: earlierTimes.length, time: formatDateTime(earlierTimes[0]) }) : "";
  const unreadManagers: string[] = [...(snapshot?.tool_scan_errors ?? []), ...(snapshot?.system_scan_errors ?? [])].map((e) => e.manager);
  const isPreviousValue = (app: AppEntry) => unreadManagers.includes(app.management);
  const toolErrorText = [
    ...(snapshot?.tool_scan_errors ?? []).map(formatToolScanError),
    ...(snapshot?.system_scan_errors ?? []).map(formatSystemScanError),
    ...(apps.some(isPreviousValue) ? [t("banner.previous_values")] : []),
  ].join(" ");
  const oldIndex = snapshot?.warnings_i18n
    ?.filter((w) => w.code === "apt_index_old")
    .map((w) => ({ ...w, params: { ...w.params, date: formatDateShort(String(w.params?.date ?? "")) } }))[0];
  const missingIndex = apps.find((a) => a.status_reason_i18n?.code === "apt_index_missing")?.status_reason_i18n;
  const indexNotice = messageText(missingIndex ?? oldIndex);

  const interruptedApp = apps.find((a) => a.id === interruption?.app_id);

  // 창이 열려 있으면 뒤의 본문은 가려지므로 오류를 그 창 안에서 보여 준다.
  const errorInDialog = updateModalOpen || historyOpen || reviewOpen || linkDialogApp !== null || settingsOpen || registerOpen;
  const dismissError = () => setErrorMsg(null);

  const lastCheckedText = formatTimeShort(snapshot?.checked_at ?? snapshot?.scanned_at);
  const outdatedCount = summary?.outdated ?? 0;
  const recentCount = summary?.recent ?? 0;
  const needsCheckCount = summary?.needs_check ?? 0;

  return (
    <div
      className="flex h-full flex-col"
      style={{ backgroundColor: "var(--a-bg)", color: "var(--a-ink)" }}
    >
      {/* 상단 바: 검색, 업데이트 확인, 설정만 유지 · 좁은 창/고배율에서 자연스럽게 줄바꿈 */}
      <header
        className="flex shrink-0 flex-wrap items-center justify-between gap-x-4 gap-y-2 px-4 py-2.5"
        style={{
          backgroundColor: "var(--a-surface)",
          borderBottom: "1px solid var(--a-border)",
        }}
      >
        {/* 요약을 이름 아래에 두어야 기본 폭에서 단추까지 한 줄에 들어간다. */}
        <div className="flex min-w-0 flex-col gap-y-0.5">
          <div className="flex flex-wrap items-center gap-x-3">
          <h1
            className="m-0 shrink-0 font-semibold tracking-tight"
            style={{ fontSize: 16, letterSpacing: "-0.02em" }}
          >
            {t("app_name")}
          </h1>
          <nav aria-label={t("nav.label")} className="flex gap-1">
            {(["apps", "discover"] as const).map((key) => (
              <button
                key={key}
                type="button"
                data-testid={`nav-${key}`}
                aria-current={view === key ? "page" : undefined}
                disabled={loading}
                onClick={() => setViewState(key)}
                className="ak-nav"
              >
                {t(`nav.${key}`)}
              </button>
            ))}
          </nav>
          </div>
          {summary && (
            <p
              className="m-0 tabular-nums"
              style={{ fontSize: 12, color: "var(--a-ink-muted)" }}
            >
              {tNodes(
                "header.summary",
                {
                  count: outdatedCount,
                  recent: recentCount,
                  needs_check: needsCheckCount,
                  time: lastCheckedText,
                },
                {
                  count: (
                    <strong key="count" style={{ color: "var(--a-accent)", fontWeight: 600 }}>
                      {outdatedCount.toLocaleString(currentLanguage())}
                    </strong>
                  ),
                },
              )}
            </p>
          )}
        </div>

        <div className="ak-header-tools">
          <div className="ak-search relative flex items-center">
            <label htmlFor="patchcrab-search" className="visually-hidden">
              {t(view === "discover" ? "discover.search_label" : "header.search_label")}
            </label>
            <Search
              aria-hidden="true"
              size={14}
              className="pointer-events-none absolute left-2.5"
              style={{ color: "var(--a-ink-subtle)" }}
            />
            <input
              ref={searchRef}
              id="patchcrab-search"
              type="search"
              value={view === "discover" ? discoverQuery : query}
              onChange={(e) => (view === "discover" ? setDiscoverQuery : setQuery)(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter" && (e.nativeEvent.isComposing || e.keyCode === 229)) {
                  e.preventDefault();
                }
              }}
              placeholder={t("header.search_placeholder")}
              disabled={loading}
              className="ak-transition h-8 w-full rounded-md pl-8 pr-2.5 disabled:opacity-60"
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
            disabled={checking || loading}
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
            <span>{checking ? t("header.checking") : t("header.check")}</span>
          </button>
          <button
            type="button"
            disabled={loading}
            onClick={() => {
              dismissError();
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
            <span>{t("header.register")}</span>
          </button>
          <button
            type="button"
            disabled={loading}
            data-testid="open-install"
            onClick={() => {
              dismissError();
              setInstallPreset(null);
              setInstallOpen(true);
            }}
            className="ak-transition inline-flex h-8 shrink-0 cursor-pointer items-center gap-1.5 rounded-md px-2.5"
            style={{
              fontSize: 13,
              backgroundColor: "var(--a-surface)",
              border: "1px solid var(--a-accent)",
              color: "var(--a-accent)",
            }}
          >
            <Download aria-hidden="true" size={14} />
            <span>{t("header.install")}</span>
          </button>
          <button
            type="button"
            disabled={loading}
            onClick={() => {
              dismissError();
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
            <span>{t("header.history")}</span>
          </button>
          <button
            type="button"
            disabled={loading}
            aria-label={t("header.settings")}
            data-testid="open-settings"
            onClick={() => {
              dismissError();
              setSettingsOpen(true);
            }}
            className="ak-settings-btn ak-transition inline-flex h-8 w-8 shrink-0 cursor-pointer items-center justify-center rounded-md"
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
      {(offline || rateLimited || interruption || privilege || wingetErrorText || toolErrorText || indexNotice || errorMsg || settled) && (
        <div className="shrink-0 space-y-px">
          {settled && (
            <div
              role="status"
              data-testid="settled-banner"
              className="flex flex-wrap items-center gap-2 px-4 py-2"
              style={{
                backgroundColor: settled.updated ? "var(--a-accent-soft)" : "var(--a-banner-bg)",
                borderBottom: `1px solid ${settled.updated ? "var(--a-accent)" : "var(--a-banner-border)"}`,
                fontSize: 13,
              }}
            >
              {settled.updated ? (
                <CheckCircle2 aria-hidden="true" size={14} className="shrink-0" style={{ color: "var(--a-accent)" }} />
              ) : (
                <AlertTriangle aria-hidden="true" size={14} className="shrink-0" style={{ color: "var(--a-recent)" }} />
              )}
              <span className="min-w-0 flex-1 basis-60 break-words">{messageText(settled.message_i18n, settled.message)}</span>
              <ActionButton small onClick={() => setSettled(null)}>
                {t("common.close")}
              </ActionButton>
            </div>
          )}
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
                  {snapshot ? t("banner.offline", { time: lastCheckedText }) : t("banner.offline_first")}
                </span>
              </span>
            </div>
          )}
          {rateLimited && (
            <div
              role="status"
              className="flex items-start gap-2 px-4 py-2"
              style={{
                backgroundColor: "var(--a-banner-bg)",
                borderBottom: "1px solid var(--a-banner-border)",
                fontSize: 13,
              }}
            >
              <AlertTriangle aria-hidden="true" size={14} className="mt-0.5 shrink-0" style={{ color: "var(--a-recent)" }} />
              <span className="min-w-0 break-words">
                {t("banner.rate_limited", {
                  count: limited.length,
                  time: formatTimeShort(limited.map((a) => a.check_meta.rate_limit_reset_at).sort().at(-1)),
                  command: "gh auth login",
                })}
              </span>
            </div>
          )}
          {interruption && (
            <div
              role="status"
              data-testid="interrupted-banner"
              className="flex flex-wrap items-center gap-2 px-4 py-2"
              style={{
                backgroundColor: "var(--a-banner-bg)",
                borderBottom: "1px solid var(--a-banner-border)",
                fontSize: 13,
              }}
            >
              <AlertTriangle aria-hidden="true" size={14} className="mt-0.5 shrink-0" style={{ color: "var(--a-recent)" }} />
              <span className="min-w-0 flex-1 basis-60 break-words">
                {t("banner.interrupted", {
                  name: interruption.app_name,
                  message: messageText(interruption.message_i18n, interruption.message),
                })}
              </span>
              {interruptedApp && (
                <ActionButton
                  small
                  onClick={() => {
                    revealApp(interruptedApp);
                    setMobileDetailOpen(true);
                  }}
                >
                  {t("banner.show_app")}
                </ActionButton>
              )}
              <ActionButton small onClick={() => setInterruption(null)}>
                {t("common.close")}
              </ActionButton>
            </div>
          )}
          {privilege && (
            <div
              role="status"
              data-testid="privilege-banner"
              className="flex items-start gap-2 px-4 py-2"
              style={{
                backgroundColor: "var(--a-banner-bg)",
                borderBottom: "1px solid var(--a-banner-border)",
                fontSize: 13,
              }}
            >
              <AlertTriangle aria-hidden="true" size={14} className="mt-0.5 shrink-0" style={{ color: "var(--a-recent)" }} />
              <span className="min-w-0 break-words">
                {t(privilege === "admin" ? "banner.running_as_admin" : "update.other_account_banner")}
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
              <span className="min-w-0 flex-1 break-words">{toolErrorText}</span>
            </div>
          )}
          {indexNotice && (
            <div
              role="status"
              data-testid="index-banner"
              className="flex flex-wrap items-center gap-2 px-4 py-2"
              style={{
                backgroundColor: "var(--a-banner-bg)",
                borderBottom: "1px solid var(--a-banner-border)",
                fontSize: 13,
              }}
            >
              <AlertTriangle aria-hidden="true" size={14} style={{ color: "var(--a-recent)" }} />
              <span className="min-w-0 flex-1 basis-60 break-words">{indexNotice}</span>
              <button
                type="button"
                disabled={busy || checking}
                onClick={() => void handleRefreshIndex()}
                className="h-7 shrink-0 cursor-pointer rounded-md px-2.5 disabled:opacity-50"
                style={{
                  fontSize: 12,
                  backgroundColor: "var(--a-surface)",
                  border: "1px solid var(--a-border-strong)",
                  color: "var(--a-ink)",
                }}
              >
                {t("action.refresh_index")}
              </button>
            </div>
          )}
          {wingetErrorText && (
            <div
              role="alert"
              className="flex items-start gap-2 px-4 py-2"
              style={{
                backgroundColor: "var(--a-error-bg)",
                borderBottom: "1px solid var(--a-error-border)",
                fontSize: 13,
              }}
            >
              <AlertTriangle aria-hidden="true" size={14} className="mt-0.5 shrink-0" style={{ color: "var(--a-check)" }} />
              <span className="min-w-0 break-words">
                {snapshot?.winget_error_i18n?.code === "winget_not_installed" ? wingetErrorText : t("banner.winget_failed", { reason: wingetErrorText })}
              </span>
            </div>
          )}
          {earlierText && (
            <div
              role="status"
              data-testid="earlier-banner"
              className="flex items-start gap-2 px-4 py-2"
              style={{
                backgroundColor: "var(--a-banner-bg)",
                borderBottom: "1px solid var(--a-banner-border)",
                fontSize: 13,
              }}
            >
              <AlertTriangle aria-hidden="true" size={14} className="mt-0.5 shrink-0" style={{ color: "var(--a-recent)" }} />
              <span className="min-w-0 break-words">{earlierText}</span>
            </div>
          )}
          {errorMsg && !errorInDialog && (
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
                {t("common.close")}
              </button>
            </div>
          )}
        </div>
      )}

      {/* 불러오는 중 */}
      {loading ? (
        <main className="flex flex-1 flex-col items-center justify-center gap-3 p-6">
          <progress aria-label={t("list.loading_label")} className="ak-progress h-2 w-56" />
          <p className="m-0" style={{ fontSize: 14, color: "var(--a-ink-muted)" }}>
            {t("list.loading")}
          </p>
        </main>
      ) : view === "discover" ? (
        <DiscoverView
          snapshot={snapshot}
          query={discoverQuery}
          filter={discoverFilter}
          onFilter={setDiscoverFilter}
          onClearQuery={() => setDiscoverQuery("")}
          onInstall={(item) => {
            dismissError();
            setInstallPreset({ repo: item.repo, repoId: item.repo_id });
            setInstallOpen(true);
          }}
          onShowApp={showApp}
        />
      ) : (!snapshot || snapshot.apps.length === 0) && checking ? (
        <main className="flex flex-1 flex-col items-center justify-center gap-3 p-6 text-center">
          <progress aria-label={t("list.first_checking")} className="ak-progress h-2 w-56" />
          <p role="status" className="m-0" style={{ fontSize: 14 }}>
            {t("list.first_checking")}
          </p>
          <p className="m-0" style={{ fontSize: 13, color: "var(--a-ink-muted)" }}>
            {t("list.first_checking_hint")}
          </p>
        </main>
      ) : !snapshot || snapshot.apps.length === 0 ? (
        <main className="flex flex-1 flex-col items-center justify-center gap-3 p-6 text-center">
          <h2 className="m-0 font-semibold" style={{ fontSize: 16 }}>
            {t("list.never_checked")}
          </h2>
          <p className="m-0 max-w-xl text-balance" style={{ fontSize: 14, color: "var(--a-ink-muted)" }}>
            {t("list.never_checked_hint")}
          </p>
          <p className="m-0 max-w-xl text-balance" style={{ fontSize: 13, color: "var(--a-ink-muted)" }}>
            {t("list.first_privacy")}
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
            <span>{t("header.check")}</span>
          </button>
        </main>
      ) : (
        <main
          className="ak-workspace min-h-0 flex-1"
          data-detail-open={mobileDetailOpen ? "true" : "false"}
        >
          {/* 좌측: 출처 탭 + 고정 머리글 묶음 목록 */}
          <section
            aria-label={t("list.label")}
            className="ak-list-pane flex min-h-0 flex-col"
            style={{ backgroundColor: "var(--a-surface)" }}
          >
            {/* 출처별 필터 탭 · 영향별 필터 */}
            <div
              className="ak-list-filters shrink-0"
              style={{
                backgroundColor: "var(--a-surface)",
                borderBottom: "1px solid var(--a-border)",
              }}
            >
            <div
              role="tablist"
              aria-label={t("list.source_filter")}
              className="flex flex-wrap items-center gap-1"
            >
              {SOURCE_TABS.filter((tab) => tab.key !== (linux ? "winget" : "system")).map((tab) => {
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
                    <span>{t(tab.label)}</span>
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
              {/* 출처 모름 탭은 서명 상태로 정렬하므로 고르는 칸이 없다. */}
              {sourceFilter !== "unknown_origin" && (
                <div className="ak-list-tools">
                  <ImpactFilter counts={impactCounts} active={impactFilter} onChange={setImpactFilter} />
                  <label className="ak-sort">
                    <span style={{ color: "var(--a-ink-subtle)" }}>{t("sort.label")}</span>
                    <select data-testid="sort" className="ak-select" value={sortKey} onChange={(e) => changeSort(parseSort(e.target.value))}>
                      {SORT_KEYS.map((key) => (
                        <option key={key} value={key}>
                          {t(`sort.${key}`)}
                        </option>
                      ))}
                    </select>
                  </label>
                </div>
              )}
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
                        {batchProgress
                          ? messageText(batchProgress.message_i18n, batchProgress.message)
                          : t("suggest.progress", {
                              current: Math.max(1, suggestDoneCount),
                              total: Math.max(1, suggestEligibleCount),
                            })}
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
                        {t("common.cancel")}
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
                      className="ak-progress h-1.5 w-full"
                    />
                  </div>
                ) : suggestPendingCount > 0 ? (
                  <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-2">
                    <div className="min-w-0 flex-1">
                      <div className="font-semibold tabular-nums">
                        {t("suggest.pending", { count: suggestPendingCount })}
                      </div>
                      <p
                        className="m-0 mt-0.5 break-words"
                        style={{ fontSize: 12, color: "var(--a-ink-muted)" }}
                      >
                        {t("suggest.privacy")}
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
                          {t("suggest.review_count", { count: strongReviewApps.length })}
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
                        {suggestDoneCount > 0 ? t("suggest.continue") : t("suggest.start")}
                      </button>
                    </div>
                  </div>
                ) : (
                  <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-2">
                    <div className="min-w-0 flex-1">
                      <div className="font-semibold tabular-nums">
                        {t("suggest.review_ready", { count: strongReviewApps.length })}
                      </div>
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
                        {t("suggest.again")}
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
                        {t("suggest.review")}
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
                      {t("unknown_origin.heading", { count: unknownOriginData.shown.length })}
                    </div>
                    <p
                      className="m-0 mt-0.5 tabular-nums"
                      style={{ fontSize: 12, color: "var(--a-ink-muted)" }}
                    >
                      {t("unknown_origin.counts", {
                        unsigned: unknownOriginData.unsigned,
                        unchecked: unknownOriginData.unchecked,
                        signed: unknownOriginData.signed,
                      })}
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
                                    <span className="break-words font-medium" style={{ fontSize: 14 }}>
                                      {item.name}
                                    </span>
                                    {!linux && <span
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
                                    </span>}
                                    {hasCand && (
                                      <span
                                        className="rounded px-1.5 py-0.5 font-medium whitespace-nowrap"
                                        style={{
                                          fontSize: 11,
                                          backgroundColor: "var(--a-accent-soft)",
                                          color: "var(--a-accent)",
                                        }}
                                      >
                                        {t("unknown_origin.has_candidates")}
                                      </span>
                                    )}
                                  </div>
                                  <div
                                    className="break-words"
                                    style={{ fontSize: 12, color: "var(--a-ink-muted)" }}
                                  >
                                    {item.publisher || t("unknown_origin.publisher_unknown")}
                                    {item.note ? ` · ${t("unknown_origin.note", { note: item.note })}` : ""}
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
                                  {t("unknown_origin.link")}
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
                                  {t("unknown_origin.note_button")}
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
                                  {t("unknown_origin.hide")}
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
                      {t("unknown_origin.empty")}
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
                        {t("unknown_origin.excluded", {
                          count: unknownOriginData.ruleExcludedItems.length,
                          game: unknownOriginData.counts.game,
                          driver: unknownOriginData.counts.driver,
                          system_component: unknownOriginData.counts.system_component,
                        })}
                      </summary>
                      <ul className="m-0 list-none p-0">
                        {unknownOriginData.ruleExcludedItems.map(({ app: ex, reason }) => (
                          <li
                            key={ex.id}
                            className="flex items-center justify-between gap-2 px-4 py-2"
                            style={{ borderTop: "1px solid var(--a-border)", fontSize: 13 }}
                          >
                            <div className="min-w-0 flex-1">
                              <div className="break-words">{ex.name}</div>
                              <div
                                className="break-words"
                                style={{ fontSize: 12, color: "var(--a-ink-subtle)" }}
                              >
                                {ex.publisher || t("unknown_origin.publisher_unknown")}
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
                              {t(`exclusion.${reason}`)}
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
                        {t("unknown_origin.hidden", { count: unknownOriginData.hiddenItems.length })}
                      </summary>
                      <ul className="m-0 list-none p-0">
                        {unknownOriginData.hiddenItems.map(({ app: hd }) => (
                          <li
                            key={hd.id}
                            className="flex items-center justify-between gap-2 px-4 py-2"
                            style={{ borderTop: "1px solid var(--a-border)", fontSize: 13 }}
                          >
                            <span className="min-w-0 flex-1 break-words">{hd.name}</span>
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
                              {t("unknown_origin.show_again")}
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
                const flat = group.status === "flat";
                const isOpen = group.status === "flat" || isGroupOpen(group.status);
                /** "모두 선택"은 업데이트가 있는 항목만 고른다. */
                const selectable = flat ? group.items.filter((a) => a.status === "outdated") : group.items;
                const selectAll =
                  (flat || group.status === "outdated") && isOpen ? selectAllTargets(selectable, activeImpacts) : null;
                return (
                  <div key={group.status}>
                    <div
                      className="sticky top-0 z-10 flex h-9 w-full items-center justify-between px-4"
                      style={{
                        backgroundColor: "var(--a-surface-subtle)",
                        borderBottom: "1px solid var(--a-border)",
                        columnGap: 12,
                      }}
                    >
                      {group.status === "flat" ? (
                        <span className="flex-1 tabular-nums" style={{ fontSize: 13, color: "var(--a-ink-muted)", fontWeight: 600 }}>
                          {t("sort.count", { count: group.items.length })}
                        </span>
                      ) : (
                      <button
                        type="button"
                        aria-expanded={isOpen}
                        onClick={() => toggleGroup(group.status as AppStatus)}
                        className="ak-transition flex h-full flex-1 cursor-pointer items-center gap-1.5 whitespace-nowrap border-0 bg-transparent p-0 text-left [&>svg]:shrink-0"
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
                        <span>{t(`status.${group.status}`)}</span>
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
                            {t("group.expand")}
                          </span>
                        )}
                      </button>
                      )}
                      {selectAll && selectAll.removesFirstExcluded > 0 && (
                        <span
                          data-testid="removes-first-excluded-note"
                          title={t("group.removes_first_reason")}
                          className="min-w-0 truncate tabular-nums font-normal"
                          style={{ fontSize: 12, color: "var(--a-check)" }}
                        >
                          {t("group.removes_first_excluded", { count: selectAll.removesFirstExcluded })}
                        </span>
                      )}
                      {selectAll && selectAll.highExcluded > 0 && (
                        <span
                          data-testid="when-needed-excluded-note"
                          title={t("group.high_reason")}
                          className="inline-flex min-w-0 items-center gap-1 tabular-nums font-normal"
                          style={{ fontSize: 12, color: "var(--a-risk-when-fg)" }}
                        >
                          <span className="inline-flex shrink-0">
                            <RiskGlyph tier="when_needed" size={11} />
                          </span>
                          <span className="truncate">
                            {t("group.high_excluded", { count: selectAll.highExcluded })}
                          </span>
                        </span>
                      )}
                      {selectAll && selectAll.ids.length > 0 && (
                        <SelectAllBox
                          state={selectAllState(selectable, selectAll.ids, selectedUpdateIds)}
                          count={selectAll.ids.length}
                          onToggle={() =>
                            setSelectedUpdateIds((prev) => toggleSelectAll(selectable, selectAll.ids, prev))
                          }
                        />
                      )}
                    </div>

                    {isOpen && (
                      <ul className="m-0 list-none p-0">
                        {group.items.map((item) => {
                          const active = selected?.id === item.id;
                          const changeLabel = repoChangeLabel(item);
                          const isProtected = Boolean(item.protected);
                          const isSelectable = item.status === "outdated" || item.status === "recent";
                          const block = isSelectable ? selectBlock(item) : null;
                          const bundle = isRuntimeBundle(item);
                          const previousFirst = isSelectable && !block && item.winget?.available_version ? item.winget.upgrade_behavior : null;
                          const showRisk =
                            !bundle &&
                            (activeImpacts.length > 0 ||
                            item.status === "outdated" ||
                            item.status === "recent" ||
                            item.status === "needs_check" ||
                            item.status === "up_to_date");
                          const riskInfo = getAppRisk(item);
                          const riskColors = riskTierColors(riskInfo.tier);
                          return (
                            <li
                              key={item.id}
                              className="ak-row relative flex min-h-11 items-center"
                              data-active={active ? "true" : "false"}
                              style={{ borderBottom: "1px solid var(--a-border)" }}
                            >
                              {isSelectable ? (
                                <SelectCell
                                  app={item}
                                  checked={selectedUpdateIds.includes(item.id)}
                                  onToggle={() => toggleUpdateSelection(item.id)}
                                />
                              ) : (
                                // 확인란이 없는 묶음도 아이콘과 이름의 세로줄을 맞춘다.
                                <span aria-hidden="true" className="ak-row-check" />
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
                                data-dates={sortKey === "date" ? "" : undefined}
                                className="ak-transition ak-row-btn relative min-h-11 min-w-0 flex-1 cursor-pointer py-1.5 pl-1.5 pr-4 text-left"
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
                                {/* 영향 이름표가 없는 행은 이름이 그 칸까지 쓴다. */}
                                <span
                                  className={`ak-col-name flex min-w-0 flex-wrap items-center gap-x-1.5 gap-y-0.5 ${showRisk ? "" : "col-span-2"}`}
                                >
                                  {flat && (
                                    <span role="img" data-testid="row-status" aria-label={t(`status.${item.status}`)} title={t(`status.${item.status}`)} className="inline-flex shrink-0">
                                      <StatusGlyph status={item.status} size={13} />
                                    </span>
                                  )}
                                  <span
                                    className="max-w-full min-w-0 break-words font-medium"
                                    style={{ fontSize: 14 }}
                                  >
                                    {item.name}
                                  </span>
                                  <PinTag app={item} />
                                  {item.security?.fixed_by_update && item.pin?.state !== "security_fix" && (
                                    <span
                                      data-testid="security-fix-badge"
                                      className="inline-flex max-w-full items-center gap-0.5 rounded px-1.5 py-0.5 font-medium"
                                      style={{
                                        fontSize: 11,
                                        backgroundColor: "var(--a-error-bg)",
                                        color: "var(--a-check)",
                                      }}
                                    >
                                      <ShieldAlert aria-hidden="true" size={11} />
                                      <span>{t("row.security_fix")}</span>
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
                                      <span>{t("common.dont_overwrite")}</span>
                                    </span>
                                  )}
                                  {needsOwnUpdate(block) && (
                                    <span data-testid="manual-badge" title={t(`row.block.${block}`)} className="ak-tag">
                                      {t("row.badge.manual")}
                                    </span>
                                  )}
                                  {filesMissing(item) && (
                                    <span data-testid="missing-files-badge" className="ak-tag" style={{ color: "var(--a-check)", borderColor: "var(--a-error-border)" }}>
                                      {t("row.badge.missing_files")}
                                    </span>
                                  )}
                                  {removesPrevious(previousFirst) && (
                                    <span data-testid="removes-first-badge" title={t("group.removes_first_reason")} className="ak-tag">
                                      {t(previousFirst === "uninstall_previous" ? "row.badge.removes_first" : "row.badge.may_remove_first")}
                                    </span>
                                  )}
                                  {item.disambiguator && (
                                    <span
                                      className="min-w-0 break-all"
                                      style={{ fontSize: 12, color: "var(--a-ink-subtle)" }}
                                    >
                                      {messageText(item.disambiguator_i18n, item.disambiguator)}
                                    </span>
                                  )}
                                  {item.earlier_result_at && (
                                    <span data-testid="row-earlier" className="min-w-0 break-words" style={{ fontSize: 12, color: "var(--a-recent)" }}>
                                      {t("row.earlier_result")} <span className="inline-block max-w-full">{formatDateTime(item.earlier_result_at)}</span>
                                    </span>
                                  )}
                                  {changeLabel && (
                                    <span
                                      className="inline-flex max-w-full items-center gap-1 font-medium"
                                      style={{ fontSize: 13, color: "var(--a-recent)" }}
                                    >
                                      <AlertTriangle aria-hidden="true" size={12} className="shrink-0" />
                                      <span className="min-w-0 break-words">{changeLabel}</span>
                                    </span>
                                  )}
                                </span>
                                {showRisk && (
                                  <span data-col="risk" className="ak-col-risk">
                                    <span
                                      className="inline-flex max-w-full items-center gap-1 rounded px-1.5 py-0.5 font-medium whitespace-nowrap"
                                      style={{
                                        fontSize: 11,
                                        backgroundColor: riskColors.bg,
                                        color: riskColors.fg,
                                      }}
                                      title={riskReasonText(riskInfo)}
                                    >
                                      <RiskGlyph tier={riskInfo.tier} size={11} />
                                      <span className="truncate">{riskTierLabel(riskInfo.tier, riskInfo.unclassified)}</span>
                                      {riskInfo.source === "user" && <span>{t("row.set_by_user")}</span>}
                                    </span>
                                  </span>
                                )}
                                <span
                                  data-col="source"
                                  className="ak-col-source"
                                  style={{ fontSize: 13, color: "var(--a-ink-subtle)" }}
                                >
                                  {t(`management.${item.management}`)}
                                </span>
                                <span data-col="version" className="ak-col-ver">
                                  {bundle ? (
                                    <span style={{ fontSize: 13, color: "var(--a-ink-subtle)" }}>{runtimeCount(item)}</span>
                                  ) : (
                                  <VersionDiff
                                    manual={needsOwnUpdate(block) || block === "pinned" || block === "itself"}
                                    installedRaw={item.installed_version_raw}
                                    installedDisplay={item.installed_version_display}
                                    latestRaw={item.latest_version_raw}
                                    latestDisplay={item.latest_version_display}
                                    status={item.status}
                                    fileVersion={fileBasedVersion(item)}
                                  />
                                  )}
                                </span>
                                <span
                                  data-col="age"
                                  className="ak-col-age tabular-nums"
                                  style={{ fontSize: 13, color: "var(--a-ink-subtle)" }}
                                >
                                  {sortKey === "date"
                                    ? formatDateShort(item.installed_at || item.first_seen_at) || "—"
                                    : formatAgeDays(item.release?.age_days ?? item.package?.age_days)}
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

              {/* Downloads에 남은 설치 파일과 이전 파일. 업데이트 묶음과 개수에 넣지 않는다. */}
              {received.length > 0 && (
                <div>
                  <button
                    type="button"
                    aria-expanded={receivedOpen}
                    onClick={() => toggleGroup("received")}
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
                      {receivedOpen ? (
                        <ChevronDown aria-hidden="true" size={14} />
                      ) : (
                        <ChevronRight aria-hidden="true" size={14} />
                      )}
                      <FolderDown aria-hidden="true" size={14} />
                      <span>{t("received.title")}</span>
                      <span className="tabular-nums font-normal" style={{ color: "var(--a-ink-subtle)" }}>
                        {received.length}
                      </span>
                    </span>
                    {!receivedOpen && (
                      <span className="font-normal" style={{ color: "var(--a-ink-subtle)" }}>
                        {t("group.expand")}
                      </span>
                    )}
                  </button>
                  {receivedOpen && (
                    <>
                      <p
                        className="m-0 px-4 py-2"
                        style={{
                          fontSize: 12,
                          color: "var(--a-ink-muted)",
                          borderBottom: "1px solid var(--a-border)",
                        }}
                      >
                        {t("received.hint")}
                      </p>
                      <ul className="m-0 list-none p-0">
                        {received.map((item) => {
                          const active = selected?.id === item.id;
                          const path = item.executable_path ?? "";
                          return (
                            <li
                              key={item.id}
                              className="ak-row"
                              data-active={active ? "true" : "false"}
                              style={{ borderBottom: "1px solid var(--a-border)" }}
                            >
                              <button
                                type="button"
                                data-app-id={item.id}
                                aria-current={active ? "true" : undefined}
                                onClick={() => {
                                  setSelectedId(item.id);
                                  if (window.innerWidth < 840) setMobileDetailOpen(true);
                                }}
                                className="flex w-full min-w-0 cursor-pointer items-center gap-2.5 border-0 bg-transparent py-2 pl-10 pr-4 text-left"
                                style={{ color: "var(--a-ink)", fontSize: 13 }}
                              >
                                <AppIcon name={item.name} dataUri={icons[item.id]} size={22} />
                                <span className="min-w-0 flex-1">
                                  <span className="block break-words font-medium">{item.name}</span>
                                  <span
                                    className="block break-all"
                                    style={{ fontSize: 12, color: "var(--a-ink-subtle)" }}
                                  >
                                    {path.slice(path.lastIndexOf("\\") + 1)}
                                  </span>
                                </span>
                                <span
                                  className="shrink-0 text-right tabular-nums"
                                  style={{ fontSize: 12, color: "var(--a-ink-muted)" }}
                                >
                                  {formatVersionForUi(item.installed_version_raw, item.installed_version_display)}
                                </span>
                              </button>
                            </li>
                          );
                        })}
                      </ul>
                    </>
                  )}
                </div>
              )}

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
                        <span>{t("archives.title")}</span>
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
                          {t("group.expand")}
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
                                <div className="break-words font-medium">{arch.file_name}</div>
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
                                  <span>{t("archives.open_release")}</span>
                                </button>
                              )}
                            </li>
                          );
                        })}
                      </ul>
                    )}
                  </div>
                )}

              {grouped.length === 0 && (received.length === 0 || !receivedOpen) && (
                <div
                  role="status"
                  className="flex h-48 flex-col items-center justify-center gap-2 p-4 text-center"
                  style={{ color: "var(--a-ink-muted)", fontSize: 14 }}
                >
                  <span className="max-w-md break-words">
                    {activeImpacts.length === 0
                      ? t("list.empty")
                      : query.trim()
                        ? t("impact.empty_query", {
                            impacts: activeImpacts.map(impactLabel).join(" · "),
                            query: query.trim(),
                          })
                        : t("impact.empty", { impacts: activeImpacts.map(impactLabel).join(" · ") })}
                  </span>
                  {activeImpacts.length > 0 && (
                    <button
                      type="button"
                      onClick={() => setImpactFilter([])}
                      className="h-8 cursor-pointer rounded-md px-3"
                      style={{
                        fontSize: 13,
                        backgroundColor: "var(--a-surface)",
                        border: "1px solid var(--a-border-strong)",
                        color: "var(--a-ink)",
                      }}
                    >
                      {t("impact.clear")}
                    </button>
                  )}
                  <button
                    type="button"
                    onClick={() => {
                      setQuery("");
                      setSourceFilter("all");
                      setImpactFilter([]);
                    }}
                    className="cursor-pointer border-0 bg-transparent underline underline-offset-2"
                    style={{ fontSize: 13, color: "var(--a-accent)" }}
                  >
                    {t("list.reset_filter")}
                  </button>
                </div>
              )}
                </>
              )}
            </div>

            {/* 고른 것이 없어도 두어 업데이트를 시작하는 방법을 알린다. */}
            <div
              data-testid="run-bar"
              className="flex shrink-0 flex-wrap items-center justify-between gap-2 px-4 py-2.5"
              style={{
                backgroundColor: selectedUpdateIds.length > 0 ? "var(--a-row-active)" : "var(--a-surface)",
                borderTop: `1px solid ${selectedUpdateIds.length > 0 ? "var(--a-accent)" : "var(--a-border)"}`,
                fontSize: 13,
              }}
            >
              <div id="run-bar-status" className="flex min-w-0 flex-1 basis-52 flex-wrap items-center gap-x-3 gap-y-1">
                {selectedUpdateIds.length === 0 ? (
                  <span className="min-w-0 break-words" style={{ color: "var(--a-ink-muted)" }}>
                    {t(`selection.hint.${runBarHint(apps, visibleApps)}`)}
                  </span>
                ) : (
                  <>
                    <span className="tabular-nums font-semibold">
                      {t("selection.count", { count: selectedUpdateIds.length })}
                    </span>
                    {hiddenSelectedCount > 0 && (
                      <span data-testid="hidden-selection" className="tabular-nums" style={{ color: "var(--a-recent)" }}>
                        {t("selection.hidden", { count: hiddenSelectedCount })}
                      </span>
                    )}
                    <button type="button" onClick={() => setSelectedUpdateIds([])} className="ak-link" style={{ color: "var(--a-ink-muted)" }}>
                      {t("selection.clear")}
                    </button>
                  </>
                )}
              </div>
              <button
                type="button"
                disabled={busy || selectedUpdateIds.length === 0}
                aria-describedby="run-bar-status"
                onClick={() => void handleOpenUpdateConfirm()}
                className="ak-run-btn h-8 cursor-pointer rounded-md px-3.5 font-medium"
                style={{ fontSize: 13 }}
              >
                {busy ? t("common.checking") : t("selection.review")}
              </button>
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
              <span className="truncate" title={t("footer.keys")}>{t("footer.keys")}</span>
              {notice && (
                <span data-testid="notice" className="ml-auto min-w-0 truncate" title={notice} style={{ color: "var(--a-ink)" }}>
                  {notice}
                </span>
              )}
              {buildLabel && <BuildBadge label={buildLabel} />}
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
              checking={checking}
              previousValue={isPreviousValue(selected)}
              onUpdate={
                selected.itself && isUpdateRow(selected)
                  ? () => setSelfOpen(true)
                  : canUpdate(selected)
                    ? () => void handleOpenUpdateConfirm({}, [selected.id])
                    : null
              }
              setupActions={setupActions(selected)}
              block={isUpdateRow(selected) ? selectBlock(selected) : null}
              suggestLoading={suggestLoading}
              hasBackup={(backupsByApp[selected.id]?.length ?? 0) > 0}
              focusNoteSignal={focusNoteSignal}
              onBack={() => setMobileDetailOpen(false)}
              onOpenLinkDialog={() => {
                dismissError();
                setLinkDialogApp(selected);
              }}
              onSuggest={() => void handleSuggest(selected)}
              onConfirmCandidate={(repo) => void handleLinkRepo(selected, repo)}
              onUnlink={() => void handleUnlink(selected)}
              onToggleIgnore={() => void handleToggleIgnore(selected)}
              onToggleSkip={() => void handleToggleSkip(selected)}
              onToggleProtect={() => void handleToggleProtect(selected)}
              onSetPinned={(pinned) => void runChange(() => setPinned(selected.id, pinned), t(pinned ? "flash.pinned" : "flash.unpinned"))}
              onSwitchVersion={(version) => void handleOpenUpdateConfirm({}, [selected.id], { version })}
              onSetRiskOverride={(tier) => void handleSetRiskOverride(selected, tier)}
              onSaveNote={(note) => handleSaveNote(selected, note)}
              onToggleOriginHidden={() => void handleToggleOriginHidden(selected)}
              onUnregisterManual={() => void handleUnregisterManual(selected)}
              onRollback={() => void handleRollback(selected.id)}
              receivedShown={
                !selected.received_file &&
                Boolean(selected.downloads_file) &&
                (config.received_shown ?? []).includes(selected.canonical_key)
              }
              onSetReceivedShown={(shown) => void handleSetReceivedShown(selected, shown)}
              onOpenProgram={(id) => {
                const program = apps.find((a) => a.id === id);
                if (program) revealApp(program);
              }}
              onSetLinkPackage={(name) =>
                void runChange(
                  () => setLinkPackage(selected.id, name),
                  t("flash.package_set", { name: name ?? t("detail.tag_package_pick") }),
                )
              }
              onSetWingetId={(id) =>
                void runChange(
                  () => setWingetId(selected.id, id),
                  id ? t("flash.winget_linked", { id }) : t("flash.winget_unlinked"),
                )
              }
              onRefreshIndex={() => void handleRefreshIndex()}
              newer={newerEntry(selected, apps)}
              onUninstall={() => setUninstallApp(selected)}
              qaFindWinget={params.get("qaWinget") === "1"}
            />
          ) : (
            <aside
              className="ak-detail-pane flex items-center justify-center p-6"
              style={{ backgroundColor: "var(--a-bg)", color: "var(--a-ink-muted)", fontSize: 14 }}
            >
              {t("list.pick_app")}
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
            top: Math.min(contextMenu.y, window.innerHeight - 212),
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
              {t("common.open_release_page")}
            </button>
          )}
          {contextMenu.app.management !== "npm" && contextMenu.app.management !== "uv" && !isSystemManager(contextMenu.app.management) && (
            <button
              type="button"
              role="menuitem"
              onClick={() => {
                dismissError();
                setLinkDialogApp(contextMenu.app);
              }}
              className="flex h-8 w-full cursor-pointer items-center border-0 bg-transparent px-3 text-left"
              style={{ color: "var(--a-ink)" }}
            >
              {contextMenu.app.github ? t("action.change_repo") : t("action.link_repo")}
            </button>
          )}
          {canSkipVersion(contextMenu.app) && (
            <button
              type="button"
              role="menuitem"
              onClick={() => void handleToggleSkip(contextMenu.app)}
              className="flex h-8 w-full cursor-pointer items-center border-0 bg-transparent px-3 text-left"
              style={{ color: "var(--a-ink)" }}
            >
              {contextMenu.app.skipped_version ? t("action.unskip") : t("action.skip")}
            </button>
          )}
          <button
            type="button"
            role="menuitem"
            onClick={() => void handleToggleIgnore(contextMenu.app)}
            className="flex h-8 w-full cursor-pointer items-center border-0 bg-transparent px-3 text-left"
            style={{ color: "var(--a-ink)" }}
          >
            {contextMenu.app.ignored ? t("action.unignore") : t("action.ignore_app")}
          </button>
          <button
            type="button"
            role="menuitem"
            onClick={() => setUninstallApp(contextMenu.app)}
            className="flex h-8 w-full cursor-pointer items-center border-0 bg-transparent px-3 text-left"
            style={{ color: "var(--a-check)", borderTop: "1px solid var(--a-border)" }}
          >
            {t("action.uninstall")}
          </button>
        </div>
      )}

      <UpdateModal
        open={updateModalOpen}
        keepBackups={config.keep_backups ?? true}
        apps={apps}
        stage={updateStage}
        plan={updatePlan}
        excludedItems={confirmExcludedIds
          .map((id) => confirmItemCache[id])
          .filter((it): it is UpdatePlan["items"][number] => Boolean(it))}
        progress={updateProgress}
        runResult={updateRunResult}
        busy={busy}
        error={errorMsg}
        onDismissError={dismissError}
        onClose={() => {
          setUpdateModalOpen(false);
          setErrorMsg(null);
          setUpdateStage("confirm");
          setConfirmExcludedIds([]);
        }}
        onRefreshPlan={handleRefreshUpdatePlan}
        onExcludeItems={handleExcludeConfirmItems}
        onIncludeItem={handleIncludeConfirmItem}
        onProtectApp={async (appId, assetOverrides) => {
          const target = apps.find((a) => a.id === appId);
          if (target) await handleToggleProtect(target, assetOverrides);
        }}
        onExecute={handleExecuteUpdate}
        onCancelRun={async () => {
          await cancelUpdateRun();
        }}
        onRollback={handleRollback}
        rollbacks={rollbacks}
        onResume={(appIds) => handleOpenUpdateConfirm({}, appIds, { version: versionFor(appIds) })}
        restIds={updateRestIds}
        linux={linux}
        onContinueAsAdmin={(appIds, assetOverrides, restIds) =>
          handleOpenUpdateConfirm(assetOverrides, appIds, { forAdmin: true, restIds, version: versionFor(appIds) })
        }
        reportsOpen={reportsOpen}
        onDiagnose={(appId) => setDiagnosticsTarget({ appId })}
        onUninstall={setUninstallApp}
      />

      <UninstallDialog
        app={uninstallApp}
        onClose={() => setUninstallApp(null)}
        onExecute={handleUninstall}
        reportsOpen={reportsOpen}
        onDiagnose={(appId) => setDiagnosticsTarget({ appId })}
      />

      <HistoryDialog
        open={historyOpen}
        entries={historyEntries}
        backupsByApp={backupsByApp}
        busy={busy}
        error={errorMsg}
        onDismissError={dismissError}
        onClose={() => {
          setHistoryOpen(false);
          setErrorMsg(null);
        }}
        reportsOpen={reportsOpen}
        onDiagnose={(appId) => setDiagnosticsTarget({ appId })}
        onRollback={handleRollback}
        rollbacks={rollbacks}
      />

      <BatchReviewDialog
        open={reviewOpen}
        apps={strongReviewApps}
        remainingCount={suggestPendingCount}
        busy={busy}
        error={errorMsg}
        onDismissError={dismissError}
        onClose={() => {
          setReviewOpen(false);
          dismissError();
        }}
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
        submitError={errorMsg}
        onDismissError={dismissError}
        onClose={() => {
          setLinkDialogApp(null);
          dismissError();
        }}
        onSubmit={async (repo) => {
          if (linkDialogApp) await handleLinkRepo(linkDialogApp, repo);
        }}
      />

      <SettingsDialog
        open={settingsOpen}
        config={config}
        systemLanguage={systemLanguage}
        theme={theme}
        busy={busy}
        logDir={logDir}
        hidden={diagnosticsTarget !== null}
        error={errorMsg}
        onDismissError={dismissError}
        onDiagnose={() => setDiagnosticsTarget({})}
        onThemeChange={(next) => {
          setTheme(next);
          applyThemePreference(next);
        }}
        onClose={() => {
          setSettingsOpen(false);
          dismissError();
        }}
        onSave={handleSaveSettings}
        onRemoveBackups={handleRemoveBackups}
        onSelfUpdate={() => {
          setSettingsOpen(false);
          dismissError();
          setSelfOpen(true);
        }}
      />

      {buildLabel && (loading || !snapshot || snapshot.apps.length === 0) && (
        <div className="pointer-events-none fixed right-3 bottom-2">
          <BuildBadge label={buildLabel} />
        </div>
      )}

      <InstallDialog
        open={installOpen}
        preset={installPreset}
        linux={linux}
        progress={installProgress}
        onClose={() => setInstallOpen(false)}
        onFinished={({ snapshot: next, summary: counts }) => {
          if (next && counts) applyCheckResult({ snapshot: next, summary: counts });
          void refreshHistory();
        }}
        onReload={async () => {
          const { snapshot: next, summary: counts } = await loadInitialState();
          if (!next || !counts) return false;
          applyCheckResult({ snapshot: next, summary: counts });
          return true;
        }}
        onRunEnd={() => setInstallProgress(null)}
        onShowApp={showApp}
      />

      <SelfUpdateDialog open={selfOpen} progress={selfProgress} onClose={() => setSelfOpen(false)} onRunEnd={() => setSelfProgress(null)} />

      <DiagnosticsDialog target={diagnosticsTarget} onClose={() => setDiagnosticsTarget(null)} />

      <RegisterAppDialog
        open={registerOpen}
        initialPath={registerInitialPath}
        busy={busy}
        linux={linux}
        submitError={errorMsg}
        onDismissError={dismissError}
        onClose={() => {
          setRegisterOpen(false);
          setRegisterInitialPath("");
          dismissError();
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
            {t("drop.hint")}
          </div>
        </div>
      )}
    </div>
  );
}
