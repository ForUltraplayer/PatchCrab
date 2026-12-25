//! @file status.rs
//! @brief 화면·CLI 공용 상태 판정 및 요약 집계(단일 진실 원천)

use crate::detect::tool_command;
use crate::model::{
    AppEntry, AppStatus, CommandUnavailable, ManagementChannel, PackageManager, RepoCandidate,
    ScanSummary, SecurityLevel, StatusCode,
};
use crate::security::range::{self, VersionScheme};
use crate::version::{self, VersionCompare};
use chrono::{DateTime, Utc};
use std::cmp::Ordering;

const GAME_ARP_MARKERS: &[&str] = &[
    "steam app ",
    "riot game ",
    "uplay install ",
    "ubisoft connect install ",
    "krinstall ",
    "riot vanguard",
];

const GAME_PATH_MARKERS: &[&str] = &[
    r"\steamapps\common\",
    r"\steamlibrary\",
    r"\epic games\",
    r"\riot games\",
    r"\gog galaxy\games\",
    r"\ubisoft game launcher\games\",
    r"\ea games\",
    r"\origin games\",
    r"\xboxgames\",
    r"\games\",
    r"\nexon\ngm\",
];

const GAME_PUBLISHER_MARKERS: &[&str] = &[
    "blizzard entertainment",
    "riot games",
    "nexon",
    "neople",
    "square enix",
    "capcom",
    "bandai namco",
    "electronic arts",
    "ubisoft",
    "epic games",
    "valve",
    "cd projekt red",
    "hypergryph",
    "kuro technology",
    "happyelements",
    "mihoyo",
    "cognosphere",
    "shift up",
    "treyarch",
    "activision",
];

const GAME_NAME_OR_ARP_MARKERS: &[&str] = &[
    "anticheat",
    "anti-cheat",
    "game manager",
    "vanguard",
    "redlauncher",
];

const DRIVER_NAME_MARKERS: &[&str] = &[
    "driver",
    "drivers",
    "드라이버",
    "chipset",
    "audio device",
    "usb audio",
    "virtual audio cable",
    "vbcable",
    "network connections",
    "proset",
];

const DRIVER_ARP_MARKERS: &[&str] = &[
    "driver",
    "display.driver",
    "hdaudio.driver",
    "iodrivers",
];

const RUNTIME_NAME_MARKERS: &[&str] = &[
    "redistributable",
    "runtime",
    "software development kit",
    " sdk",
    "sdk ",
    "common components",
    "license support",
    "coreeditorfonts",
    "webview2",
    "directx",
    "openal",
    "physx",
    "vulkan",
];

const WINDOWS_COMPONENT_NAME_MARKERS: &[&str] = &[
    "windows",
    "update health",
    "compatibility",
    "xbox",
    "visual studio installer",
    "office",
    "edge",
    "defender",
    "store",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SuggestExclusion {
    Game,
    Driver,
    Runtime,
    WindowsComponent,
}

/// 설치 정보(레지스트리 식별자·설치 경로·게시자·런처 키워드)로 게임/런처 항목인지 판별한다.
pub fn is_game_entry(app: &AppEntry) -> bool {
    if let Some(arp) = app.registry_arp_id.as_deref() {
        let lower = arp.to_ascii_lowercase();
        if GAME_ARP_MARKERS.iter().any(|m| lower.contains(m))
            || GAME_NAME_OR_ARP_MARKERS.iter().any(|m| lower.contains(m))
        {
            return true;
        }
    }
    if let Some(loc) = app.install_location.as_deref() {
        let norm = loc.replace('/', "\\").to_ascii_lowercase();
        let with_slash = if norm.ends_with('\\') {
            norm
        } else {
            format!("{norm}\\")
        };
        if GAME_PATH_MARKERS.iter().any(|m| with_slash.contains(m)) {
            return true;
        }
    }
    if let Some(pub_name) = app.publisher.as_deref() {
        let lower = pub_name.to_ascii_lowercase();
        if GAME_PUBLISHER_MARKERS.iter().any(|m| lower.contains(m)) {
            return true;
        }
    }
    let name_lower = app.name.to_ascii_lowercase();
    GAME_NAME_OR_ARP_MARKERS.iter().any(|m| name_lower.contains(m))
}

pub fn is_driver_entry(app: &AppEntry) -> bool {
    let name_lower = app.name.to_lowercase();
    if DRIVER_NAME_MARKERS.iter().any(|m| name_lower.contains(m)) {
        return true;
    }
    if let Some(arp) = app.registry_arp_id.as_deref() {
        let lower = arp.to_ascii_lowercase();
        if DRIVER_ARP_MARKERS.iter().any(|m| lower.contains(m)) {
            return true;
        }
    }
    if let Some(loc) = app.install_location.as_deref() {
        let norm = loc.replace('/', "\\").to_ascii_lowercase();
        if norm.contains(r"\installer2\") {
            return true;
        }
    }
    false
}

pub fn is_runtime_entry(app: &AppEntry) -> bool {
    let name_lower = app.name.to_ascii_lowercase();
    name_lower.starts_with("vs_")
        || RUNTIME_NAME_MARKERS.iter().any(|m| name_lower.contains(m))
}

pub fn is_windows_component_entry(app: &AppEntry) -> bool {
    let name_lower = app.name.to_ascii_lowercase();
    if name_lower.starts_with("microsoft windows ") {
        return true;
    }
    if let Some(pub_name) = app.publisher.as_deref()
        && pub_name.to_ascii_lowercase().contains("microsoft")
        && WINDOWS_COMPONENT_NAME_MARKERS
            .iter()
            .any(|m| name_lower.contains(m))
    {
        return true;
    }
    if let Some(loc) = app.install_location.as_deref() {
        let norm = loc.replace('/', "\\").to_ascii_lowercase();
        let trimmed = norm.trim_end_matches('\\');
        if trimmed == r"c:\windows" || trimmed.starts_with(r"c:\windows\") {
            return true;
        }
    }
    false
}

/// 일괄 GitHub 저장소 검색에서 제외할 항목 유형을 반환한다.
pub fn suggest_exclusion_reason(app: &AppEntry) -> Option<SuggestExclusion> {
    if is_game_entry(app) {
        return Some(SuggestExclusion::Game);
    }
    if is_driver_entry(app) {
        return Some(SuggestExclusion::Driver);
    }
    if is_runtime_entry(app) {
        return Some(SuggestExclusion::Runtime);
    }
    if is_windows_component_entry(app) {
        return Some(SuggestExclusion::WindowsComponent);
    }
    None
}

/// 일괄 GitHub 저장소 검색 대상에 포함할 미연결 프로그램인지 판별한다.
pub fn is_suggest_eligible(app: &AppEntry) -> bool {
    !app.ignored
        && app.management_channel() == ManagementChannel::Unmanaged
        && suggest_exclusion_reason(app).is_none()
}

/// 자동 연결하지 않은 항목 중 사용자가 바로 검토할 유력한 GitHub 저장소 후보가 있는지 판별한다.
pub fn has_strong_candidate(candidates: &[RepoCandidate]) -> bool {
    candidates.iter().any(|c| c.strong_match)
}

/// 하나의 프로그램 항목에 대해 상태, 사유, 표시용 최신 버전을 판정한다.
pub fn evaluate_app(app: &mut AppEntry, min_release_age_days: u32, now: DateTime<Utc>) {
    app.management = app.management_channel();
    app.status_code = None;

    let installed_raw = app.installed_version_raw.clone();
    app.installed_version_display = installed_raw.as_deref().map(version::display_version);

    if let Some(rel) = app.release.as_mut() {
        rel.display_version = version::display_version(&rel.tag_name);
        if let Some(pub_at) = rel.published_at.as_deref()
            && let Ok(dt) = DateTime::parse_from_rfc3339(pub_at)
        {
            rel.age_days = Some((now - dt.with_timezone(&Utc)).num_days().max(0));
        }
    }

    if app.ignored {
        app.status = AppStatus::Ignored;
        app.set_status_reason(msg!(AppIgnored));
        app.suggest_eligible = false;
        populate_latest_from_sources(app);
        return;
    }

    app.suggest_eligible = is_suggest_eligible(app);

    if matches!(app.management, ManagementChannel::Npm | ManagementChannel::Uv) {
        evaluate_package(app, min_release_age_days, now);
        return;
    }

    // 1. GitHub 릴리스가 확인된 경우 우선 판정
    if let Some(rel) = &app.release {
        let latest_raw = rel.tag_name.clone();
        let latest_disp = rel.display_version.clone();
        app.latest_version_raw = Some(latest_raw.clone());
        app.latest_version_display = Some(latest_disp.clone());

        let Some(inst) = installed_raw.as_deref() else {
            app.status = AppStatus::NeedsCheck;
            app.set_status_reason(msg!(InstalledVersionUnavailable));
            return;
        };

        if version::is_winget_less_than(inst) {
            if is_skipped(app, &latest_disp, &latest_raw) {
                app.status = AppStatus::Ignored;
                app.set_status_reason(msg!(VersionSkipped, version = latest_disp));
            } else if is_too_recent(rel.age_days, min_release_age_days)
                && !is_no_wait_fix(app, &latest_raw)
            {
                let age = rel.age_days.unwrap_or(0);
                app.status = AppStatus::Recent;
                app.set_status_reason(msg!(ReleaseTooRecent, age = age, min_days = min_release_age_days));
            } else {
                app.status = AppStatus::Outdated;
                app.status_code =
                    is_no_wait_fix(app, &latest_raw).then_some(StatusCode::SecurityFixNoWait);
                app.set_status_reason(msg!(GithubReleaseAvailable));
            }
            return;
        }

        match version::compare_versions(inst, &latest_raw) {
            VersionCompare::Older => {
                if is_skipped(app, &latest_disp, &latest_raw) {
                    app.status = AppStatus::Ignored;
                    app.set_status_reason(msg!(VersionSkipped, version = latest_disp));
                } else if is_too_recent(rel.age_days, min_release_age_days)
                    && !is_no_wait_fix(app, &latest_raw)
                {
                    let age = rel.age_days.unwrap_or(0);
                    app.status = AppStatus::Recent;
                    app.set_status_reason(msg!(ReleaseTooRecent, age = age, min_days = min_release_age_days));
                } else {
                    app.status = AppStatus::Outdated;
                    app.status_code =
                        is_no_wait_fix(app, &latest_raw).then_some(StatusCode::SecurityFixNoWait);
                    app.set_status_reason(if app.check_meta.stale_due_to_rate_limit {
                        msg!(GithubReleaseAvailableCached)
                    } else {
                        msg!(GithubReleaseAvailable)
                    });
                }
            }
            VersionCompare::Equal | VersionCompare::Newer => {
                // winget에 더 높은 버전이 있으면 winget 기준으로 다시 확인
                if let Some(wg_avail) = app
                    .winget
                    .as_ref()
                    .and_then(|w| w.available_version.as_deref())
                    && matches!(version::compare_versions(inst, wg_avail), VersionCompare::Older)
                {
                    let wg_disp = version::display_version(wg_avail);
                    app.latest_version_raw = Some(wg_avail.to_string());
                    app.latest_version_display = Some(wg_disp.clone());
                    if is_skipped(app, &wg_disp, wg_avail) {
                        app.status = AppStatus::Ignored;
                        app.set_status_reason(msg!(VersionSkipped, version = wg_disp));
                    } else {
                        app.status = AppStatus::Outdated;
                        app.set_status_reason(msg!(WingetUpgradeAvailable));
                    }
                    return;
                }
                app.status = AppStatus::UpToDate;
                app.set_status_reason(if app.check_meta.stale_due_to_rate_limit {
                    msg!(UpToDateLastResult)
                } else {
                    msg!(UpToDate)
                });
            }
            VersionCompare::Incomparable(reason) => {
                app.status = AppStatus::NeedsCheck;
                app.set_status_reason(msg!(VersionIncomparable, reason = reason));
            }
        }
        return;
    }

    // 2. winget 업그레이드 정보가 있는 경우
    if let Some(wg_avail) = app
        .winget
        .as_ref()
        .and_then(|w| w.available_version.clone())
    {
        let wg_disp = version::display_version(&wg_avail);
        app.latest_version_raw = Some(wg_avail.clone());
        app.latest_version_display = Some(wg_disp.clone());

        let Some(inst) = installed_raw.as_deref() else {
            app.status = AppStatus::NeedsCheck;
            app.set_status_reason(msg!(WingetCandidateVersionUnknown));
            return;
        };
        if inst.trim().eq_ignore_ascii_case("unknown") {
            app.status = AppStatus::NeedsCheck;
            app.set_status_reason(msg!(WingetCandidateVersionUnknown));
            return;
        }
        if version::is_winget_less_than(inst) {
            if is_skipped(app, &wg_disp, &wg_avail) {
                app.status = AppStatus::Ignored;
                app.set_status_reason(msg!(VersionSkipped, version = wg_disp));
            } else {
                app.status = AppStatus::Outdated;
                app.set_status_reason(msg!(WingetUpgradeAvailable));
            }
            return;
        }
        match version::compare_versions(inst, &wg_avail) {
            VersionCompare::Older => {
                if is_skipped(app, &wg_disp, &wg_avail) {
                    app.status = AppStatus::Ignored;
                    app.set_status_reason(msg!(VersionSkipped, version = wg_disp));
                } else {
                    app.status = AppStatus::Outdated;
                    app.set_status_reason(msg!(WingetUpgradeAvailable));
                }
            }
            VersionCompare::Equal | VersionCompare::Newer => {
                app.status = AppStatus::UpToDate;
                app.set_status_reason(msg!(UpToDate));
            }
            VersionCompare::Incomparable(reason) => {
                app.status = AppStatus::NeedsCheck;
                app.set_status_reason(msg!(VersionIncomparable, reason = reason));
            }
        }
        return;
    }

    // 3. GitHub 저장소는 연결되었지만 릴리스 확인 실패/미실행
    if app.github.is_some() {
        app.latest_version_raw = None;
        app.latest_version_display = None;
        app.status = AppStatus::NeedsCheck;
        app.set_status_reason(
            app.check_meta
                .error_message()
                .unwrap_or_else(|| msg!(GithubReleaseNotChecked)),
        );
        return;
    }

    // 4. GitHub·winget 모두 미연결인 프로그램
    app.latest_version_raw = None;
    app.latest_version_display = None;
    if has_strong_candidate(&app.candidates) {
        app.status = AppStatus::NeedsCheck;
        app.set_status_reason(msg!(StrongCandidateFound));
    } else if is_game_entry(app) {
        app.status = AppStatus::Untracked;
        app.set_status_reason(msg!(GameLauncherItem));
    } else if let Some(err) = app.check_meta.error_message()
        && app.winget.is_some()
    {
        app.status = AppStatus::NeedsCheck;
        app.set_status_reason(msg!(WingetCheckFailed, detail = err));
    } else if app.winget.is_some() {
        if installed_raw.is_none()
            || installed_raw
                .as_deref()
                .is_some_and(|v| v.trim().eq_ignore_ascii_case("unknown"))
        {
            app.status = AppStatus::NeedsCheck;
            app.set_status_reason(msg!(InstalledVersionUnknown));
        } else {
            app.status = AppStatus::UpToDate;
            app.set_status_reason(msg!(WingetUpToDate));
        }
    } else {
        app.status = AppStatus::Untracked;
        app.set_status_reason(msg!(NoUpdateSource));
    }
}

/// 확인된 취약점(실제 공격 또는 심각도 높음 이상)의 수정 버전이면 출시 대기를 적용하지 않는다.
/// 이 값은 `security::refresh_app`만 정하며, 릴리스 노트의 문구로는 정해지지 않는다.
fn is_no_wait_fix(app: &AppEntry, latest_raw: &str) -> bool {
    app.security.no_wait_version.as_deref() == Some(latest_raw)
}

/// npm · uv 도구의 상태를 정한다. 사유는 문장 없이 `status_code`로만 돌려준다.
fn evaluate_package(app: &mut AppEntry, min_release_age_days: u32, now: DateTime<Utc>) {
    let installed = app.installed_version_raw.clone();
    let skipped = app.skipped_version.clone();
    let no_wait = app.security.no_wait_version.clone();
    (app.status_reason, app.status_reason_i18n) = (String::new(), None);
    app.latest_version_raw = None;
    app.latest_version_display = None;
    let Some(pkg) = app.package.as_mut() else {
        return;
    };
    pkg.update_command = None;
    if pkg.command_unavailable == Some(CommandUnavailable::UnsafeText) {
        pkg.command_unavailable = None;
    }
    pkg.age_days = pkg
        .published_at
        .as_deref()
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .map(|dt| (now - dt.with_timezone(&Utc)).num_days().max(0));

    let (status, code) = if !pkg.origin.is_public() {
        (AppStatus::Untracked, StatusCode::PackageNotPublic)
    } else if let Some(latest) = pkg.latest_version.clone() {
        let scheme = match pkg.manager {
            PackageManager::Npm => VersionScheme::Semver,
            PackageManager::Uv => VersionScheme::Pep440,
        };
        app.latest_version_raw = Some(latest.clone());
        app.latest_version_display = Some(latest.clone());
        match installed.as_deref().and_then(|i| range::compare(i, &latest, scheme)) {
            None => (AppStatus::NeedsCheck, StatusCode::PackageVersionUnreadable),
            Some(Ordering::Equal | Ordering::Greater) => {
                (AppStatus::UpToDate, StatusCode::PackageUpToDate)
            }
            Some(Ordering::Less) => {
                if pkg.command_unavailable.is_none() {
                    match tool_command::build_update_command(pkg, &latest) {
                        Some(cmd) => pkg.update_command = Some(cmd),
                        None => pkg.command_unavailable = Some(CommandUnavailable::UnsafeText),
                    }
                }
                if skipped.as_deref() == Some(latest.as_str()) {
                    app.set_status_reason(msg!(VersionSkipped, version = latest));
                    (AppStatus::Ignored, StatusCode::PackageUpdateAvailable)
                } else if no_wait.as_deref() == Some(latest.as_str()) {
                    (AppStatus::Outdated, StatusCode::SecurityFixNoWait)
                } else if is_too_recent(pkg.age_days, min_release_age_days) {
                    (AppStatus::Recent, StatusCode::PackageRecent)
                } else {
                    (AppStatus::Outdated, StatusCode::PackageUpdateAvailable)
                }
            }
        }
    } else if pkg.lookup_error.is_some() {
        (AppStatus::NeedsCheck, StatusCode::PackageCheckFailed)
    } else {
        (AppStatus::NeedsCheck, StatusCode::PackageNotChecked)
    };
    app.status = status;
    app.status_code = Some(code);
}

fn populate_latest_from_sources(app: &mut AppEntry) {
    if let Some(rel) = &app.release {
        app.latest_version_raw = Some(rel.tag_name.clone());
        app.latest_version_display = Some(rel.display_version.clone());
    } else if let Some(avail) = app.winget.as_ref().and_then(|w| w.available_version.clone()) {
        app.latest_version_display = Some(version::display_version(&avail));
        app.latest_version_raw = Some(avail);
    } else if let Some(latest) = app.package.as_ref().and_then(|p| p.latest_version.clone()) {
        app.latest_version_display = Some(latest.clone());
        app.latest_version_raw = Some(latest);
    }
}

fn is_too_recent(age_days: Option<i64>, min_days: u32) -> bool {
    min_days > 0 && age_days.is_some_and(|d| d < min_days as i64)
}

fn is_skipped(app: &AppEntry, disp: &str, raw: &str) -> bool {
    let Some(skipped) = app.skipped_version.as_deref() else {
        return false;
    };
    let s_disp = version::display_version(skipped);
    s_disp.eq_ignore_ascii_case(disp) || skipped.eq_ignore_ascii_case(raw)
}

pub fn summarize(apps: &[AppEntry]) -> ScanSummary {
    let mut s = ScanSummary {
        total: apps.len(),
        outdated: 0,
        recent: 0,
        needs_check: 0,
        up_to_date: 0,
        untracked: 0,
        ignored: 0,
        winget_upgrades: 0,
        github_linked: 0,
        partial_failures: 0,
        suggest_eligible: 0,
        suggest_pending: 0,
        suggest_strong_apps: 0,
        known_exploited: 0,
        vulnerable: 0,
    };
    for app in apps {
        match app.status {
            AppStatus::Outdated => s.outdated += 1,
            AppStatus::Recent => s.recent += 1,
            AppStatus::NeedsCheck => s.needs_check += 1,
            AppStatus::UpToDate => s.up_to_date += 1,
            AppStatus::Untracked => s.untracked += 1,
            AppStatus::Ignored => s.ignored += 1,
        }
        if app
            .winget
            .as_ref()
            .is_some_and(|w| w.available_version.is_some())
        {
            s.winget_upgrades += 1;
        }
        if app.github.is_some() {
            s.github_linked += 1;
        }
        if !app.ignored {
            match app.security.level {
                SecurityLevel::KnownExploited => s.known_exploited += 1,
                SecurityLevel::Vulnerable => s.vulnerable += 1,
                _ => {}
            }
        }
        if app.check_meta.error.is_some()
            || app.package.as_ref().is_some_and(|p| p.lookup_error.is_some())
        {
            s.partial_failures += 1;
        }
        if app.suggest_eligible {
            s.suggest_eligible += 1;
            if app.suggest_checked_at.is_none() {
                s.suggest_pending += 1;
            }
        }
        if !app.ignored && app.github.is_none() && has_strong_candidate(&app.candidates) {
            s.suggest_strong_apps += 1;
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{CheckMeta, LinkEvidence, ManagementChannel, ReleaseInfo, RepoLink, SourceKind};
    use chrono::Duration;

    fn base_app(installed: Option<&str>) -> AppEntry {
        AppEntry {
            id: "demo-12345678".into(),
            canonical_key: "reg:demo".into(),
            name: "Demo".into(),
            publisher: None,
            installed_version_raw: installed.map(str::to_string),
            installed_version_display: None,
            latest_version_raw: None,
            latest_version_display: None,
            status: AppStatus::NeedsCheck,
            status_reason: String::new(),
            status_reason_i18n: None,
            management: ManagementChannel::Github,
            sources: vec![SourceKind::Registry],
            install_location: None,
            executable_path: None,
            display_icon: None,
            registry_arp_id: None,
            installer_kind: crate::model::InstallerKind::Unknown,
            owner_url_hint: None,
            winget: None,
            github: Some(RepoLink {
                owner: "acme".into(),
                repo: "demo".into(),
                full_name: "acme/demo".into(),
                html_url: "https://github.com/acme/demo".into(),
                original_full_name: None,
                owner_changed: false,
                repo_renamed: false,
                archived: None,
                evidence: LinkEvidence::UserManual,
            }),
            release: None,
            candidates: Vec::new(),
            ignored: false,
            skipped_version: None,
            suggest_checked_at: None,
            suggest_eligible: false,
            disambiguator: None,
            disambiguator_i18n: None,
            protected: false,
            modified_warning: None,
            modified_warning_i18n: None,
            update_risk: crate::model::UpdateRiskInfo::default(),
            installed_at: None,
            first_seen_at: None,
            signature: None,
            origin: crate::model::OriginSummary::default(),
            origin_site: None,
            origin_candidates: vec![],
            note: None,
            descriptions: vec![],
            origin_hidden: false,
            unknown_origin_exclusion: None,
            manual_registered: false,
            package: None,
            security: Default::default(),
            status_code: None,
            check_meta: CheckMeta::default(),
        }
    }

    #[test]
    fn distinguishes_recent_from_outdated_by_min_age_days() {
        let now = Utc::now();
        let mut recent = base_app(Some("1.0.0"));
        recent.release = Some(ReleaseInfo {
            tag_name: "v1.2.0".into(),
            display_version: "1.2.0".into(),
            name: None,
            published_at: Some((now - Duration::days(1)).to_rfc3339()),
            age_days: None,
            prerelease: false,
            html_url: "https://github.com/acme/demo/releases/tag/v1.2.0".into(),
            release_notes: None,
            assets: vec![],
        });
        evaluate_app(&mut recent, 3, now);
        assert_eq!(recent.status, AppStatus::Recent);

        let mut outdated = base_app(Some("1.0.0"));
        outdated.release = Some(ReleaseInfo {
            tag_name: "v1.2.0".into(),
            display_version: "1.2.0".into(),
            name: None,
            published_at: Some((now - Duration::days(5)).to_rfc3339()),
            age_days: None,
            prerelease: false,
            html_url: "https://github.com/acme/demo/releases/tag/v1.2.0".into(),
            release_notes: None,
            assets: vec![],
        });
        evaluate_app(&mut outdated, 3, now);
        assert_eq!(outdated.status, AppStatus::Outdated);
    }

    #[test]
    fn handles_skip_version_and_incomparable_never_up_to_date() {
        let now = Utc::now();
        let mut skipped = base_app(Some("1.0.0"));
        skipped.skipped_version = Some("1.2.0".into());
        skipped.release = Some(ReleaseInfo {
            tag_name: "v1.2.0".into(),
            display_version: "1.2.0".into(),
            name: None,
            published_at: Some((now - Duration::days(10)).to_rfc3339()),
            age_days: None,
            prerelease: false,
            html_url: "https://github.com/acme/demo/releases/tag/v1.2.0".into(),
            release_notes: None,
            assets: vec![],
        });
        evaluate_app(&mut skipped, 3, now);
        assert_eq!(skipped.status, AppStatus::Ignored);

        let mut bad = base_app(Some("1.0.0"));
        bad.release = Some(ReleaseInfo {
            tag_name: "nightly-abc".into(),
            display_version: "nightly-abc".into(),
            name: None,
            published_at: Some((now - Duration::days(10)).to_rfc3339()),
            age_days: None,
            prerelease: false,
            html_url: "https://github.com/acme/demo/releases/tag/nightly-abc".into(),
            release_notes: None,
            assets: vec![],
        });
        evaluate_app(&mut bad, 3, now);
        assert_eq!(bad.status, AppStatus::NeedsCheck);
    }

    #[test]
    fn marks_winget_app_needs_check_on_winget_format_error() {
        let now = Utc::now();
        let mut app = base_app(Some("1.0.0"));
        app.github = None;
        app.winget = Some(crate::model::WingetInfo {
            package_id: "Acme.Sample".into(),
            installed_version: Some("1.0.0".into()),
            available_version: None,
            source: Some("winget".into()),
            local_identifier: None,
            installed_scope: None,
            installer_category: None,
        });
        app.check_meta.error = Some("winget 출력 형식이 예상과 다름".into());

        evaluate_app(&mut app, 3, now);
        assert_eq!(app.status, AppStatus::NeedsCheck);
        assert!(app.status_reason.contains("winget 확인 오류"));
        let summary = summarize(&[app]);
        assert_eq!(summary.partial_failures, 1);
        assert_eq!(summary.up_to_date, 0);
    }

    #[test]
    fn classifies_games_and_unlinked_apps_as_untracked_unless_linked_or_strong_candidate() {
        let now = Utc::now();

        // 게임 항목(미연결) -> untracked, needs_check 0건
        let mut game = base_app(Some("Unknown"));
        game.github = None;
        game.registry_arp_id = Some(r"ARP\Machine\X64\Steam App 123456".into());
        game.install_location = Some(r"D:\Steam\steamapps\common\SampleGame".into());
        evaluate_app(&mut game, 3, now);
        assert_eq!(game.status, AppStatus::Untracked);
        assert_eq!(game.status_reason, "게임 런처 설치 항목");
        let s = summarize(&[game.clone()]);
        assert_eq!(s.needs_check, 0);
        assert_eq!(s.untracked, 1);

        // 게임 항목에 사용자가 저장소를 연결하면 일반 추적 목록으로 이동
        game.github = Some(RepoLink {
            owner: "acme".into(),
            repo: "sample-game".into(),
            full_name: "acme/sample-game".into(),
            html_url: "https://github.com/acme/sample-game".into(),
            original_full_name: None,
            owner_changed: false,
            repo_renamed: false,
            archived: None,
            evidence: LinkEvidence::UserManual,
        });
        game.installed_version_raw = Some("1.0.0".into());
        game.release = Some(ReleaseInfo {
            tag_name: "v1.1.0".into(),
            display_version: "1.1.0".into(),
            name: None,
            published_at: Some((now - Duration::days(10)).to_rfc3339()),
            age_days: None,
            prerelease: false,
            html_url: "https://github.com/acme/sample-game/releases/tag/v1.1.0".into(),
            release_notes: None,
            assets: vec![],
        });
        evaluate_app(&mut game, 3, now);
        assert_eq!(game.status, AppStatus::Outdated);

        // 출처 없는 일반 프로그램(버전 있음/없음) -> untracked
        let mut commercial = base_app(Some("2.0.0"));
        commercial.github = None;
        evaluate_app(&mut commercial, 3, now);
        assert_eq!(commercial.status, AppStatus::Untracked);

        let mut no_ver = base_app(None);
        no_ver.github = None;
        evaluate_app(&mut no_ver, 3, now);
        assert_eq!(no_ver.status, AppStatus::Untracked);

        // 유력 후보가 있으면 needs_check
        let mut with_strong = base_app(Some("1.0.0"));
        with_strong.github = None;
        with_strong.candidates.push(RepoCandidate {
            full_name: "acme/demo".into(),
            owner: "acme".into(),
            html_url: "https://github.com/acme/demo".into(),
            description: None,
            stars: 500,
            updated_at: None,
            latest_release_date: Some("2026-12-01T00:00:00Z".into()),
            latest_release_tag: Some("v2.0.0".into()),
            publisher_matched: true,
            version_matched: false,
            strong_match: true,
            match_reason: "저장소명·게시자 일치".into(),
            match_reason_i18n: None,
            confidence: 0.9,
        });
        evaluate_app(&mut with_strong, 3, now);
        assert_eq!(with_strong.status, AppStatus::NeedsCheck);
    }

    #[test]
    fn excludes_games_drivers_runtimes_and_windows_components_from_suggest() {
        let now = Utc::now();

        let mut game = base_app(Some("1.0.0"));
        game.github = None;
        game.publisher = Some("Blizzard Entertainment".into());
        game.install_location = Some(r"D:\Games\SampleTitle".into());
        evaluate_app(&mut game, 3, now);
        assert!(!game.suggest_eligible);
        assert_eq!(suggest_exclusion_reason(&game), Some(SuggestExclusion::Game));

        let mut driver = base_app(Some("6.0.0"));
        driver.github = None;
        driver.name = "Sample USB Audio Device Driver".into();
        evaluate_app(&mut driver, 3, now);
        assert!(!driver.suggest_eligible);
        assert_eq!(
            suggest_exclusion_reason(&driver),
            Some(SuggestExclusion::Driver)
        );

        let mut runtime = base_app(Some("14.0.0"));
        runtime.github = None;
        runtime.name = "Sample C++ Redistributable (x64)".into();
        evaluate_app(&mut runtime, 3, now);
        assert!(!runtime.suggest_eligible);
        assert_eq!(
            suggest_exclusion_reason(&runtime),
            Some(SuggestExclusion::Runtime)
        );

        let mut win_comp = base_app(Some("5.0.0"));
        win_comp.github = None;
        win_comp.name = "Update Health Tools".into();
        win_comp.publisher = Some("Microsoft Corporation".into());
        evaluate_app(&mut win_comp, 3, now);
        assert!(!win_comp.suggest_eligible);
        assert_eq!(
            suggest_exclusion_reason(&win_comp),
            Some(SuggestExclusion::WindowsComponent)
        );

        let mut regular = base_app(Some("1.2.3"));
        regular.github = None;
        regular.name = "Sample Utility App".into();
        regular.publisher = Some("Example Studio".into());
        evaluate_app(&mut regular, 3, now);
        assert!(regular.suggest_eligible);
        assert_eq!(suggest_exclusion_reason(&regular), None);

        let summary = summarize(&[game, driver, runtime, win_comp, regular]);
        assert_eq!(summary.suggest_eligible, 1);
        assert_eq!(summary.suggest_pending, 1);
    }
}
