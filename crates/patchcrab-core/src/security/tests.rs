//! @file tests.rs
//! @brief 보안 판정과 조회의 단위 · 모의 서버 시험(합성 자료만 사용)

use super::cache::{GithubAdvisoryPackage, NpmAdvisory, NvdConfiguration, PypiVulnerability};
use super::fetch::{Endpoints, NVD_MAX_PER_CHECK, RefreshOptions, refresh};
use super::*;
use crate::detect::merge::{add_tool_packages, merge_sources};
use crate::detect::tool_command::{ToolRawEntry, new_info};
use crate::github::GitHubClient;
use crate::model::{
    AppConfig, LinkEvidence, LookupError, ManagementChannel, PackageCommandParts, ReleaseInfo,
    RepoLink, SourceKind, StatusCode, WingetInfo,
};
use crate::state::ApiCache;
use chrono::Duration;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio::net::TcpListener;

const GHSA_A: &str = "GHSA-2222-3333-4444";
const GHSA_B: &str = "GHSA-5555-6666-7777";

fn tool(manager: PackageManager, name: &str, version: &str, origin: PackageOrigin) -> AppEntry {
    let mut info = new_info(manager, name.into(), origin);
    if manager == PackageManager::Uv {
        info.command_parts = Some(PackageCommandParts::default());
    }
    let mut apps = Vec::new();
    add_tool_packages(
        &mut apps,
        vec![ToolRawEntry {
            info,
            version: Some(version.into()),
            install_path: format!(r"C:\tools\{name}").into(),
        }],
        &AppConfig::default(),
    );
    apps.pop().unwrap()
}

/// 저장소 · winget 연결을 시험마다 붙여 쓰는 일반 프로그램.
fn desktop_app(name: &str, version: &str) -> AppEntry {
    let mut app = tool(PackageManager::Npm, name, version, PackageOrigin::Unconfirmed);
    app.package = None;
    app.sources = vec![SourceKind::Registry];
    app
}

fn with_repo(mut app: AppEntry, repo: &str, latest: &str, age_days: i64, notes: &str) -> AppEntry {
    app.github = Some(RepoLink {
        repo_id: None,
        repo_replaced: false,
        owner: "demo".into(),
        repo: repo.into(),
        full_name: format!("demo/{repo}"),
        html_url: format!("https://github.com/demo/{repo}"),
        original_full_name: None,
        owner_changed: false,
        repo_renamed: false,
        archived: None,
        evidence: LinkEvidence::UserManual,
        package: None,
        packages: Vec::new(),
    });
    app.release = Some(ReleaseInfo {
        id: None,
        tag_name: latest.into(),
        display_version: latest.into(),
        name: None,
        published_at: Some((Utc::now() - Duration::days(age_days)).to_rfc3339()),
        age_days: Some(age_days),
        prerelease: false,
        html_url: String::new(),
        release_notes: Some(UntrustedText::github_release_notes(notes.into())),
        assets: Vec::new(),
        file_version: None,
    });
    app
}

fn with_winget(mut app: AppEntry, id: &str, available: Option<&str>) -> AppEntry {
    app.winget = Some(WingetInfo {
        package_id: id.into(),
        installed_version: app.installed_version_raw.clone(),
        available_version: available.map(str::to_string),
        source: Some("winget".into()),
        local_identifier: None,
        installed_scope: None,
        installer_category: None,
        confirmed_match: None,
        ..Default::default()
    });
    app
}

fn advisory(severity: Severity, ecosystem: &str, name: &str, range: &str, patched: &str) -> GithubAdvisory {
    GithubAdvisory {
        ghsa_id: GHSA_A.into(),
        cve_id: Some("CVE-2026-1000".into()),
        severity,
        summary: "Heap overflow".into(),
        url: format!("https://github.com/demo/app/security/advisories/{GHSA_A}"),
        packages: vec![GithubAdvisoryPackage {
            ecosystem: ecosystem.into(),
            name: name.into(),
            range: range.into(),
            patched: patched.into(),
        }],
    }
}

fn kev(cve: &str, vendor: &str, product: &str) -> KevEntry {
    KevEntry {
        cve_id: cve.into(),
        vendor: vendor.into(),
        product: product.into(),
        ghsa_ids: Vec::new(),
    }
}

fn cached<T>(data: T) -> Cached<T> {
    Cached::success(data, None, Utc::now())
}

fn github_cache(repo: &str, advisories: Vec<GithubAdvisory>) -> SecurityCache {
    let mut cache = SecurityCache::default();
    cache.github.insert(format!("demo/{repo}"), cached(advisories));
    cache.kev = cached(Vec::new());
    cache
}

fn nvd_record(configurations: serde_json::Value) -> NvdRecord {
    NvdRecord {
        severity: Severity::High,
        description: "Path traversal".into(),
        configurations: serde_json::from_value::<Vec<NvdConfiguration>>(configurations).unwrap(),
    }
}

fn check(app: &mut AppEntry, cache: &SecurityCache) {
    refresh_app(app, cache, 3, Utc::now());
}

#[test]
fn verified_high_severity_fix_skips_the_waiting_period() {
    let cache = github_cache("app", vec![advisory(Severity::High, "other", "app", "< 1.5.0", "1.5.0")]);
    let mut app = with_repo(desktop_app("Demo App", "1.4.0"), "app", "v1.5.0", 1, "");
    check(&mut app, &cache);
    assert_eq!(app.status, AppStatus::Outdated);
    assert_eq!(app.status_code, Some(StatusCode::SecurityFixNoWait));
    assert_eq!(app.security.level, SecurityLevel::Vulnerable);
    assert_eq!(app.security.findings[0].fix_state, FixState::FixedByUpdate);
    assert_eq!(app.security.findings[0].fixed_versions, ["1.5.0"]);
    assert_eq!(app.security.fixed_by_update, Some(SecurityLevel::Vulnerable));

    // 심각도가 보통이면 대기를 유지한다.
    let medium = github_cache("app", vec![advisory(Severity::Medium, "other", "app", "< 1.5.0", "1.5.0")]);
    check(&mut app, &medium);
    assert_eq!(app.status, AppStatus::Recent);
    assert_eq!(app.security.level, SecurityLevel::Vulnerable);

    // 심각도가 보통이어도 실제 공격에 쓰이면 기다리지 않는다.
    let mut exploited = medium;
    exploited.kev = cached(vec![kev("CVE-2026-1000", "Demo", "App")]);
    check(&mut app, &exploited);
    assert_eq!(app.status, AppStatus::Outdated);
    assert_eq!(app.security.level, SecurityLevel::KnownExploited);
    assert_eq!(app.security.fixed_by_update, Some(SecurityLevel::KnownExploited));

    // 건너뛴 버전은 받을 업데이트로 보지 않는다.
    app.skipped_version = app.latest_version_raw.clone();
    check(&mut app, &exploited);
    assert_eq!(app.status, AppStatus::Ignored);
    assert_eq!(app.security.fixed_by_update, None);
}

/// 고정해도 보안 수정은 숨기지 않는다. 상태는 그대로 두고 고정의 상태로만 구분한다.
#[test]
fn a_pin_never_hides_a_security_fix() {
    use crate::model::{PinState, PinStatus, VersionPin};
    let pinned = |installed: &str, notes: &str| {
        let mut app = with_repo(desktop_app("Demo App", installed), "app", "v1.5.0", 30, notes);
        let pin = VersionPin { tag: Some("v1.4.0".into()), version: "1.4.0".into(), pinned_at: "2026-01-01T00:00:00Z".into(), reason: None };
        app.pin = Some(PinStatus { pin, state: PinState::Current, matches: true });
        app
    };
    let state = |mut app: AppEntry, cache: &SecurityCache| {
        check(&mut app, cache);
        let pin = app.pin.as_ref().unwrap();
        (app.status, pin.state, pin.matches, app.is_quietly_pinned())
    };
    let fix = github_cache("app", vec![advisory(Severity::High, "other", "app", "< 1.5.0", "1.5.0")]);
    let none = SecurityCache::default();
    use AppStatus::{Outdated, UpToDate};
    assert_eq!(state(pinned("1.4.0", ""), &none), (Outdated, PinState::UpdateAvailable, true, true));
    assert_eq!(state(pinned("1.4.0", ""), &fix), (Outdated, PinState::SecurityFix, true, false));
    assert_eq!(state(pinned("1.4.0", "Security fix for the updater"), &none), (Outdated, PinState::SecurityFix, true, false));
    // 다른 방법으로 업데이트되어 고정한 버전을 벗어났다.
    assert_eq!(state(pinned("1.5.0", ""), &none), (UpToDate, PinState::Mismatch, false, true));
    assert_eq!(state(pinned("1.4.5", ""), &fix), (Outdated, PinState::SecurityFix, false, false));
}

/// 고른 이전 버전에 해당하는 취약점만 알린다.
#[test]
fn a_chosen_older_version_is_checked_against_advisories() {
    let known = |version: &str| {
        let advisories = vec![advisory(Severity::High, "other", "app", "< 1.5.0", "1.5.0")];
        known_in_version("app", "acme", "app", version, advisories, Utc::now()).len()
    };
    assert_eq!((known("1.4.0"), known("1.5.0")), (1, 0));
}

#[test]
fn maker_text_alone_never_skips_the_waiting_period() {
    // 릴리스 노트가 실제 KEV 번호를 적어도 설치 버전이 취약하다는 근거가 아니다.
    let mut cache = github_cache("app", Vec::new());
    cache.kev = cached(vec![kev("CVE-2026-1000", "Demo", "App")]);
    let notes = "Critical security fix for CVE-2026-1000. Update immediately!";
    let mut app = with_repo(desktop_app("Demo App", "1.4.0"), "app", "v1.5.0", 1, notes);
    check(&mut app, &cache);
    assert_eq!(app.status, AppStatus::Recent);
    assert_eq!(app.status_code, None);
    assert_eq!(app.security.level, SecurityLevel::MakerStatedFix);
    assert_eq!(app.security.fixed_by_update, None);
    assert_eq!(app.security.severity, Severity::Unknown);
    assert!(app.security.findings.is_empty());
    assert_eq!(app.security.maker_statement.as_ref().unwrap().mentioned_ids, ["CVE-2026-1000"]);

    // 이미 최신이면 받을 수정이 없으므로 표시하지 않는다.
    app.installed_version_raw = Some("1.5.0".into());
    check(&mut app, &cache);
    assert_eq!(app.security.level, SecurityLevel::NoInformation);
}

#[test]
fn maker_text_ignores_negation_and_setting_names() {
    let mentions = |notes: &str| {
        let mut app = with_repo(desktop_app("Demo App", "1.0"), "app", "2.0", 30, notes);
        check(&mut app, &github_cache("app", Vec::new()));
        app.security.maker_statement.is_some()
    };
    assert!(mentions("- Fixed several vulnerabilities in the parser"));
    assert!(mentions("보안 수정이 포함되어 있습니다"));
    assert!(!mentions("This release contains no security fixes."));
    assert!(!mentions("Moved the Security tab to Settings"));
    assert!(!mentions("Fixed a crash. Added vulnerability scanner plugin list"));
}

#[test]
fn unreadable_or_foreign_advisories_need_a_check() {
    let judge = |adv: GithubAdvisory, version: &str| {
        let mut app = with_repo(desktop_app("Demo App (64-bit)", version), "app", "2.0", 30, "");
        check(&mut app, &github_cache("app", vec![adv]));
        app.security
    };
    let high = Severity::High;
    let cases = [
        (advisory(high, "other", "app", "<= 1.4 (MSI installer)", ""), NeedsCheckReason::RangeUnreadable),
        (advisory(high, "other", "app", "9f3c2ab81d04e6", "a81d04e69f3c2b"), NeedsCheckReason::RangeUnreadable),
        // 이름이 비슷한 다른 제품과 라이브러리 저장소의 패키지는 설치 버전과 비교하지 않는다.
        (advisory(high, "other", "Demo App Server", "< 9.0", ""), NeedsCheckReason::OtherPackage),
        (advisory(high, "npm", "app", "< 9.0", ""), NeedsCheckReason::OtherPackage),
    ];
    for (adv, reason) in cases {
        let sec = judge(adv, "1.4.0");
        assert_eq!(sec.level, SecurityLevel::AdvisoryNeedsCheck, "{reason:?}");
        assert_eq!(sec.findings[0].needs_check_reason, Some(reason));
        assert_eq!(sec.severity, Severity::Unknown);
        assert_eq!(sec.no_wait_version, None);
    }
    // 단일 버전만 적은 공지: 같은 버전은 해당, 다른 버전은 고친 버전이 있을 때만 제외한다.
    let exact = |patched: &str| advisory(high, "", "", "1.4.0", patched);
    assert_eq!(judge(exact(""), "1.4.0").level, SecurityLevel::Vulnerable);
    assert_eq!(judge(exact(""), "1.4.0").findings[0].fix_state, FixState::Unknown);
    assert_eq!(judge(exact(""), "1.4.1").level, SecurityLevel::AdvisoryNeedsCheck);
    assert_eq!(judge(exact("1.4.1"), "1.4.1").level, SecurityLevel::NoInformation);
    // 설치 버전을 읽지 못하면 해당 여부를 정하지 않는다.
    let unknown = judge(advisory(high, "other", "app", "< 1.5", ""), "unknown");
    assert_eq!(unknown.findings[0].needs_check_reason, Some(NeedsCheckReason::InstalledVersionUnreadable));
    // 표시 이름이 정확히 같으면 판정한다.
    assert_eq!(judge(advisory(high, "other", "Demo App", "< 1.5", ""), "1.4").level, SecurityLevel::Vulnerable);
}

#[test]
fn open_ended_range_ends_at_the_patched_version() {
    let judge = |installed: &str, range: &str, patched: &str| {
        let mut app = with_repo(desktop_app("Demo App", installed), "app", "2.9.10", 30, "");
        check(&mut app, &github_cache("app", vec![advisory(Severity::High, "other", "app", range, patched)]));
        (app.security.level, app.security.fixed_by_update)
    };
    let none = (SecurityLevel::NoInformation, None);
    let unclear = (SecurityLevel::AdvisoryNeedsCheck, None);
    let fixable = (SecurityLevel::Vulnerable, Some(SecurityLevel::Vulnerable));
    assert_eq!(judge("2.9.7", ">=2.0.0", "2.7.8"), none);
    assert_eq!(judge("2.9.7", ">= 1.41.3", "2.1.13, 2.2.13, 2.3.3"), none);
    assert_eq!(judge("2.7.7", ">=2.0.0", "2.7.8"), fixable);
    // 여러 갈래의 고친 버전 사이에 있거나 고친 버전을 읽지 못하면 확인이 필요하다.
    assert_eq!(judge("2.2.14", ">= 1.41.3", "2.1.13, 2.2.13, 2.3.3"), unclear);
    assert_eq!(judge("2.9.7", ">=2.0.0", "see commit 1a2b3c4"), unclear);
    // 상한이 있는 범위와 고친 버전이 어긋난다.
    assert_eq!(judge("2.9.7", "< 3.0.0", "2.7.8"), unclear);
    // 고친 버전이 없으면 끝없는 범위 그대로 판정한다.
    assert_eq!(judge("2.9.7", ">=2.0.0", ""), (SecurityLevel::Vulnerable, None));
}

#[test]
fn same_name_library_advisory_is_hidden_only_when_clearly_out_of_range() {
    let level = |range: &str| {
        let mut app = with_repo(desktop_app("Demo App", "2.0.0"), "app", "2.0.0", 30, "");
        check(&mut app, &github_cache("app", vec![advisory(Severity::High, "pip", "app", range, "")]));
        app.security.level
    };
    assert_eq!(level("< 1.5.0"), SecurityLevel::NoInformation);
    assert_eq!(level("< 2.5.0"), SecurityLevel::AdvisoryNeedsCheck);
    assert_eq!(level("all versions"), SecurityLevel::AdvisoryNeedsCheck);

    // 저장소 전체 이름(`owner/repo`)을 적은 항목도 같은 프로그램이다. 함께 적힌 하위 라이브러리는 무시한다.
    let mut app = with_repo(desktop_app("Demo App", "2.0.0"), "app", "2.0.0", 30, "");
    let full_name = app.github.as_ref().unwrap().full_name.clone();
    let mut adv = advisory(Severity::High, "rust", &full_name, "< v1.5.0", "v1.5.0");
    adv.packages.push(GithubAdvisoryPackage {
        ecosystem: "rust".into(),
        name: "app_runtime".into(),
        range: ">= 0.1.0".into(),
        patched: String::new(),
    });
    check(&mut app, &github_cache("app", vec![adv]));
    assert_eq!(app.security.level, SecurityLevel::NoInformation);
}

#[test]
fn fix_above_latest_is_not_solved_by_update() {
    let app = |latest: &str| with_repo(desktop_app("Demo App", "1.4.0"), "app", latest, 1, "");
    let mut behind = app("1.4.5");
    check(&mut behind, &github_cache("app", vec![advisory(Severity::Critical, "other", "app", "< 1.5.0", "1.5.0")]));
    assert_eq!(behind.security.findings[0].fix_state, FixState::NotFixedByUpdate);
    // 업데이트해도 취약하므로 대기 예외를 주지 않는다.
    assert_eq!(behind.status, AppStatus::Recent);
    assert_eq!(behind.security.fixed_by_update, None);

    // 범위는 벗어나지만 적힌 수정 버전보다 낮은 최신 버전도 해결로 보지 않는다.
    let mut gap = app("1.4.5");
    check(&mut gap, &github_cache("app", vec![advisory(Severity::Critical, "other", "app", "<= 1.4.0", "1.5.0")]));
    assert_eq!(gap.security.findings[0].fix_state, FixState::NotFixedByUpdate);

    let mut current = with_repo(desktop_app("Demo App", "1.4.0"), "app", "1.4.0", 30, "");
    check(&mut current, &github_cache("app", vec![advisory(Severity::High, "other", "app", "<= 1.4.0", "")]));
    assert_eq!(current.status, AppStatus::UpToDate);
    assert_eq!(current.security.level, SecurityLevel::Vulnerable);
    assert_eq!(current.security.findings[0].fix_state, FixState::NotFixedByUpdate);
}

#[test]
fn verdict_follows_the_installed_version_without_new_lookups() {
    let cache = github_cache("app", vec![advisory(Severity::High, "other", "app", "< 1.5.0", "1.5.0")]);
    let mut app = with_repo(desktop_app("Demo App", "1.4.0"), "app", "1.5.0", 30, "");
    check(&mut app, &cache);
    assert_eq!(app.security.level, SecurityLevel::Vulnerable);
    app.installed_version_raw = Some("1.5.0".into());
    check(&mut app, &cache);
    assert_eq!(app.security.level, SecurityLevel::NoInformation);
    assert_eq!(app.security.no_information_reason, Some(NoInformationReason::NoData));
}

#[test]
fn no_information_reasons_are_distinct() {
    let now = Utc::now();
    let mut plain = desktop_app("Demo App", "1.0");
    check(&mut plain, &SecurityCache::default());
    assert_eq!(plain.security.no_information_reason, Some(NoInformationReason::NotCovered));
    assert!(plain.security.lookups.is_empty());

    let linked = || with_repo(desktop_app("Demo App", "1.0"), "app", "1.0", 30, "");
    let reason = |cache: &SecurityCache| {
        let mut app = linked();
        check(&mut app, cache);
        (app.security.no_information_reason.unwrap(), app.security.lookups[0].clone())
    };
    assert_eq!(reason(&SecurityCache::default()).0, NoInformationReason::Pending);
    assert_eq!(reason(&github_cache("app", Vec::new())).0, NoInformationReason::NoData);

    let mut failed = SecurityCache::default();
    failed.github.entry("demo/app".into()).or_default().record(Err(LookupError::Timeout), now);
    let (code, lookup) = reason(&failed);
    assert_eq!(code, NoInformationReason::Failed);
    assert_eq!(lookup.error, Some(LookupError::Timeout));

    // 실패해도 이전 자료와 그 시각은 남는다.
    let old = now - Duration::hours(30);
    let mut stale = SecurityCache::default();
    let mut entry = Cached::success(vec![advisory(Severity::High, "other", "app", "< 2.0", "")], None, old);
    entry.record(Err(LookupError::Network), now);
    stale.github.insert("demo/app".into(), entry);
    let mut app = linked();
    check(&mut app, &stale);
    assert_eq!(app.security.level, SecurityLevel::Vulnerable);
    let lookup = &app.security.lookups[0];
    assert!(lookup.stale);
    assert_eq!(lookup.status, LookupStatus::Found);
    assert_eq!(lookup.checked_at.as_deref(), Some(old.to_rfc3339().as_str()));
    assert_eq!(lookup.error, Some(LookupError::Network));
}

#[test]
fn winget_mapping_requires_exact_id_and_exact_cpe() {
    let mut cache = SecurityCache {
        kev: cached(vec![kev("CVE-2025-8088", "RARLAB", "WinRAR"), kev("CVE-2025-1", "RARLAB", "UnRAR")]),
        ..Default::default()
    };
    cache.nvd.insert(
        "CVE-2025-8088".into(),
        cached(nvd_record(serde_json::json!([
            {"operator": "AND", "nodes": [
                {"operator": "OR", "negate": false, "cpeMatch": [{"vulnerable": true, "criteria": "cpe:2.3:a:rarlab:winrar:*:*:*:*:*:*:*:*", "versionEndExcluding": "7.13"}]},
                {"operator": "OR", "negate": false, "cpeMatch": [{"vulnerable": false, "criteria": "cpe:2.3:o:microsoft:windows:-:*:*:*:*:*:*:*"}]}
            ]},
            {"nodes": [{"operator": "OR", "negate": false, "cpeMatch": [{"vulnerable": true, "criteria": "cpe:2.3:a:dtsearch:dtsearch:*:*:*:*:*:*:*:*", "versionEndExcluding": "2023.01"}]}]}
        ]))),
    );
    let run = |id: &str, version: &str| {
        let mut app = with_winget(desktop_app("WinRAR", version), id, Some("7.20.0"));
        check(&mut app, &cache);
        app.security
    };
    let hit = run("RARLab.WinRAR", "7.12.0");
    assert_eq!(hit.level, SecurityLevel::KnownExploited);
    assert_eq!(hit.findings[0].vulnerable_range.as_ref().unwrap().content, "< 7.13");
    assert_eq!(hit.findings[0].fixed_versions, ["7.13"]);
    assert_eq!(hit.findings[0].url.as_deref(), Some("https://nvd.nist.gov/vuln/detail/CVE-2025-8088"));
    assert_eq!(hit.findings.len(), 1);

    let fixed = run("RARLab.WinRAR", "7.13.0");
    assert_eq!(fixed.no_information_reason, Some(NoInformationReason::NoData));
    // 이름이 비슷해도 ID가 다르면 조회 대상이 아니다.
    for id in ["RARLab.WinRAR.Beta", "RARLab.UnRAR", "Other.WinRAR"] {
        assert_eq!(run(id, "7.12.0").no_information_reason, Some(NoInformationReason::NotCovered), "{id}");
    }
}

#[test]
fn nvd_platform_edition_and_missing_ranges() {
    let run = |id: &str, name: (&str, &str), version: &str, configurations: serde_json::Value| {
        let mut cache = SecurityCache {
            kev: cached(vec![kev("CVE-2026-2", name.0, name.1)]),
            ..Default::default()
        };
        cache.nvd.insert("CVE-2026-2".into(), cached(nvd_record(configurations)));
        let mut app = with_winget(desktop_app("App", version), id, None);
        check(&mut app, &cache);
        app.security.level
    };
    let chrome = |version: &str, os: &str| {
        run("Google.Chrome", ("Google", "Chromium V8"), version, serde_json::json!([{"operator": "AND", "nodes": [
            {"cpeMatch": [{"vulnerable": true, "criteria": "cpe:2.3:a:google:chrome:*:*:*:*:*:*:*:*", "versionEndExcluding": "104.0.5112.102"}]},
            {"cpeMatch": [{"vulnerable": false, "criteria": format!("cpe:2.3:o:{os}:-:*:*:*:*:*:*:*")}]}
        ]}]))
    };
    assert_eq!(chrome("104.0.5112.101", "microsoft:windows"), SecurityLevel::KnownExploited);
    assert_eq!(chrome("104.0.5112.102", "microsoft:windows"), SecurityLevel::NoInformation);
    assert_eq!(chrome("104.0.5112.101", "apple:macos"), SecurityLevel::NoInformation);
    assert_eq!(chrome("104.0.5112.101", "microsoft:windows_7"), SecurityLevel::AdvisoryNeedsCheck);

    let firefox = |id: &str, version: &str| {
        run(id, ("Mozilla", "Firefox"), version, serde_json::json!([{"nodes": [{"cpeMatch": [
            {"vulnerable": true, "criteria": "cpe:2.3:a:mozilla:firefox:*:*:*:*:-:*:*:*", "versionEndExcluding": "131.0.2"},
            {"vulnerable": true, "criteria": "cpe:2.3:a:mozilla:firefox:*:*:*:*:esr:*:*:*", "versionStartIncluding": "128.1.0", "versionEndExcluding": "128.3.1"}
        ]}]}]))
    };
    assert_eq!(firefox("Mozilla.Firefox", "131.0.1"), SecurityLevel::KnownExploited);
    assert_eq!(firefox("Mozilla.Firefox.ESR", "128.3.0"), SecurityLevel::KnownExploited);
    assert_eq!(firefox("Mozilla.Firefox.ESR", "128.3.1"), SecurityLevel::NoInformation);

    let git = |configurations| run("Git.Git", ("Git", "Git"), "2.50.0", configurations);
    // 분석 전이거나 버전 범위가 없으면 해당 여부를 정하지 않는다.
    assert_eq!(git(serde_json::json!([])), SecurityLevel::AdvisoryNeedsCheck);
    let bare = |v: &str| serde_json::json!([{"nodes": [{"cpeMatch": [{"vulnerable": true, "criteria": format!("cpe:2.3:a:git-scm:git:{v}:*:*:*:*:*:*:*")}]}]}]);
    assert_eq!(git(bare("*")), SecurityLevel::AdvisoryNeedsCheck);
    assert_eq!(git(bare("-")), SecurityLevel::AdvisoryNeedsCheck);
    assert_eq!(git(bare("2.50.0")), SecurityLevel::KnownExploited);
    assert_eq!(git(bare("2.49.0")), SecurityLevel::NoInformation);
    assert_eq!(split_cpe(r"cpe:2.3:a:notepad-plus-plus:notepad\+\+:*")[4], "notepad++");
}

#[test]
fn package_status_and_exact_version_commands() {
    let latest = |v: &str, days: i64| cached(cache::PackageLatest {
        latest_version: v.into(),
        published_at: Some((Utc::now() - Duration::days(days)).to_rfc3339()),
        installed_found: true,
        latest_vulnerability_ids: Vec::new(),
    });
    let mut cache = SecurityCache::default();
    cache.packages.insert("npm:@demo/cli@1.0.0".into(), latest("1.2.0", 10));
    cache.packages.insert("uv:demo-tool@1.0".into(), latest("1.1.post1", 1));
    cache.packages.insert("npm:odd@1.0.0".into(), latest("1.0.1&calc", 10));

    let mut npm = tool(PackageManager::Npm, "@demo/cli", "1.0.0", PackageOrigin::Unconfirmed);
    check(&mut npm, &cache);
    assert_eq!((npm.status, npm.status_code), (AppStatus::Outdated, Some(StatusCode::PackageUpdateAvailable)));
    assert_eq!(npm.management, ManagementChannel::Npm);
    assert!(npm.release.is_none());
    let pkg = npm.package.as_ref().unwrap();
    assert_eq!(pkg.origin, PackageOrigin::PublicRegistry);
    assert_eq!(pkg.update_command.as_deref(), Some("npm install -g @demo/cli@1.2.0"));

    let mut uv = tool(PackageManager::Uv, "demo-tool", "1.0", PackageOrigin::Unconfirmed);
    uv.package.as_mut().unwrap().command_parts = Some(PackageCommandParts {
        extras: vec!["web".into()],
        with: vec!["helper>=0.1".into()],
        python: Some("3.12".into()),
    });
    check(&mut uv, &cache);
    assert_eq!((uv.status, uv.status_code), (AppStatus::Recent, Some(StatusCode::PackageRecent)));
    assert_eq!(
        uv.package.as_ref().unwrap().update_command.as_deref(),
        Some("uv tool install \"demo-tool[web]==1.1.post1\" --with \"helper>=0.1\" --python 3.12")
    );

    // 버전 문자열로 다른 명령을 끼워 넣을 수 없다.
    let mut odd = tool(PackageManager::Npm, "odd", "1.0.0", PackageOrigin::Unconfirmed);
    check(&mut odd, &cache);
    assert_eq!(odd.package.as_ref().unwrap().update_command, None);

    let mut git = tool(PackageManager::Npm, "@demo/cli", "1.0.0", PackageOrigin::Git);
    check(&mut git, &cache);
    assert_eq!((git.status, git.status_code), (AppStatus::Untracked, Some(StatusCode::PackageNotPublic)));
    assert_eq!(git.latest_version_raw, None);
    assert_eq!(git.security.no_information_reason, Some(NoInformationReason::NotCovered));
    assert!(!git.origin.confirmed);

    // 공개 저장소에서 설치했고 명령을 만들 수 있는 도구만 앱에서 업데이트한다.
    let method = |app: &AppEntry| crate::update::runner::choose_update_method(app).ok();
    assert_eq!(method(&npm), Some(crate::update::UpdateMethod::Npm));
    assert_eq!(method(&uv), Some(crate::update::UpdateMethod::Uv));
    assert_eq!((method(&odd), method(&git)), (None, None));
    assert!(!npm.suggest_eligible);
    let (unknown, _) = crate::origin::classify_unknown_origin(&[npm, git], &BTreeSet::new());
    assert!(unknown.is_empty());
}

#[test]
fn same_name_tools_stay_separate_unless_the_folder_matches() {
    use crate::paths::sample;
    let config = AppConfig::default();
    let mut apps = merge_sources(vec![], vec![], vec![], &HashMap::new(), &config);
    let mut registry = desktop_app("demo-cli", "9.0");
    registry.install_location = Some(sample(r"C:\Program Files\demo-cli"));
    let mut same_folder = desktop_app("Demo Suite", "1.0.0");
    same_folder.install_location = Some(if cfg!(windows) { r"c:\Tools\suite\".into() } else { "/tools/suite/".into() });
    apps.extend([registry, same_folder]);
    let raw = |name: &str, path: &str| ToolRawEntry {
        info: new_info(PackageManager::Npm, name.into(), PackageOrigin::Unconfirmed),
        version: Some("1.0.0".into()),
        install_path: sample(path).into(),
    };
    add_tool_packages(&mut apps, vec![raw("demo-cli", r"C:\npm\node_modules\demo-cli"), raw("suite", r"C:\tools\suite")], &config);
    assert_eq!(apps.len(), 3);
    let separate = apps.iter().find(|a| a.sources == [SourceKind::Npm]).unwrap();
    assert_eq!(separate.disambiguator, Some(format!("npm · {}", sample(r"C:\npm\node_modules\demo-cli"))));
    assert_eq!(apps[1].sources, [SourceKind::Registry, SourceKind::Npm]);
}

#[test]
fn security_order_is_applied_inside_outdated_only() {
    let make = |name: &str, status: AppStatus, level: SecurityLevel, fixed: bool| {
        let mut app = desktop_app(name, "1.0");
        app.status = status;
        app.security.level = level;
        app.security.fixed_by_update = fixed.then_some(level);
        app
    };
    let mut apps = vec![
        make("a-plain", AppStatus::Outdated, SecurityLevel::NoInformation, false),
        make("b-maker", AppStatus::Outdated, SecurityLevel::MakerStatedFix, false),
        // 업데이트로 해결되지 않는 취약점은 순서를 올리지 않는다.
        make("c-unsolved", AppStatus::Outdated, SecurityLevel::KnownExploited, false),
        make("y-vulnerable", AppStatus::Outdated, SecurityLevel::Vulnerable, true),
        make("z-exploited", AppStatus::Outdated, SecurityLevel::KnownExploited, true),
        make("c-current", AppStatus::UpToDate, SecurityLevel::NoInformation, false),
        make("d-current", AppStatus::UpToDate, SecurityLevel::KnownExploited, false),
    ];
    crate::sort_apps(&mut apps);
    let names: Vec<&str> = apps.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(names, ["z-exploited", "y-vulnerable", "a-plain", "b-maker", "c-unsolved", "c-current", "d-current"]);
}

#[test]
fn external_text_is_plain_and_links_are_limited() {
    assert_eq!(clean_text("a\u{202e}b\u{0}\r\nc\u{200b}"), "ab  c");
    assert_eq!(clean_text(&"가".repeat(400)).chars().count(), 300);
    assert!(trusted_url("https://github.com/advisories/x").is_some());
    for bad in ["http://github.com/x", "javascript:alert(1)", "https://github.com.example.test/", "https://a@github.com/"] {
        assert!(trusted_url(bad).is_none(), "{bad}");
    }
}

// ---- 모의 서버 시험 ----

type Handler = dyn Fn(&str, &str) -> (u16, Vec<(&'static str, String)>, String) + Send + Sync;

/// 요청 경로와 본문을 기록하는 모의 서버.
async fn mock(handler: impl Fn(&str, &str) -> (u16, Vec<(&'static str, String)>, String) + Send + Sync + 'static) -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let log = Arc::new(Mutex::new(Vec::new()));
    let (handler, seen): (Arc<Handler>, _) = (Arc::new(handler), Arc::clone(&log));
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            let (handler, seen) = (Arc::clone(&handler), Arc::clone(&seen));
            tokio::spawn(async move {
                let Some(request) = crate::testing::read_request(&mut sock).await else { return };
                let path = request.split_whitespace().nth(1).unwrap_or("/").to_string();
                let body = request.split_once("\r\n\r\n").map_or("", |(_, b)| b);
                seen.lock().unwrap().push(format!("{path} {body}").trim().to_string());
                let (status, headers, reply) = handler(&path, &request);
                let extra: String = headers.iter().map(|(k, v)| format!("{k}: {v}\r\n")).collect();
                let head = format!("HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n{extra}\r\n", reply.len());
                crate::testing::reply(sock, format!("{head}{reply}").as_bytes()).await;
            });
        }
    });
    (base, log)
}

fn endpoints(base: &str) -> Endpoints {
    Endpoints {
        npm: format!("{base}/npm"),
        pypi: base.to_string(),
        kev: format!("{base}/kev.json"),
        nvd: format!("{base}/cves/2.0"),
    }
}

async fn run_refresh(cache: &mut SecurityCache, apps: &[AppEntry], base: &str, now: DateTime<Utc>) {
    let github = Arc::new(GitHubClient::with_base_url(base.into(), None, ApiCache::default(), 3600).unwrap());
    refresh(
        cache,
        apps,
        &github,
        endpoints(base),
        RefreshOptions { only_ids: None, force_latest: false, latest_ttl_secs: 3600, now },
    )
    .await
    .unwrap();
}

const EMPTY_KEV: &str = r#"{"vulnerabilities":[{"cveID":"CVE-2020-0001","vendorProject":"X","product":"Y","dateAdded":"2020-01-01"}]}"#;

fn kev_document(items: &[(&str, &str, &str, &str)]) -> String {
    let list: Vec<_> = items
        .iter()
        .map(|(cve, vendor, product, notes)| {
            serde_json::json!({"cveID": cve, "vendorProject": vendor, "product": product, "dateAdded": "2026-01-01", "notes": notes})
        })
        .collect();
    serde_json::json!({ "vulnerabilities": list }).to_string()
}

#[tokio::test]
async fn npm_lookup_sends_one_package_per_request_and_matches_kev_by_ghsa() {
    let (base, log) = mock(|path, _| {
        let body = match path {
            "/npm/@demo%2fcli/latest" => r#"{"version":"1.2.0"}"#.to_string(),
            "/npm/@demo%2fcli/1.0.0" => r#"{"version":"1.0.0"}"#.to_string(),
            "/npm/@demo%2fcli" => r#"{"time":{"created":"2020-01-01T00:00:00Z","1.2.0":"2026-01-02T00:00:00Z"}}"#.to_string(),
            "/npm/current/latest" => r#"{"version":"3.0.0"}"#.to_string(),
            "/npm/-/npm/v1/security/advisories/bulk" => format!(
                r#"{{"@demo/cli":[{{"id":7,"url":"https://github.com/advisories/{GHSA_B}","title":"RCE","severity":"moderate","vulnerable_versions":"<1.1.0"}}]}}"#
            ),
            "/kev.json" => kev_document(&[("CVE-2026-0009", "Demo", "CLI", &format!("https://github.com/advisories/{GHSA_B}"))]),
            _ => return (404, vec![], "{}".into()),
        };
        (200, vec![], body)
    })
    .await;
    let mut apps = vec![
        tool(PackageManager::Npm, "@demo/cli", "1.0.0", PackageOrigin::Unconfirmed),
        tool(PackageManager::Npm, "current", "3.0.0", PackageOrigin::Unconfirmed),
        tool(PackageManager::Npm, "@corp/secret", "1.0.0", PackageOrigin::OtherIndex),
        tool(PackageManager::Npm, "linked", "1.0.0", PackageOrigin::LocalPath),
    ];
    let mut cache = SecurityCache::default();
    let now = Utc::now();
    run_refresh(&mut cache, &apps, &base, now).await;
    apps.iter_mut().for_each(|a| check(a, &cache));

    assert_eq!(apps[0].status, AppStatus::Outdated);
    assert_eq!(apps[0].security.level, SecurityLevel::KnownExploited);
    assert_eq!(apps[0].security.severity, Severity::Medium);
    assert_eq!(apps[0].security.findings[0].fix_state, FixState::FixedByUpdate);
    // 응답에 다른 이름의 공지가 섞여도 요청한 이름만 쓴다.
    assert_eq!(apps[1].security.no_information_reason, Some(NoInformationReason::NoData));
    assert_eq!(apps[1].status, AppStatus::UpToDate);

    let requests = log.lock().unwrap().clone();
    let bulk: Vec<&String> = requests.iter().filter(|r| r.contains("advisories/bulk")).collect();
    assert_eq!(bulk.len(), 2);
    assert!(bulk.iter().all(|r| r.contains("@demo/cli") != r.contains("current")));
    assert!(!requests.iter().any(|r| r.contains("secret") || r.contains("linked")));
    // 이미 최신인 패키지는 전체 문서를 받지 않는다.
    assert!(!requests.iter().any(|r| r == "/npm/current"));

    // 24시간 안에는 다시 부르지 않는다.
    let count = requests.len();
    run_refresh(&mut cache, &apps, &base, now + Duration::minutes(30)).await;
    assert_eq!(log.lock().unwrap().len(), count);
    // 24시간이 지나면 보안 자료를 다시 조회한다.
    run_refresh(&mut cache, &apps, &base, now + Duration::hours(25)).await;
    let bulk_total = log.lock().unwrap().iter().filter(|r| r.contains("advisories/bulk")).count();
    assert_eq!(bulk_total, 4);
}

#[tokio::test]
async fn package_missing_from_the_registry_is_not_compared() {
    let (base, _) = mock(|path, _| match path {
        "/npm/private-fork/latest" => (200, vec![], r#"{"version":"9.0.0"}"#.into()),
        "/kev.json" => (200, vec![], EMPTY_KEV.into()),
        "/pypi/other-tool/json" => (200, vec![], r#"{"info":{"version":"5.0"},"releases":{"5.0":[]},"urls":[]}"#.into()),
        _ => (404, vec![], "{}".into()),
    })
    .await;
    let mut apps = vec![
        tool(PackageManager::Npm, "private-fork", "1.0.0-local", PackageOrigin::Unconfirmed),
        tool(PackageManager::Uv, "other-tool", "1.0", PackageOrigin::Unconfirmed),
    ];
    let mut cache = SecurityCache::default();
    run_refresh(&mut cache, &apps, &base, Utc::now()).await;
    for app in &mut apps {
        check(app, &cache);
        assert_eq!(app.package.as_ref().unwrap().origin, PackageOrigin::VersionNotFound);
        assert_eq!(app.status_code, Some(StatusCode::PackageNotPublic));
        assert_eq!(app.latest_version_raw, None);
    }
}

#[tokio::test]
async fn pypi_lookup_uses_version_specific_data_and_nvd_severity() {
    let (base, log) = mock(|path, _| {
        let vuln = |id: &str, cve: &str, withdrawn: &str| format!(
            r#"{{"id":"{id}","aliases":["{cve}"],"fixed_in":["1.2"],"summary":null,"details":"Bad input","link":"https://osv.dev/vulnerability/{id}","withdrawn":{withdrawn}}}"#
        );
        let body = match path {
            "/pypi/demo-tool/json" => format!(
                r#"{{"info":{{"version":"1.3"}},"releases":{{"1.0":[],"1.3":[]}},"urls":[{{"upload_time_iso_8601":"2026-02-02T00:00:00Z"}},{{"upload_time_iso_8601":"2026-02-01T00:00:00Z"}}],"vulnerabilities":[{}]}}"#,
                vuln("PYSEC-2", "CVE-2026-12", "null")
            ),
            "/pypi/demo-tool/1.0/json" => format!(
                r#"{{"info":{{"version":"1.0"}},"vulnerabilities":[{},{},{}]}}"#,
                vuln("PYSEC-1", "CVE-2026-0011", "null"),
                vuln("PYSEC-2", "CVE-2026-0012", "null"),
                vuln("PYSEC-3", "CVE-2026-0013", "\"2026-01-01T00:00:00Z\"")
            ),
            "/cves/2.0?cveId=CVE-2026-0011" => r#"{"vulnerabilities":[{"cve":{"id":"CVE-2026-0011","metrics":{"cvssMetricV31":[{"type":"Primary","cvssData":{"baseSeverity":"CRITICAL"}}]}}}]}"#.to_string(),
            "/cves/2.0?cveId=CVE-2026-0012" => return (503, vec![], String::new()),
            "/kev.json" => EMPTY_KEV.to_string(),
            _ => return (404, vec![], "{}".into()),
        };
        (200, vec![], body)
    })
    .await;
    let mut app = tool(PackageManager::Uv, "demo-tool", "1.0", PackageOrigin::Unconfirmed);
    let mut cache = SecurityCache::default();
    run_refresh(&mut cache, std::slice::from_ref(&app), &base, Utc::now()).await;
    check(&mut app, &cache);

    assert_eq!(app.package.as_ref().unwrap().published_at.as_deref(), Some("2026-02-01T00:00:00Z"));
    assert_eq!(app.security.findings.len(), 2);
    let first = &app.security.findings[0];
    assert_eq!((first.id.as_str(), first.severity), ("CVE-2026-0011", Severity::Critical));
    assert_eq!(first.fix_state, FixState::FixedByUpdate);
    let second = &app.security.findings[1];
    assert_eq!(second.severity, Severity::Unknown);
    // 최신 버전에도 같은 취약점이 있으면 업데이트로 해결되지 않는다.
    assert_eq!(second.fix_state, FixState::NotFixedByUpdate);
    let nvd = app.security.lookups.iter().find(|l| l.source == SecuritySource::Nvd).unwrap();
    assert_eq!((nvd.remaining, nvd.error), (1, Some(LookupError::RateLimited)));
    // NVD에는 CVE 번호만 보낸다.
    let requests = log.lock().unwrap().clone();
    assert!(requests.iter().filter(|r| r.starts_with("/cves/")).all(|r| r.starts_with("/cves/2.0?cveId=CVE-") && !r.contains("demo")));
}

#[tokio::test]
async fn nvd_lookups_are_capped_and_resume_on_the_next_check() {
    let items: Vec<(String, &str, &str, &str)> =
        (1..=8).map(|i| (format!("CVE-2026-100{i}"), "Git", "Git", "")).collect();
    let doc = kev_document(&items.iter().map(|(c, v, p, n)| (c.as_str(), *v, *p, *n)).collect::<Vec<_>>());
    let (base, log) = mock(move |path, _| {
        if path == "/kev.json" {
            return (200, vec![("ETag", "\"k1\"".into())], doc.clone());
        }
        let cve = path.rsplit('=').next().unwrap_or("");
        let body = serde_json::json!({"vulnerabilities": [{"cve": {"id": cve, "configurations": [{"nodes": [{"cpeMatch": [
            {"vulnerable": true, "criteria": "cpe:2.3:a:git-scm:git:*:*:*:*:*:*:*:*", "versionEndExcluding": "2.0"}]}]}]}}]});
        (200, vec![], body.to_string())
    })
    .await;
    let mut app = with_winget(desktop_app("Git", "2.50.0"), "Git.Git", None);
    let mut cache = SecurityCache::default();
    let now = Utc::now();
    let calls = || log.lock().unwrap().iter().filter(|r| r.starts_with("/cves/")).count();

    run_refresh(&mut cache, std::slice::from_ref(&app), &base, now).await;
    assert_eq!(calls(), NVD_MAX_PER_CHECK);
    check(&mut app, &cache);
    assert_eq!(app.security.no_information_reason, Some(NoInformationReason::Pending));
    let nvd = |app: &AppEntry| app.security.lookups.iter().find(|l| l.source == SecuritySource::Nvd).unwrap().remaining;
    assert_eq!(nvd(&app), 3);

    // 30초 안의 다음 실행은 제한을 넘지 않도록 부르지 않는다.
    run_refresh(&mut cache, std::slice::from_ref(&app), &base, now).await;
    assert_eq!(calls(), NVD_MAX_PER_CHECK);

    cache.nvd_requests = vec![(Utc::now() - Duration::seconds(31)).to_rfc3339()];
    run_refresh(&mut cache, std::slice::from_ref(&app), &base, now).await;
    assert_eq!(calls(), 8);
    check(&mut app, &cache);
    assert_eq!(app.security.no_information_reason, Some(NoInformationReason::NoData));
}

#[tokio::test]
async fn kev_uses_etag_and_keeps_old_data_on_failure() {
    let phase = Arc::new(Mutex::new(0));
    let current = Arc::clone(&phase);
    let (base, _) = mock(move |path, request| {
        assert_eq!(path, "/kev.json");
        match *current.lock().unwrap() {
            0 => (200, vec![("ETag", "\"k1\"".into())], EMPTY_KEV.into()),
            1 if request.to_ascii_lowercase().contains("if-none-match: \"k1\"") => (304, vec![], String::new()),
            1 => (500, vec![], String::new()),
            2 => (200, vec![], "<html>".into()),
            _ => (429, vec![], String::new()),
        }
    })
    .await;
    let mut cache = SecurityCache::default();
    let start = Utc::now();
    run_refresh(&mut cache, &[], &base, start).await;
    assert_eq!(cache.kev.data.as_ref().unwrap().len(), 1);

    *phase.lock().unwrap() = 1;
    let day2 = start + Duration::hours(25);
    run_refresh(&mut cache, &[], &base, day2).await;
    assert_eq!(cache.kev.error, None);
    assert_eq!(cache.kev.fetched_at.as_deref(), Some(day2.to_rfc3339().as_str()));

    for (step, error) in [(2, LookupError::InvalidResponse), (3, LookupError::RateLimited)] {
        *phase.lock().unwrap() = step;
        run_refresh(&mut cache, &[], &base, day2 + Duration::hours(25)).await;
        assert_eq!(cache.kev.error, Some(error));
        assert_eq!(cache.kev.data.as_ref().unwrap().len(), 1);
        assert_eq!(cache.kev.fetched_at.as_deref(), Some(day2.to_rfc3339().as_str()));
    }
}

#[tokio::test]
async fn github_advisories_leave_quota_for_release_checks() {
    let left = Arc::new(Mutex::new(13));
    let counter = Arc::clone(&left);
    let (base, log) = mock(move |path, _| {
        if path == "/kev.json" {
            return (200, vec![], EMPTY_KEV.into());
        }
        let mut left = counter.lock().unwrap();
        *left -= 1;
        let body = serde_json::json!([
            {"ghsa_id": GHSA_A, "cve_id": null, "severity": "high", "summary": "S", "html_url": "https://github.com/x", "state": "published",
             "vulnerabilities": [{"package": null, "vulnerable_version_range": null, "patched_versions": null}]},
            {"ghsa_id": GHSA_B, "cve_id": null, "severity": "high", "summary": "Draft", "html_url": "https://github.com/x", "state": "draft", "vulnerabilities": []}
        ]);
        (200, vec![("X-RateLimit-Remaining", left.to_string()), ("X-RateLimit-Resource", "core".into())], body.to_string())
    })
    .await;
    let apps: Vec<AppEntry> = (0..20)
        .map(|i| with_repo(desktop_app(&format!("App {i}"), "1.0"), &format!("app{i}"), "1.0", 30, ""))
        .collect();
    let mut cache = SecurityCache::default();
    run_refresh(&mut cache, &apps, &base, Utc::now()).await;
    // 동시에 보낸 요청 수만큼만 예비분을 넘을 수 있다.
    let calls = log.lock().unwrap().iter().filter(|r| r.starts_with("/repos/")).count();
    assert!((3..=6).contains(&calls), "{calls}");
    assert!(*left.lock().unwrap() >= 7);
    // 공개되지 않은 초안은 저장하지 않는다.
    assert!(cache.github.values().all(|e| e.data.as_ref().unwrap().len() == 1));
    let mut waiting = apps
        .into_iter()
        .find(|a| !cache.github.contains_key(&a.github.as_ref().unwrap().full_name))
        .unwrap();
    check(&mut waiting, &cache);
    assert_eq!(waiting.security.no_information_reason, Some(NoInformationReason::Pending));
}

#[test]
fn cache_file_round_trips_and_recovers_from_damage() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("security-cache.json");
    let store = cache::SecurityCacheStore::new(path.clone());
    let mut data = SecurityCache::default();
    data.npm.insert(
        "a@1.0.0".into(),
        cached(vec![NpmAdvisory {
            ghsa_id: Some(GHSA_A.into()),
            advisory_id: "npm-1".into(),
            title: "T".into(),
            severity: Severity::High,
            vulnerable_versions: "<2".into(),
            url: "https://github.com/x".into(),
        }]),
    );
    data.pypi.insert(
        "b@1".into(),
        cached(vec![PypiVulnerability { id: "PYSEC-1".into(), aliases: vec![], fixed_in: vec![], summary: None, url: None }]),
    );
    store.save(&mut data).unwrap();
    let loaded = store.load();
    assert_eq!(loaded.npm["a@1.0.0"].data, data.npm["a@1.0.0"].data);
    assert_eq!(loaded.pypi["b@1"].data, data.pypi["b@1"].data);
    std::fs::write(&path, "{broken").unwrap();
    assert!(store.load().npm.is_empty());
}
