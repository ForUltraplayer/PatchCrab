//! @file status.rs
//! @brief 화면·CLI 공용 상태 판정 및 요약 집계(단일 진실 원천)

use crate::model::{AppEntry, AppStatus, ManagementChannel, ScanSummary};
use crate::version::{self, VersionCompare};
use chrono::{DateTime, Utc};

/// 하나의 프로그램 항목에 대해 상태, 사유, 표시용 최신 버전을 판정한다.
pub fn evaluate_app(app: &mut AppEntry, min_release_age_days: u32, now: DateTime<Utc>) {
    app.management = match (app.github.is_some(), app.winget.is_some()) {
        (true, true) => ManagementChannel::Both,
        (true, false) => ManagementChannel::Github,
        (false, true) => ManagementChannel::Winget,
        (false, false) => ManagementChannel::Unmanaged,
    };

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
        app.status_reason = "프로그램 무시됨".to_string();
        populate_latest_from_sources(app);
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
            app.status_reason = "설치된 버전을 확인할 수 없음".to_string();
            return;
        };

        if version::is_winget_less_than(inst) {
            if is_skipped(app, &latest_disp, &latest_raw) {
                app.status = AppStatus::Ignored;
                app.status_reason = format!("버전 {latest_disp} 건너뜀");
            } else if is_too_recent(rel.age_days, min_release_age_days) {
                let age = rel.age_days.unwrap_or(0);
                app.status = AppStatus::Recent;
                app.status_reason = format!("릴리스 후 {age}일 경과 (최소 {min_release_age_days}일 미만)");
            } else {
                app.status = AppStatus::Outdated;
                app.status_reason = "GitHub 새 릴리스 있음".to_string();
            }
            return;
        }

        match version::compare_versions(inst, &latest_raw) {
            VersionCompare::Older => {
                if is_skipped(app, &latest_disp, &latest_raw) {
                    app.status = AppStatus::Ignored;
                    app.status_reason = format!("버전 {latest_disp} 건너뜀");
                } else if is_too_recent(rel.age_days, min_release_age_days) {
                    let age = rel.age_days.unwrap_or(0);
                    app.status = AppStatus::Recent;
                    app.status_reason =
                        format!("릴리스 후 {age}일 경과 (최소 {min_release_age_days}일 미만)");
                } else {
                    app.status = AppStatus::Outdated;
                    app.status_reason = if app.check_meta.stale_due_to_rate_limit {
                        "GitHub 새 릴리스 있음 (호출 한도로 캐시 표시)".to_string()
                    } else {
                        "GitHub 새 릴리스 있음".to_string()
                    };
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
                        app.status_reason = format!("버전 {wg_disp} 건너뜀");
                    } else {
                        app.status = AppStatus::Outdated;
                        app.status_reason = "winget 업그레이드 있음".to_string();
                    }
                    return;
                }
                app.status = AppStatus::UpToDate;
                app.status_reason = if app.check_meta.stale_due_to_rate_limit {
                    "최신 (호출 한도로 마지막 확인 결과 표시)".to_string()
                } else {
                    "최신".to_string()
                };
            }
            VersionCompare::Incomparable(reason) => {
                app.status = AppStatus::NeedsCheck;
                app.status_reason = format!("버전 비교 불가 ({reason})");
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
            app.status_reason = "현재 버전 미확인 (winget 업그레이드 후보)".to_string();
            return;
        };
        if inst.trim().eq_ignore_ascii_case("unknown") {
            app.status = AppStatus::NeedsCheck;
            app.status_reason = "현재 버전 미확인 (winget 업그레이드 후보)".to_string();
            return;
        }
        if version::is_winget_less_than(inst) {
            if is_skipped(app, &wg_disp, &wg_avail) {
                app.status = AppStatus::Ignored;
                app.status_reason = format!("버전 {wg_disp} 건너뜀");
            } else {
                app.status = AppStatus::Outdated;
                app.status_reason = "winget 업그레이드 있음".to_string();
            }
            return;
        }
        match version::compare_versions(inst, &wg_avail) {
            VersionCompare::Older => {
                if is_skipped(app, &wg_disp, &wg_avail) {
                    app.status = AppStatus::Ignored;
                    app.status_reason = format!("버전 {wg_disp} 건너뜀");
                } else {
                    app.status = AppStatus::Outdated;
                    app.status_reason = "winget 업그레이드 있음".to_string();
                }
            }
            VersionCompare::Equal | VersionCompare::Newer => {
                app.status = AppStatus::UpToDate;
                app.status_reason = "최신".to_string();
            }
            VersionCompare::Incomparable(reason) => {
                app.status = AppStatus::NeedsCheck;
                app.status_reason = format!("버전 비교 불가 ({reason})");
            }
        }
        return;
    }

    // 3. GitHub 저장소는 연결되었지만 릴리스 확인 실패/미실행
    if app.github.is_some() {
        app.latest_version_raw = None;
        app.latest_version_display = None;
        app.status = AppStatus::NeedsCheck;
        app.status_reason = app
            .check_meta
            .error
            .clone()
            .unwrap_or_else(|| "GitHub 릴리스 확인 필요".to_string());
        return;
    }

    // 4. 미연결 프로그램
    app.latest_version_raw = None;
    app.latest_version_display = None;
    if installed_raw.is_none()
        || installed_raw
            .as_deref()
            .is_some_and(|v| v.trim().eq_ignore_ascii_case("unknown"))
    {
        app.status = AppStatus::NeedsCheck;
        app.status_reason = "설치된 버전 미확인".to_string();
    } else if let Some(err) = &app.check_meta.error
        && app.winget.is_some()
    {
        app.status = AppStatus::NeedsCheck;
        app.status_reason = format!("winget 확인 오류 ({err})");
    } else if app.winget.is_some() {
        app.status = AppStatus::UpToDate;
        app.status_reason = "winget 기준 최신".to_string();
    } else {
        app.status = AppStatus::NeedsCheck;
        app.status_reason = "업데이트 출처 미연결".to_string();
    }
}

fn populate_latest_from_sources(app: &mut AppEntry) {
    if let Some(rel) = &app.release {
        app.latest_version_raw = Some(rel.tag_name.clone());
        app.latest_version_display = Some(rel.display_version.clone());
    } else if let Some(avail) = app.winget.as_ref().and_then(|w| w.available_version.clone()) {
        app.latest_version_display = Some(version::display_version(&avail));
        app.latest_version_raw = Some(avail);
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
        ignored: 0,
        winget_upgrades: 0,
        github_linked: 0,
        partial_failures: 0,
    };
    for app in apps {
        match app.status {
            AppStatus::Outdated => s.outdated += 1,
            AppStatus::Recent => s.recent += 1,
            AppStatus::NeedsCheck => s.needs_check += 1,
            AppStatus::UpToDate => s.up_to_date += 1,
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
        if app.check_meta.error.is_some() {
            s.partial_failures += 1;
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
            management: ManagementChannel::Github,
            sources: vec![SourceKind::Registry],
            install_location: None,
            executable_path: None,
            display_icon: None,
            registry_arp_id: None,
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
                evidence: LinkEvidence::UserManual,
            }),
            release: None,
            candidates: Vec::new(),
            ignored: false,
            skipped_version: None,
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
        });
        app.check_meta.error = Some("winget 출력 형식이 예상과 다름".into());

        evaluate_app(&mut app, 3, now);
        assert_eq!(app.status, AppStatus::NeedsCheck);
        assert!(app.status_reason.contains("winget 확인 오류"));
        let summary = summarize(&[app]);
        assert_eq!(summary.partial_failures, 1);
        assert_eq!(summary.up_to_date, 0);
    }
}
