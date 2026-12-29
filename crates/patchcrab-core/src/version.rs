//! @file version.rs
//! @brief 버전 문자열 정규화 · 비교 · 사전 릴리스 및 winget `< X` 형식 처리

use crate::message::Message;
use chrono::NaiveDate;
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
    // Debian 패키지는 시험판을 `1.0.0~rc.1`로 적는다. `~ubuntu22.04`처럼 배포판을 적은 것은 시험판이 아니다.
    let unified = core.split_once('~').filter(|(_, rest)| is_prerelease_tag(rest)).map(|(number, rest)| format!("{number}-{rest}"));
    let core = unified.as_deref().unwrap_or(core);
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
    PRERELEASE_HINT_RE.is_match(tag_version(tag.trim()))
}

/// npm 패키지 이름(`name`, `@scope/name`) 형식인지 확인한다.
pub fn is_package_name(raw: &str) -> bool {
    let part = |s: &str| {
        !s.is_empty()
            && !s.starts_with('.')
            && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    };
    match raw.strip_prefix('@') {
        Some(scoped) => scoped.split_once('/').is_some_and(|(scope, name)| part(scope) && part(name)),
        None => part(raw),
    }
}

/// `<패키지 이름>@<버전>` 릴리스 태그를 나눈다. 다른 형식이면 `None`이다.
pub fn split_package_tag(tag: &str) -> Option<(&str, &str)> {
    let (package, version) = tag.trim().rsplit_once('@')?;
    let digits = version.strip_prefix(['v', 'V']).unwrap_or(version);
    (is_package_name(package)
        && digits.starts_with(|c: char| c.is_ascii_digit())
        && parse_version(version).is_ok())
    .then_some((package, version))
}

/// 릴리스 태그에서 설치 버전과 비교할 부분. 패키지 태그가 아니면 태그 원문이다.
pub fn tag_version(tag: &str) -> &str {
    split_package_tag(tag).map_or(tag, |(_, version)| version)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReleaseVersionBasis {
    Tag,
    File,
    /// 설치 버전에는 빌드 번호가 있으나 같은 형식의 배포 파일 버전이 없어 앞뒤를 정할 수 없음
    Unclear,
}

/// 태그 `v8.0.5`와 배포 파일 `Sample-8.0.5604.exe`처럼 같은 자리에 빌드 번호를 쓰는지 보고 비교 기준을 정한다.
///
/// 설치 버전 `8.0.5604`를 태그 `v8.0.6`과 바로 비교하면 새 릴리스가 더 낮은 버전이 된다.
pub fn release_version_basis(installed: &str, tag: &str, file: &str) -> ReleaseVersionBasis {
    let significant = |raw: &str| {
        parse_version(raw).map(|v| {
            let mut segments = v.segments;
            while segments.len() > 1 && segments.last() == Some(&0) {
                segments.pop();
            }
            segments
        })
    };
    let (Ok(installed), Ok(tag), Ok(file)) = (significant(installed), significant(tag), significant(file)) else {
        return ReleaseVersionBasis::Tag;
    };
    // 앞자리가 같고 처음 달라지는 자리의 숫자가 두 자리 이상 길면 그 자리를 빌드 번호로 본다.
    let build_position = |version: &[u64]| {
        let at = |list: &[u64], i: usize| list.get(i).copied().unwrap_or(0);
        let position = (0..version.len().max(tag.len())).find(|&i| at(version, i) != at(&tag, i))?;
        let digits = |n: u64| n.to_string().len();
        (position > 0 && digits(at(version, position)) >= digits(at(&tag, position)) + 2).then_some(position)
    };
    let Some(position) = build_position(&file) else {
        return ReleaseVersionBasis::Tag;
    };
    let digits_at = |list: &[u64]| list.get(position).map_or(0, |n| n.to_string().len());
    if installed.len() == file.len() && digits_at(&installed) + 1 >= digits_at(&file) {
        ReleaseVersionBasis::File
    } else if build_position(&installed).is_some() {
        ReleaseVersionBasis::Unclear
    } else {
        ReleaseVersionBasis::Tag
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileVersionVerdict {
    /// 근거가 없어 설치 정보로 정한 판정을 유지함
    KeepRegistered,
    /// 이미 최신 버전 이상으로 업데이트됨
    UpToDate,
    /// 파일 버전이 더 높지만 같은 번호 체계인지 확실하지 않음
    Unclear,
}

/// 설치 정보보다 높은 실행 파일 버전으로 "업데이트 있음"을 거둘지 정한다.
///
/// 번호 체계와 제품 이름이 모두 맞을 때만 최신으로 보고, 하나만 맞으면 확실하지 않은 것으로 둔다.
/// 둘 다 다르면 다른 제품의 실행 파일로 보고 기존 판정을 유지한다.
pub fn judge_file_version(file: &str, latest: &str, same_product: bool) -> FileVersionVerdict {
    let (Ok(file), Ok(latest)) = (parse_version(file), parse_version(latest)) else {
        return FileVersionVerdict::KeepRegistered;
    };
    let significant = |segments: &[u64]| {
        let len = segments.iter().rposition(|n| *n != 0).map_or(1, |i| i + 1);
        segments[..len].to_vec()
    };
    let (file, latest_digits) = (significant(&file.segments), significant(&latest.segments));
    let order = file.cmp(&latest_digits);
    if order == Ordering::Less
        // 파일 버전에는 시험판 표시와 개정 번호가 없어 숫자가 같으면 앞뒤를 정할 수 없다.
        || (order == Ordering::Equal && (latest.prerelease.is_some() || latest.revision.is_some()))
        // .NET · npm 기본값 1.0.0과 Cargo · Tauri 기본값 0.1.0은 업데이트해도 그대로인 경우가 많다.
        || file == [1]
        || file == [0, 1]
        // `3.0.0.0`처럼 주 버전만 있는 값은 최신 버전과 정확히 같을 때만 쓴다.
        || (file.len() == 1 && order != Ordering::Equal)
    {
        return FileVersionVerdict::KeepRegistered;
    }
    let same_numbering = file.first() == latest.segments.first()
        && (file.len() <= latest.segments.len() || file.starts_with(&latest.segments));
    match (same_numbering, same_product) {
        (true, true) => FileVersionVerdict::UpToDate,
        (false, false) => FileVersionVerdict::KeepRegistered,
        _ => FileVersionVerdict::Unclear,
    }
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

/// `v2.0`과 `2.0`처럼 표기만 다른 같은 버전인지. 버전으로 읽을 수 없는 값은 글자가 같을 때만 같다.
/// 한 버전을 `2.0 -> v2.0`처럼 두 번 보여 주지 않을 때 쓴다.
pub fn same_version(a: &str, b: &str) -> bool {
    a.trim() == b.trim() || compare_versions(tag_version(a), tag_version(b)) == VersionCompare::Equal
}

/// 설치된 버전이 목표 버전 이상인지. 설치한 뒤 새 버전이 들어갔는지 확인할 때만 쓴다.
/// 앞뒤를 정하는 비교([`compare_versions`])와 달리 연도의 표기만 다른 같은 버전도 받아들인다.
pub fn reaches(installed: &str, target: &str) -> bool {
    matches!(compare_versions(installed, target), VersionCompare::Equal | VersionCompare::Newer)
        || same_with_short_year(installed, target)
}

/// `26.4.1.0`과 `2026.4.1`처럼 연도를 두 자리로 줄인 것 말고는 같은 버전인지 확인한다.
/// `6.4.1`과 `2006.4.1`처럼 우연히 맞는 번호를 받지 않도록 연도로 볼 수 있는 범위를 좁히고, 뒤의 번호까지 모두 같아야 한다.
fn same_with_short_year(a: &str, b: &str) -> bool {
    let (Ok(a), Ok(b)) = (parse_version(a), parse_version(b)) else { return false };
    let (short, long) = if a.segments[0] < b.segments[0] { (&a, &b) } else { (&b, &a) };
    let rest = |v: &ParsedVersion| {
        let end = v.segments.iter().rposition(|n| *n != 0).map_or(0, |last| last + 1);
        v.segments.get(1..end).unwrap_or_default().to_vec()
    };
    (2015..=2049).contains(&long.segments[0])
        && short.segments[0] + 2000 == long.segments[0]
        && !rest(long).is_empty()
        && rest(short) == rest(long)
        && short.revision == long.revision
        && short.prerelease == long.prerelease
}

/// `26.12.154.2`나 `2026.12.3`처럼 연도와 달로 시작하는 버전이 나온 달의 첫날. 그런 번호가 아니면 `None`이다.
pub fn calendar_month(raw: &str) -> Option<NaiveDate> {
    let numbers: Vec<u32> =
        raw.trim().trim_start_matches(['v', 'V']).split('.').map(|part| part.parse().ok()).collect::<Option<_>>()?;
    let [year, month, _, ..] = numbers.as_slice() else { return None };
    let year = match year {
        15..=49 => 2000 + year,
        2015..=2049 => *year,
        _ => return None,
    };
    NaiveDate::from_ymd_opt(year as i32, *month, 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spelling_alone_does_not_make_another_version() {
        for (a, b) in [("v2.0", "2.0"), ("2.0", "2.0.0"), ("release-1.4.2", "1.4.2"), ("tool@1.2.0", "v1.2.0"), ("nightly", "nightly ")] {
            assert!(same_version(a, b), "{a} {b}");
        }
        for (a, b) in [("2.0", "2.0.1"), ("2.0-beta.1", "2.0"), ("nightly", "stable"), ("", "1.0"), ("26.4.1", "2026.4.1")] {
            assert!(!same_version(a, b), "{a} {b}");
        }
    }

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
        assert_eq!(compare_versions("0.2.0~rc.1", "0.2.0"), VersionCompare::Older);
        assert!(same_version("0.2.0~rc.1", "0.2.0-rc.1") && !same_version("0.2.0~rc.1", "0.2.0"));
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
    fn a_short_year_reaches_the_same_version_only() {
        // Nsight Compute는 제거 목록에 26.4.1.0, winget에 2026.4.1로 적혀 있다.
        assert!(reaches("26.4.1.0", "2026.4.1"));
        assert!(reaches("2026.4.1", "26.4.1"));
        assert!(reaches("26.4", "2026.4.0"));
        assert!(reaches("2.0", "1.9"));
        for (installed, target) in [
            ("26.4.0.26265", "2026.4.1"),
            ("26.3.1.0", "2026.4.1"),
            ("25.4.1.0", "2026.4.1"),
            ("6.4.1", "2006.4.1"),
            ("14.4.1", "2014.4.1"),
            ("26", "2026"),
            ("26.0", "2026.0"),
            ("26.4.1-beta", "2026.4.1"),
            ("26.4.1", "2026.4.1-2"),
            ("Unknown", "2026.4.1"),
        ] {
            assert!(!reaches(installed, target), "{installed} {target}");
        }
        // 목록에서 새 버전인지 정하는 비교는 바뀌지 않는다.
        assert_eq!(compare_versions("26.4.1.0", "2026.4.1"), VersionCompare::Older);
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

    #[test]
    fn splits_package_tags_only_when_both_parts_are_valid() {
        assert_eq!(split_package_tag("@acme/cli@0.3.52"), Some(("@acme/cli", "0.3.52")));
        assert_eq!(split_package_tag("sample-cli@v1.2.0-beta.1"), Some(("sample-cli", "v1.2.0-beta.1")));
        for plain in ["v1.2.3", "1.2.3", "@1.2.3", "@acme@1.0", "acme/cli@1.0", "cli@latest", "release@home"] {
            assert_eq!(split_package_tag(plain), None, "{plain}");
            assert_eq!(tag_version(plain), plain);
        }
        assert_eq!(display_version(tag_version("@acme/cli@0.3.52")), "0.3.52");
        assert!(is_prerelease_tag("sample-cli@1.2.0-beta.1"));
        // 패키지 이름에 든 낱말로 시험판을 판정하지 않는다.
        assert!(!is_prerelease_tag("@acme/preview-tools@1.2.0"));
    }

    #[test]
    fn uses_file_version_only_when_tag_hides_the_build_number() {
        use ReleaseVersionBasis::{File, Tag, Unclear};
        for (installed, tag, file, expected) in [
            // 같은 자리에 빌드 번호를 쓰는 배포
            ("8.0.5604", "v8.0.5", "8.0.5604", File),
            ("8.0.5604.0", "v8.0.6", "8.0.6012", File),
            ("8.0.5604", "v8.1.0", "8.1.1201", File),
            // 설치 버전이 태그와 같은 형식이면 태그로 비교한다.
            ("8.0.5", "v8.0.6", "8.0.6012", Tag),
            ("1.4.2", "v1.4.3", "1.4.3", Tag),
            ("1.4.2.0", "v1.4.3", "1.4.3.0", Tag),
            // 파일 이름의 버전이 태그와 무관하면 쓰지 않는다.
            ("2.0.0", "v2.1.0", "5.4.1200", Tag),
            ("1.9.0", "v1.10.0", "1.10.0", Tag),
            // 설치 버전에는 빌드 번호가 있는데 파일 이름의 형식이 다르다.
            ("8.0.5604", "v8.0.6", "8.0.6.6012", Unclear),
        ] {
            assert_eq!(release_version_basis(installed, tag, file), expected, "{installed} {tag} {file}");
        }
    }

    #[test]
    fn trusts_file_version_only_when_numbering_and_product_match() {
        use FileVersionVerdict::{KeepRegistered, Unclear, UpToDate};
        for (file, latest, same_product, expected) in [
            // 프로그램이 스스로 업데이트해 설치 정보만 낡음
            ("0.0.6.903", "0.0.6.212", true, UpToDate),
            ("2.4.0.0", "v2.4.0", true, UpToDate),
            ("4.0.4220", "4.0", true, UpToDate),
            ("2.0.0.0", "v2.0.0", true, UpToDate),
            // 최신보다 낮으면 업데이트가 남아 있음
            ("0.0.6.100", "0.0.6.212", true, KeepRegistered),
            ("2026.09.27.232945", "2026.12.12", true, KeepRegistered),
            // 개발 도구가 넣는 고정값이나 주 버전만 있는 값
            ("1.0.0.0", "v0.18.2", true, KeepRegistered),
            ("1.0.0+749344ea", "v0.18.2", true, KeepRegistered),
            ("1.0.0.0", "v1.0.0", true, KeepRegistered),
            ("0.1.0", "v0.0.9", true, KeepRegistered),
            ("3.0.0.0", "2.5.1", true, KeepRegistered),
            // 다른 제품의 실행 파일이고 번호 체계도 다름
            ("1.3.9.2055", "v1.0.3", false, KeepRegistered),
            ("51.1052.0.0", "11.2.0", false, KeepRegistered),
            // 한쪽 근거만 있음
            ("0.0.6.903", "0.0.6.212", false, Unclear),
            ("5.7.4.0", "1.3.0", true, Unclear),
            ("1.5.2.1234", "1.5.0", true, Unclear),
            // 시험판인지 파일 버전으로는 알 수 없음
            ("2.0.0.0", "v2.0.0-beta.3", true, KeepRegistered),
            ("2026.7", "2026.07-1", true, KeepRegistered),
            ("알 수 없음", "1.2.0", true, KeepRegistered),
        ] {
            assert_eq!(judge_file_version(file, latest, same_product), expected, "{file} {latest} {same_product}");
        }
    }
}
