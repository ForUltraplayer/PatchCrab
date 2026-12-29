/**
 * @file api.ts
 * @brief Tauri IPC 브리지 및 헤드리스 검증용 읽기 전용 JSON 로더
 */
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWebview, type DragDropEvent } from "@tauri-apps/api/webview";
import { open } from "@tauri-apps/plugin-dialog";
import { browserLanguage, t } from "./i18n.ts";
import type {
  BackgroundStatus,
  BackupList,
  BatchLinkInput,
  BatchSuggestPayload,
  BatchSuggestProgress,
  CatalogView,
  CheckPayload,
  CloseOutcome,
  CloseProgress,
  DiagnosticsPreview,
  HistoryPayload,
  InitialPayload,
  InstallConsent,
  InstallPlan,
  InstallRequest,
  InstallRunPayload,
  InterruptedPayload,
  LanguageSetting,
  QaPayload,
  RegisterAppPayload,
  ReleaseListing,
  RemovedBackups,
  RepoInspection,
  RollbackPayload,
  RunningProcess,
  SelfUpdatePlan,
  SelfUpdateResult,
  SettledSelfUpdate,
  SetupStepInput,
  StoredBackup,
  SuggestPayload,
  UpdateExecuteOptions,
  UpdatePlan,
  UpdateProgressEvent,
  UpdateRunPayload,
  UpdateRunSummary,
  UpdateRiskTier,
  UninstallPayload,
  UninstallPlan,
  VersionRequest,
  WingetCandidateReport,
  WingetDescriptionUpdate,
} from "./types.ts";
import type { UiError } from "./uiErrors.ts";

export function isTauriRuntime(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

function getQaDataUrl(): string | null {
  const param = new URLSearchParams(window.location.search).get("qaData");
  if (!param) return null;
  // 동일 출처 경로만 허용해 외부 URL 로드를 차단한다.
  if (param.startsWith("/") && !param.startsWith("//")) {
    return param;
  }
  return null;
}

let cachedQaIcons: Record<string, string> | null = null;
let cachedQaExtras: {
  qaInstallProgress?: UpdateProgressEvent;
  qaSelfProgress?: UpdateProgressEvent;
  qaSettled?: SettledSelfUpdate;
  qaPlan?: UpdatePlan;
  qaProgress?: UpdateProgressEvent;
  qaRun?: UpdateRunSummary;
  qaHistory?: HistoryPayload;
  qaWinget?: WingetCandidateReport;
  qaUninstall?: Record<string, UninstallPlan>;
  qaClose?: QaPayload["qaClose"];
  qaInterrupted?: QaPayload["qaInterrupted"];
  qaDiagnostics?: DiagnosticsPreview;
  qaBackups?: BackupList;
  qaBackupSizes?: Record<string, number>;
  qaCatalog?: CatalogView;
} = {};

export function getQaExtras() {
  return cachedQaExtras;
}

export async function loadInitialState(): Promise<InitialPayload> {
  if (isTauriRuntime()) {
    return invoke<InitialPayload>("load_initial_state");
  }
  const qaUrl = getQaDataUrl();
  if (qaUrl) {
    const resp = await fetch(qaUrl);
    if (!resp.ok) {
      throw new Error(t("qa.load_failed", { status: String(resp.status) }));
    }
    const data = (await resp.json()) as QaPayload;
    cachedQaIcons = data.icons ?? {};
    cachedQaExtras = {
      qaInstallProgress: data.qaInstallProgress,
      qaSelfProgress: data.qaSelfProgress,
      qaSettled: data.qaSettled,
      qaPlan: data.qaPlan,
      qaProgress: data.qaProgress,
      qaRun: data.qaRun,
      qaHistory: data.qaHistory,
      qaWinget: data.qaWinget,
      qaUninstall: data.qaUninstall,
      qaClose: data.qaClose,
      qaInterrupted: data.qaInterrupted,
      qaDiagnostics: data.qaDiagnostics,
      qaBackups: data.qaBackups,
      qaBackupSizes: data.qaBackupSizes,
      qaCatalog: data.qaCatalog,
    };
    return {
      language: browserLanguage(),
      system_language: browserLanguage(),
      running_as_admin: data.running_as_admin ?? false,
      other_account: data.other_account ?? false,
      reports_open: data.reports_open ?? false,
      log_dir: data.platform === "linux" ? "~/.local/share/patchcrab/logs" : "%LOCALAPPDATA%\\PatchCrab\\logs",
      is_official_release: !data.build_label,
      build_label: data.build_label ?? "",
      platform: data.platform ?? "windows",
      config: data.config,
      snapshot: data.snapshot,
      summary: data.summary,
    };
  }
  return {
    language: browserLanguage(),
    system_language: browserLanguage(),
    running_as_admin: false,
    other_account: false,
    reports_open: false,
    log_dir: "%LOCALAPPDATA%\\PatchCrab\\logs",
    is_official_release: true,
    build_label: "",
    platform: "windows",
    config: {
      schema_version: "2.0",
      min_release_age_days: 3,
      include_prerelease: false,
      portable_dirs: [],
      links: {},
      unlinked: [],
      ignored: [],
      skipped_versions: {},
    },
    snapshot: null,
    summary: null,
  };
}

export async function recoverInterrupted(): Promise<InterruptedPayload | null> {
  if (!isTauriRuntime()) return null;
  return invoke<InterruptedPayload | null>("recover_interrupted");
}

/** 새 실행을 시작하기 전에 도중에 꺼진 실행을 확인했을 때 온다. */
export async function listenInterrupted(handler: (found: InterruptedPayload) => void): Promise<UnlistenFn> {
  if (!isTauriRuntime()) return () => {};
  return listen<InterruptedPayload>("run-interrupted", (event) => {
    handler(event.payload);
  });
}

/** 기록하지 못한 오류를 다시 오류로 만들지 않는다. */
export function reportUiError(error: UiError): void {
  if (isTauriRuntime()) invoke("report_ui_error", { ...error }).catch(() => {});
}

export async function getProblemText(appId: string): Promise<string> {
  if (!isTauriRuntime()) throw new Error(t("desktop_only.check"));
  return invoke<string>("problem_text", { appId });
}

export async function previewDiagnostics(appId?: string): Promise<DiagnosticsPreview> {
  if (!isTauriRuntime()) {
    if (cachedQaExtras.qaDiagnostics) return cachedQaExtras.qaDiagnostics;
    throw new Error(t("desktop_only.check"));
  }
  return invoke<DiagnosticsPreview>("preview_diagnostics", { appId: appId ?? null });
}

/** 저장 창을 띄우고 저장한 경로를 돌려준다. 취소하면 `null`이다. */
export async function saveDiagnostics(): Promise<string | null> {
  if (!isTauriRuntime()) throw new Error(t("desktop_only.check"));
  return invoke<string | null>("save_diagnostics");
}

export async function openDiagnosticsFolder(): Promise<void> {
  if (!isTauriRuntime()) throw new Error(t("desktop_only.check"));
  await invoke("open_diagnostics_folder");
}

/** 열 폴더의 경로는 화면이 넘기지 않고 앱이 기록과 목록에서 찾는다. */
export async function openAppFolder(appId: string, leftover: boolean): Promise<void> {
  if (!isTauriRuntime()) throw new Error(t("desktop_only.check"));
  await invoke("open_app_folder", { appId, leftover });
}

export async function openReportPage(code?: string): Promise<void> {
  if (!isTauriRuntime()) throw new Error(t("desktop_only.check"));
  await invoke("open_report_page", { code: code ?? null });
}

export async function runCheck(
  force: boolean,
  rescan: boolean,
  onlyId?: string,
): Promise<CheckPayload> {
  if (!isTauriRuntime()) {
    throw new Error(t("desktop_only.check"));
  }
  return invoke<CheckPayload>("run_check", {
    force,
    rescan,
    onlyId: onlyId ?? null,
  });
}

export async function getAppIcons(appIds: string[]): Promise<Record<string, string>> {
  if (appIds.length === 0) return {};
  if (isTauriRuntime()) {
    return invoke<Record<string, string>>("get_app_icons", { appIds });
  }
  if (cachedQaIcons) {
    return Object.fromEntries(
      appIds
        .filter((id) => cachedQaIcons && id in cachedQaIcons)
        .map((id) => [id, cachedQaIcons![id]]),
    );
  }
  return {};
}

export async function suggestRepos(appId: string): Promise<SuggestPayload> {
  if (!isTauriRuntime()) {
    throw new Error(t("desktop_only.check"));
  }
  return invoke<SuggestPayload>("suggest_repos", { appId });
}

export async function runBatchSuggest(force: boolean): Promise<BatchSuggestPayload> {
  if (!isTauriRuntime()) {
    throw new Error(t("desktop_only.check"));
  }
  return invoke<BatchSuggestPayload>("run_batch_suggest", { force });
}

export async function cancelBatchSuggest(): Promise<boolean> {
  if (!isTauriRuntime()) return false;
  return invoke<boolean>("cancel_batch_suggest");
}

export async function listenBatchSuggestProgress(
  handler: (progress: BatchSuggestProgress) => void,
): Promise<UnlistenFn> {
  if (!isTauriRuntime()) return () => {};
  return listen<BatchSuggestProgress>("batch-suggest-progress", (event) => {
    handler(event.payload);
  });
}

export async function linkReposBatch(links: BatchLinkInput[]): Promise<CheckPayload> {
  if (!isTauriRuntime()) {
    throw new Error(t("desktop_only.check"));
  }
  return invoke<CheckPayload>("link_repos_batch", { links });
}

export async function linkRepo(appId: string, repo: string): Promise<CheckPayload> {
  if (!isTauriRuntime()) {
    throw new Error(t("desktop_only.check"));
  }
  return invoke<CheckPayload>("link_repo", { appId, repo });
}

export async function unlinkRepo(appId: string): Promise<CheckPayload> {
  if (!isTauriRuntime()) {
    throw new Error(t("desktop_only.check"));
  }
  return invoke<CheckPayload>("unlink_repo", { appId });
}

export async function setIgnored(appId: string, ignored: boolean): Promise<CheckPayload> {
  if (!isTauriRuntime()) {
    throw new Error(t("desktop_only.check"));
  }
  return invoke<CheckPayload>("set_ignored", { appId, ignored });
}

export async function setSkippedVersion(
  appId: string,
  skipVersion: string | null,
): Promise<CheckPayload> {
  if (!isTauriRuntime()) {
    throw new Error(t("desktop_only.check"));
  }
  return invoke<CheckPayload>("set_skipped_version", { appId, skipVersion });
}

export async function updateSettings(
  minReleaseAgeDays: number,
  includePrerelease: boolean,
  portableDirs: string[],
  showDownloadArchives?: boolean,
  backupMaxCount?: number,
  backupMaxMb?: number,
  keepBackups?: boolean,
  language?: LanguageSetting,
): Promise<InitialPayload> {
  if (!isTauriRuntime()) {
    throw new Error(t("desktop_only.check"));
  }
  return invoke<InitialPayload>("update_settings", {
    minReleaseAgeDays,
    includePrerelease,
    portableDirs,
    showDownloadArchives: showDownloadArchives ?? null,
    backupMaxCount: backupMaxCount ?? null,
    backupMaxMb: backupMaxMb ?? null,
    keepBackups: keepBackups ?? null,
    language: language ?? null,
  });
}

export async function prepareUpdatePlan(
  appIds: string[],
  assetOverrides: Record<string, string>,
  version?: VersionRequest,
): Promise<UpdatePlan> {
  if (!isTauriRuntime()) {
    throw new Error(t("desktop_only.check"));
  }
  return invoke<UpdatePlan>("prepare_update_plan", { appIds, assetOverrides, version: version ?? null });
}

/** 관리자 권한으로 실행할 항목만 모아 그 권한을 기준으로 다시 판정한다. */
export async function prepareAdminPlan(
  appIds: string[],
  assetOverrides: Record<string, string>,
  version?: VersionRequest,
): Promise<UpdatePlan> {
  if (!isTauriRuntime()) {
    throw new Error(t("desktop_only.check"));
  }
  return invoke<UpdatePlan>("prepare_admin_plan", { appIds, assetOverrides, version: version ?? null });
}

/** 방금 확인한 계획만 관리자 권한으로 실행한다. 앱은 일반 권한 그대로 둔다. */
export async function executeAdminPlan(planId: string, consents: UpdateExecuteOptions): Promise<UpdateRunPayload> {
  if (!isTauriRuntime()) {
    throw new Error(t("desktop_only.check"));
  }
  return invoke<UpdateRunPayload>("execute_admin_plan", { planId, consents });
}

export async function executeUpdatePlan(
  planId: string,
  consents: UpdateExecuteOptions,
): Promise<UpdateRunPayload> {
  if (!isTauriRuntime()) {
    throw new Error(t("desktop_only.check"));
  }
  return invoke<UpdateRunPayload>("execute_update_plan", { planId, consents });
}

export async function cancelUpdateRun(): Promise<boolean> {
  if (!isTauriRuntime()) return false;
  return invoke<boolean>("cancel_update_run");
}

/** 지금 항목을 끝낸 뒤 멈춘다. 멈추기 전에는 `stop`을 거짓으로 불러 되돌린다. */
export async function stopAfterCurrent(stop: boolean): Promise<boolean> {
  if (!isTauriRuntime()) return false;
  return invoke<boolean>("stop_after_current", { stop });
}

/** `forUpdate`이면 업데이트할 때 따로 멈추는 서비스는 두고 나머지만 닫는다. */
export async function closeRunningApp(appId: string, forUpdate: boolean): Promise<CloseOutcome> {
  if (!isTauriRuntime()) throw new Error(t("desktop_only.check"));
  return invoke<CloseOutcome>("close_running_app", { appId, forUpdate });
}

export async function stopCloseWait(appId: string): Promise<void> {
  if (isTauriRuntime()) await invoke("stop_close_wait", { appId });
}

/** `confirmed`에 있는 프로세스만 끝낸다. 그사이 새로 실행된 것은 건드리지 않는다. */
export async function forceCloseApp(
  appId: string,
  forUpdate: boolean,
  confirmed: RunningProcess[],
): Promise<CloseOutcome> {
  if (!isTauriRuntime()) throw new Error(t("desktop_only.check"));
  return invoke<CloseOutcome>("force_close_app", { appId, forUpdate, confirmed });
}

export async function reopenApp(appId: string): Promise<void> {
  if (!isTauriRuntime()) throw new Error(t("desktop_only.check"));
  await invoke("reopen_app", { appId });
}

export async function listenCloseProgress(handler: (progress: CloseProgress) => void): Promise<UnlistenFn> {
  if (!isTauriRuntime()) return () => {};
  return listen<CloseProgress>("close-progress", (event) => {
    handler(event.payload);
  });
}

export async function listenUpdateProgress(
  handler: (progress: UpdateProgressEvent) => void,
): Promise<UnlistenFn> {
  if (!isTauriRuntime()) return () => {};
  return listen<UpdateProgressEvent>("update-progress", (event) => {
    handler(event.payload);
  });
}

export async function rollbackApp(appId: string, backupId?: string): Promise<RollbackPayload> {
  if (!isTauriRuntime()) {
    throw new Error(t("desktop_only.check"));
  }
  return invoke<RollbackPayload>("rollback_app", {
    appId,
    backupId: backupId ?? null,
  });
}

export async function setLinkPackage(appId: string, packageName: string | null): Promise<CheckPayload> {
  if (!isTauriRuntime()) {
    throw new Error(t("desktop_only.check"));
  }
  return invoke<CheckPayload>("set_link_package", { appId, package: packageName });
}

export async function findWingetCandidates(appId: string): Promise<WingetCandidateReport> {
  if (!isTauriRuntime()) {
    const sample = cachedQaExtras.qaWinget;
    if (sample) return sample;
    throw new Error(t("desktop_only.check"));
  }
  return invoke<WingetCandidateReport>("find_winget_candidates", { appId });
}

export async function setWingetId(appId: string, packageId: string | null): Promise<CheckPayload> {
  if (!isTauriRuntime()) {
    throw new Error(t("desktop_only.check"));
  }
  return invoke<CheckPayload>("set_winget_id", { appId, packageId });
}

export async function setReceivedShown(appId: string, shown: boolean): Promise<CheckPayload> {
  if (!isTauriRuntime()) {
    throw new Error(t("desktop_only.check"));
  }
  return invoke<CheckPayload>("set_received_shown", { appId, shown });
}

/** `save`가 거짓이면 삭제할 수 있는지만 확인하고 계획을 저장하지 않는다. */
export async function loadUninstallPlan(appId: string, save: boolean): Promise<UninstallPlan> {
  if (!isTauriRuntime()) {
    const sample = cachedQaExtras.qaUninstall?.[appId];
    if (sample) return sample;
    throw new Error(t("desktop_only.check"));
  }
  return invoke<UninstallPlan>(save ? "prepare_uninstall" : "preview_uninstall", { appId });
}

export async function executeUninstall(appId: string, planId: string): Promise<UninstallPayload> {
  if (!isTauriRuntime()) {
    throw new Error(t("desktop_only.check"));
  }
  return invoke<UninstallPayload>("execute_uninstall", { appId, planId });
}

export async function stopUninstallWait(): Promise<void> {
  if (isTauriRuntime()) await invoke("stop_uninstall_wait");
}

export async function setProtected(appId: string, isProtected: boolean): Promise<CheckPayload> {
  if (!isTauriRuntime()) {
    throw new Error(t("desktop_only.check"));
  }
  return invoke<CheckPayload>("set_protected", { appId, protected: isProtected });
}

/** 고정하면 해제할 때까지 업데이트하지 않는다. 새 버전과 보안 수정은 계속 확인한다. */
export async function setPinned(appId: string, pinned: boolean): Promise<CheckPayload> {
  requireDesktop();
  return invoke<CheckPayload>("set_pinned", { appId, pinned, reason: null });
}

/** `target`은 `owner/repo`나 프로그램 ID이다. 부를 때마다 GitHub에 한 번 묻는다. */
export async function listReleases(target: string, packageName: string | null, includePrerelease: boolean, page: number): Promise<ReleaseListing> {
  requireDesktop();
  return invoke<ReleaseListing>("list_releases", { target, package: packageName, includePrerelease, page });
}

/** 찾기 화면을 열거나 사용자가 새 목록을 받을 때만 부른다. GitHub API는 쓰지 않는다. */
export async function openCatalog(refresh: boolean): Promise<CatalogView> {
  if (!isTauriRuntime() && cachedQaExtras.qaCatalog) return cachedQaExtras.qaCatalog;
  requireDesktop();
  return invoke<CatalogView>("open_catalog", { refresh });
}

export async function setRiskOverride(
  appId: string,
  tier: UpdateRiskTier | null,
): Promise<CheckPayload> {
  if (!isTauriRuntime()) {
    throw new Error(t("desktop_only.check"));
  }
  return invoke<CheckPayload>("set_risk_override", { appId, tier });
}

export async function loadUpdateHistory(
  appId?: string,
  limit?: number,
): Promise<HistoryPayload> {
  if (!isTauriRuntime()) {
    return cachedQaExtras.qaHistory ?? { entries: [], backups_by_app: {} };
  }
  return invoke<HistoryPayload>("load_update_history", {
    appId: appId ?? null,
    limit: limit ?? null,
  });
}

const NO_BACKUPS: BackupList = { total_bytes: 0, keep_backups: true, max_count: 3, max_mb: 1024, over_limit: false, backups: [] };

export async function listBackups(): Promise<BackupList> {
  return isTauriRuntime() ? invoke<BackupList>("list_backups") : (cachedQaExtras.qaBackups ?? NO_BACKUPS);
}

/** 이 한도로 바꾸면 지워질 백업 */
export async function previewBackupLimits(maxCount: number, maxMb: number): Promise<StoredBackup[]> {
  return isTauriRuntime() ? invoke<StoredBackup[]>("preview_backup_limits", { maxCount, maxMb }) : [];
}

export async function removeBackups(backupIds: string[]): Promise<RemovedBackups> {
  if (!isTauriRuntime()) {
    throw new Error(t("desktop_only.check"));
  }
  return invoke<RemovedBackups>("remove_backups", { backupIds });
}

/** 업데이트하면 만들 백업의 크기. 백업을 만들지 않는 프로그램은 들어 있지 않다. */
export async function estimateBackupSizes(appIds: string[]): Promise<Record<string, number>> {
  return isTauriRuntime() ? invoke<Record<string, number>>("estimate_backup_sizes", { appIds }) : (cachedQaExtras.qaBackupSizes ?? {});
}

export async function openExternalUrl(url: string): Promise<void> {
  if (!url.startsWith("https://")) return;
  if (isTauriRuntime()) {
    await invoke("open_external_url", { url });
    return;
  }
  window.open(url, "_blank", "noopener,noreferrer");
}

export async function pickFolder(): Promise<string | null> {
  if (!isTauriRuntime()) return null;
  const result = await open({ directory: true, multiple: false });
  return typeof result === "string" ? result : null;
}

/** Linux의 실행 파일에는 정해진 확장자가 없어 모든 파일에서 고르게 한다. */
export async function pickExecutableFile(linux: boolean): Promise<string | null> {
  if (!isTauriRuntime()) return null;
  const result = await open({
    directory: false,
    multiple: false,
    filters: linux ? undefined : [{ name: t("picker.executables"), extensions: ["exe"] }],
  });
  return typeof result === "string" ? result : null;
}

export async function setAppNote(appId: string, note: string | null): Promise<CheckPayload> {
  if (!isTauriRuntime()) {
    throw new Error(t("desktop_only.check"));
  }
  return invoke<CheckPayload>("set_app_note", { appId, note });
}

export async function setOriginHidden(appId: string, hidden: boolean): Promise<CheckPayload> {
  if (!isTauriRuntime()) {
    throw new Error(t("desktop_only.check"));
  }
  return invoke<CheckPayload>("set_origin_hidden", { appId, hidden });
}

export async function registerManualApp(
  path: string,
  name: string | null,
  repo: string | null,
): Promise<RegisterAppPayload> {
  if (!isTauriRuntime()) {
    throw new Error(t("desktop_only.check"));
  }
  return invoke<RegisterAppPayload>("register_manual_app", { path, name, repo });
}

export async function unregisterManualApp(appId: string): Promise<CheckPayload> {
  if (!isTauriRuntime()) {
    throw new Error(t("desktop_only.check"));
  }
  return invoke<CheckPayload>("unregister_manual_app", { appId });
}

/** apt 패키지 목록을 새로 받은 뒤 프로그램을 다시 확인한다. */
export async function refreshPackageIndex(): Promise<CheckPayload> {
  if (!isTauriRuntime()) {
    throw new Error(t("desktop_only.check"));
  }
  return invoke<CheckPayload>("refresh_package_index");
}

export async function fetchWingetDescription(
  appId: string,
): Promise<WingetDescriptionUpdate | null> {
  if (!isTauriRuntime()) {
    throw new Error(t("desktop_only.check"));
  }
  return invoke<WingetDescriptionUpdate | null>("fetch_winget_description", { appId });
}

export async function listenFileDrop(
  handler: (event: DragDropEvent) => void,
): Promise<UnlistenFn> {
  if (!isTauriRuntime()) return () => {};
  return getCurrentWebview().onDragDropEvent((event) => {
    handler(event.payload);
  });
}

function requireDesktop(): void {
  if (!isTauriRuntime()) throw new Error(t("desktop_only.check"));
}

/** `pcrab`이나 주기적 확인이 목록을 바꾸었을 때 부른다. 받으면 `reloadInventory`로 다시 읽는다. */
export async function onInventoryChanged(handler: () => void): Promise<UnlistenFn> {
  if (!isTauriRuntime()) return () => {};
  return listen("inventory-changed", handler);
}

export async function reloadInventory(): Promise<CheckPayload> {
  requireDesktop();
  return invoke<CheckPayload>("reload_inventory");
}

/** 저장소를 확인한다. 아무것도 받거나 바꾸지 않는다. */
export async function inspectRepo(request: InstallRequest): Promise<RepoInspection> {
  requireDesktop();
  return invoke<RepoInspection>("inspect_repo", { request });
}

export async function prepareInstallPlan(request: InstallRequest): Promise<InstallPlan> {
  requireDesktop();
  return invoke<InstallPlan>("prepare_install_plan", { request });
}

/** 취소는 `cancelUpdateRun`을 쓴다. */
export async function executeInstallPlan(planId: string, consent: InstallConsent): Promise<InstallRunPayload> {
  requireDesktop();
  return invoke<InstallRunPayload>("execute_install_plan", { planId, consent });
}

export async function onInstallProgress(handler: (event: UpdateProgressEvent) => void): Promise<UnlistenFn> {
  if (!isTauriRuntime()) return () => {};
  return listen<UpdateProgressEvent>("install-progress", (event) => handler(event.payload));
}

/** 설치한 뒤 바꾼 설정을 기록한다. 설정을 대신 바꾸지 않는다. */
export async function recordSetupStep(appId: string, step: SetupStepInput): Promise<CheckPayload> {
  requireDesktop();
  return invoke<CheckPayload>("record_setup_step", { appId, step });
}

export async function removeSetupStep(appId: string, stepId: string): Promise<CheckPayload> {
  requireDesktop();
  return invoke<CheckPayload>("remove_setup_step", { appId, stepId });
}

export async function setInstallReason(appId: string, reason: string | null): Promise<CheckPayload> {
  requireDesktop();
  return invoke<CheckPayload>("set_install_reason", { appId, reason });
}

/** 이 앱의 새 버전을 확인하고 실행할 계획을 만든다. */
export async function prepareSelfUpdate(): Promise<SelfUpdatePlan> {
  requireDesktop();
  return invoke<SelfUpdatePlan>("prepare_self_update");
}

export async function executeSelfUpdate(planId: string, consent: InstallConsent): Promise<SelfUpdateResult> {
  requireDesktop();
  return invoke<SelfUpdateResult>("execute_self_update", { planId, consent });
}

export async function onSelfUpdateProgress(handler: (event: UpdateProgressEvent) => void): Promise<UnlistenFn> {
  if (!isTauriRuntime()) return () => {};
  return listen<UpdateProgressEvent>("self-update-progress", (event) => handler(event.payload));
}

/** `install`이면 설치 파일을 시작하고 앱을 끝내고, 아니면 앱을 다시 시작한다. 저장하지 않은 입력이 없는지 확인한 뒤 부른다. */
export async function finishSelfUpdate(install: boolean): Promise<void> {
  requireDesktop();
  return invoke("finish_self_update", { install });
}

/** 지난번 자체 업데이트의 결과. 앱을 시작할 때 한 번 부르며, 한 번 가져가면 다음에는 없다. */
export async function takeSettledSelfUpdate(): Promise<SettledSelfUpdate | null> {
  if (!isTauriRuntime()) return null;
  return invoke<SettledSelfUpdate | null>("take_settled_self_update");
}

export async function backgroundStatus(): Promise<BackgroundStatus> {
  requireDesktop();
  return invoke<BackgroundStatus>("background_status");
}

/** 사용자가 설정을 바꿀 때만 부른다. 켜면 운영체제에 예약을 등록하고 끄면 지운다. */
export async function setBackgroundCheck(enabled: boolean, intervalHours: number): Promise<BackgroundStatus> {
  requireDesktop();
  return invoke<BackgroundStatus>("set_background_check", { enabled, intervalHours });
}
