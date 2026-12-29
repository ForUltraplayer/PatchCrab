//! @file mod.rs
//! @brief 설치 버전의 보안 정보 판정(조회와 분리된 순수 계산)과 상태 반영
//!
//! 결과는 코드와 원시 값으로만 돌려준다. 문장은 화면과 CLI의 표시 함수에서 만든다.

pub mod cache;
pub mod fetch;
pub mod kev_map;
pub mod range;

use crate::model::{
    AppEntry, AppStatus, Applicability, FixState, LinkEvidence, LookupStatus, MakerStatement,
    NeedsCheckReason, NoInformationReason, PackageManager, PackageOrigin, SecurityFinding,
    SecurityInfo, SecurityLevel, SecurityLookup, SecuritySource, Severity, SourceKind, UntrustedText,
};
use crate::status;
use cache::{
    Cached, CpeMatch, GithubAdvisory, KevEntry, NvdRecord, SECURITY_TTL_SECS, SecurityCache,
    package_key,
};
use chrono::{DateTime, Utc};
use kev_map::{EditionRule, KevProduct};
use range::{RangeVerdict, VersionRange, VersionScheme};
use regex::Regex;
use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::sync::LazyLock;

const MAX_TEXT_CHARS: usize = 300;

static CVE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\bCVE-[0-9]{4}-[0-9]{4,}\b").expect("valid CVE regex"));
static GHSA_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\bGHSA(?:-[23456789cfghjmpqrvwx]{4}){3}\b").expect("valid GHSA regex")
});
/// 릴리스 노트의 보안 수정 문구. 설정 이름처럼 `security`만 있는 문장은 잡지 않는다.
static SECURITY_PHRASE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\bsecurity\s+(?:fix(?:es)?|patch(?:es)?|updates?|vulnerabilit(?:y|ies)|issues?|advisor(?:y|ies)|hotfix)\b|\b(?:fix(?:es|ed)?|patch(?:es|ed)?|address(?:es|ed)?|resolv(?:es|ed))\b[^.\n]{0,60}\bvulnerabilit(?:y|ies)\b|보안\s*(?:수정|패치|업데이트|취약점)|취약점[^.\n]{0,20}(?:수정|해결|패치)",
    )
    .expect("valid phrase regex")
});
static NEGATION_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(?:no|not|without|non)\b[^.\n]{0,24}$").expect("valid negation"));

pub fn normalize_cve(raw: &str) -> Option<String> {
    let id = raw.trim().to_ascii_uppercase();
    CVE_RE.find(&id).filter(|m| m.len() == id.len())?;
    Some(id)
}

pub fn extract_cve_ids(text: &str) -> Vec<String> {
    let ids: BTreeSet<String> = CVE_RE
        .find_iter(text)
        .map(|m| m.as_str().to_ascii_uppercase())
        .collect();
    ids.into_iter().collect()
}

/// GHSA 번호는 `GHSA-` 뒤를 소문자로 통일한다.
pub fn extract_ghsa_ids(text: &str) -> Vec<String> {
    let ids: BTreeSet<String> = GHSA_RE
        .find_iter(text)
        .map(|m| format!("GHSA{}", m.as_str()[4..].to_ascii_lowercase()))
        .collect();
    ids.into_iter().collect()
}

/// 외부 글에서 제어 문자와 표시 방향을 바꾸는 문자를 빼고 길이를 제한한다.
pub fn clean_text(raw: &str) -> String {
    raw.chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .filter(|c| {
            !c.is_control() && !matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}')
        })
        .take(MAX_TEXT_CHARS)
        .collect::<String>()
        .trim()
        .to_string()
}

fn external_text(raw: &str) -> Option<UntrustedText> {
    let text = clean_text(raw);
    (!text.is_empty()).then(|| UntrustedText::security_advisory(text))
}

/// 자료 원문 링크는 자료를 제공하는 곳의 https 주소만 남긴다.
fn trusted_url(raw: &str) -> Option<String> {
    let url = url::Url::parse(raw).ok()?;
    (url.scheme() == "https"
        && url.username().is_empty()
        && matches!(url.host_str(), Some("github.com" | "osv.dev" | "nvd.nist.gov")))
    .then(|| url.to_string())
}

fn nvd_url(cve: &str) -> String {
    format!("https://nvd.nist.gov/vuln/detail/{cve}")
}

/// 상태와 보안 정보를 함께 다시 계산한다. 네트워크를 쓰지 않는다.
///
/// 판정은 항상 현재 설치 버전으로 새로 하므로, 프로그램을 직접 업데이트한 뒤에는 이전 취약 표시가 남지 않는다.
pub fn refresh_app(app: &mut AppEntry, cache: &SecurityCache, min_release_age_days: u32, now: DateTime<Utc>) {
    apply_package_latest(app, cache);
    app.security = SecurityInfo::default();
    status::evaluate_app(app, min_release_age_days, now);
    app.security = assess(app, cache, now);
    if app.status == AppStatus::Recent
        && app.security.findings.iter().any(|f| {
            f.applicability == Applicability::Affected
                && f.fix_state == FixState::FixedByUpdate
                && (f.known_exploited || f.severity >= Severity::High)
        })
    {
        app.security.no_wait_version = app.latest_version_raw.clone();
        status::evaluate_app(app, min_release_age_days, now);
    }
    status::evaluate_pin(app);
}

/// 저장소의 공지에서 `version`에 해당하는 취약점의 번호. 설치된 프로그램과 같은 규칙으로 판정한다.
pub(crate) fn known_in_version(name: &str, owner: &str, repo: &str, version: &str, advisories: Vec<GithubAdvisory>, now: DateTime<Utc>) -> Vec<String> {
    let mut app = crate::detect::merge::new_entry(name, String::new(), SourceKind::Portable);
    app.github = Some(crate::detect::merge::make_link(owner, repo, LinkEvidence::UserManual));
    app.installed_version_raw = Some(version.to_string());
    let entry = Cached { data: Some(advisories), ..Cached::default() };
    let mut out = Collector { findings: Vec::new(), lookups: Vec::new(), cleared_cves: BTreeSet::new() };
    assess_github(&mut out, &app, Some(&entry), None, now);
    out.findings.into_iter().filter(|f| f.applicability == Applicability::Affected).map(|f| f.id).collect()
}

/// 저장된 인벤토리를 보여 줄 때 보안 정보만 현재 캐시로 다시 계산한다. 상태는 바꾸지 않는다.
pub fn reassess(app: &mut AppEntry, cache: &SecurityCache, now: DateTime<Utc>) {
    let no_wait_version = app.security.no_wait_version.take();
    app.security = assess(app, cache, now);
    app.security.no_wait_version = no_wait_version;
    status::evaluate_pin(app);
}

/// 캐시된 npm 저장소 · PyPI 조회 결과를 도구 정보에 반영한다.
fn apply_package_latest(app: &mut AppEntry, cache: &SecurityCache) {
    let (Some(pkg), Some(installed)) = (&mut app.package, app.installed_version_raw.as_deref()) else {
        return;
    };
    if !pkg.origin.is_public() && pkg.origin != PackageOrigin::VersionNotFound {
        return;
    }
    let Some(entry) = cache.packages.get(&packages_key(pkg.manager, &pkg.name, installed)) else {
        return;
    };
    pkg.lookup_error = entry.error;
    let Some(data) = &entry.data else { return };
    pkg.checked_at = entry.fetched_at.clone();
    if data.installed_found {
        pkg.origin = PackageOrigin::PublicRegistry;
        pkg.latest_version = Some(data.latest_version.clone());
        pkg.published_at = data.published_at.clone();
    } else {
        // 같은 이름이 있어도 설치한 버전이 없으면 다른 패키지일 수 있으므로 비교하지 않는다.
        pkg.origin = PackageOrigin::VersionNotFound;
        pkg.latest_version = None;
        pkg.published_at = None;
    }
}

pub(crate) fn packages_key(manager: PackageManager, name: &str, version: &str) -> String {
    let prefix = match manager {
        PackageManager::Npm => "npm",
        PackageManager::Uv => "uv",
    };
    format!("{prefix}:{}", package_key(name, version))
}

struct Collector {
    findings: Vec<SecurityFinding>,
    lookups: Vec<SecurityLookup>,
    /// NVD 범위로 해당하지 않음을 확인한 번호
    cleared_cves: BTreeSet<String>,
}

/// 앱 하나의 보안 정보를 캐시된 자료만으로 판정한다.
fn assess(app: &AppEntry, cache: &SecurityCache, now: DateTime<Utc>) -> SecurityInfo {
    let mut out = Collector {
        findings: Vec::new(),
        lookups: Vec::new(),
        cleared_cves: BTreeSet::new(),
    };
    let installed = app.installed_version_raw.as_deref();
    let latest = reachable_latest(app);
    let kev = cache.kev.data.as_deref().unwrap_or_default();

    if let (Some(pkg), Some(installed)) = (&app.package, installed)
        && pkg.origin.is_public()
    {
        let key = package_key(&pkg.name, installed);
        match pkg.manager {
            PackageManager::Npm => assess_npm(&mut out, cache.npm.get(&key), installed, latest, now),
            PackageManager::Uv => {
                let latest_ids = cache
                    .packages
                    .get(&packages_key(pkg.manager, &pkg.name, installed))
                    .and_then(|c| c.data.as_ref())
                    .map(|d| d.latest_vulnerability_ids.as_slice());
                assess_pypi(&mut out, cache, &key, latest_ids, now);
            }
        }
    }
    if let Some(gh) = &app.github {
        let entry = cache.github.get(&gh.full_name.to_ascii_lowercase());
        assess_github(&mut out, app, entry, latest, now);
    }
    let mapped = app
        .winget
        .as_ref()
        .and_then(|w| kev_map::product_for_winget_id(&w.package_id));
    if let Some(product) = mapped {
        assess_nvd(&mut out, cache, product, installed, latest, now);
    }

    let covered = !out.lookups.is_empty();
    if covered {
        out.lookups.push(lookup_of(
            SecuritySource::CisaKev,
            Some(&cache.kev),
            false,
            now,
        ));
    }

    let mut findings = merge_findings(out.findings, &out.cleared_cves);
    for f in &mut findings {
        f.known_exploited = kev.iter().any(|k| {
            f.cve_ids.contains(&k.cve_id) || k.ghsa_ids.iter().any(|g| f.ghsa_ids.contains(g))
        });
    }
    if let Some(kev_lookup) = out.lookups.last_mut()
        && findings.iter().any(|f| f.known_exploited)
    {
        kev_lookup.status = LookupStatus::Found;
    }
    findings.sort_by(|a, b| {
        let affected = |f: &SecurityFinding| f.applicability == Applicability::Affected;
        affected(b)
            .cmp(&affected(a))
            .then_with(|| b.known_exploited.cmp(&a.known_exploited))
            .then_with(|| b.severity.cmp(&a.severity))
            .then_with(|| b.id.cmp(&a.id))
    });

    let maker_statement = maker_statement(app);
    let affected: Vec<&SecurityFinding> = findings
        .iter()
        .filter(|f| f.applicability == Applicability::Affected)
        .collect();
    let level = if affected.iter().any(|f| f.known_exploited) {
        SecurityLevel::KnownExploited
    } else if !affected.is_empty() {
        SecurityLevel::Vulnerable
    } else if maker_statement.is_some() {
        SecurityLevel::MakerStatedFix
    } else if !findings.is_empty() {
        SecurityLevel::AdvisoryNeedsCheck
    } else {
        SecurityLevel::NoInformation
    };
    let severity = affected.iter().map(|f| f.severity).max().unwrap_or_default();

    let no_information_reason = (level == SecurityLevel::NoInformation).then(|| {
        let has = |status: LookupStatus| {
            out.lookups
                .iter()
                .filter(|l| l.source != SecuritySource::CisaKev || mapped.is_some())
                .any(|l| l.status == status)
        };
        if !covered {
            NoInformationReason::NotCovered
        } else if has(LookupStatus::Failed) {
            NoInformationReason::Failed
        } else if has(LookupStatus::Pending) {
            NoInformationReason::Pending
        } else {
            NoInformationReason::NoData
        }
    });

    let fixable = affected.iter().filter(|f| {
        f.fix_state == FixState::FixedByUpdate
            && matches!(app.status, AppStatus::Outdated | AppStatus::Recent)
    });
    let fixed_by_update = fixable
        .map(|f| if f.known_exploited { SecurityLevel::KnownExploited } else { SecurityLevel::Vulnerable })
        .min_by_key(|l| sort_rank(Some(*l)));

    SecurityInfo {
        level,
        severity,
        no_information_reason,
        findings,
        maker_statement,
        lookups: out.lookups,
        fixed_by_update,
        no_wait_version: None,
    }
}

/// 업데이트하면 받게 되는 버전. 이미 최신이면 설치 버전 자체이다.
fn reachable_latest(app: &AppEntry) -> Option<&str> {
    if app.status == AppStatus::UpToDate {
        app.current_version()
    } else {
        app.latest_version_raw.as_deref()
    }
}

fn lookup_of<T>(
    source: SecuritySource,
    entry: Option<&Cached<T>>,
    found: bool,
    now: DateTime<Utc>,
) -> SecurityLookup {
    let status = match entry {
        Some(e) if e.data.is_some() => {
            if found {
                LookupStatus::Found
            } else {
                LookupStatus::NoData
            }
        }
        Some(e) if e.error.is_some() => LookupStatus::Failed,
        _ => LookupStatus::Pending,
    };
    SecurityLookup {
        source,
        status,
        checked_at: entry.and_then(|e| e.fetched_at.clone()),
        stale: entry.is_some_and(|e| e.data.is_some() && !e.is_fresh(now, SECURITY_TTL_SECS)),
        error: entry.and_then(|e| e.error),
        remaining: 0,
    }
}

fn applicability(verdict: RangeVerdict) -> Option<Applicability> {
    match verdict {
        RangeVerdict::Affected => Some(Applicability::Affected),
        RangeVerdict::Unknown => Some(Applicability::NeedsCheck),
        RangeVerdict::NotAffected => None,
    }
}

fn fix_state_from(latest_verdict: Option<RangeVerdict>) -> FixState {
    match latest_verdict {
        Some(RangeVerdict::NotAffected) => FixState::FixedByUpdate,
        Some(RangeVerdict::Affected) => FixState::NotFixedByUpdate,
        Some(RangeVerdict::Unknown) | None => FixState::Unknown,
    }
}

fn assess_npm(
    out: &mut Collector,
    entry: Option<&Cached<Vec<cache::NpmAdvisory>>>,
    installed: &str,
    latest: Option<&str>,
    now: DateTime<Utc>,
) {
    let before = out.findings.len();
    for adv in entry.and_then(|e| e.data.as_ref()).into_iter().flatten() {
        let range = VersionRange::parse(&adv.vulnerable_versions);
        let verdict = |v: &str| {
            range
                .as_ref()
                .map_or(RangeVerdict::Unknown, |r| r.evaluate(v, VersionScheme::Semver))
        };
        let Some(applicability) = applicability(verdict(installed)) else {
            continue;
        };
        let affected = applicability == Applicability::Affected;
        out.findings.push(SecurityFinding {
            id: adv.ghsa_id.clone().unwrap_or_else(|| adv.advisory_id.clone()),
            cve_ids: Vec::new(),
            ghsa_ids: adv.ghsa_id.iter().cloned().collect(),
            source: SecuritySource::NpmAdvisory,
            severity: adv.severity,
            applicability,
            needs_check_reason: (!affected).then_some(if range.is_none() {
                NeedsCheckReason::RangeUnreadable
            } else {
                NeedsCheckReason::InstalledVersionUnreadable
            }),
            known_exploited: false,
            title: external_text(&adv.title),
            vulnerable_range: external_text(&adv.vulnerable_versions),
            fixed_versions: Vec::new(),
            fix_state: if affected { fix_state_from(latest.map(verdict)) } else { FixState::Unknown },
            url: trusted_url(&adv.url),
            checked_at: entry.and_then(|e| e.fetched_at.clone()),
        });
    }
    let found = out.findings.len() > before;
    out.lookups.push(lookup_of(SecuritySource::NpmAdvisory, entry, found, now));
}

/// PyPI는 요청한 버전에 해당하는 취약점만 돌려주므로 범위를 다시 해석하지 않는다.
fn assess_pypi(
    out: &mut Collector,
    cache: &SecurityCache,
    key: &str,
    latest_ids: Option<&[String]>,
    now: DateTime<Utc>,
) {
    let entry = cache.pypi.get(key);
    let vulns = entry.and_then(|e| e.data.as_deref()).unwrap_or_default();
    let mut severity_entries = Vec::new();
    for v in vulns {
        let all_ids = std::iter::once(&v.id).chain(&v.aliases).cloned().collect::<Vec<_>>();
        let joined = all_ids.join(" ");
        let cve_ids = extract_cve_ids(&joined);
        let ghsa_ids = extract_ghsa_ids(&joined);
        // PyPI 응답에는 심각도가 없으므로 같은 CVE 번호의 NVD 심각도를 쓴다.
        let severity = cve_ids
            .iter()
            .filter_map(|c| {
                let nvd = cache.nvd.get(c);
                severity_entries.push(nvd);
                nvd?.data.as_ref().map(|d| d.severity)
            })
            .max()
            .unwrap_or_default();
        out.findings.push(SecurityFinding {
            id: cve_ids.first().or(ghsa_ids.first()).unwrap_or(&v.id).clone(),
            cve_ids,
            ghsa_ids,
            source: SecuritySource::Pypi,
            severity,
            applicability: Applicability::Affected,
            needs_check_reason: None,
            known_exploited: false,
            title: v.summary.as_deref().and_then(external_text),
            vulnerable_range: None,
            fixed_versions: v.fixed_in.iter().filter(|f| range::is_version_token(f)).cloned().collect(),
            fix_state: match latest_ids {
                Some(ids) if all_ids.iter().any(|id| ids.contains(id)) => FixState::NotFixedByUpdate,
                Some(_) => FixState::FixedByUpdate,
                None => FixState::Unknown,
            },
            url: v.url.as_deref().and_then(trusted_url),
            checked_at: entry.and_then(|e| e.fetched_at.clone()),
        });
    }
    out.lookups.push(lookup_of(SecuritySource::Pypi, entry, !vulns.is_empty(), now));
    if !severity_entries.is_empty() {
        out.lookups.push(summarize_nvd(&severity_entries, true, now));
    }
}

fn normalize_product_name(raw: &str) -> String {
    raw.to_lowercase()
        .chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '-' | '_'))
        .collect()
}

/// 공지가 이 프로그램 자체를 가리키는지 정확한 이름으로만 확인한다.
fn advisory_names_app(app: &AppEntry, repo: &str, name: &str) -> bool {
    let target = normalize_product_name(name);
    if target.is_empty() {
        return true;
    }
    // `owner/repo` 전체를 적은 공지는 이 저장소의 프로그램을 가리킨다.
    if app.github.as_ref().is_some_and(|g| g.full_name.eq_ignore_ascii_case(name.trim())) {
        return true;
    }
    let base_name = app.name.split(" (").next().unwrap_or(&app.name);
    [repo, app.name.as_str(), base_name]
        .into_iter()
        .chain(app.winget.as_ref().and_then(|w| w.package_id.rsplit('.').next()))
        .any(|candidate| normalize_product_name(candidate) == target)
}

struct GithubVerdict {
    installed: RangeVerdict,
    latest: Option<RangeVerdict>,
    reason: NeedsCheckReason,
    range: String,
    fixed: Vec<String>,
}

fn evaluate_github_package(
    pkg: &cache::GithubAdvisoryPackage,
    installed: Option<&str>,
    latest: Option<&str>,
) -> GithubVerdict {
    let scheme = VersionScheme::General;
    let range = VersionRange::parse(&pkg.range);
    let fixed = range::parse_patched_versions(&pkg.patched);
    let at_least_all_fixed = |v: &str| {
        !fixed.is_empty()
            && fixed
                .iter()
                .all(|f| matches!(range::compare(v, f, scheme), Some(Ordering::Greater | Ordering::Equal)))
    };
    let below_all_fixed = |v: &str| {
        !fixed.is_empty()
            && fixed.iter().all(|f| range::compare(v, f, scheme) == Some(Ordering::Less))
    };
    let judge = |v: &str| {
        let base = range.as_ref().map_or(RangeVerdict::Unknown, |r| match r.evaluate(v, scheme) {
            // 단일 버전만 적은 공지는 그 버전이 해당한다는 뜻일 뿐 나머지가 안전하다는 근거가 아니다.
            RangeVerdict::NotAffected if r.lists_only_exact_versions() => RangeVerdict::Unknown,
            verdict => verdict,
        });
        let open_ended = range.as_ref().is_some_and(VersionRange::is_open_ended);
        match base {
            RangeVerdict::Unknown if at_least_all_fixed(v) => RangeVerdict::NotAffected,
            // `>= 2.0.0`에 고친 버전 2.7.8을 따로 적는 공지가 있다. 끝은 고친 버전이 정한다.
            RangeVerdict::Affected if open_ended && at_least_all_fixed(v) => RangeVerdict::NotAffected,
            // 고친 버전 칸을 읽지 못했거나 여러 고친 버전의 사이에 있으면 끝을 알 수 없다.
            RangeVerdict::Affected
                if open_ended && !pkg.patched.trim().is_empty() && !below_all_fixed(v) =>
            {
                RangeVerdict::Unknown
            }
            // 범위와 고친 버전이 서로 어긋나면 판정하지 않는다.
            RangeVerdict::Affected if at_least_all_fixed(v) => RangeVerdict::Unknown,
            verdict => verdict,
        }
    };
    GithubVerdict {
        installed: installed.map_or(RangeVerdict::Unknown, judge),
        latest: latest.map(|v| {
            // 고친 버전이 따로 적혀 있고 아직 받을 수 없으면 업데이트로 해결되지 않는다.
            if below_all_fixed(v) { RangeVerdict::Affected } else { judge(v) }
        }),
        reason: match (&range, installed) {
            (None, _) => NeedsCheckReason::RangeUnreadable,
            (Some(_), Some(v)) if range::compare(v, v, scheme).is_some() => NeedsCheckReason::RangeUnreadable,
            _ => NeedsCheckReason::InstalledVersionUnreadable,
        },
        range: pkg.range.clone(),
        fixed,
    }
}

fn assess_github(
    out: &mut Collector,
    app: &AppEntry,
    entry: Option<&Cached<Vec<GithubAdvisory>>>,
    latest: Option<&str>,
    now: DateTime<Utc>,
) {
    let before = out.findings.len();
    let repo = app.github.as_ref().map_or("", |g| g.repo.as_str());
    for adv in entry.and_then(|e| e.data.as_ref()).into_iter().flatten() {
        // npm · pip처럼 라이브러리 저장소의 버전은 설치한 프로그램의 버전과 다를 수 있어 판정하지 않는다.
        let own: Vec<GithubVerdict> = adv
            .packages
            .iter()
            .filter(|p| {
                !is_library_ecosystem(&p.ecosystem) && advisory_names_app(app, repo, &p.name)
            })
            .map(|p| evaluate_github_package(p, advisory_version(app), latest))
            .collect();
        let chosen = own
            .iter()
            .find(|v| v.installed == RangeVerdict::Affected)
            .or_else(|| own.iter().find(|v| v.installed == RangeVerdict::Unknown));
        let (applicability, reason, fix_state, range_text, fixed) = match chosen {
            Some(v) if v.installed == RangeVerdict::Affected => (
                Applicability::Affected,
                None,
                fix_state_from(v.latest),
                v.range.clone(),
                v.fixed.clone(),
            ),
            Some(v) => (
                Applicability::NeedsCheck,
                Some(v.reason),
                FixState::Unknown,
                v.range.clone(),
                v.fixed.clone(),
            ),
            // 라이브러리 항목이라도 이름이 같고 범위를 벗어난 것이 분명하면 표시할 내용이 없다.
            None if own.is_empty() && clearly_out_of_range(app, repo, adv, latest) => continue,
            None if own.is_empty() => (
                Applicability::NeedsCheck,
                Some(if adv.packages.is_empty() {
                    NeedsCheckReason::NoVersionData
                } else {
                    NeedsCheckReason::OtherPackage
                }),
                FixState::Unknown,
                adv.packages.iter().map(|p| p.range.as_str()).collect::<Vec<_>>().join("; "),
                Vec::new(),
            ),
            None => continue,
        };
        let cve_ids: Vec<String> = adv.cve_id.iter().cloned().collect();
        out.findings.push(SecurityFinding {
            id: cve_ids.first().unwrap_or(&adv.ghsa_id).clone(),
            cve_ids,
            ghsa_ids: vec![adv.ghsa_id.clone()],
            source: SecuritySource::GithubAdvisory,
            severity: adv.severity,
            applicability,
            needs_check_reason: reason,
            known_exploited: false,
            title: external_text(&adv.summary),
            vulnerable_range: external_text(&range_text),
            fixed_versions: fixed,
            fix_state,
            url: trusted_url(&adv.url),
            checked_at: entry.and_then(|e| e.fetched_at.clone()),
        });
    }
    let found = out.findings.len() > before;
    out.lookups.push(lookup_of(SecuritySource::GithubAdvisory, entry, found, now));
}

/// 공지에서 이름이 이 프로그램과 같은 항목이 모두 설치 버전을 벗어나는지 확인한다.
fn clearly_out_of_range(app: &AppEntry, repo: &str, adv: &GithubAdvisory, latest: Option<&str>) -> bool {
    let mut named = adv
        .packages
        .iter()
        .filter(|p| !p.name.trim().is_empty() && advisory_names_app(app, repo, &p.name))
        .peekable();
    named.peek().is_some()
        && named.all(|p| {
            evaluate_github_package(p, advisory_version(app), latest).installed
                == RangeVerdict::NotAffected
        })
}

/// 저장소 공지의 범위와 비교할 설치 버전. 공지는 태그의 버전을 쓰므로 설치 버전의 형식이 태그와 다르면 비교하지 않는다.
fn advisory_version(app: &AppEntry) -> Option<&str> {
    app.current_version()
        .filter(|_| app.release.as_ref().is_none_or(|r| r.file_version.is_none()))
}

fn is_library_ecosystem(raw: &str) -> bool {
    matches!(
        raw.trim().to_ascii_lowercase().as_str(),
        "npm" | "pip" | "maven" | "nuget" | "rubygems" | "composer" | "go" | "rust" | "erlang"
            | "pub" | "swift" | "actions"
    )
}

/// 표에 있는 제품의 KEV 항목을 최근 등록 순으로 돌려준다.
pub(crate) fn kev_cves_for<'a>(kev: &'a [KevEntry], product: &KevProduct) -> Vec<&'a str> {
    kev.iter()
        .filter(|k| {
            product
                .kev_names
                .iter()
                .any(|(vendor, name)| k.vendor == *vendor && k.product == *name)
        })
        .map(|k| k.cve_id.as_str())
        .collect()
}

struct NvdVerdict {
    verdict: RangeVerdict,
    range: String,
    fixed: Vec<String>,
}

/// CPE 2.3 문자열을 이스케이프를 풀어 자리별로 나눈다.
fn split_cpe(raw: &str) -> Vec<String> {
    let mut parts = vec![String::new()];
    let mut escaped = false;
    for ch in raw.chars() {
        match ch {
            _ if escaped => {
                parts.last_mut().expect("non-empty").push(ch);
                escaped = false;
            }
            '\\' => escaped = true,
            ':' => parts.push(String::new()),
            _ => parts.last_mut().expect("non-empty").push(ch),
        }
    }
    parts
}

/// NVD 구성에서 표의 CPE와 같은 제품만 판정한다. 그 제품이 없으면 `None`이다.
fn evaluate_nvd(record: &NvdRecord, product: &KevProduct, version: Option<&str>) -> Option<NvdVerdict> {
    let mut verdicts: Vec<(RangeVerdict, String, Option<String>)> = Vec::new();
    for config in &record.configurations {
        let is_own = |m: &CpeMatch| {
            let p = split_cpe(&m.criteria);
            p.len() >= 11 && p[2] == "a" && p[3] == product.cpe.0 && p[4] == product.cpe.1
        };
        if !config.nodes.iter().flat_map(|n| &n.cpe_match).any(is_own) {
            continue;
        }
        // 함께 설치돼야 하는 조건(운영체제 등)이 Windows가 아니면 이 PC에 해당하지 않는다.
        let mut certain = !config.negate;
        let mut windows = true;
        for node in config.nodes.iter().filter(|n| !n.cpe_match.iter().any(is_own)) {
            let platforms: Vec<Vec<String>> =
                node.cpe_match.iter().map(|m| split_cpe(&m.criteria)).collect();
            let microsoft = |p: &Vec<String>, exact: bool| {
                p.len() > 4
                    && p[2] == "o"
                    && p[3] == "microsoft"
                    && if exact { p[4] == "windows" } else { p[4].starts_with("windows") }
            };
            if node.negate || platforms.iter().any(|p| p.get(2).is_none_or(|part| part != "o")) {
                certain = false;
            } else if platforms.iter().any(|p| microsoft(p, true)) {
            } else if platforms.iter().any(|p| microsoft(p, false)) {
                certain = false;
            } else {
                windows = false;
            }
        }
        if !windows {
            continue;
        }
        for m in config.nodes.iter().flat_map(|n| &n.cpe_match).filter(|m| m.vulnerable && is_own(m)) {
            let p = split_cpe(&m.criteria);
            let (cpe_version, update, sw_edition, target_sw) = (&p[5], &p[6], &p[9], &p[10]);
            let edition_ok = match product.edition {
                EditionRule::Standard => matches!(sw_edition.as_str(), "*" | "-"),
                EditionRule::Esr => matches!(sw_edition.as_str(), "*" | "esr"),
            };
            if !edition_ok || !matches!(target_sw.as_str(), "*" | "-" | "windows") {
                continue;
            }
            let bounds = VersionRange::from_bounds(
                m.version_start_including.as_deref(),
                m.version_start_excluding.as_deref(),
                m.version_end_including.as_deref(),
                m.version_end_excluding.as_deref(),
            );
            let range = match cpe_version.as_str() {
                "*" => bounds,
                "-" => None,
                exact => Some(VersionRange::exact(exact)),
            };
            let mut verdict = match (&range, version) {
                (Some(r), Some(v)) => r.evaluate(v, VersionScheme::General),
                _ => RangeVerdict::Unknown,
            };
            let vague = !certain || !matches!(update.as_str(), "*" | "-");
            if vague && verdict == RangeVerdict::Affected {
                verdict = RangeVerdict::Unknown;
            }
            verdicts.push((verdict, describe_cpe_range(cpe_version, m), m.version_end_excluding.clone()));
        }
    }
    if verdicts.is_empty() {
        return None;
    }
    let verdict = [RangeVerdict::Affected, RangeVerdict::Unknown]
        .into_iter()
        .find(|v| verdicts.iter().any(|(x, ..)| x == v))
        .unwrap_or(RangeVerdict::NotAffected);
    let matching = || verdicts.iter().filter(|(v, ..)| *v == verdict);
    Some(NvdVerdict {
        verdict,
        range: matching().map(|(_, r, _)| r.as_str()).collect::<Vec<_>>().join(" || "),
        fixed: matching().filter_map(|(.., f)| f.clone()).collect(),
    })
}

fn describe_cpe_range(version: &str, m: &CpeMatch) -> String {
    let text = [
        (">=", &m.version_start_including),
        (">", &m.version_start_excluding),
        ("<=", &m.version_end_including),
        ("<", &m.version_end_excluding),
    ]
    .into_iter()
    .filter_map(|(op, v)| v.as_ref().map(|v| format!("{op} {v}")))
    .collect::<Vec<_>>()
    .join(", ");
    if text.is_empty() { version.to_string() } else { text }
}

fn assess_nvd(
    out: &mut Collector,
    cache: &SecurityCache,
    product: &KevProduct,
    installed: Option<&str>,
    latest: Option<&str>,
    now: DateTime<Utc>,
) {
    let Some(kev) = cache.kev.data.as_deref() else {
        // KEV가 없으면 조회할 번호 자체를 알 수 없다.
        out.lookups.push(SecurityLookup {
            source: SecuritySource::Nvd,
            ..lookup_of(SecuritySource::CisaKev, Some(&cache.kev), false, now)
        });
        return;
    };
    let cves = kev_cves_for(kev, product);
    let entries: Vec<Option<&Cached<NvdRecord>>> = cves.iter().map(|c| cache.nvd.get(*c)).collect();
    let before = out.findings.len();
    for (cve, entry) in cves.iter().zip(&entries) {
        let Some(record) = entry.and_then(|e| e.data.as_ref()) else {
            continue;
        };
        let (verdict, reason) = if record.configurations.is_empty() {
            // 아직 분석되지 않은 번호. KEV의 제품명은 같지만 버전 근거가 없다.
            (
                NvdVerdict { verdict: RangeVerdict::Unknown, range: String::new(), fixed: Vec::new() },
                NeedsCheckReason::NoVersionData,
            )
        } else {
            let Some(v) = evaluate_nvd(record, product, installed) else {
                continue;
            };
            let readable = installed
                .is_some_and(|i| range::compare(i, i, VersionScheme::General).is_some());
            (
                v,
                if readable { NeedsCheckReason::NoVersionData } else { NeedsCheckReason::InstalledVersionUnreadable },
            )
        };
        let Some(applicability) = applicability(verdict.verdict) else {
            out.cleared_cves.insert((*cve).to_string());
            continue;
        };
        let affected = applicability == Applicability::Affected;
        out.findings.push(SecurityFinding {
            id: (*cve).to_string(),
            cve_ids: vec![(*cve).to_string()],
            ghsa_ids: Vec::new(),
            source: SecuritySource::Nvd,
            severity: record.severity,
            applicability,
            needs_check_reason: (!affected).then_some(reason),
            known_exploited: true,
            title: external_text(&record.description),
            vulnerable_range: external_text(&verdict.range),
            fixed_versions: verdict.fixed,
            fix_state: if affected {
                fix_state_from(
                    latest.and_then(|v| evaluate_nvd(record, product, Some(v))).map(|v| v.verdict),
                )
            } else {
                FixState::Unknown
            },
            url: Some(nvd_url(cve)),
            checked_at: entry.and_then(|e| e.fetched_at.clone()),
        });
    }
    let found = out.findings.len() > before;
    out.lookups.push(summarize_nvd(&entries, found, now));
}

/// 여러 CVE 조회를 한 줄로 요약한다. 시각은 가장 오래된 자료 기준이다.
fn summarize_nvd(entries: &[Option<&Cached<NvdRecord>>], found: bool, now: DateTime<Utc>) -> SecurityLookup {
    let with_data: Vec<&Cached<NvdRecord>> =
        entries.iter().flatten().copied().filter(|e| e.data.is_some()).collect();
    let remaining = entries.len() - with_data.len();
    let error = entries.iter().flatten().find_map(|e| e.error);
    SecurityLookup {
        source: SecuritySource::Nvd,
        status: if found {
            LookupStatus::Found
        } else if remaining == 0 {
            LookupStatus::NoData
        } else if error.is_some() && with_data.is_empty() {
            LookupStatus::Failed
        } else {
            LookupStatus::Pending
        },
        checked_at: with_data.iter().filter_map(|e| e.fetched_at.clone()).min(),
        stale: with_data.iter().any(|e| !e.is_fresh(now, SECURITY_TTL_SECS)),
        error,
        remaining,
    }
}

/// 같은 번호를 여러 자료가 다루면 해당 여부를 확인한 자료를 남긴다.
fn merge_findings(findings: Vec<SecurityFinding>, cleared: &BTreeSet<String>) -> Vec<SecurityFinding> {
    let affected_cves: BTreeSet<String> = findings
        .iter()
        .filter(|f| f.applicability == Applicability::Affected)
        .flat_map(|f| f.cve_ids.clone())
        .collect();
    let mut seen: BTreeSet<(String, bool)> = BTreeSet::new();
    findings
        .into_iter()
        .filter(|f| {
            f.applicability == Applicability::Affected
                || !f.cve_ids.iter().any(|c| affected_cves.contains(c) || cleared.contains(c))
        })
        .filter(|f| seen.insert((f.id.clone(), f.applicability == Applicability::Affected)))
        .collect()
}

/// 받을 새 릴리스의 노트에 제작자가 보안 수정을 적었는지 확인한다.
fn maker_statement(app: &AppEntry) -> Option<MakerStatement> {
    let release = app.release.as_ref()?;
    if !matches!(app.status, AppStatus::Outdated | AppStatus::Recent)
        || app.latest_version_raw.as_deref() != Some(release.version_raw())
    {
        return None;
    }
    let body = &release.release_notes.as_ref()?.content;
    let mentioned_ids: Vec<String> = extract_cve_ids(body)
        .into_iter()
        .chain(extract_ghsa_ids(body))
        .collect();
    let phrase = SECURITY_PHRASE_RE
        .find_iter(body)
        .any(|m| !NEGATION_RE.is_match(&body[..m.start()]));
    (phrase || !mentioned_ids.is_empty()).then(|| MakerStatement {
        version: release.version_raw().to_string(),
        mentioned_ids,
    })
}

/// "업데이트 있음" 안에서 먼저 보여 줄 순서.
pub fn sort_rank(fixed_by_update: Option<SecurityLevel>) -> u8 {
    match fixed_by_update {
        Some(SecurityLevel::KnownExploited) => 0,
        Some(SecurityLevel::Vulnerable) => 1,
        _ => 2,
    }
}

#[cfg(test)]
mod tests;
