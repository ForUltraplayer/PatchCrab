//! @file zone.rs
//! @brief NTFS Zone.Identifier 출처 URL 파싱 · GitHub 주소 판별 · Downloads 아카이브 출처 맵

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use url::Url;

const RESERVED_OWNERS: &[&str] = &[
    "sponsors",
    "orgs",
    "topics",
    "search",
    "settings",
    "features",
    "marketplace",
    "releases",
    "login",
    "signup",
    "about",
    "pricing",
    "explore",
    "notifications",
    "pulls",
    "issues",
    "new",
    "account",
    "collections",
    "trending",
    "apps",
    "security",
    "enterprise",
    "site",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZoneInfo {
    pub referrer_url: Option<String>,
    pub host_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GitHubUrlMatch {
    Repo {
        owner: String,
        repo: String,
        original_url: String,
    },
    OwnerOnly {
        owner: String,
        original_url: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadsOrigin {
    pub archive_path: String,
    pub archive_stem: String,
    pub normalized_stem: String,
    pub owner: String,
    pub repo: String,
    pub source_url: String,
    pub extracted_version: Option<String>,
}

/// 출처 저장용 URL에서 사용자 정보, 쿼리 문자열, 조각(`#` 뒤)을 제거한다.
/// 임시 토큰 유출을 막기 위해 `http`/`https` 호스트가 있는 주소만 반환한다.
pub fn sanitize_origin_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut parsed = Url::parse(trimmed).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    parsed.host_str()?;
    let _ = parsed.set_username("");
    let _ = parsed.set_password(None);
    parsed.set_query(None);
    parsed.set_fragment(None);
    Some(parsed.to_string())
}

/// 정리된 출처 URL에서 소문자 호스트 이름을 추출한다.
pub fn extract_url_host(url: &str) -> Option<String> {
    let parsed = Url::parse(url.trim()).ok()?;
    parsed.host_str().map(|h| h.to_ascii_lowercase())
}

/// ZoneInfo에서 GitHub 여부와 무관하게 정리된 다운로드 사이트 주소와 호스트를 추출한다.
pub fn site_origin_from_zone(zone: &ZoneInfo) -> Option<(String, String)> {
    for candidate in [zone.referrer_url.as_deref(), zone.host_url.as_deref()]
        .into_iter()
        .flatten()
    {
        if let Some(clean_url) = sanitize_origin_url(candidate)
            && let Some(host) = extract_url_host(&clean_url)
        {
            return Some((host, clean_url));
        }
    }
    None
}

/// HTTPS GitHub URL에서 `owner/repo` 또는 소유자 URL을 추출한다.
/// `http://` 및 github.com 이외 호스트는 거부하며, 저장용 URL은 쿼리·조각·사용자 정보를 제거한다.
pub fn extract_github_url(raw: &str) -> Option<GitHubUrlMatch> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let parsed = Url::parse(trimmed).ok()?;
    if parsed.scheme() != "https" {
        return None;
    }
    let host = parsed.host_str()?.to_ascii_lowercase();
    if host != "github.com" && host != "www.github.com" {
        return None;
    }
    let segments: Vec<&str> = parsed
        .path_segments()?
        .filter(|s| !s.is_empty())
        .collect();
    if segments.is_empty() {
        return None;
    }
    let owner = segments[0];
    if RESERVED_OWNERS.contains(&owner.to_ascii_lowercase().as_str()) {
        return None;
    }
    if !is_valid_owner(owner) {
        return None;
    }
    if segments.len() == 1 {
        return Some(GitHubUrlMatch::OwnerOnly {
            owner: owner.to_string(),
            original_url: format!("https://github.com/{owner}"),
        });
    }
    let repo = segments[1].trim_end_matches(".git");
    if repo.is_empty() || !is_valid_repo(repo) {
        return None;
    }
    let clean_url = sanitize_origin_url(trimmed)
        .unwrap_or_else(|| format!("https://github.com/{owner}/{repo}"));
    Some(GitHubUrlMatch::Repo {
        owner: owner.to_string(),
        repo: repo.to_string(),
        original_url: clean_url,
    })
}

fn is_valid_owner(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 39
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn is_valid_repo(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 100
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
}

/// Zone.Identifier 스트림 본문을 파싱한다.
pub fn parse_zone_identifier(content: &str) -> ZoneInfo {
    let mut referrer_url = None;
    let mut host_url = None;
    for line in content.lines() {
        let trimmed = line.trim();
        if let Some(val) = trimmed.strip_prefix("ReferrerUrl=") {
            let v = val.trim();
            if !v.is_empty() {
                referrer_url = Some(v.to_string());
            }
        } else if let Some(val) = trimmed.strip_prefix("HostUrl=") {
            let v = val.trim();
            if !v.is_empty() {
                host_url = Some(v.to_string());
            }
        }
    }
    ZoneInfo {
        referrer_url,
        host_url,
    }
}

/// 파일의 `Zone.Identifier` NTFS 대체 데이터 스트림을 읽는다.
pub fn read_zone_identifier(path: &Path) -> Option<ZoneInfo> {
    #[cfg(windows)]
    {
        let ads_path = format!("{}:Zone.Identifier", path.to_string_lossy());
        let content = fs::read_to_string(ads_path).ok()?;
        let info = parse_zone_identifier(&content);
        if info.referrer_url.is_some() || info.host_url.is_some() {
            Some(info)
        } else {
            None
        }
    }
    // 일부 브라우저와 wget은 받은 주소를 파일의 확장 속성에 적는다.
    #[cfg(not(windows))]
    {
        let read = |name| read_attribute(path, name).filter(|v| !v.is_empty());
        let info = ZoneInfo { referrer_url: read(c"user.xdg.referrer.url"), host_url: read(c"user.xdg.origin.url") };
        (info.referrer_url.is_some() || info.host_url.is_some()).then_some(info)
    }
}

#[cfg(not(windows))]
fn read_attribute(path: &Path, name: &std::ffi::CStr) -> Option<String> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut value = vec![0u8; 8192];
    let len = unsafe { libc::getxattr(path.as_ptr(), name.as_ptr(), value.as_mut_ptr().cast(), value.len()) };
    value.truncate(usize::try_from(len).ok()?);
    String::from_utf8(value).ok().map(|v| v.trim().to_string())
}

#[cfg(not(windows))]
pub fn write_attributes(path: &Path, referrer_url: &str, host_url: &str) {
    use std::os::unix::ffi::OsStrExt;
    let Ok(path) = std::ffi::CString::new(path.as_os_str().as_bytes()) else { return };
    for (name, value) in [(c"user.xdg.referrer.url", referrer_url), (c"user.xdg.origin.url", host_url)] {
        unsafe { libc::setxattr(path.as_ptr(), name.as_ptr(), value.as_ptr().cast(), value.len(), 0) };
    }
}

/// ZoneInfo에서 GitHub 저장소 출처를 추출한다(`ReferrerUrl` 우선, `HostUrl` 보조).
pub fn github_repo_from_zone(zone: &ZoneInfo) -> Option<(String, String, String)> {
    for candidate in [zone.referrer_url.as_deref(), zone.host_url.as_deref()]
        .into_iter()
        .flatten()
    {
        if let Some(GitHubUrlMatch::Repo {
            owner,
            repo,
            original_url,
        }) = extract_github_url(candidate)
        {
            return Some((owner, repo, original_url));
        }
    }
    None
}

/// `%USERPROFILE%\Downloads` 최상위 파일의 Zone.Identifier GitHub 출처 맵을 구성한다.
/// 여기서 찾은 항목은 단독 앱으로 추가하지 않고, 이미 탐지된 앱의 출처 근거로만 사용한다.
pub fn scan_downloads_zone_map() -> HashMap<String, DownloadsOrigin> {
    downloads_dir().map_or_else(HashMap::new, |dir| scan_downloads_zone_map_in(&dir))
}

/// `%USERPROFILE%\Downloads`. Linux에서는 사용자가 정한 다운로드 폴더이다.
pub fn downloads_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    return std::env::var("USERPROFILE").ok().map(|profile| Path::new(&profile).join("Downloads"));
    #[cfg(not(windows))]
    {
        let home = PathBuf::from(std::env::var_os("HOME").filter(|h| !h.is_empty())?);
        Some(user_dir(&user_dirs_file(), "XDG_DOWNLOAD_DIR", &home).unwrap_or_else(|| home.join("Downloads")))
    }
}

/// 바탕 화면, 문서처럼 사용자가 정한 표준 폴더
#[cfg(not(windows))]
pub fn user_dirs() -> Vec<PathBuf> {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else { return Vec::new() };
    let text = user_dirs_file();
    text.lines().filter_map(|l| l.trim().split_once('=')).filter_map(|(name, _)| user_dir(&text, name, &home)).collect()
}

#[cfg(not(windows))]
fn user_dirs_file() -> String {
    crate::state::xdg_dir("XDG_CONFIG_HOME", ".config")
        .and_then(|dir| fs::read_to_string(dir.join("user-dirs.dirs")).ok())
        .unwrap_or_default()
}

/// `XDG_DOWNLOAD_DIR="$HOME/다운로드"` 형식
#[cfg(not(windows))]
fn user_dir(text: &str, name: &str, home: &Path) -> Option<PathBuf> {
    let value = text.lines().find_map(|l| l.trim().strip_prefix(name)?.strip_prefix('='))?.trim().trim_matches('"');
    let path = match value.strip_prefix("$HOME") {
        Some(rest) => home.join(rest.trim_start_matches('/')),
        None => PathBuf::from(value),
    };
    // 폴더를 정하지 않으면 홈 폴더 자체가 적힌다.
    (path.is_absolute() && path != home).then_some(path)
}

pub fn scan_downloads_zone_map_in(dir: &Path) -> HashMap<String, DownloadsOrigin> {
    let mut map = HashMap::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return map;
    };
    let exts: &[&str] = if cfg!(windows) {
        &["zip", "7z", "rar", "exe", "msi"]
    } else {
        &["zip", "gz", "tgz", "xz", "txz", "appimage", "deb"]
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_default();
        if !exts.contains(&ext.as_str()) {
            continue;
        }
        let Some(zone) = read_zone_identifier(&path) else {
            continue;
        };
        let Some((owner, repo, source_url)) = github_repo_from_zone(&zone) else {
            continue;
        };
        let stem = &crate::detect::program::stem(&path);
        let normalized_stem = normalize_match_key(stem);
        if normalized_stem.is_empty() {
            continue;
        }
        let extracted_version = crate::detect::pe_version::extract_version_from_name(stem);
        let origin = DownloadsOrigin {
            archive_path: path.to_string_lossy().to_string(),
            archive_stem: stem.to_string(),
            normalized_stem: normalized_stem.clone(),
            owner,
            repo,
            source_url,
            extracted_version,
        };
        map.entry(stem.to_ascii_lowercase())
            .or_insert_with(|| origin.clone());
        map.entry(normalized_stem).or_insert(origin);
    }
    map
}

/// 탐지된 프로그램의 폴더명·이름·버전으로 Downloads 출처를 엄격하게 대조한다.
pub fn match_downloads_origin(
    downloads_map: &HashMap<String, DownloadsOrigin>,
    folder_name: Option<&str>,
    app_name: &str,
    installed_version: Option<&str>,
) -> Option<DownloadsOrigin> {
    if downloads_map.is_empty() {
        return None;
    }
    // 1. 폴더명이 아카이브 스템과 정확히 일치(예: Tool-v1.0.1-win-x64 vs Tool-v1.0.1-win-x64.zip)
    if let Some(folder) = folder_name {
        let lower = folder.trim().to_ascii_lowercase();
        if let Some(origin) = downloads_map.get(&lower) {
            return Some(origin.clone());
        }
    }
    // 2. 정규화된 앱 이름 스템이 일치하고, 양쪽 모두 버전이 있으면 버전도 일치해야 함
    let norm_app = normalize_match_key(app_name);
    if norm_app.len() >= 4
        && let Some(origin) = downloads_map.get(&norm_app)
    {
        match (installed_version, origin.extracted_version.as_deref()) {
            (Some(inst), Some(arch)) => {
                if crate::version::compare_versions(inst, arch)
                    == crate::version::VersionCompare::Equal
                {
                    return Some(origin.clone());
                }
            }
            (None, _) | (_, None) => return Some(origin.clone()),
        }
    }
    None
}

/// 파일명·폴더명·앱 이름에서 버전·플랫폼·설치자 꼬리표를 떼어 정규화 키를 만든다.
pub fn normalize_match_key(raw: &str) -> String {
    match_key(raw, |c| c.is_ascii_alphanumeric())
}

/// [`normalize_match_key`]와 같으나 한글 · 일본어 같은 글자도 남긴다. 설치된 프로그램끼리 이름을 비교할 때 쓴다.
fn program_name_key(raw: &str) -> String {
    match_key(&raw.to_lowercase(), char::is_alphanumeric)
}

fn match_key(raw: &str, is_letter: fn(char) -> bool) -> String {
    let lower = raw.to_ascii_lowercase();
    let tokens: Vec<&str> = lower
        .split(|c: char| !is_letter(c))
        .filter(|t| !t.is_empty())
        .collect();
    let stop: HashSet<&str> = [
        "win", "win32", "win64", "windows", "x64", "x86", "amd64", "arm64", "portable", "setup",
        "installer", "unsigned", "release", "bin", "64비트", "32비트", "64ビット", "32ビット",
    ]
    .into_iter()
    .collect();
    let mut kept = Vec::new();
    for tok in tokens {
        if stop.contains(tok) {
            break;
        }
        // 버전 토큰(v1, 1, 0 등)을 만나면 그 뒤는 버전/플랫폼 꼬리표로 간주한다.
        if (tok.starts_with('v') && tok[1..].chars().next().is_some_and(|c| c.is_ascii_digit()))
            || tok.chars().all(|c| c.is_ascii_digit())
        {
            if !kept.is_empty() {
                break;
            }
        }
        kept.push(tok);
    }
    kept.join("")
}

/// 다른 프로그램과 우연히 같기 어려운 이름인지 확인한다. 한글 · 일본어 한 글자는 영문 두 글자로 센다.
pub fn is_distinct_name(raw: &str) -> bool {
    program_name_key(raw).chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum::<usize>() >= 3
}

/// 버전과 구조 표기만 다른 같은 이름인지 비교한다. 짧은 이름은 원래 이름으로 비교한다.
pub fn same_program_name(a: &str, b: &str) -> bool {
    let (key_a, key_b) = (program_name_key(a), program_name_key(b));
    if !is_distinct_name(a) || key_b.is_empty() {
        a.trim().to_lowercase() == b.trim().to_lowercase()
    } else {
        key_a == key_b
    }
}

/// 이미 설치된 프로그램과 연결되지 않은 다운로드 폴더의 GitHub 압축 파일을 수집한다.
pub fn collect_unmatched_download_archives(
    downloads_map: &HashMap<String, DownloadsOrigin>,
    apps: &[crate::model::AppEntry],
) -> Vec<crate::model::DownloadArchiveEntry> {
    let mut matched_paths = HashSet::new();
    let mut matched_repos = HashSet::new();
    for app in apps {
        if let Some(gh) = &app.github {
            matched_repos.insert(gh.full_name.to_ascii_lowercase());
            if let crate::model::LinkEvidence::DownloadsZoneIdentifier { archive_path, .. } =
                &gh.evidence
            {
                matched_paths.insert(archive_path.to_ascii_lowercase());
            }
        }
    }

    let mut seen_paths = HashSet::new();
    let mut out = Vec::new();
    for origin in downloads_map.values() {
        let lower_path = origin.archive_path.to_ascii_lowercase();
        if !seen_paths.insert(lower_path.clone()) {
            continue;
        }
        let path = Path::new(&origin.archive_path);
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_default();
        if !matches!(ext.as_str(), "zip" | "7z" | "rar") {
            continue;
        }
        let full_name = format!("{}/{}", origin.owner, origin.repo);
        if matched_paths.contains(&lower_path)
            || matched_repos.contains(&full_name.to_ascii_lowercase())
        {
            continue;
        }
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(&origin.archive_stem)
            .to_string();
        let size_bytes = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        let id = crate::model::stable_app_id(&file_name, &format!("archive:{lower_path}"));
        out.push(crate::model::DownloadArchiveEntry {
            id,
            file_name,
            archive_path: origin.archive_path.clone(),
            size_bytes,
            extracted_version: origin.extracted_version.clone(),
            github_full_name: full_name,
            source_url: origin.source_url.clone(),
            latest_version: None,
            latest_release_url: None,
            has_update: false,
        });
    }
    out.sort_by(|a, b| a.file_name.to_lowercase().cmp(&b.file_name.to_lowercase()));
    out
}

/// 소유자 URL만 있을 때 해당 소유자 아래에서 확인할 저장소 이름 후보 슬러그를 만든다.
pub fn build_owner_repo_slugs(
    app_name: &str,
    arp_id: Option<&str>,
    exe_path: Option<&str>,
) -> Vec<String> {
    let mut out = Vec::new();
    let mut push = |raw: &str| {
        let s = raw.trim().trim_matches('"');
        if s.is_empty() || s.starts_with('{') || s.len() > 64 {
            return;
        }
        if !s
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
        {
            return;
        }
        if !out.iter().any(|x: &String| x.eq_ignore_ascii_case(s)) {
            out.push(s.to_string());
        }
    };

    if let Some(arp) = arp_id
        && let Some(subkey) = arp.rsplit('\\').next()
    {
        push(subkey);
    }
    if let Some(exe) = exe_path
        && let Some(stem) = Path::new(exe).file_stem().and_then(|s| s.to_str())
    {
        push(stem);
    }
    let compact: String = app_name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();
    push(&compact.to_ascii_lowercase());
    let dashed: String = app_name
        .to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    push(&dashed);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_origin_urls_stripping_userinfo_query_and_fragment() {
        let with_userinfo = format!(
            "https://{}:{}@example.com/dl/app.exe?token=sample123&exp=99#section",
            "demo", "placeholder"
        );
        assert_eq!(
            sanitize_origin_url(&with_userinfo),
            Some("https://example.com/dl/app.exe".into())
        );
        let gh_with_userinfo = format!(
            "https://{}:{}@github.com/acme/tool/releases/download/v1.0/a.zip?X-Amz-Signature=deadbeef#top",
            "demo", "placeholder"
        );
        assert_eq!(
            extract_github_url(&gh_with_userinfo),
            Some(GitHubUrlMatch::Repo {
                owner: "acme".into(),
                repo: "tool".into(),
                original_url: "https://github.com/acme/tool/releases/download/v1.0/a.zip".into(),
            })
        );
        assert_eq!(sanitize_origin_url("ftp://example.com/file.exe"), None);
        assert_eq!(sanitize_origin_url("javascript:alert(1)"), None);
        assert_eq!(
            extract_url_host("https://Downloads.Example.ORG/app.exe"),
            Some("downloads.example.org".into())
        );
        let zone_ref = format!(
            "https://{}:{}@example.org/app/?sid=xyz#dl",
            "demo", "placeholder"
        );
        let z = parse_zone_identifier(&format!(
            "[ZoneTransfer]\r\nZoneId=3\r\nReferrerUrl={zone_ref}\r\n"
        ));
        assert_eq!(
            site_origin_from_zone(&z),
            Some(("example.org".into(), "https://example.org/app/".into()))
        );
    }

    #[test]
    fn extracts_repo_and_owner_urls_https_only() {
        assert_eq!(
            extract_github_url("https://github.com/acme-org/widget-app/releases/tag/v1.2.3"),
            Some(GitHubUrlMatch::Repo {
                owner: "acme-org".into(),
                repo: "widget-app".into(),
                original_url: "https://github.com/acme-org/widget-app/releases/tag/v1.2.3".into(),
            })
        );
        assert_eq!(
            extract_github_url("https://github.com/acme-org/widget-app.git"),
            Some(GitHubUrlMatch::Repo {
                owner: "acme-org".into(),
                repo: "widget-app".into(),
                original_url: "https://github.com/acme-org/widget-app.git".into(),
            })
        );
        assert_eq!(
            extract_github_url("https://github.com/solo-dev"),
            Some(GitHubUrlMatch::OwnerOnly {
                owner: "solo-dev".into(),
                original_url: "https://github.com/solo-dev".into(),
            })
        );
        assert_eq!(extract_github_url("http://github.com/acme/widget"), None);
        assert_eq!(extract_github_url("https://github.com/sponsors/acme"), None);
        assert_eq!(extract_github_url("https://example.com/acme/widget"), None);
    }

    #[test]
    fn parses_zone_identifier_and_matches_archives() {
        let z = parse_zone_identifier(
            "[ZoneTransfer]\r\nZoneId=3\r\nReferrerUrl=https://github.com/org/mytool/releases/tag/v1.0.1\r\nHostUrl=https://release-assets.githubusercontent.com/file.zip\r\n",
        );
        assert_eq!(
            github_repo_from_zone(&z).map(|(o, r, _)| (o, r)),
            Some(("org".into(), "mytool".into()))
        );

        let mut map = HashMap::new();
        map.insert(
            "mytool-v1.0.1-win-x64".to_string(),
            DownloadsOrigin {
                archive_path: "Downloads/MyTool-v1.0.1-win-x64.zip".into(),
                archive_stem: "MyTool-v1.0.1-win-x64".into(),
                normalized_stem: "mytool".into(),
                owner: "org".into(),
                repo: "mytool".into(),
                source_url: "https://github.com/org/mytool/releases/tag/v1.0.1".into(),
                extracted_version: Some("1.0.1".into()),
            },
        );
        assert!(match_downloads_origin(&map, Some("MyTool-v1.0.1-win-x64"), "MyTool", Some("1.0.1")).is_some());
        assert_eq!(normalize_match_key("MyTool-v1.0.1-win-x64"), "mytool");
    }

    #[test]
    fn builds_deduped_owner_slugs() {
        let slugs = build_owner_repo_slugs(
            "Sample Tool",
            Some(r"ARP\Machine\X64\sampletool"),
            Some(r"C:\Apps\SampleTool\sampletool.exe"),
        );
        assert_eq!(slugs[0], "sampletool");
        assert!(slugs.contains(&"sample-tool".to_string()));
    }
}
