/**
 * @file selection.ts
 * @brief 영향별 필터와 업데이트 선택 규칙(화면과 시험이 함께 쓰는 순수 함수)
 */
import type { AppEntry, SystemManager, SystemPackage, UpdateMethod, UpdateRiskInfo, UpgradeBehavior } from "./types.ts";

/** 필터와 단추에 쓰는 네 가지 영향. `unknown`은 JSON의 `one_by_one`과 `unclassified`를 합친 값이다. */
export const IMPACTS = ["low", "medium", "high", "unknown"] as const;
export type Impact = (typeof IMPACTS)[number];

export function impactOf(app: { update_risk?: UpdateRiskInfo | null }): Impact {
  const risk = app.update_risk;
  if (risk?.tier === "easy") return "low";
  if (risk?.tier === "when_needed") return "high";
  return !risk || risk.unclassified ? "unknown" : "medium";
}

/** 아무것도 켜지 않으면 전체를 표시한다. */
export function matchesImpact(app: AppEntry, active: readonly Impact[]): boolean {
  return active.length === 0 || active.includes(impactOf(app));
}

export function countImpacts(apps: readonly AppEntry[]): Record<Impact, number> {
  return apps.reduce(
    (counts, app) => {
      counts[impactOf(app)] += 1;
      return counts;
    },
    { low: 0, medium: 0, high: 0, unknown: 0 },
  );
}

/** 관리 출처, 업데이트 방법, 삭제 방법이 배포판의 패키지 관리자인지 확인한다. */
export function isSystemManager(name: string | null | undefined): name is SystemManager {
  return name === "apt" || name === "flatpak" || name === "snap";
}

/** 체크 칸 대신 행에 표시할 이유 */
export type SelectBlock = "itself" | "protected" | "pinned" | "tool" | "no_file" | "upgrade_denied" | "not_found";

/** 앱에서 업데이트할 수 없는 항목의 이유. 고를 수 있으면 `null`이다. */
export function selectBlock(app: AppEntry): SelectBlock | null {
  if (app.itself) return "itself";
  if (app.protected) return "protected";
  if (app.pin) return "pinned";
  // 공개 저장소가 아닌 출처이거나 설치 옵션을 옮길 수 없는 도구에는 명령이 없다.
  if ((app.management === "npm" || app.management === "uv") && !app.package?.update_command) return "tool";
  if (app.no_update_file) return "no_file";
  // winget 업데이트가 있으면 GitHub에도 연결되어 있어도 winget으로 업데이트한다.
  if (!app.winget?.available_version) return null;
  if (app.winget.upgrade_behavior === "deny") return "upgrade_denied";
  return app.winget.found_by_id === false ? "not_found" : null;
}

/** 새 버전을 설치하기 전에 기존 버전을 지우는 업데이트. 실패하면 프로그램이 없어질 수 있다. */
export function removesPrevious(behavior: UpgradeBehavior | null | undefined): boolean {
  return behavior === "uninstall_previous" || behavior === "may_uninstall_previous";
}

/** 백업을 보관했다면 되돌릴 수 있는 항목인지. 코어가 `can_rollback`을 정할 때 보관 설정을 뺀 조건과 같다. */
export function rollbackCapable(method: UpdateMethod, system: SystemPackage | null | undefined): boolean {
  if (method === "github_portable" || method === "npm" || method === "uv") return true;
  // apt는 이전 버전으로 되돌리지 않는다. snap은 리비전을, flatpak은 64자리 커밋을 알아야 한다.
  if (system?.manager === "snap") return system.revision != null;
  return system?.manager === "flatpak" && /^[0-9a-f]{64}$/i.test(system.revision ?? "");
}

export function isUpdateRow(app: AppEntry): boolean {
  return app.status === "outdated" || app.status === "recent";
}

/** 여기서 바로 업데이트할 수 있는 항목. 목록의 확인란과 상세의 단추가 같은 조건을 쓴다. */
export function canUpdate(app: AppEntry): boolean {
  return isUpdateRow(app) && selectBlock(app) === null;
}

/** 이 앱에서 해결할 수 없어 사용자가 직접 업데이트해야 하는 이유인지. 나머지는 설정을 풀면 된다. */
export function needsOwnUpdate(block: SelectBlock | null): block is Exclude<SelectBlock, "protected" | "pinned" | "itself"> {
  return block !== null && block !== "protected" && block !== "pinned" && block !== "itself";
}

/** 버전을 고정할 수 있는 항목. 설치된 버전을 모르면 무엇에 고정할지 정할 수 없다. */
export function canPin(app: AppEntry): boolean {
  return !app.itself && !app.received_file && !app.pin && !isRuntimeBundle(app) && Boolean(app.installed_version_raw || app.installed_version_display);
}

/** GitHub 릴리스에서 다른 버전을 골라 바꿀 수 있는 항목. `switch.rs`의 `method`와 같은 조건이다. */
export function canChooseVersion(app: AppEntry): boolean {
  return Boolean(app.github) && !app.itself && !app.received_file && !app.package && !(app.system_package && !app.system_package.local);
}

/** 무설치 프로그램만 이전 버전으로 바로 바꿀 수 있다. */
export function canDowngrade(app: AppEntry): boolean {
  return app.sources.length === 1 && app.sources[0] === "portable";
}

/** 최신이거나 고정했으면 건너뛸 새 버전이 없다. 이미 건너뛰고 있으면 해제할 수 있어야 한다. */
export function canSkipVersion(app: AppEntry): boolean {
  return Boolean(app.skipped_version) || (!app.pin && Boolean(app.latest_version_display || app.latest_version_raw) && app.status !== "up_to_date");
}

/** 모든 flatpak 런타임을 묶은 항목. 버전 하나나 영향으로 나타낼 수 없다. */
export function isRuntimeBundle(app: AppEntry): boolean {
  return app.system_package?.manager === "flatpak" && app.system_package.name === "runtimes";
}

/** 고른 것이 없을 때 실행 막대에 적을 안내. `nothing`은 업데이트할 것이 하나도 없다는 뜻이다. */
export type RunBarHint = "pick" | "hidden" | "blocked" | "nothing";

export function runBarHint(apps: readonly AppEntry[], visible: readonly AppEntry[]): RunBarHint {
  if (visible.some(canUpdate)) return "pick";
  if (apps.some(canUpdate)) return "hidden";
  return apps.some(isUpdateRow) ? "blocked" : "nothing";
}

/** 실행한 뒤의 선택. 이번 계획에 넣지 않은 선택은 그대로 두고, 멈춰서 남은 항목은 이어서 할 수 있게 고른다. */
export function selectionAfterRun(selected: readonly string[], planned: readonly string[], notRun: readonly string[]): string[] {
  return [...new Set([...selected.filter((id) => !planned.includes(id)), ...notRun])];
}

export interface SelectAll {
  /** "모두 선택"이 고르는 항목 */
  ids: string[];
  /** 영향 큼이라 뺀 수. 직접 골라야 한다. */
  highExcluded: number;
  /** 기존 버전을 먼저 지우는 업데이트라 뺀 수 */
  removesFirstExcluded: number;
}

/**
 * 화면에 보이는 "업데이트 있음" 항목 가운데 한꺼번에 고를 것을 정한다.
 * 영향 큼만 걸러 보고 있으면 사용자가 직접 고른 것으로 보고 포함한다.
 */
export function selectAllTargets(shown: readonly AppEntry[], active: readonly Impact[]): SelectAll {
  const eligible = shown.filter((a) => selectBlock(a) === null && !a.github?.owner_changed);
  const onlyHigh = active.length === 1 && active[0] === "high";
  const keepsPrevious = eligible.filter(
    (a) => !(a.winget?.available_version && removesPrevious(a.winget.upgrade_behavior)),
  );
  const picked = onlyHigh ? keepsPrevious : keepsPrevious.filter((a) => impactOf(a) !== "high");
  return {
    ids: picked.map((a) => a.id),
    highExcluded: keepsPrevious.length - picked.length,
    removesFirstExcluded: eligible.length - keepsPrevious.length,
  };
}

export type CheckState = "none" | "some" | "all";

/** 따로 고른 영향 큼이 있어도 "모두 선택" 대상이 모두 골라졌으면 `all`이다. */
export function selectAllState(
  shown: readonly AppEntry[],
  targetIds: readonly string[],
  selected: readonly string[],
): CheckState {
  if (targetIds.length > 0 && targetIds.every((id) => selected.includes(id))) return "all";
  return shown.some((a) => selected.includes(a.id)) ? "some" : "none";
}

/** 전체 체크 칸을 눌렀을 때의 선택. 보이지 않는 항목의 선택은 바꾸지 않는다. */
export function toggleSelectAll(
  shown: readonly AppEntry[],
  targetIds: readonly string[],
  selected: readonly string[],
): string[] {
  if (selectAllState(shown, targetIds, selected) === "all") {
    const visible = new Set(shown.map((a) => a.id));
    return selected.filter((id) => !visible.has(id));
  }
  return [...new Set([...selected, ...targetIds])];
}

export function countHidden(selected: readonly string[], visible: readonly AppEntry[]): number {
  const ids = new Set(visible.map((a) => a.id));
  return selected.filter((id) => !ids.has(id)).length;
}

/** 다시 확인한 뒤 업데이트할 것이 없어졌거나 막힌 항목의 선택을 푼다. */
export function keepSelectable(selected: readonly string[], apps: readonly AppEntry[]): string[] {
  const ids = new Set(apps.filter((a) => isUpdateRow(a) && selectBlock(a) === null).map((a) => a.id));
  return selected.filter((id) => ids.has(id));
}

/** 상세에 표시할 항목. 고른 것이 목록에서 사라지면 보이는 첫 항목, 보이는 것이 없으면 비운다. */
export function pickDetail(
  selectedId: string | null,
  listed: readonly AppEntry[],
  visible: readonly AppEntry[],
): AppEntry | null {
  return listed.find((a) => a.id === selectedId) ?? visible[0] ?? null;
}

/** winget 연결을 끊거나 다시 쓸 수 있는 ID. 다시 대조할 근거(`registry_arp_id`)가 없으면 끊지 않는다. */
export function wingetActions(app: AppEntry) {
  const known = Boolean(app.registry_arp_id);
  return {
    linked: (known && app.winget?.package_id) || null,
    restore: (known && ((app.winget_unlinked && app.unlinked_winget_id) || (app.other_winget && app.sources.includes("registry") && app.other_winget.package_id))) || null,
  };
}

/** 등록만 남고 파일이 없는 것으로 확인된 항목 */
export function filesMissing(app: AppEntry): boolean {
  return app.install_health?.missing_files === true;
}

/** 새 버전이 따로 설치된 항목 */
export function newerEntry(app: AppEntry, apps: readonly AppEntry[]): AppEntry | null {
  return (app.superseded_by && apps.find((a) => a.id === app.superseded_by?.app_id)) || null;
}
