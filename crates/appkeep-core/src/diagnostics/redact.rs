//! @file redact.rs
//! @brief 로그와 진단 파일에서 개인 정보와 비밀 값을 가림
//!
//! 로그를 쓸 때와 진단 파일을 만들 때 모두 이 파일만 거친다. 가린 자리에는 `<user>`처럼 무엇을 가렸는지 남긴다.

use regex::{Captures, Regex};
use serde_json::Value;
use std::collections::HashSet;
use std::ops::Range;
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
    /// 두 글자 이하의 이름은 다른 낱말에 섞여 있을 때가 많아 더 엄격하게 본다.
    short: bool,
    ascii: bool,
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
/// 앞의 낱말은 `path:\\서버`처럼 붙여 쓴 것이다. 한 글자면 JSON으로 바뀐 드라이브(`C:\\Users`)이므로 두 글자부터 본다.
static UNC: LazyLock<Regex> = LazyLock::new(|| {
    regex(&format!(r#"(^|[\s"'=(,\[;|]|[A-Za-z0-9_]{{2,}}:)(\\{{2}}|\\{{4}}){SHARE}"#))
});
static LONG_UNC: LazyLock<Regex> = LazyLock::new(|| regex(&format!(r#"((?:\\{{2}}|\\{{4}})[?.]\\{{1,2}}(?i:UNC))(\\{{1,2}}){SHARE}"#)));
/// 서버와 공유 이름. 공유 이름의 빈칸은 뒤에 `\`가 이어질 때만 이름의 일부로 본다.
const SHARE: &str = r#"([^\\/\s"'<>|:*?.][^\\/\s"'<>|:*?]*)(\\{1,2})(?:[^\\/"'<>|:*?\r\n]+(\\{1,2})|[^\\/\s"'<>|:*?]+)"#;
/// 경로가 시작하는 자리. `https://`나 `HKLM:\`은 앞에 글자가 더 있어 드라이브가 아니다.
static PATH_START: LazyLock<Regex> = LazyLock::new(|| regex(r"(?:(?:^|[^A-Za-z0-9])[A-Za-z]:|<share>)(\\{1,4}|/)"));
static STANDARD_FOLDER: LazyLock<Regex> = LazyLock::new(|| {
    regex(r"(?i)^(?:windows|program files(?: \((?:x86|arm)\))?|programdata|users|documents and settings|progra~\d|docume~\d)$")
});
/// 폴더 이름에도 점이 들어가므로 알려진 확장자로만 파일을 구분한다.
static FILE_NAME: LazyLock<Regex> = LazyLock::new(|| {
    regex(concat!(
        r"(?i)^.*?\.(?:exe|msi|msp|mst|msix|msixbundle|appx|appxbundle|cab|zip|7z|rar|gz|xz|tar|tgz|iso|nupkg|whl|jar|",
        r"dll|sys|ocx|pdb|inf|com|bat|cmd|ps1|vbs|js|mjs|py|lnk|ico|png|log|jsonl?|ya?ml|toml|xml|ini|cfg|config|reg|",
        r"txt|md|html?|csv|db|dat|bin|tmp|part|bak|old|appimage|deb|desktop|service|conf|sh)(?:[^A-Za-z0-9]|$)"
    ))
});
/// 자유 문장에 적힌 winget 패키지 ID와 프로그램 이름. `admin`이나 `MSI`가 사용자나 PC의 이름이어도 원인을 찾는 데 필요하다.
static KNOWN_ID: LazyLock<Regex> = LazyLock::new(|| {
    regex(concat!(
        r#"(?i)--id['"]?[\s=,]+['"]?([a-z0-9][a-z0-9+_\-]*(?:\.[a-z0-9+_\-]+)+)"#,
        r"|App id: (\S+) App name: [^\r\n]+|Manifest fields: Name \[[^\]\r\n]+\]"
    ))
});
/// 값이 정해진 코드, ID, 등록 이름, 프로그램 이름, 버전인 필드. 이름과 같은 낱말이 있어도 사람이나 PC를 가리키지 않는다.
const CODED_FIELDS: &[&str] = &[
    "apt", "arch", "app_name", "asset_version_detected", "close_block", "code", "command", "confirmed_match", "desktop", "display", "edition", "elevation",
    "event", "file_scope", "flatpak", "id", "install_scope", "install_state", "installed_architecture", "installed_scope", "installer_category",
    "installer_kind", "kernel", "kind", "local_identifier", "management", "manager", "method", "name", "npm", "origin", "outcome", "package",
    "process", "processes", "reinstall_command", "release_tag", "remaining", "running_processes", "scope", "scope_argument",
    "scope_support", "snap", "source", "sources", "stage", "state_basis", "status", "tier", "auto_tier", "upgrade_behavior", "uv", "version",
    "version_after", "webview2", "winget", "winget_log", "winget_source",
];
/// 배포 파일의 이름이나 패키지 ID, 실행한 명령. 삭제 명령처럼 경로가 들어 있을 때는 이름도 가린다.
const FILE_FIELDS: &[&str] = &["artifact_name", "checksum_asset_name", "file", "program"];
/// 회사 계정의 OneDrive 폴더는 사용자 폴더 안에 있어도 회사 이름이 붙는다.
static ONEDRIVE: LazyLock<Regex> = LazyLock::new(|| regex(r#"(?i)(OneDrive - )([^\\/:*?"<>|\r\n]+)"#));
static USER_DIR: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r#"(?i)((?:\\|/|%5c|%2f)(?:users|documents and settings|docume~\d)(?:\\u005c|\\|/|%5c|%2f)+)((?:\\u[0-9a-f]{4}|[^\\/"'<>|:*?\r\n])+)"#,
    )
});
/// Linux의 홈 폴더, 이동식 디스크, 사용자 실행 폴더. 주소 속의 `/home/`은 앞에 글자가 있어 걸리지 않는다.
#[cfg(not(windows))]
static UNIX_USER: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r#"((?:^|file://|[^A-Za-z0-9._~%/<>\\@+\-])/(?:home|media|run/media|run/user)/|(?i:%2f(?:home|media|run%2fmedia|run%2fuser)%2f))([^/\\"'<>|:*?\s]+)"#,
    )
});
/// 폴더가 하나 이상 이어지는 Linux의 절대 경로. `/quiet`나 `소유자/이름`은 경로로 보지 않는다.
#[cfg(not(windows))]
static UNIX_START: LazyLock<Regex> =
    LazyLock::new(|| regex(r#"(?:^|file://|[^A-Za-z0-9._~%/<>\\@+\-])(/)[^/\s:"'<>|]+/"#));
static SEPARATOR: LazyLock<Regex> = LazyLock::new(|| regex(r"(?i)%5c|%2f|\\u005c"));
static SID: LazyLock<Regex> = LazyLock::new(|| regex(r"(?i)\bS-1-5-21-\d+-\d+-\d+(?:-\d+)?"));
static EMAIL: LazyLock<Regex> =
    LazyLock::new(|| regex(r"[A-Za-z0-9._%+\-]+@[A-Za-z][A-Za-z0-9\-]*(?:\.[A-Za-z0-9\-]+)*\.[A-Za-z]{2,}\b"));
static GITHUB_PATH: LazyLock<Regex> =
    LazyLock::new(|| regex(r"^(?i)((?:www\.|api\.|raw\.|codeload\.)?github(?:usercontent)?\.com/(?:repos/)?)([^/]+)/([^/]+)(.*)$"));

/// PC의 이름과, 도메인이 붙어 있으면 그것을 뺀 이름. 배포판이 처음에 정하는 이름은 누구의 PC인지 알려 주지 않고,
/// 가리면 배포판과 패키지의 이름까지 사라져 뺀다.
#[cfg(not(windows))]
fn host_names(host: &str) -> Vec<(String, &'static str)> {
    [host, host.split('.').next().unwrap_or_default()]
        .into_iter()
        .filter(|name| !["localhost", "ubuntu", "debian", "linux"].contains(&name.to_lowercase().as_str()))
        .map(|name| (name.to_string(), "<computer>"))
        .collect()
}

/// 모든 PC에 있는 공용 폴더의 이름
const SHARED_PROFILES: [&str; 4] = ["public", "default", "default user", "all users"];

impl Redactor {
    /// 지금 로그인한 사용자와 PC의 이름을 가린다.
    pub fn system() -> Self {
        let read = |name: &str| std::env::var(name).unwrap_or_default();
        let last = |path: &str| path.rsplit(['\\', '/']).next().unwrap_or_default().to_string();
        #[cfg(not(windows))]
        {
            let host = std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default();
            let users = [read("USER"), read("LOGNAME"), last(read("HOME").trim_end_matches('/'))];
            return Self::with_names(users.map(|name| (name, "<user>")).into_iter().chain(host_names(host.trim())));
        }
        #[cfg(windows)]
        let profile = read("USERPROFILE");
        #[cfg(windows)]
        Self::with_names([
            (read("USERNAME"), "<user>"),
            (last(&profile), "<user>"),
            (last(&short_path(&profile)), "<user>"),
            (read("COMPUTERNAME"), "<computer>"),
            (read("USERDOMAIN"), "<domain>"),
            (read("USERDNSDOMAIN"), "<domain>"),
        ])
    }

    /// `User`처럼 가린 자리에 쓰는 말과 같은 이름은 누구인지 알려 주지 않고, 가리면 `user` 같은 값까지 사라져 빼 둔다.
    pub fn with_names<'a>(names: impl IntoIterator<Item = (impl AsRef<str> + 'a, &'static str)>) -> Self {
        let mut seen = HashSet::new();
        let names = names
            .into_iter()
            .map(|(name, label)| (name.as_ref().trim().to_string(), label))
            .filter(|(name, _)| !["", "user", "computer", "domain"].contains(&name.to_lowercase().as_str()))
            .filter(|(name, _)| seen.insert(name.to_lowercase()))
            .map(|(name, label)| Name {
                pattern: name_pattern(&name),
                label,
                short: name.chars().count() <= 2,
                ascii: name.is_ascii(),
            })
            .collect();
        Self { names, public_repos: HashSet::new() }
    }

    pub fn allow_repos(mut self, repos: impl IntoIterator<Item = String>) -> Self {
        self.public_repos.extend(repos.into_iter().map(|r| r.to_ascii_lowercase()));
        self
    }

    pub fn apply(&self, text: &str) -> Redacted {
        self.mask(text, &self.names)
    }

    /// 정해진 코드, ID, 프로그램 이름, 버전만 든 값. 이름은 가리지 않고 경로, 비밀 값, 주소만 가린다.
    pub fn apply_coded(&self, text: &str) -> Redacted {
        self.mask(text, &[])
    }

    /// JSON의 값만 가리고 필드 이름은 바꾸지 않는다. 글로 바꾸면 `\\`나 `\"`에 규칙이 어긋나므로 바꾸기 전에 거친다.
    pub fn apply_json(&self, value: &mut Value) {
        self.field("", value);
    }

    fn field(&self, name: &str, value: &mut Value) {
        match value {
            Value::String(text) if is_secret_field(name) && !text.is_empty() => *text = "<redacted>".into(),
            Value::String(text) if name == "install_location" => *text = self.apply_folder(text).text,
            Value::String(text) if is_coded_field(name) || (FILE_FIELDS.contains(&name) && !text.contains(['\\', ':']) && !text.starts_with('/')) => *text = self.apply_coded(text).text,
            Value::String(text) => *text = self.apply(text).text,
            Value::Array(items) => {
                // 명령의 인자 가운데 옵션 이름과 winget에 넘기는 정해진 값
                let mut coded = false;
                for item in items {
                    let option = item.as_str().is_some_and(|t| t.starts_with('-') && t.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'));
                    let known = item.as_str().is_some_and(|t| ["--id", "--source", "--scope", "--version"].contains(&t));
                    self.field(if name == "args" && (option || coded) { "code" } else { name }, item);
                    coded = known;
                }
            }
            Value::Object(fields) => fields.iter_mut().for_each(|(name, value)| self.field(name, value)),
            _ => {}
        }
    }

    fn mask(&self, text: &str, names: &[Name]) -> Redacted {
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
        let share = |c: &Captures| {
            let end = c.get(5).map_or("", |m| m.as_str());
            // JSON으로 바뀐 `HKLM:\\SOFTWARE`는 레지스트리 경로이다.
            let registry = ["hklm:", "hkcu:", "hkcr:", "hku:", "hkcc:"].contains(&c[1].to_ascii_lowercase().as_str());
            (!registry).then(|| format!("{}{}<server>{}<share>{end}", &c[1], &c[2], &c[4]))
        };
        text = replace(text, &LONG_UNC, &share);
        text = replace(text, &UNC, &share);
        text = replace(text, &USER_DIR, &|c| user_dir(&c[1], &c[2]));
        #[cfg(not(windows))]
        {
            text = replace(text, &UNIX_USER, &|c| {
                // 주소에 적힌 경로는 구분자도 `%2F`로 적혀 있어 이름 뒤의 폴더까지 이어진다.
                let rest = SEPARATOR.find(&c[2]).map_or("", |m| &c[2][m.start()..]);
                let id = c[1].to_ascii_lowercase().replace("%2f", "/").ends_with("/run/user/");
                Some(format!("{}{}{rest}", &c[1], if id { "<uid>" } else { "<user>" }))
            });
        }
        text = replace(text, &SID, &|_| Some("<sid>".into()));
        text = replace(text, &EMAIL, &|_| Some("<email>".into()));
        text = replace(text, &ONEDRIVE, &|c| Some(format!("{}<folder>", &c[1])));
        for name in names {
            // 앞뒤 글자를 함께 찾으면 `john\john`의 두 번째 이름을 놓치므로, 이름만 찾고 앞뒤는 따로 본다.
            let source = std::mem::take(&mut text);
            let known = known_ids(&source);
            text = name
                .pattern
                .replace_all(&source, |c: &Captures| {
                    let at = c.get(0).map_or(0..0, |m| m.range());
                    let within = known.iter().any(|k| k.start <= at.start && at.end <= k.end);
                    if !within && name.stands_alone(&source[..at.start], &c[0], &source[at.end..]) {
                        count += 1;
                        name.label.to_string()
                    } else {
                        c[0].to_string()
                    }
                })
                .into_owned();
        }
        let (text, folders) = hide_folders(&text);
        Redacted { text, count: count + folders }
    }

    /// 폴더 경로만 든 값. 마지막 이름도 파일이 아니라 폴더이다.
    pub fn apply_folder(&self, path: &str) -> Redacted {
        let end = crate::paths::HOST.separator();
        let Redacted { text, count } = self.apply(&format!("{}{end}", path.trim_end_matches(['\\', '/'])));
        Redacted { text: text.trim_end_matches(end).to_string(), count }
    }

    /// 계정과 `?` · `#` 뒤를 지우고, 공개된 것을 확인하지 못한 저장소와 내부 주소는 이름까지 가린다.
    fn url(&self, scheme: &str, rest: &str) -> Option<String> {
        let kept = rest.split(['?', '#']).next().unwrap_or_default();
        if scheme.eq_ignore_ascii_case("file") {
            let address = kept.trim_start_matches('/');
            let slashes = &kept[..kept.len() - address.len()];
            let mut parts = address.splitn(3, '/');
            let (server, shared) = (parts.next().unwrap_or_default(), parts.next().map_or("", |_| "/<share>"));
            // `file:///C:/...`는 이 PC의 경로이므로 경로 규칙에 맡긴다.
            let local = slashes.len() == 1 || server.is_empty() || server.eq_ignore_ascii_case("localhost");
            let tail = parts.next().map_or(String::new(), |tail| format!("/{tail}"));
            return (!local).then(|| format!("{scheme}://{slashes}<server>{shared}{tail}"));
        }
        let (authority, path) = kept.split_at(kept.find('/').unwrap_or(kept.len()));
        let host = authority.rsplit('@').next().unwrap_or_default();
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

/// `"client_secret": "값"`처럼 필드 이름이 비밀 값임을 알려 주는 경우
fn is_secret_field(name: &str) -> bool {
    let line = format!("{name}: x");
    HEADER.is_match(&line) || PAIR.captures(&line).is_some_and(|c| secret_pair(&c[1], &c[2], &c[3]).is_some())
}

fn is_coded_field(name: &str) -> bool {
    CODED_FIELDS.contains(&name) || ["_id", "_version", "_code"].iter().any(|end| name.ends_with(end))
}

/// 앞의 `App name:` 같은 표시도 함께 남긴다. 표시가 사라지면 두 번째로 가릴 때 찾지 못한다.
/// 패키지 ID는 같은 글의 다른 자리에 나온 것도 찾는다.
fn known_ids(text: &str) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    for c in KNOWN_ID.captures_iter(text) {
        found.extend(c.get(0).map(|m| m.range()));
        if let Some(id) = c.get(1).or(c.get(2)).map(|m| m.as_str()) {
            found.extend(text.match_indices(id).map(|(at, _)| at..at + id.len()));
        }
    }
    found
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
    regex(&format!("(?i){}", forms.join("|")))
}

impl Name {
    /// 찾은 자리가 다른 낱말의 일부가 아니라 이름인지 앞뒤 글자로 정한다.
    fn stands_alone(&self, before: &str, found: &str, after: &str) -> bool {
        // 이미 가린 자리와, `setup.msi`처럼 이름과 같은 확장자
        let extension = before.ends_with('.')
            && after.chars().next().is_none_or(|c| !c.is_alphanumeric())
            && FILE_NAME.is_match(&format!("a.{found}"));
        if extension || (before.ends_with('<') && after.starts_with('>')) {
            return false;
        }
        // 주소의 `%5C` · `%20`은 글자가 아니라 구분자이다.
        let coded = |at: &[u8]| matches!(at, [b'%', b'0'..=b'7', hex] if hex.is_ascii_hexdigit());
        let coded_before = before.len() >= 3 && coded(&before.as_bytes()[before.len() - 3..]);
        let coded_after = after.len() >= 3 && coded(&after.as_bytes()[..3]);
        let sides = [
            before.chars().next_back().filter(|_| !coded_before),
            after.chars().next().filter(|_| !coded_after),
        ];
        match (self.short, self.ascii) {
            // 한글 이름 뒤에는 조사가 바로 붙으므로 영문과 숫자로만 된 이름만 낱말 경계를 본다.
            (false, false) => true,
            (false, true) => sides.iter().flatten().all(|c| !c.is_ascii_alphanumeric()),
            (true, false) => {
                // `\uXXXX`와 `%XX`로 적힌 글자가 이어지면 다른 낱말의 일부이다.
                let continues = (found.starts_with("\\u") && after.starts_with("\\u"))
                    || (found.starts_with('%') && after.starts_with('%') && !coded_after);
                !continues && sides.iter().flatten().all(|c| !c.is_alphanumeric())
            }
            // `Acme.go`나 `--go`처럼 패키지 ID와 옵션에 든 것은 남긴다.
            (true, true) => {
                let near_path = coded_before || coded_after || sides.iter().flatten().any(|c| "\\/\"'".contains(*c));
                (found.len() > 1 || near_path)
                    && sides.iter().flatten().all(|c| c.is_whitespace() || "\\/\"'()[],".contains(*c))
            }
        }
    }
}

/// 표준 폴더 밖의 경로는 드라이브와 파일 이름, 폴더의 깊이만 남긴다. 폴더 이름에 사람이나 회사의 이름이 들어 있을 수 있다.
/// 문장 안의 경로가 어디서 끝나는지는 정확히 알 수 없어, 빈칸이 든 마지막 폴더 이름은 뒷부분이 남을 수 있다.
fn hide_folders(text: &str) -> (String, usize) {
    let (mut out, mut at, mut count) = (String::with_capacity(text.len()), 0, 0);
    while let Some(start) = path_start(text, at) {
        let first = start.get(1).map_or(0..0, |m| m.range());
        // JSON으로 바뀐 글에서는 구분자가 `\\`이고, 하나뿐인 `\`는 `\n`이나 `\"`이다.
        let least = if first.len() == 1 { 1 } else { 2 };
        // `D:`나 `\\?\D:`로 시작하는 값
        let leading = first.start <= 6 && !text[..first.start].contains(char::is_whitespace);
        out.push_str(&text[at..first.end]);
        at = first.end;
        let (mut depth, mut standard) = (0, false);
        // 홈 폴더 바로 아래에서, 정해진 이름인지 확인할 폴더의 깊이
        #[cfg(not(windows))]
        let mut own_folder = None;
        loop {
            let rest = &text[at..];
            let end = rest.find(['\\', '/', ':', '*', '?', '"', '|', '\r', '\n']).unwrap_or(rest.len());
            let (name, after) = rest.split_at(end);
            // 경로에 두 구분자가 섞일 수 있다. 폴더 이름은 빈칸으로 끝나지 않으므로 빈칸 뒤의 `/`는 `/quiet` 같은 옵션이다.
            let option = after.starts_with('/') && name.ends_with(char::is_whitespace);
            let separator = if option { 0 } else { after.len() - after.trim_start_matches(['\\', '/']).len() };
            let least = if after.starts_with('/') { 1 } else { least };
            let file = FILE_NAME.find(name).map(|m| name[..m.end()].trim_end_matches(|c: char| !c.is_ascii_alphanumeric()).len());
            let hidden = name.is_empty() || (name.starts_with('<') && name.ends_with('>'));
            // 파일 이름 뒤에 빈칸이 이어지면 다음 인자이다.
            let ends = separator < least || file.is_some_and(|len| name[len..].starts_with(char::is_whitespace));
            if !ends {
                standard |= depth == 0 && STANDARD_FOLDER.is_match(name);
                #[cfg(windows)]
                let mount = false;
                // `/run/media/이름`은 이동식 디스크이고, 그 밖의 `/run`은 시스템 폴더이다.
                #[cfg(not(windows))]
                let mount = (depth == 0 && (UNIX_MOUNTS.contains(&name) || (name == "run" && after.starts_with("/media/"))))
                        || (depth == 1 && name == "media" && text[..at].ends_with("/run/"));
                #[cfg(not(windows))]
                {
                    standard |= depth == 0 && !mount && UNIX_FOLDERS.contains(&name);
                    if depth == 0 && ["home", "root"].contains(&name) {
                        own_folder = Some(if name == "home" { 2 } else { 1 });
                    }
                    if own_folder == Some(depth) {
                        standard = is_common_home_folder(name);
                    }
                }
                if standard || hidden || mount {
                    out.push_str(name);
                } else {
                    out.push_str("<folder>");
                    count += 1;
                }
                out.push_str(&after[..separator]);
                at += end + separator;
                depth += 1;
                continue;
            }
            #[cfg(not(windows))]
            if own_folder == Some(depth) {
                standard = is_common_home_folder(name.split_whitespace().next().unwrap_or_default());
            }
            if !standard && !hidden && file.is_none() {
                // 값 전체가 경로이면 빈칸까지 이름이고, 문장 안이면 첫 낱말까지만 이름으로 본다.
                let alone = leading && after.is_empty();
                let len = if alone { name.len() } else { name.find([' ', '\t', '\'', ',', ';', ')', ']']).unwrap_or(name.len()) };
                if len > 0 && !name[..len].starts_with('<') && !STANDARD_FOLDER.is_match(&name[..len]) {
                    out.push_str("<folder>");
                    count += 1;
                    at += len;
                }
            }
            break;
        }
    }
    out.push_str(&text[at..]);
    (out, count)
}

fn path_start(text: &str, at: usize) -> Option<Captures<'_>> {
    let drive = PATH_START.captures_at(text, at);
    #[cfg(not(windows))]
    {
        let start = |c: &Captures| c.get(1).map_or(usize::MAX, |m| m.start());
        return drive.into_iter().chain(UNIX_START.captures_at(text, at)).min_by_key(start);
    }
    #[cfg(windows)]
    drive
}

/// 프로그램과 시스템 파일이 있는 폴더. 사람이나 회사의 이름이 들어가지 않아 그대로 남긴다. 홈 폴더의 이름은 먼저 가린다.
#[cfg(not(windows))]
const UNIX_FOLDERS: [&str; 18] = [
    "bin", "boot", "dev", "etc", "home", "lib", "lib64", "opt", "proc", "root", "run", "sbin", "snap", "sys", "tmp", "usr", "var", "lost+found",
];
/// 홈 폴더 아래에서 그대로 남기는 폴더. 다른 폴더의 이름에는 회사나 작업의 이름이 들어 있을 수 있다.
#[cfg(not(windows))]
fn is_common_home_folder(name: &str) -> bool {
    name.starts_with('.') || ["bin", "Applications", "Downloads", "Desktop", "snap"].contains(&name)
}
#[cfg(not(windows))]
const UNIX_MOUNTS: [&str; 3] = ["media", "mnt", "srv"];

/// Windows가 만든 짧은 이름(`ADMINI~1`)의 경로. 한글 이름은 규칙으로 짐작할 수 없는 글자로 바뀌어 직접 묻는다.
#[cfg(windows)]
fn short_path(path: &str) -> String {
    use windows_sys::Win32::Storage::FileSystem::GetShortPathNameW;
    let wide: Vec<u16> = path.encode_utf16().chain([0]).collect();
    let mut buffer = [0u16; 1024];
    let len = unsafe { GetShortPathNameW(wide.as_ptr(), buffer.as_mut_ptr(), buffer.len() as u32) } as usize;
    String::from_utf16_lossy(buffer.get(..len).unwrap_or_default())
}

#[cfg(test)]
mod tests;
