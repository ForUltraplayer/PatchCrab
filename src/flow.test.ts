/**
 * @file flow.test.ts
 * @brief 설치 · 자체 업데이트 창의 확인과 실패 표시 판정
 */
import assert from "node:assert/strict";
import { test } from "node:test";
import { allConfirmed, consentFor, failureMessage, findingCautions, foundInstaller, mergeRequired, needsConfirmation, nextStep, planCautions, replanRequest, selfFinish } from "./flow.ts";
import type { Caution, ConsentKind, InstallFailure, InstallPlan, RequiredConsent } from "./types.ts";

const consent = (kind: ConsentKind, message = kind): RequiredConsent => ({ kind, option: `--allow-${kind}`, message, message_i18n: { code: message } });

test("sends only the consents that were shown and ticked", () => {
  const required = [consent("recent"), consent("unverified")];
  assert.deepEqual(consentFor(required, new Set<ConsentKind>(["recent", "unsigned"])), { allow_recent: true });
  assert.equal(allConfirmed(required, new Set<ConsentKind>(["recent"])), false);
  assert.equal(allConfirmed(required, new Set<ConsentKind>(["recent", "unverified"])), true);
  assert.equal(allConfirmed([], new Set()), true);
});

test("keeps earlier consents when the download adds another", () => {
  const merged = mergeRequired([consent("recent"), consent("elevated")], [consent("unsigned")]);
  assert.deepEqual(merged.map((r) => r.kind), ["recent", "elevated", "unsigned"]);
  assert.deepEqual(consentFor(merged, new Set<ConsentKind>(["recent", "elevated", "unsigned"])), {
    allow_recent: true,
    allow_elevated: true,
    allow_unsigned: true,
  });
});

test("detects a pending confirmation and how a self-update finishes", () => {
  assert.equal(needsConfirmation({ block_code: "confirmation_required" }), true);
  assert.equal(needsConfirmation({ block_code: null }), false);
  assert.equal(selfFinish({ outcome: "updated" }), "restart");
  assert.equal(selfFinish({ outcome: "ready_to_install" }), "install");
  assert.equal(selfFinish({ outcome: "failed" }), null);
  assert.equal(selfFinish({ outcome: "user_cancelled" }), null);
});

test("asks for a new installer plan when a program file turns out to be an installer", () => {
  const file = "LocalSend-1.19.1-windows-x86-64.exe";
  const zip = "LocalSend-1.19.1-windows-x86-64.zip";
  assert.deepEqual(foundInstaller({ block_code: "asset_is_installer", artifact_name: file, portable_asset: zip }), { file, zip });
  assert.deepEqual(foundInstaller({ block_code: "asset_is_installer", artifact_name: file }), { file, zip: null });
  assert.equal(foundInstaller({ block_code: "confirmation_required", artifact_name: file }), null);
  // 같은 계획에 확인만 더해서는 설치 파일을 실행하지 않는다.
  assert.equal(needsConfirmation({ block_code: "asset_is_installer" }), false);
  const plan = { repo: "localsend/localsend", package: null, requested_tag: "v1.19.1", repo_id: 7, reason: "Share files", pin: true, target_dir: "C:\\Apps\\LocalSend" } as InstallPlan;
  assert.deepEqual(replanRequest(plan, "installer", file), {
    repo: "localsend/localsend",
    tag: "v1.19.1",
    package: null,
    asset: file,
    form: "installer",
    include_prerelease: false,
    reason: "Share files",
    expected_repo_id: 7,
    pin: true,
  });
});

test("drops cautions that another part of the screen already states", () => {
  const caution = (code: Caution["code"]): Caution => ({ code, message: code, message_i18n: { code } });
  const all = (["archived", "already_installed", "unverified", "recent_release", "may_elevate", "same_name", "fork", "stale", "moved"] as const).map(caution);
  assert.deepEqual(findingCautions(all).map((c) => c.code), ["archived", "recent_release", "fork", "stale", "moved"]);
  assert.deepEqual(planCautions(all).map((c) => c.code), ["moved"]);
});

test("shows the failure reason and one next action once", () => {
  const failure: InstallFailure = {
    code: "missing_component",
    source: "installer_log",
    message: "",
    message_i18n: { code: "failure_needs_component" },
    next_action: "",
    next_action_i18n: { code: "next_install_component" },
  };
  assert.equal(failureMessage(failure, { code: "failure_needs_component" }), null);
  assert.deepEqual(failureMessage(failure, { code: "result_app_running" }), { code: "failure_needs_component" });
  const next = (code: string, found?: InstallFailure, install_state?: string) =>
    nextStep({ failure: found, next_action: code, next_action_i18n: { code }, install_state })?.message?.code;
  assert.equal(next("next_check_installed_yourself", failure), "next_install_component");
  assert.equal(next("next_check_installed_yourself"), "next_check_installed_yourself");
  // 다시 설치하라는 안내에는 남은 파일을 먼저 옮기라는 말이 있다.
  assert.equal(next("next_reinstall_command_leftover", failure, "removed"), "next_reinstall_command_leftover");
  assert.equal(nextStep({ next_action: null }), null);
});
