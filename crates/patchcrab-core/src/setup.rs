//! @file setup.rs
//! @brief 프로그램을 설치한 이유와 설치한 뒤 바꾼 설정을 프로그램별로 기록
//!
//! 설정을 대신 바꾸지 않는다. 무엇을 왜 바꿨는지 남겨 나중에 확인하거나 되돌릴 수 있게 할 뿐이다.

use crate::model::{AppConfig, AppEntry, AppSetup, SetupKind, SetupStep};
use crate::state::AppPaths;
use crate::{PatchCrabError, Result, edit_config, load_app, save_config_and_refresh};
use chrono::Utc;
use regex::Regex;
use std::sync::LazyLock;

const MAX_TEXT: usize = 500;
/// 넘으면 오래된 것부터 지운다.
const MAX_STEPS: usize = 200;

/// 키와 토큰의 모양, 또는 `password=값`처럼 적은 것. 설정 파일은 진단 파일이나 백업으로 옮겨질 수 있어 값을 남기지 않는다.
static SECRET: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"\bgh[pousr]_[A-Za-z0-9]{20,}|\bgithub_pat_[A-Za-z0-9_]{20,}|\bsk-[A-Za-z0-9_-]{16,}|\bAKIA[0-9A-Z]{16}\b|\bxox[abp]-[A-Za-z0-9-]{10,}|",
        r"-----BEGIN [A-Z ]*PRIVATE KEY|\beyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\.|",
        r"(?i)\b(password|passwd|pwd|secret|token|api[_-]?key|access[_-]?key)\s*[=:]\s*[^\s<*]{6,}|://[^/\s:@]+:[^/\s@]+@"
    ))
    .unwrap()
});

/// 새로 기록할 설정
#[derive(Debug, Clone, Default)]
pub struct NewStep {
    pub kind: SetupKind,
    pub text: String,
    pub source_url: Option<String>,
    pub how_to_revert: Option<String>,
}

/// 줄바꿈과 이어진 빈칸을 한 칸으로 바꾸고, 화면을 바꾸는 제어 문자를 뺀다.
pub fn clean_text(raw: &str) -> String {
    raw.split_whitespace()
        .map(|word| word.chars().filter(|c| !c.is_control()).collect::<String>())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn checked(raw: &str) -> Result<String> {
    let text = clean_text(raw);
    let count = text.chars().count();
    let problem = if text.is_empty() {
        msg!(SetupTextEmpty)
    } else if count > MAX_TEXT {
        msg!(SetupTextTooLong, max = MAX_TEXT, count = count)
    } else if SECRET.is_match(&text) {
        msg!(SetupLooksSecret)
    } else {
        return Ok(text);
    };
    Err(PatchCrabError::InvalidInput(problem))
}

/// 설치 이유도 같은 기준으로 확인한다.
pub fn checked_reason(raw: &str) -> Result<String> {
    checked(raw)
}

fn change<T>(
    paths: &AppPaths,
    app_id: &str,
    dry_run: bool,
    edit: impl FnOnce(&mut AppSetup) -> Result<T>,
) -> Result<(AppEntry, T)> {
    let mut app = load_app(paths, app_id)?;
    let mut config = edit_config(paths, dry_run)?;
    let mut setup = config.setups.get(&app.canonical_key).cloned().unwrap_or_default();
    let made = edit(&mut setup)?;
    if !dry_run {
        put(&mut config, &app.canonical_key, setup.clone());
        save_config_and_refresh(paths, config)?;
    }
    app.setup = Some(setup).filter(|s| !s.is_empty());
    Ok((app, made))
}

pub(crate) fn put(config: &mut AppConfig, canonical_key: &str, setup: AppSetup) {
    if setup.is_empty() {
        config.setups.remove(canonical_key);
    } else {
        config.setups.insert(canonical_key.to_string(), setup);
    }
}

/// 설치한 뒤 바꾼 설정 하나를 기록한다.
pub fn record_step(paths: &AppPaths, app_id: &str, new: NewStep, dry_run: bool) -> Result<(AppEntry, SetupStep)> {
    let text = checked(&new.text)?;
    let how_to_revert = new.how_to_revert.as_deref().map(checked).transpose()?;
    let source_url = new
        .source_url
        .map(|raw| match url::Url::parse(raw.trim()) {
            Ok(url) if url.scheme() == "https" && url.username().is_empty() && url.password().is_none() => Ok(url.to_string()),
            _ => Err(PatchCrabError::InvalidInput(msg!(SetupSourceInvalid))),
        })
        .transpose()?;
    change(paths, app_id, dry_run, |setup| {
        let now = Utc::now();
        let next = setup.steps.iter().filter_map(|s| s.id.parse::<u32>().ok()).max().unwrap_or(0) + 1;
        let step = SetupStep { id: next.to_string(), recorded_at: now.to_rfc3339(), kind: new.kind, text, source_url, how_to_revert };
        // 같은 내용을 다시 적으면 새로 만들지 않고 시각과 내용을 바꾼다.
        setup.steps.retain(|s| s.text != step.text);
        setup.steps.push(step.clone());
        let extra = setup.steps.len().saturating_sub(MAX_STEPS);
        setup.steps.drain(..extra);
        Ok(step)
    })
}

pub fn remove_step(paths: &AppPaths, app_id: &str, step_id: &str, dry_run: bool) -> Result<(AppEntry, SetupStep)> {
    change(paths, app_id, dry_run, |setup| {
        let missing = || PatchCrabError::NotFound(msg!(SetupStepNotFound, step = step_id));
        let at = setup.steps.iter().position(|s| s.id == step_id).ok_or_else(missing)?;
        Ok(setup.steps.remove(at))
    })
}

/// 설치한 이유를 바꾼다. `None`이면 지운다.
pub fn set_reason(paths: &AppPaths, app_id: &str, reason: Option<&str>, dry_run: bool) -> Result<(AppEntry, Option<String>)> {
    let reason = reason.map(checked).transpose()?;
    change(paths, app_id, dry_run, |setup| {
        setup.reason.clone_from(&reason);
        Ok(reason)
    })
}

/// 버전 자리를 `*`로 바꾼 파일 이름. 다음 업데이트에서 같은 종류의 파일을 고르는 데 쓴다.
pub fn asset_pattern(name: &str, tag: &str) -> String {
    let version = crate::version::display_version(crate::version::tag_version(tag));
    if version.is_empty() || !version.contains(|c: char| c.is_ascii_digit()) {
        return name.to_string();
    }
    // `1.2`가 `11.2`의 뒷부분이나 `1.2.3`의 앞부분과 맞지 않게 앞뒤가 숫자나 점+숫자이면 바꾸지 않는다.
    let mut out = String::new();
    let mut rest = name;
    while let Some(at) = rest.find(&version) {
        let (before, after) = (&rest[..at], &rest[at + version.len()..]);
        let joined = before.ends_with(|c: char| c.is_ascii_digit())
            || after.starts_with(|c: char| c.is_ascii_digit())
            || (after.starts_with('.') && after[1..].starts_with(|c: char| c.is_ascii_digit()));
        out.push_str(before);
        out.push_str(if joined { &version } else { "*" });
        rest = after;
    }
    out + rest
}

/// 버전만 다른 같은 종류의 파일인지
pub fn matches_pattern(pattern: &str, name: &str, tag: &str) -> bool {
    asset_pattern(name, tag).eq_ignore_ascii_case(pattern)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_one_line_without_secrets() {
        assert_eq!(checked(" set \r\n theme\u{7} = dark ").unwrap(), "set theme = dark");
        for secret in ["token: ghp_0123456789abcdefghijABCDEFGHIJ", "set API_KEY=abcdef123456", "https://me:pw123@host/x", "-----BEGIN RSA PRIVATE KEY-----"] {
            let error = checked(secret).unwrap_err();
            assert!(matches!(error, PatchCrabError::InvalidInput(m) if m.code == crate::message::MessageCode::SetupLooksSecret), "{secret}");
        }
        for fine in ["Added the API key to the app's settings screen", "password: <asked the user>", "token limit = 8k", "Set log=debug"] {
            assert!(checked(fine).is_ok(), "{fine}");
        }
        assert!(checked("  ").is_err() && checked(&"가".repeat(MAX_TEXT + 1)).is_err());
    }

    #[test]
    fn remembers_the_kind_of_file_without_its_version() {
        assert_eq!(asset_pattern("Sample-1.2.0-win-x64.zip", "v1.2.0"), "Sample-*-win-x64.zip");
        assert_eq!(asset_pattern("Sample-11.2.0.exe", "1.2.0"), "Sample-11.2.0.exe");
        assert_eq!(asset_pattern("Sample.exe", "nightly"), "Sample.exe");
        assert!(matches_pattern("Sample-*-win-x64.zip", "sample-1.3.0-win-x64.zip", "v1.3.0"));
        assert!(!matches_pattern("Sample-*-win-x64.zip", "Sample-1.3.0-win-x64-full.zip", "v1.3.0"));
    }
}
