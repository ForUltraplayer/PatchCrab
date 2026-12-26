//! @file range.rs
//! @brief 취약 버전 범위 문자열의 엄격한 해석과 버전 비교(npm semver · PEP 440 · 일반 Windows 버전)

use crate::version::{self, VersionCompare};
use regex::Regex;
use std::cmp::Ordering;
use std::sync::LazyLock;

/// 범위 포함 여부. 정확히 해석하지 못하면 추측하지 않고 `Unknown`을 돌려준다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RangeVerdict {
    Affected,
    NotAffected,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VersionScheme {
    /// npm 패키지(semver 2.0)
    Semver,
    /// PyPI 패키지(PEP 440)
    Pep440,
    /// GitHub 태그 · winget · CPE 버전
    General,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Comparator {
    op: Op,
    version: String,
}

/// OR로 묶인 AND 조건 목록.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionRange(Vec<Vec<Comparator>>);

const VERSION_PATTERN: &str =
    r"[vV]?(?:[0-9]{1,9}(?:\.[0-9]{1,9})+(?:[-+._]?[0-9A-Za-z]+(?:[-+._][0-9A-Za-z]+)*)?|[0-9]{1,5})";

static VERSION_TOKEN_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!("^{VERSION_PATTERN}$")).expect("valid version token"));

static COMPARATOR_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(r"^(<=|>=|<|>|=)?\s*({VERSION_PATTERN})(\s*,\s*|\s+|$)"))
        .expect("valid comparator")
});

static OR_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*\|\|\s*").expect("valid or"));

static PATCHED_SPLIT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\s*(?:,|\|\||\bor\b|\band\b)\s*").expect("valid split"));

/// 커밋 해시 · 문장 · 와일드카드를 버전으로 오인하지 않도록 형식을 확인한다.
pub fn is_version_token(raw: &str) -> bool {
    VERSION_TOKEN_RE.is_match(raw.trim())
}

/// `patched_versions`처럼 고친 버전만 적는 칸을 해석한다. 하나라도 버전이 아니면 빈 목록이다.
pub fn parse_patched_versions(raw: &str) -> Vec<String> {
    let parts: Vec<&str> = PATCHED_SPLIT_RE
        .split(raw.trim())
        .map(|p| p.trim().trim_start_matches(">=").trim_start_matches('=').trim())
        .collect();
    if parts.iter().all(|p| is_version_token(p)) {
        parts.into_iter().map(str::to_string).collect()
    } else {
        Vec::new()
    }
}

impl VersionRange {
    /// 전체 문자열이 비교식으로만 이루어진 경우에만 해석한다.
    pub fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        let clauses = OR_RE
            .split(trimmed)
            .map(parse_clause)
            .collect::<Option<Vec<_>>>()?;
        Some(Self(clauses.into_iter().flatten().collect()))
    }

    /// NVD cpeMatch의 시작 · 끝 조건으로 범위를 만든다. 조건이 하나도 없으면 `None`이다.
    pub fn from_bounds(
        start_including: Option<&str>,
        start_excluding: Option<&str>,
        end_including: Option<&str>,
        end_excluding: Option<&str>,
    ) -> Option<Self> {
        let clause: Vec<Comparator> = [
            (Op::Ge, start_including),
            (Op::Gt, start_excluding),
            (Op::Le, end_including),
            (Op::Lt, end_excluding),
        ]
        .into_iter()
        .filter_map(|(op, v)| {
            v.map(|v| Comparator {
                op,
                version: v.to_string(),
            })
        })
        .collect();
        (!clause.is_empty()).then(|| Self(vec![clause]))
    }

    pub fn exact(version: &str) -> Self {
        Self(vec![vec![Comparator {
            op: Op::Eq,
            version: version.to_string(),
        }]])
    }

    /// `>= 2.0.0`처럼 끝이 없는 조건이 있는지 확인한다.
    pub fn is_open_ended(&self) -> bool {
        self.0
            .iter()
            .any(|clause| clause.iter().all(|c| matches!(c.op, Op::Gt | Op::Ge)))
    }

    /// 단일 버전만 적힌 공지는 다른 버전의 영향 여부를 알 수 없다.
    pub fn lists_only_exact_versions(&self) -> bool {
        self.0.iter().flatten().all(|c| c.op == Op::Eq)
    }

    pub fn evaluate(&self, installed: &str, scheme: VersionScheme) -> RangeVerdict {
        let mut unknown = false;
        for clause in &self.0 {
            let results: Vec<Option<bool>> = clause
                .iter()
                .map(|c| {
                    compare(installed, &c.version, scheme).map(|ord| match c.op {
                        Op::Lt => ord == Ordering::Less,
                        Op::Le => ord != Ordering::Greater,
                        Op::Gt => ord == Ordering::Greater,
                        Op::Ge => ord != Ordering::Less,
                        Op::Eq => ord == Ordering::Equal,
                    })
                })
                .collect();
            if results.contains(&Some(false)) {
                continue;
            }
            if results.contains(&None) {
                unknown = true;
                continue;
            }
            return RangeVerdict::Affected;
        }
        if unknown {
            RangeVerdict::Unknown
        } else {
            RangeVerdict::NotAffected
        }
    }
}

/// `<1.2`, `>= 1.0, < 2.0`, `1.0.1`을 해석한다. 쉼표로 이은 단일 버전 목록은 OR로 본다.
fn parse_clause(raw: &str) -> Option<Vec<Vec<Comparator>>> {
    let mut rest = raw.trim();
    let mut items = Vec::new();
    let mut all_comma = true;
    while !rest.is_empty() {
        let caps = COMPARATOR_RE.captures(rest)?;
        let op = match caps.get(1).map(|m| m.as_str()) {
            Some("<") => Op::Lt,
            Some("<=") => Op::Le,
            Some(">") => Op::Gt,
            Some(">=") => Op::Ge,
            _ => Op::Eq,
        };
        let separator = caps.get(3).map_or("", |m| m.as_str());
        let end = caps.get(0)?.end();
        // 쉼표로 끝나면 뒤에 조건이 빠진 문자열이다.
        if separator.contains(',') && rest[end..].is_empty() {
            return None;
        }
        if !separator.is_empty() && !separator.contains(',') {
            all_comma = false;
        }
        items.push(Comparator {
            op,
            version: caps[2].to_string(),
        });
        rest = &rest[end..];
    }
    if items.is_empty() {
        return None;
    }
    let exact = items.iter().filter(|c| c.op == Op::Eq).count();
    if exact == items.len() {
        return (items.len() == 1 || all_comma).then(|| items.into_iter().map(|c| vec![c]).collect());
    }
    let lower = items.iter().filter(|c| matches!(c.op, Op::Gt | Op::Ge)).count();
    let upper = items.iter().filter(|c| matches!(c.op, Op::Lt | Op::Le)).count();
    // `< 1.2, < 2.3`처럼 한 조건에 같은 방향 경계가 둘이면 뜻이 모호하므로 판정하지 않는다.
    (exact == 0 && lower <= 1 && upper <= 1).then(|| vec![items])
}

pub fn compare(a: &str, b: &str, scheme: VersionScheme) -> Option<Ordering> {
    match scheme {
        VersionScheme::Semver => Some(parse_semver(a)?.cmp_precedence(&parse_semver(b)?)),
        VersionScheme::Pep440 => Some(parse_pep440(a)?.cmp(&parse_pep440(b)?)),
        VersionScheme::General => match version::compare_versions(a, b) {
            VersionCompare::Older => Some(Ordering::Less),
            VersionCompare::Equal => Some(Ordering::Equal),
            VersionCompare::Newer => Some(Ordering::Greater),
            VersionCompare::Incomparable(_) => None,
        },
    }
}

/// npm 보안 자료에는 `<2`처럼 자리를 줄인 경계도 있으므로 빠진 자리를 0으로 채운다.
fn parse_semver(raw: &str) -> Option<semver::Version> {
    let core = raw.trim().trim_start_matches(['v', 'V']);
    if let Ok(v) = semver::Version::parse(core) {
        return Some(v);
    }
    if core.chars().all(|c| c.is_ascii_digit() || c == '.') {
        let dots = core.matches('.').count();
        if dots < 2 {
            return semver::Version::parse(&format!("{core}{}", ".0".repeat(2 - dots))).ok();
        }
    }
    None
}

static PEP440_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?ix)^v?(?:([0-9]+)!)?([0-9]+(?:\.[0-9]+)*)
        (?:[-_.]?(alpha|a|beta|b|preview|pre|c|rc)[-_.]?([0-9]*))?
        (?:-([0-9]+)|[-_.]?(post|rev|r)[-_.]?([0-9]*))?
        (?:[-_.]?(dev)[-_.]?([0-9]*))?
        (?:\+([a-z0-9]+(?:[-_.][a-z0-9]+)*))?$",
    )
    .expect("valid PEP 440 regex")
});

/// PEP 440 정렬 키. 순서는 dev < a < b < rc < 정식 < post이다.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Pep440Key {
    epoch: u64,
    release: Vec<u64>,
    pre: (i8, u64),
    post: i128,
    dev: i128,
    local: Vec<(u8, u64, String)>,
}

fn parse_pep440(raw: &str) -> Option<Pep440Key> {
    let caps = PEP440_RE.captures(raw.trim())?;
    let num = |i: usize| -> Option<u64> {
        match caps.get(i).map(|m| m.as_str()) {
            None | Some("") => Some(0),
            Some(s) => s.parse().ok(),
        }
    };
    let mut release = caps[2]
        .split('.')
        .map(|p| p.parse::<u64>().ok())
        .collect::<Option<Vec<_>>>()?;
    while release.len() > 1 && release.last() == Some(&0) {
        release.pop();
    }
    let has_post = caps.get(5).is_some() || caps.get(6).is_some();
    let has_dev = caps.get(8).is_some();
    let pre = match caps.get(3).map(|m| m.as_str().to_ascii_lowercase()) {
        Some(p) => (
            match p.as_str() {
                "a" | "alpha" => 0,
                "b" | "beta" => 1,
                _ => 2,
            },
            num(4)?,
        ),
        // `1.0.dev1`은 1.0의 모든 사전 배포보다 앞선다.
        None if has_dev && !has_post => (-1, 0),
        None => (3, 0),
    };
    let post = if caps.get(5).is_some() {
        i128::from(num(5)?)
    } else if caps.get(6).is_some() {
        i128::from(num(7)?)
    } else {
        -1
    };
    let dev = if has_dev { i128::from(num(9)?) } else { i128::MAX };
    let local = caps
        .get(10)
        .map(|m| {
            m.as_str()
                .to_ascii_lowercase()
                .split(['-', '_', '.'])
                .map(|p| match p.parse::<u64>() {
                    Ok(n) => (1, n, String::new()),
                    Err(_) => (0, 0, p.to_string()),
                })
                .collect()
        })
        .unwrap_or_default();
    Some(Pep440Key {
        epoch: num(1)?,
        release,
        pre,
        post,
        dev,
        local,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use RangeVerdict::{Affected, NotAffected, Unknown};

    fn eval(range: &str, installed: &str, scheme: VersionScheme) -> RangeVerdict {
        VersionRange::parse(range).map_or(Unknown, |r| r.evaluate(installed, scheme))
    }

    #[test]
    fn evaluates_less_than_less_equal_and_multiple_ranges() {
        let s = VersionScheme::Semver;
        assert_eq!(eval("<4.17.21", "4.17.20", s), Affected);
        assert_eq!(eval("<4.17.21", "4.17.21", s), NotAffected);
        assert_eq!(eval(">=4.0.0 <=4.17.23", "4.17.23", s), Affected);
        assert_eq!(eval(">=4.0.0 <=4.17.23", "3.9.0", s), NotAffected);
        let multi = ">=1.0.0 <1.2.6 || >=2.0.0 <2.0.3";
        assert_eq!(eval(multi, "1.2.5", s), Affected);
        assert_eq!(eval(multi, "1.2.6", s), NotAffected);
        assert_eq!(eval(multi, "2.0.2", s), Affected);
        assert_eq!(eval(multi, "2.0.3", s), NotAffected);
        assert_eq!(eval("<2", "1.99.0", s), Affected);
        assert_eq!(eval(">= 1.0, < 2.0", "1.5", VersionScheme::General), Affected);
        assert_eq!(eval("1.0.1, 1.0.2", "1.0.2", VersionScheme::General), Affected);
        assert_eq!(eval("<= 8.9.8", "8.9.8", VersionScheme::General), Affected);
        assert_eq!(eval("<= 8.9.8", "8.98.0", VersionScheme::General), NotAffected);
    }

    #[test]
    fn prerelease_versions_follow_precedence() {
        let s = VersionScheme::Semver;
        assert_eq!(eval("<1.2.6", "1.2.6-beta.1", s), Affected);
        assert_eq!(eval(">=1.2.6-beta.2 <1.2.7", "1.2.6-beta.1", s), NotAffected);
        assert_eq!(eval(">=1.2.6-beta.2 <1.2.7", "1.2.6-beta.10", s), Affected);
        // 빌드 정보는 우선순위에 영향을 주지 않는다.
        assert_eq!(eval("=1.2.6", "1.2.6+build.5", s), Affected);
        assert_eq!(eval("< 7.13", "7.13.0-rc.1", VersionScheme::General), Affected);
        assert_eq!(eval("< 7.13", "7.13.0", VersionScheme::General), NotAffected);
    }

    #[test]
    fn unreadable_ranges_are_unknown() {
        for raw in [
            "",
            "<= 8.9.7 (MSI installer)",
            "all versions before 2.0",
            "9f3c2ab81d04e6",
            "< 9f3c2ab",
            "commit 1a2b3c4",
            "1.x",
            "^1.2.3",
            "~1.2",
            "1.0 - 2.0",
            "< 1.2, < 2.3",
            ">= 1.0,",
            "<",
            "1234567",
        ] {
            assert!(VersionRange::parse(raw).is_none(), "{raw}");
        }
        assert_eq!(eval("< 2.0", "unknown", VersionScheme::General), Unknown);
        assert_eq!(eval("< 2.0", "< 1.5", VersionScheme::General), Unknown);
    }

    #[test]
    fn patched_versions_reject_hashes_and_sentences() {
        assert_eq!(parse_patched_versions("v8.9.8.1 or v8.9.9"), ["v8.9.8.1", "v8.9.9"]);
        assert_eq!(parse_patched_versions(">= 1.2.3"), ["1.2.3"]);
        assert!(parse_patched_versions("None / unpatched").is_empty());
        assert!(parse_patched_versions("1.2.3, 9f3c2ab").is_empty());
        assert!(parse_patched_versions("").is_empty());
    }

    #[test]
    fn pep440_order() {
        let ordered = [
            "1.0.dev1", "1.0a1.dev2", "1.0a1", "1.0b2", "1.0rc1", "1.0", "1.0+local.1",
            "1.0.post1.dev1", "1.0.post1", "1.0.1", "1!0.5",
        ];
        for pair in ordered.windows(2) {
            assert_eq!(
                compare(pair[0], pair[1], VersionScheme::Pep440),
                Some(Ordering::Less),
                "{pair:?}"
            );
        }
        assert_eq!(compare("1.0.0", "1", VersionScheme::Pep440), Some(Ordering::Equal));
        assert_eq!(compare("1.0-1", "1.0.post1", VersionScheme::Pep440), Some(Ordering::Equal));
        assert_eq!(compare("abc", "1.0", VersionScheme::Pep440), None);
    }
}
