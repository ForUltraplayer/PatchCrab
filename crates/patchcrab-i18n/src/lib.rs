//! @file lib.rs
//! @brief 표시 언어 결정과 `locales` 언어 파일을 이용한 문장 만들기 (CLI · 데스크톱 공용)

use patchcrab_core::message::{Message, Param, fill};
use patchcrab_core::model::LanguageSetting;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};
use std::sync::OnceLock;

/// 지원하는 언어는 여기에서만 정한다. 언어를 더하면 `locales/<코드>` 폴더와 화면의 `src/languages.ts`에도 넣어야 하며, 빠지면 `tests/locales.rs`가 실패한다.
/// 숫자는 Windows의 주 언어 번호(LANGID의 아래 10비트)이다.
macro_rules! languages {
    ($($variant:ident $code:literal $windows_id:literal),+ $(,)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
        #[serde(rename_all = "snake_case")]
        pub enum Lang {
            $($variant),+
        }

        impl Lang {
            pub const ALL: [Lang; [$($code),+].len()] = [$(Lang::$variant),+];

            pub const fn code(self) -> &'static str {
                match self {
                    $(Lang::$variant => $code),+
                }
            }

            #[cfg(windows)]
            pub fn system() -> Lang {
                match unsafe { windows_sys::Win32::Globalization::GetUserDefaultUILanguage() } & 0x3ff {
                    $($windows_id => Lang::$variant,)+
                    _ => Lang::En,
                }
            }

            pub fn resolve(setting: LanguageSetting) -> Lang {
                match setting {
                    $(LanguageSetting::$variant => Lang::$variant,)+
                    LanguageSetting::System => Lang::system(),
                }
            }
        }

        /// 언어 파일은 실행 파일에 넣는다. 뒤의 파일이 같은 키를 덮어쓴다. `linux.json`에는 Linux에서 다르게 적는 문장만 있다.
        fn catalog(lang: Lang) -> &'static Catalog {
            static CATALOGS: OnceLock<[Catalog; Lang::ALL.len()]> = OnceLock::new();
            &CATALOGS.get_or_init(|| {
                [$([
                    include_str!(concat!("../../../locales/", $code, "/shared.json")),
                    include_str!(concat!("../../../locales/", $code, "/cli.json")),
                    #[cfg(not(windows))]
                    include_str!(concat!("../../../locales/", $code, "/linux.json")),
                ]
                .into_iter()
                .flat_map(|text| serde_json::from_str::<Catalog>(text).expect("locales JSON is checked by tests"))
                .collect()),+]
            })[lang as usize]
        }
    };
}

languages! {
    Ko "ko" 0x12,
    En "en" 0x09,
    Ja "ja" 0x11,
}

impl Lang {
    /// `ko-KR`, `ja_JP.UTF-8` 같은 언어 표기에서 앞의 언어만 본다. 지원하지 않는 언어는 영어.
    pub fn from_tag(tag: &str) -> Lang {
        let primary = tag.split(['-', '_', '.']).next().unwrap_or_default();
        Lang::ALL
            .into_iter()
            .find(|l| l.code().eq_ignore_ascii_case(primary))
            .unwrap_or(Lang::En)
    }

    #[cfg(not(windows))]
    pub fn system() -> Lang {
        ["LC_ALL", "LC_MESSAGES", "LANG"]
            .into_iter()
            .filter_map(|name| std::env::var(name).ok())
            .find(|value| !value.is_empty())
            .map_or(Lang::En, |value| Lang::from_tag(&value))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[serde(untagged)]
pub enum Entry {
    Text(String),
    /// 개수에 따라 모양이 다른 문장. `by`가 없으면 `count` 값으로 고른다.
    Plural {
        one: String,
        other: String,
        by: Option<String>,
    },
}

pub type Catalog = HashMap<String, Entry>;

pub fn has(lang: Lang, key: &str) -> bool {
    catalog(lang).contains_key(key)
}

/// 키의 문장에 값을 채운다. `{app}`은 언어 파일의 제품 이름이다. 없는 키는 키 이름을 그대로 돌려준다.
pub fn text(lang: Lang, key: &str, params: &BTreeMap<String, Param>) -> String {
    let template = match catalog(lang).get(key) {
        None => return key.to_string(),
        Some(Entry::Text(text)) => text,
        Some(Entry::Plural { one, other, by }) => {
            match params.get(by.as_deref().unwrap_or("count")) {
                Some(Param::Number(1)) => one,
                _ => other,
            }
        }
    };
    fill(template, |name| match params.get(name) {
        Some(Param::Number(n)) => Some(n.to_string()),
        Some(Param::Text(t)) => Some(t.clone()),
        Some(Param::Message(m)) => Some(message(lang, m)),
        None if name == "app" => Some(text(lang, "app_name", &BTreeMap::new())),
        None => None,
    })
}

/// 코드와 값으로 된 문장. 이 버전이 모르는 코드면 호환 문장을 쓴다.
pub fn message(lang: Lang, m: &Message) -> String {
    let key = format!("core.{}", m.code.as_str());
    if has(lang, &key) {
        text(lang, &key, &m.params)
    } else {
        m.to_string()
    }
}

/// 코드 필드가 없는 이전 자료와 모르는 코드는 저장된 문장을 그대로 쓴다.
pub fn message_or(lang: Lang, m: Option<&Message>, stored: &str) -> String {
    m.filter(|m| has(lang, &format!("core.{}", m.code.as_str())))
        .map_or_else(|| stored.to_string(), |m| message(lang, m))
}

/// `status.outdated`처럼 묶음 이름과 JSON 코드로 찾는 이름표. 모르는 코드는 코드를 그대로 쓴다.
/// 값이 딸린 코드(`{"code": ..., "file_name": ...}`)는 나머지 필드를 문장에 채운다.
pub fn label(lang: Lang, group: &str, code: &impl Serialize) -> String {
    let (code, params) = match serde_json::to_value(code) {
        Ok(serde_json::Value::String(code)) => (code, BTreeMap::new()),
        Ok(serde_json::Value::Object(fields)) => (
            fields.get("code").and_then(|c| c.as_str()).unwrap_or_default().to_string(),
            fields
                .iter()
                .filter_map(|(name, v)| Some((name.clone(), Param::from(v.as_str()?))))
                .collect(),
        ),
        _ => return String::new(),
    };
    let key = format!("{group}.{code}");
    if has(lang, &key) { text(lang, &key, &params) } else { code }
}

/// `tr!(lang, "키", name = value)`로 화면 문장을 만든다.
#[macro_export]
macro_rules! tr {
    ($lang:expr, $key:expr $(, $name:ident = $value:expr)* $(,)?) => {
        $crate::text($lang, $key, &std::collections::BTreeMap::from([
            $((stringify!($name).to_string(), patchcrab_core::message::Param::from($value)),)*
        ]))
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use patchcrab_core::msg;

    #[test]
    fn language_tags_fall_back_to_english() {
        assert_eq!(Lang::from_tag("ko-KR"), Lang::Ko);
        assert_eq!(Lang::from_tag("ja_JP.UTF-8"), Lang::Ja);
        assert_eq!(Lang::from_tag("fr-FR"), Lang::En);
        assert_eq!(Lang::from_tag(""), Lang::En);
        assert_eq!(Lang::resolve(LanguageSetting::Ja), Lang::Ja);
    }

    #[test]
    fn nested_message_uses_one_language() {
        let m = msg!(
            VersionIncomparable,
            reason = msg!(LatestVersionProblem, reason = msg!(VersionEmpty))
        );
        for lang in [Lang::En, Lang::Ja] {
            let rendered = message(lang, &m);
            assert!(!rendered.contains('{') && !rendered.chars().any(|c| ('가'..='힣').contains(&c)), "{rendered}");
        }
    }

    #[test]
    fn plural_follows_count() {
        let one = tr!(Lang::En, "status_code.package_recent", count = 1);
        let many = tr!(Lang::En, "status_code.package_recent", count = 3);
        assert!(one.contains("1 day ") && many.contains("3 days "), "{one} / {many}");
    }

    #[test]
    fn old_and_unknown_codes_show_stored_text() {
        let unknown: Message =
            serde_json::from_value(serde_json::json!({ "code": "code_from_newer_version" })).unwrap();
        assert_eq!(message_or(Lang::En, Some(&unknown), "저장된 문장"), "저장된 문장");
        assert_eq!(message_or(Lang::Ja, None, "저장된 문장"), "저장된 문장");
    }
}
