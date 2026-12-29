/**
 * @file flow.ts
 * @brief 설치와 자체 업데이트 창의 확인 상자 · 진행 · 실패 표시에 쓰는 판정
 */
import type {
  Caution,
  CautionCode,
  ConsentKind,
  InstallConsent,
  InstallFailure,
  InstallForm,
  InstallPlan,
  InstallRequest,
  InstallResult,
  Message,
  RequiredConsent,
  SelfUpdateResult,
} from "./types.ts";

/** 화면에 보여 주고 사용자가 고른 확인만 보낸다. */
export function consentFor(required: RequiredConsent[], ticked: ReadonlySet<ConsentKind>): InstallConsent {
  return Object.fromEntries(required.filter((r) => ticked.has(r.kind)).map((r) => [`allow_${r.kind}`, true]));
}

export function allConfirmed(required: RequiredConsent[], ticked: ReadonlySet<ConsentKind>): boolean {
  return required.every((r) => ticked.has(r.kind));
}

/** 받은 뒤에 알게 된 확인을 앞서 보여 준 것 뒤에 더한다. 같은 종류는 새 문장을 쓴다. */
export function mergeRequired(shown: RequiredConsent[], added: RequiredConsent[]): RequiredConsent[] {
  const kinds = new Set(added.map((r) => r.kind));
  return [...shown.filter((r) => !kinds.has(r.kind)), ...added];
}

/** 확인만 받으면 같은 계획을 다시 실행할 수 있는 결과 */
export function needsConfirmation(result: Pick<InstallResult | SelfUpdateResult, "block_code">): boolean {
  return result.block_code === "confirmation_required";
}

/** 무설치로 고른 파일이 설치 파일로 밝혀진 결과. 실행하지 않았으므로 설치 파일로 새 계획을 만들어 확인받는다. */
export function foundInstaller(result: Pick<InstallResult, "block_code" | "artifact_name" | "portable_asset">): { file: string; zip: string | null } | null {
  return result.block_code === "asset_is_installer" && result.artifact_name ? { file: result.artifact_name, zip: result.portable_asset ?? null } : null;
}

/** 저장소와 릴리스, 설치 이유는 그대로 두고 파일과 설치 방법만 바꾼 계획의 요청. 폴더는 설치 파일에 쓸 수 없어 넣지 않는다. */
export function replanRequest(plan: InstallPlan, form: InstallForm, asset: string): InstallRequest {
  return {
    repo: plan.repo,
    tag: plan.requested_tag ?? null,
    package: plan.package,
    asset,
    form,
    include_prerelease: plan.include_prerelease ?? false,
    reason: plan.reason,
    expected_repo_id: plan.repo_id ?? null,
    pin: plan.pin ?? false,
  };
}

/** 성공한 자체 업데이트를 마무리하는 방법. 마무리할 것이 없으면 `null`이다. */
export function selfFinish(result: Pick<SelfUpdateResult, "outcome">): "restart" | "install" | null {
  return result.outcome === "updated" ? "restart" : result.outcome === "ready_to_install" ? "install" : null;
}

/** 화면의 다른 자리에서 이미 말하는 것은 다시 적지 않는다. */
const SHOWN_ELSEWHERE: CautionCode[] = ["already_installed", "choose_asset", "choose_package", "no_asset", "unverified", "may_elevate", "elevates", "same_name", "same_repo"];

export function findingCautions(cautions: Caution[]): Caution[] {
  return cautions.filter((c) => !SHOWN_ELSEWHERE.includes(c.code));
}

/** 계획에서 빼는 주의: 확인 상자가 있는 것, 막힌 이유로 적는 것, 앞 단계에서 이미 읽은 저장소의 상태 */
const NOT_IN_PLAN: CautionCode[] = ["recent_release", "own_repo", "no_release", "fork", "stale", "archived"];

export function planCautions(cautions: Caution[]): Caution[] {
  return findingCautions(cautions).filter((c) => !NOT_IN_PLAN.includes(c.code));
}

/** 결과의 이유가 이미 말한 것은 비운다. 흔한 종료 코드로 끝난 실패는 이유 자체를 이 값으로 바꾸기 때문이다. */
export function failureMessage(failure: InstallFailure, reason?: Message | null): Message | null {
  return reason?.code === failure.message_i18n.code ? null : failure.message_i18n;
}

/**
 * 결과 하나에 보여 줄 다음 조치 하나. 설치 파일에서 찾은 이유가 있으면 그 이유의 조치가 일반 조치보다 먼저다.
 * 삭제된 프로그램의 다시 설치 안내에는 남은 파일을 먼저 옮기라는 말이 있어 바꾸지 않는다. `failure.rs`의 `apply`와 같은 기준이다.
 */
export function nextStep(result: {
  failure?: InstallFailure | null;
  next_action?: string | null;
  next_action_i18n?: Message | null;
  install_state?: string | null;
}): { message?: Message | null; text: string } | null {
  if (result.failure && result.install_state !== "removed") {
    return { message: result.failure.next_action_i18n, text: result.failure.next_action };
  }
  return result.next_action ? { message: result.next_action_i18n, text: result.next_action } : null;
}
