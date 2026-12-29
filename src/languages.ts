/**
 * @file languages.ts
 * @brief 화면이 지원하는 언어. `crates/patchcrab-i18n`의 `Lang`과 같아야 하며 `tests/locales.rs`가 대조한다.
 */
export const LANGUAGES = ["ko", "en", "ja"] as const;
export type Language = (typeof LANGUAGES)[number];
