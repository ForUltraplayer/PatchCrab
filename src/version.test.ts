/**
 * @file version.test.ts
 * @brief 표기만 다른 버전을 같은 버전으로 보는 규칙 시험(`npm test`)
 */
import assert from "node:assert/strict";
import { test } from "node:test";
import { sameVersion } from "./version.ts";

test("spelling alone does not make another version", () => {
  [["v2.0", "2.0"], ["2.0", "2.0.0"], ["release-1.4.2", "1.4.2"], ["Nightly", "nightly"]].forEach(([a, b]) =>
    assert.equal(sameVersion(a, b), true, `${a} ${b}`),
  );
  [["2.0", "2.0.1"], ["2.0-beta.1", "2.0"], ["10", "1"], ["nightly", "stable"]].forEach(([a, b]) =>
    assert.equal(sameVersion(a, b), false, `${a} ${b}`),
  );
});
