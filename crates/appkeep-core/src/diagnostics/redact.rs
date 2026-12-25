//! @file redact.rs
//! @brief 로그와 진단 파일에서 개인 정보와 비밀 값을 가림
//!
//! 로그를 쓸 때와 진단 파일을 만들 때 모두 이 파일만 거친다. 가린 자리에는 `<user>`처럼 무엇을 가렸는지 남긴다.

use regex::{Captures, Regex};
use std::collections::HashSet;
use std::sync::LazyLock;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Redacted {
    pub text: String,
    /// 가린 곳의 수
    pub count: usize,
}

/// 이 PC에서만 뜻이 있는 이름. 경로 밖에 따로 적혀 있어도 가린다.
#[derive(Debug, Clone)]
struct Name {
    pattern: Regex,
    label: &'static str,
}

#[derive(Debug, Clone, Default)]
pub struct Redactor {
    names: Vec<Name>,
    /// 공개된 것을 확인한 저장소(소문자 `소유자/이름`)
    public_repos: HashSet<String>,
}

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("valid redaction regex")
}

static HEADER: LazyLock<Regex> =
    LazyLock::new(|| regex(r#"(?i)\b((?:proxy-)?authorization|(?:set-)?cookie)(\\?["']?\s*[:=]\s*\\?["']?)([^\s"<][^\r\n"<]*)"#));
static TOKEN: LazyLock<Regex> = LazyLock::new(|| {
    regex(r"\b(?:gh[pousr]_|github_pat_|glpat-|npm_|pypi-|xox[abprs]-|sk-|AKIA)[A-Za-z0-9_\-]{8,}")
});
static SCHEME: LazyLock<Regex> = LazyLock::new(|| regex(r"(?i)\b(bearer|basic)\s+[A-Za-z0-9._~+/=\-]{8,}"));
static PAIR: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r#"(?i)((?:^|[^A-Za-z0-9])(?:[A-Za-z0-9]+[_\-])*(?:token|secret|password|passwd|pwd|passphrase|api_?key|apikey|(?:access|private|client|license|product)[_\-]?key|key|sig|signature|credential)s?)(\\?["']?\s*[:=]\s*\\?["']?|\s+["']?)([^\s"'&,;<>\\]+)"#,
    )
});
static URL: LazyLock<Regex> = LazyLock::new(|| regex(r#"(?i)\b([a-z][a-z0-9+.\-]*)://([^\s"'<>\\|]+)"#));
static UNC: LazyLock<Regex> = LazyLock::new(|| {
    regex(r#"(^|[\s"'=(,\[])(\\{2}|\\{4})([^\\/\s"'<>|:*?.][^\\/\s"'<>|:*?]*)(\\{1,2})([^\\/\s"'<>|:*?]+)"#)
});
static USER_DIR: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r#"(?i)((?:\\|/|%5c|%2f)(?:users|documents and settings|docume~\d)(?:\\u005c|\\|/|%5c|%2f)+)((?:\\u[0-9a-f]{4}|[^\\/"'<>|:*?\r\n])+)"#,
    )
});
static SEPARATOR: LazyLock<Regex> = LazyLock::new(|| regex(r"(?i)%5c|%2f|\\u005c"));
static SID: LazyLock<Regex> = LazyLock::new(|| regex(r"(?i)\bS-1-5-21-\d+-\d+-\d+(?:-\d+)?"));
static EMAIL: LazyLock<Regex> =
    LazyLock::new(|| regex(r"[A-Za-z0-9._%+\-]+@[A-Za-z][A-Za-z0-9\-]*(?:\.[A-Za-z0-9\-]+)*\.[A-Za-z]{2,}\b"));
static GITHUB_PATH: LazyLock<Regex> =
    LazyLock::new(|| regex(r"^(?i)((?:www\.|api\.|raw\.|codeload\.)?github(?:usercontent)?\.com/(?:repos/)?)([^/]+)/([^/]+)(.*)$"));

/// 모든 PC에 있는 공용 폴더의 이름
const SHARED_PROFILES: [&str; 4] = ["public", "default", "default user", "all users"];

impl Redactor {
    /// 지금 로그인한 사용자와 PC의 이름을 가린다.
    pub fn system() -> Self {
        let read = |name: &str| std::env::var(name).unwrap_or_default();
        let profile = read("USERPROFILE");
        let folder = profile.rsplit(['\\', '/']).next().unwrap_or_default().to_string();
        Self::with_names([
            (read("USERNAME"), "<user>"),
            (folder, "<user>"),
            (read("COMPUTERNAME"), "<computer>"),
            (read("USERDOMAIN"), "<domain>"),
            (read("USERDNSDOMAIN"), "<domain>"),
        ])
    }

    /// 두 글자 이하의 이름은 다른 낱말에 섞여 있을 때가 많아 경로에 있을 때만 가린다.
    pub fn with_names<'a>(names: impl IntoIterator<Item = (impl AsRef<str> + 'a, &'static str)>) -> Self {
        let mut seen = HashSet::new();
        let names = names
            .into_iter()
            .map(|(name, label)| (name.as_ref().trim().to_string(), label))
            .filter(|(name, _)| name.chars().count() > 2 && seen.insert(name.to_lowercase()))
            .map(|(name, label)| Name { pattern: name_pattern(&name), label })
            .collect();
        Self { names, public_repos: HashSet::new() }
    }

    pub fn allow_repos(mut self, repos: impl IntoIterator<Item = String>) -> Self {
        self.public_repos.extend(repos.into_iter().map(|r| r.to_ascii_lowercase()));
        self
    }

    pub fn apply(&self, text: &str) -> Redacted {
        let mut count = 0;
        let mut replace = |text: String, regex: &Regex, with: &dyn Fn(&Captures) -> Option<String>| {
            regex
                .replace_all(&text, |found: &Captures| match with(found) {
                    Some(new) => {
                        count += 1;
                        new
                    }
                    None => found[0].to_string(),
                })
                .into_owned()
        };
        let mut text = replace(text.to_string(), &HEADER, &|c| Some(format!("{}{}<redacted>", &c[1], &c[2])));
        text = replace(text, &TOKEN, &|_| Some("<redacted>".into()));
        text = replace(text, &SCHEME, &|c| Some(format!("{} <redacted>", &c[1])));
        text = replace(text, &URL, &|c| self.url(&c[1], &c[2]));
        text = replace(text, &PAIR, &|c| secret_pair(&c[1], &c[2], &c[3]));
        text = replace(text, &UNC, &|c| Some(format!("{}{}<server>{}<share>", &c[1], &c[2], &c[4])));
        text = replace(text, &USER_DIR, &|c| user_dir(&c[1], &c[2]));
        text = replace(text, &SID, &|_| Some("<sid>".into()));
        text = replace(text, &EMAIL, &|_| Some("<email>".into()));
        for name in &self.names {
            text = replace(text, &name.pattern, &|c| {
                let part = |i: usize| c.get(i).map_or("", |m| m.as_str());
                Some(format!("{}{}{}", part(1), name.label, part(2)))
            });
        }
        Redacted { text, count }
    }

    /// 계정과 `?` · `#` 뒤를 지우고, 공개된 것을 확인하지 못한 저장소와 내부 주소는 이름까지 가린다.
    fn url(&self, scheme: &str, rest: &str) -> Option<String> {
        let kept = rest.split(['?', '#']).next().unwrap_or_default();
        let (authority, path) = kept.split_at(kept.find('/').unwrap_or(kept.len()));
        let host = authority.rsplit('@').next().unwrap_or_default();
        // `file:///C:/...`는 이 PC의 경로이므로 경로 규칙에 맡긴다.
        if host.is_empty() {
            return None;
        }
        let address = format!("{host}{path}");
        let new = if is_internal_host(host) {
            format!("{scheme}://<internal>")
        } else if let Some(c) = GITHUB_PATH.captures(&address) {
            let repo = format!("{}/{}", &c[2], c[3].trim_end_matches(".git")).to_ascii_lowercase();
            if self.public_repos.contains(&repo) {
                format!("{scheme}://{address}")
            } else {
                format!("{scheme}://{}<repo>{}", &c[1], &c[4])
            }
        } else {
            format!("{scheme}://{address}")
        };
        (new != format!("{scheme}://{rest}")).then_some(new)
    }
}

/// 뒤의 낱말이 값인지 문장의 다음 낱말인지 `=`나 `:` 없이는 알 수 없어, 띄어쓰기로 이어지면 `--token 값` 형식만 가린다.
fn secret_pair(name: &str, separator: &str, value: &str) -> Option<String> {
    let option = name.trim_start_matches(|c: char| !matches!(c, '-' | '/')).starts_with(['-', '/']);
    let assigned = separator.contains([':', '=']);
    // `registry key: ...`처럼 비밀이 아닌 말이 많아, `key` 하나만 있으면 `=`일 때만 가린다.
    let plain_key = name.trim_start_matches(|c: char| !c.is_ascii_alphanumeric()).eq_ignore_ascii_case("key");
    let hidden = if plain_key && !option { separator.contains('=') } else { assigned || option };
    (hidden && !value.starts_with("//")).then(|| format!("{name}{separator}<redacted>"))
}

fn user_dir(prefix: &str, name: &str) -> Option<String> {
    // 주소로 바뀐 경로에서는 구분자도 `%5C`이므로 이름만 떼어 낸다.
    let end = SEPARATOR.find(name).map_or(name.len(), |m| m.start());
    let (name, rest) = name.split_at(end);
    let shared = SHARED_PROFILES.iter().any(|p| name.eq_ignore_ascii_case(p));
    (!shared).then(|| format!("{prefix}<user>{rest}"))
}

fn is_internal_host(host: &str) -> bool {
    let name = host.rsplit_once(':').filter(|(_, port)| port.bytes().all(|b| b.is_ascii_digit())).map_or(host, |(h, _)| h);
    let lower = name.to_ascii_lowercase();
    if let Ok(ip) = lower.trim_matches(['[', ']']).parse::<std::net::IpAddr>() {
        return match ip {
            std::net::IpAddr::V4(ip) => ip.is_private() || ip.is_loopback() || ip.is_link_local(),
            std::net::IpAddr::V6(_) => true,
        };
    }
    !lower.contains('.')
        || [".local", ".lan", ".internal", ".intranet", ".corp", ".home", ".localdomain", ".home.arpa"]
            .iter()
            .any(|suffix| lower.ends_with(suffix))
}

/// 원래 글자, 주소에 쓰는 `%XX`, JSON의 `\uXXXX`, 짧은 이름(`ADMINI~1`)을 모두 찾는다.
fn name_pattern(name: &str) -> Regex {
    let percent: String = name
        .bytes()
        .map(|b| if b.is_ascii_alphanumeric() { char::from(b).to_string() } else { format!("%{b:02X}") })
        .collect();
    let escaped: String = name.encode_utf16().map(|u| format!(r"\\u{u:04x}")).collect();
    let short: String = name.chars().filter(|c| c.is_ascii_alphanumeric()).take(6).collect();
    let mut forms = vec![regex::escape(name), regex::escape(&percent), escaped];
    if short.len() >= 3 {
        forms.push(format!(r"{short}~\d"));
    }
    let forms = forms.join("|");
    // 한글 이름 뒤에는 조사가 바로 붙으므로 영문과 숫자로만 된 이름만 낱말 경계를 본다.
    if name.is_ascii() {
        regex(&format!(r"(?i)(^|[^A-Za-z0-9])(?:{forms})([^A-Za-z0-9]|$)"))
    } else {
        regex(&format!(r"(?i)()(?:{forms})()"))
    }
}

#[cfg(test)]
mod tests;
