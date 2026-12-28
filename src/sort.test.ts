/**
 * @file sort.test.ts
 * @brief 목록 정렬
 */
import assert from "node:assert/strict";
import { test } from "node:test";
import { parseSort, sortApps } from "./sort.ts";

const app = (id: string, name: string, installed_at: string | null = null, first_seen_at: string | null = null) => ({ id, name, installed_at, first_seen_at });

const APPS = [
  app("c", "cherry", "2026-01-10"),
  app("a", "Apple", null, "2026-03-01T00:00:00Z"),
  app("n", "nodate"),
  app("b10", "Build 10", "2026-02-01"),
  app("b9", "Build 9", "2026-02-01"),
];
const ids = (list: { id: string }[]) => list.map((a) => a.id).join();

test("상태순은 받은 순서를 그대로 둔다", () => {
  assert.equal(sortApps(APPS, "status", "en"), APPS);
});

test("이름순은 대소문자를 가리지 않고 숫자를 크기로 비교한다", () => {
  assert.equal(ids(sortApps(APPS, "name", "en")), "a,b9,b10,c,n");
});

test("설치일순은 최근 것부터이고 날짜가 없는 것은 맨 뒤이다", () => {
  assert.equal(ids(sortApps(APPS, "date", "en")), "a,b9,b10,c,n");
  assert.equal(ids(sortApps([APPS[2], APPS[0], APPS[1]], "date", "en")), "a,c,n");
});

test("저장된 값이 없거나 모르는 값이면 상태순이다", () => {
  assert.equal(parseSort("date"), "date");
  assert.equal(parseSort("size"), "status");
  assert.equal(parseSort(null), "status");
});
