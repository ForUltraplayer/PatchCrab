//! @file version.rs
//! @brief 버전 문자열 정규화 · 비교 · 사전 릴리스 및 winget `< X` 형식 처리

use crate::message::Message;
use regex::Regex;
use std::cmp::Ordering;
use std::sync::LazyLock;

static VERSION_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(\d+(?:\.\d+)*)(?:[-_]([0-9A-Za-z.\-]+))?$").expect("valid version regex")
});

static NAMED_PREFIX_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?i)(?:version[\s._-]*|ver\.?\s*|release[_-]|rel[_-]|tag[_-]|v\.)").unwrap()
});

static GENERIC_PREFIX_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?i)[a-z][a-z0-9._]*[-_]v?(\d+\.\d+.*)$").unwrap()
});

static PRERELEASE_HINT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:^|[-_.])(alpha|beta|rc|pre|preview|dev|canary|nightly)(?:\d*|$|[-_.])")
        .unwrap()
});

static INLINE_PRE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(\d+(?:\.\d+)+)(alpha|beta|rc|pre|preview|dev|canary)(\d*)$").unwrap()
});

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreIdent {
    Num(u64),
    Text(String),
}

impl Ord for PreIdent {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            (PreIdent::Num(a), PreIdent::Num(b)) => a.cmp(b),
            (PreIdent::Num(_), PreIdent::Text(_)) => Ordering::Less,
            (PreIdent::Text(_), PreIdent::Num(_)) => Ordering::Greater,
            (PreIdent::Text(a), PreIdent::Text(b)) => a.cmp(b),
        }
    }
}

impl PartialOrd for PreIdent {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedVersion {
    pub segments: Vec<u64>,
    /// 단순 숫자 개정판(예: `2025.12-1`)은 prerelease가 아닌 revision으로 취급한다.
    pub revision: Option<u64>,
    pub prerelease: Option<Vec<PreIdent>>,
    pub raw: String,
    pub normalized_display: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VersionCompare {
    Older,
    Equal,
    Newer,
    Incomparable(Message),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VersionJump {
    Major(u64, u64),
    ZeroMinor(u64, u64),
}

/// 날짜형(CalVer) 버전인지 판별한다(예: `2025.12-1`, `2026.08.19`, `26.1215.5372.0`).
pub fn is_date_version(parsed: &ParsedVersion) -> bool {
    let Some(&s0) = parsed.segments.first() else {
        return false;
    };
    if (2000..=2099).contains(&s0) || (2000_01_01..=2099_12_31).contains(&s0) {
        return true;
    }
    if (20..=39).contains(&s0)
        && let Some(&s1) = parsed.segments.get(1)
        && (101..=1231).contains(&s1)
    {
        return true;
    }
    false
}

/// 주 버전 변경(예: 2.x → 3.x, 0.x → 1.x) 및 0.x 마이너 변경(예: 0.15 → 0.18)을 판별한다.
/// 날짜형(CalVer) 버전과 비교 불가·다운그레이드는 `None`을 반환한다.
pub fn detect_major_version_jump(installed: &str, latest: &str) -> Option<VersionJump> {
    if compare_versions(installed, latest) != VersionCompare::Older {
        return None;
    }
    let left = parse_version(installed).ok()?;
    let right = parse_version(latest).ok()?;
    if is_date_version(&left) || is_date_version(&right) {
        return None;
    }
    let l0 = *left.segments.first()?;
    let r0 = *right.segments.first()?;
    if l0 < r0 {
        return Some(VersionJump::Major(l0, r0));
    }
    if l0 == 0 && r0 == 0 {
        let l1 = *left.segments.get(1).unwrap_or(&0);
        let r1 = *right.segments.get(1).unwrap_or(&0);
        if l1 < r1 {
            return Some(VersionJump::ZeroMinor(l1, r1));
        }
    }
    None
}

/// winget의 `< 175.4.0.13459`처럼 상한만 알려진 버전 표기인지 판별한다.
pub fn is_winget_less_than(raw: &str) -> bool {
    raw.trim().starts_with('<')
}

pub fn parse_winget_less_than(raw: &str) -> Option<&str> {
    raw.trim()
        .strip_prefix('<')
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

pub fn parse_version(raw: &str) -> Result<ParsedVersion, Message> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(msg!(VersionEmpty));
    }
    if trimmed.eq_ignore_ascii_case("unknown") || trimmed.eq_ignore_ascii_case("n/a") {
        return Err(msg!(VersionUnknown));
    }
    if is_winget_less_than(trimmed) {
        return Err(msg!(VersionUpperBound, raw = trimmed));
    }

    // 빌드 메타데이터(+hash) 제거
    let without_build = trimmed.split('+').next().unwrap_or(trimmed).trim();

    // 접두사 제거: release-5.3.2, v.3.5.2, v1.2.3, app-v2.0.1 등
    let mut core = without_build;
    if let Some(m) = NAMED_PREFIX_RE.find(core) {
        core = &core[m.end()..];
    } else if let Some(stripped) = core.strip_prefix(['v', 'V'])
        && stripped.chars().next().is_some_and(|c| c.is_ascii_digit())
    {
        core = stripped;
    } else if let Some(caps) = GENERIC_PREFIX_RE.captures(core) {
        core = caps.get(1).map(|m| m.as_str()).unwrap_or(core);
    }

    let core = core.trim();
    // 1.0.0rc1 / 2.3.1b2 형태 보정
    if let Some(caps) = INLINE_PRE_RE.captures(&core.to_ascii_lowercase()) {
        let segments = parse_numeric_segments(&caps[1])?;
        let mut pre = vec![PreIdent::Text(caps[2].to_string())];
        if !caps[3].is_empty()
            && let Ok(n) = caps[3].parse::<u64>()
        {
            pre.push(PreIdent::Num(n));
        }
        let normalized_display = format_display(&segments, None, Some(&pre));
        return Ok(ParsedVersion {
            segments,
            revision: None,
            prerelease: Some(pre),
            raw: trimmed.to_string(),
            normalized_display,
        });
    }

    let caps = VERSION_RE
        .captures(core)
        .ok_or_else(|| msg!(VersionNonstandard, raw = trimmed))?;

    let segments = parse_numeric_segments(&caps[1])?;
    if segments.len() == 1 && caps.get(2).is_none() && trimmed.chars().all(|c| c.is_ascii_digit())
    {
        // 단일 정수는 Git commit/build number일 가능성이 있으므로 2자리 이상만 허용하거나 그대로 허용
        // 단, 연도(예: 2026) 단독이나 8자리 날짜는 일반 비교로 허용한다.
    }

    let (revision, prerelease) = match caps.get(2) {
        None => (None, None),
        Some(tail_match) => {
            let tail = tail_match.as_str().trim();
            if tail.chars().all(|c| c.is_ascii_digit()) {
                // `2025.12-1` vs `2026.07-1` 같은 패키징 개정판
                let rev = tail
                    .parse::<u64>()
                    .map_err(|_| msg!(VersionRevisionUnreadable, raw = trimmed))?;
                (Some(rev), None)
            } else {
                let idents = tail
                    .split(['.', '-'])
                    .filter(|s| !s.is_empty())
                    .map(|part| match part.parse::<u64>() {
                        Ok(n) => PreIdent::Num(n),
                        Err(_) => PreIdent::Text(part.to_ascii_lowercase()),
                    })
                    .collect::<Vec<_>>();
                if idents.is_empty() {
                    (None, None)
                } else {
                    (None, Some(idents))
                }
            }
        }
    };

    let normalized_display = core.to_string();
    Ok(ParsedVersion {
        segments,
        revision,
        prerelease,
        raw: trimmed.to_string(),
        normalized_display,
    })
}

fn parse_numeric_segments(s: &str) -> Result<Vec<u64>, Message> {
    let mut out = Vec::new();
    for part in s.split('.') {
        let n = part
            .parse::<u64>()
            .map_err(|_| msg!(VersionNumberOverflow, raw = s))?;
        out.push(n);
    }
    if out.is_empty() {
        return Err(msg!(VersionNoNumbers));
    }
    Ok(out)
}

fn format_display(segments: &[u64], revision: Option<u64>, pre: Option<&[PreIdent]>) -> String {
    let mut out = segments
        .iter()
        .map(u64::to_string)
        .collect::<Vec<_>>()
        .join(".");
    if let Some(rev) = revision {
        out.push('-');
        out.push_str(&rev.to_string());
    }
    if let Some(idents) = pre {
        out.push('-');
        let joined = idents
            .iter()
            .map(|id| match id {
                PreIdent::Num(n) => n.to_string(),
                PreIdent::Text(t) => t.clone(),
            })
            .collect::<Vec<_>>()
            .join(".");
        out.push_str(&joined);
    }
    out
}

/// 목록 표시용 버전 문자열(접두사 `v`, `v.`, `release-` 및 빌드 해시 제거).
/// 파싱할 수 없으면 원문을 그대로 돌려준다.
pub fn display_version(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Ok(parsed) = parse_version(trimmed) {
        return parsed.normalized_display;
    }
    trimmed.to_string()
}

pub fn is_prerelease_tag(tag: &str) -> bool {
    PRERELEASE_HINT_RE.is_match(tag.trim())
}

pub fn compare_versions(installed: &str, latest: &str) -> VersionCompare {
    let left = match parse_version(installed) {
        Ok(v) => v,
        Err(reason) => return VersionCompare::Incomparable(msg!(InstalledVersionProblem, reason = reason)),
    };
    let right = match parse_version(latest) {
        Ok(v) => v,
        Err(reason) => return VersionCompare::Incomparable(msg!(LatestVersionProblem, reason = reason)),
    };

    let max_len = left.segments.len().max(right.segments.len());
    for i in 0..max_len {
        let a = *left.segments.get(i).unwrap_or(&0);
        let b = *right.segments.get(i).unwrap_or(&0);
        match a.cmp(&b) {
            Ordering::Less => return VersionCompare::Older,
            Ordering::Greater => return VersionCompare::Newer,
            Ordering::Equal => {}
        }
    }

    match left.revision.unwrap_or(0).cmp(&right.revision.unwrap_or(0)) {
        Ordering::Less => return VersionCompare::Older,
        Ordering::Greater => return VersionCompare::Newer,
        Ordering::Equal => {}
    }

    match (&left.prerelease, &right.prerelease) {
        (None, None) => VersionCompare::Equal,
        (Some(_), None) => VersionCompare::Older,
        (None, Some(_)) => VersionCompare::Newer,
        (Some(a), Some(b)) => {
            let len = a.len().min(b.len());
            for i in 0..len {
                match a[i].cmp(&b[i]) {
                    Ordering::Less => return VersionCompare::Older,
                    Ordering::Greater => return VersionCompare::Newer,
                    Ordering::Equal => {}
                }
            }
            match a.len().cmp(&b.len()) {
                Ordering::Less => VersionCompare::Older,
                Ordering::Greater => VersionCompare::Newer,
                Ordering::Equal => VersionCompare::Equal,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_common_prefixes_and_dot_variants() {
        assert_eq!(display_version("v1.2.3"), "1.2.3");
        assert_eq!(display_version("v.3.5.2"), "3.5.2");
        assert_eq!(display_version("release-5.3.2"), "5.3.2");
        assert_eq!(display_version("app-v2.0.1"), "2.0.1");
        assert_eq!(display_version("0.9.6+3d331e3370efb858"), "0.9.6");
    }

    #[test]
    fn compares_four_part_versions_with_padding() {
        assert_eq!(compare_versions("1.7.8.0", "v1.9.3"), VersionCompare::Older);
        assert_eq!(compare_versions("1.7.8.0", "v1.7.8"), VersionCompare::Equal);
        assert_eq!(compare_versions("1.9.3.1", "v1.9.3"), VersionCompare::Newer);
        assert_eq!(compare_versions("3.5.2", "v.3.5.2"), VersionCompare::Equal);
        assert_eq!(
            compare_versions("5.1.2", "release-5.3.2"),
            VersionCompare::Older
        );
    }

    #[test]
    fn compares_prerelease_and_revision_versions() {
        assert_eq!(
            compare_versions("1.0.0-rc.1", "1.0.0"),
            VersionCompare::Older
        );
        assert_eq!(
            compare_versions("1.0.0-alpha.1", "1.0.0-beta.1"),
            VersionCompare::Older
        );
        assert_eq!(
            compare_versions("2025.12-1", "2026.07-1"),
            VersionCompare::Older
        );
        assert_eq!(
            compare_versions("2026.07-1", "2026.07-2"),
            VersionCompare::Older
        );
        assert_eq!(compare_versions("1.0.0", "1.0.0rc1"), VersionCompare::Newer);
        assert!(is_prerelease_tag("v2.0.0-beta.1"));
        assert!(!is_prerelease_tag("release-5.3.2"));
    }

    #[test]
    fn marks_unparseable_versions_incomparable() {
        assert!(matches!(
            compare_versions("Unknown", "1.2.3"),
            VersionCompare::Incomparable(_)
        ));
        assert!(matches!(
            compare_versions("1.2.3", "N-129398-gbfce5ca571-20261129"),
            VersionCompare::Incomparable(_)
        ));
        assert!(matches!(
            compare_versions("abc1234", "1.0.0"),
            VersionCompare::Incomparable(_)
        ));
        assert!(is_winget_less_than("< 175.4.0.13459"));
        assert_eq!(parse_winget_less_than("< 175.4.0.13459"), Some("175.4.0.13459"));
    }

    #[test]
    fn detects_major_and_zero_minor_jumps_while_ignoring_calver() {
        assert_eq!(
            detect_major_version_jump("2.3.2", "v3.2.0"),
            Some(VersionJump::Major(2, 3))
        );
        assert_eq!(
            detect_major_version_jump("0.9.5", "1.0.0"),
            Some(VersionJump::Major(0, 1))
        );
        assert_eq!(
            detect_major_version_jump("0.15.6", "0.18.2"),
            Some(VersionJump::ZeroMinor(15, 18))
        );
        assert_eq!(detect_major_version_jump("0.2.9", "0.2.14"), None);
        assert_eq!(detect_major_version_jump("1.1.2", "1.2.0"), None);
        assert_eq!(detect_major_version_jump("2025.12-1", "2026.07-1"), None);
        assert_eq!(detect_major_version_jump("2026.08.19", "2026.12.12"), None);
        assert_eq!(
            detect_major_version_jump("26.1215.5372.0", "26.1218.6710.0"),
            None
        );
        assert_eq!(detect_major_version_jump("3.0.0", "2.0.0"), None);
        assert_eq!(detect_major_version_jump("Unknown", "2.0.0"), None);
    }
}
