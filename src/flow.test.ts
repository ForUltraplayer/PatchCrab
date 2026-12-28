/**
 * @file flow.test.ts
 * @brief 설치 · 자체 업데이트 창의 확인과 실패 표시 판정
 */
import assert from "node:assert/strict";
import { test } from "node:test";
import { allConfirmed, consentFor, failureExtra, findingCautions, mergeRequired, needsConfirmation, planCautions, selfFinish } from "./flow.ts";
import type { Caution, ConsentKind, InstallFailure, RequiredConsent } from "./types.ts";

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

test("drops cautions that another part of the screen already states", () => {
  const caution = (code: Caution["code"]): Caution => ({ code, message: code, message_i18n: { code } });
  const all = (["archived", "already_installed", "unverified", "recent_release", "may_elevate"] as const).map(caution);
  assert.deepEqual(findingCautions(all).map((c) => c.code), ["archived", "recent_release"]);
  assert.deepEqual(planCautions(all).map((c) => c.code), ["archived"]);
});

test("does not repeat the failure reason and next action", () => {
  const failure: InstallFailure = {
    code: "missing_component",
    source: "installer_log",
    message: "",
    message_i18n: { code: "failure_needs_component" },
    next_action: "",
    next_action_i18n: { code: "next_install_component" },
  };
  assert.deepEqual(failureExtra(failure, { code: "failure_needs_component" }, { code: "next_install_component" }), { message: null, next: null });
  assert.deepEqual(failureExtra(failure, { code: "result_app_running" }, null), {
    message: { code: "failure_needs_component" },
    next: { code: "next_install_component" },
  });
});
