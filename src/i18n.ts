/**
 * @file i18n.ts
 * @brief 현재 표시 언어와 `locales` 언어 파일로 화면 문장을 만드는 함수
 */
import type { ReactNode } from "react";
import enLinux from "../locales/en/linux.json";
import enShared from "../locales/en/shared.json";
import enUi from "../locales/en/ui.json";
import jaLinux from "../locales/ja/linux.json";
import jaShared from "../locales/ja/shared.json";
import jaUi from "../locales/ja/ui.json";
import koLinux from "../locales/ko/linux.json";
import koShared from "../locales/ko/shared.json";
import koUi from "../locales/ko/ui.json";
import { LANGUAGES, type Language } from "./languages.ts";
import type { Message, Platform } from "./types.ts";

export type TextKey = keyof typeof koShared | keyof typeof koUi;
type Entry = string | { one: string; other: string; by?: string };
export type Params = Record<string, string | number>;

// ui.json이 shared.json의 같은 키를 덮어쓴다. 빠진 키는 tsc가 잡는다.
const CATALOGS: Record<Language, Record<TextKey, Entry>> = {
  ko: { ...koShared, ...koUi },
  en: { ...enShared, ...enUi },
  ja: { ...jaShared, ...jaUi },
};

/** Linux에서 다르게 적는 문장. CLI만 쓰는 키도 들어 있다. */
const LINUX = { ko: koLinux, en: enLinux, ja: jaLinux };

/** 처음 불러온 자료로 한 번만 정한다. */
export function setPlatform(platform: Platform) {
  if (platform === "linux") LANGUAGES.forEach((language) => Object.assign(CATALOGS[language], LINUX[language]));
}

export { LANGUAGES };

/** 데스크톱은 Rust가 정한 언어를 받는다. 이 값은 그 전의 불러오기 화면과 브라우저 검증에만 쓴다. */
export function browserLanguage(): Language {
  const tag = new URLSearchParams(window.location.search).get("lang") ?? navigator.language;
  return LANGUAGES.find((l) => tag.toLowerCase().startsWith(l)) ?? "en";
}

let current: Language = browserLanguage();

export function currentLanguage(): Language {
  return current;
}

export function setCurrentLanguage(language: Language) {
  current = language;
  document.documentElement.lang = language;
  document.title = t("app_name");
}

function template(key: TextKey, params: Params): string {
  const entry = CATALOGS[current][key];
  if (typeof entry === "string") return entry;
  // 핵심 코드의 값은 문자열로 넘어온다(messageText).
  return String(params[entry.by ?? "count"]) === "1" ? entry.one : entry.other;
}

function paramText(name: string, params: Params): string | null {
  const value = params[name];
  if (typeof value === "number") return value.toLocaleString(current);
  return value ?? (name === "app" ? t("app_name") : null);
}

export function t(key: TextKey, params: Params = {}): string {
  return template(key, params).replace(
    /\{(\w+)\}/g,
    (raw, name: string) => paramText(name, params) ?? raw,
  );
}

/** 문장 일부를 강조 태그로 바꿔 넣는다. 어순이 달라지는 언어에서도 자리표시 위치를 따른다. */
export function tNodes(key: TextKey, params: Params, slots: Record<string, ReactNode>): ReactNode[] {
  return template(key, params)
    .split(/\{(\w+)\}/g)
    .map((part, i) => (i % 2 === 0 ? part : slots[part] ?? paramText(part, params) ?? part));
}

/** 핵심 코드가 준 코드와 값으로 문장을 만든다. 코드가 없거나 모르는 코드면 저장된 문장을 그대로 쓴다. */
export function messageText(message: Message | null | undefined, stored?: string | null): string {
  const key = `core.${message?.code}`;
  if (!message || !(key in CATALOGS[current])) return stored ?? "";
  const params = Object.fromEntries(
    Object.entries(message.params ?? {}).map(([name, value]) => [
      name,
      // 종료 코드 같은 숫자에 천 단위 구분이 붙지 않도록 문자열로 넘긴다.
      typeof value === "object" ? messageText(value) : String(value),
    ]),
  );
  return t(key as TextKey, params);
}

/** 결과와 이력의 본문. 삭제되었다는 말은 옆의 설치 상태가 하므로 이유만 적는다. CLI는 전체 문장을 쓴다. */
export function outcomeText(message: Message | null | undefined, stored: string): string {
  const reason = message?.code === "result_app_removed" ? message.params?.reason : undefined;
  return typeof reason === "object" ? messageText(reason) : messageText(message, stored);
}

function isMessage(value: unknown): value is Message {
  return typeof value === "object" && value !== null && "code" in value;
}

/** 목록에서 빠진 이유. 이 버전이 모르는 코드는 적힌 그대로 쓴다. */
export function removedReasonText(code: string): string {
  const key = `catalog_removed_reason.${code}`;
  return key in CATALOGS[current] ? t(key as TextKey) : code;
}

export function errorText(error: unknown): string {
  if (isMessage(error)) return messageText(error) || error.code;
  return error instanceof Error ? error.message : String(error);
}

setCurrentLanguage(current);
