//! @file status.rs
//! @brief 화면·CLI 공용 상태 판정 및 요약 집계(단일 진실 원천)

use crate::detect::{portable_entry, tool_command};
use crate::message::Message;
use crate::model::{
    AppEntry, AppStatus, CommandUnavailable, ManagementChannel, PackageManager, PinState, RepoCandidate,
    ReceivedReason, ScanSummary, SecurityLevel, StatusCode, SystemManager, WingetMatch,
};
use crate::security::range::{self, VersionScheme};
use crate::update::{HistoryRecord, InstallState, UpdateMethod, asset, runner};
use crate::product;
use crate::version::{self, FileVersionVerdict, ReleaseVersionBasis, VersionCompare};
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
        && app.received_file.is_none()
        && app.management_channel() == ManagementChannel::Unmanaged
        && suggest_exclusion_reason(app).is_none()
}

/// 자동 연결하지 않은 항목 중 사용자가 바로 검토할 유력한 GitHub 저장소 후보가 있는지 판별한다.
pub fn has_strong_candidate(candidates: &[RepoCandidate]) -> bool {
    candidates.iter().any(|c| c.strong_match)
}

/// Windows 자체를 업그레이드하는 도구의 winget ID. 새 버전을 설치하면 그 도구가 바로 실행되어 업그레이드를 시작할 수 있다.
const WINDOWS_UPGRADE_TOOLS: &[&str] = &["Microsoft.WindowsInstallationAssistant", "Microsoft.UpdateAssistant"];

pub fn is_windows_upgrade_tool(app: &AppEntry) -> bool {
    app.winget.as_ref().is_some_and(|w| WINDOWS_UPGRADE_TOOLS.iter().any(|id| w.package_id.eq_ignore_ascii_case(id)))
}

/// winget의 새 버전이 설치된 버전보다 높게 보여도 실제로 새 버전인지 의심할 근거. 근거가 없으면 평소처럼 업데이트로 알린다.
fn doubt_winget_version(app: &AppEntry, installed: &str, available: &str, now: DateTime<Utc>) -> Option<Message> {
    let winget = app.winget.as_ref()?;
    if winget.unchanged_by.as_deref() == Some(available) {
        return Some(msg!(WingetVersionDidNotChange, latest = version::display_version(available)));
    }
    let released = winget.installer.and_then(|f| f.released)?;
    // 아직 오지 않은 달이면 `29.1.3`처럼 날짜와 관계없는 번호이다.
    let made = version::calendar_month(installed).filter(|month| *month <= now.date_naive())?;
    let digits = |version: &str| version.trim_start_matches(['v', 'V']).chars().take_while(char::is_ascii_digit).count();
    // 설치된 버전이 새 버전보다 나중에 나왔고 첫 숫자의 자릿수까지 다르면 서로 다른 것의 번호이다.
    // `26.1.0`에서 `27.0.0`으로 가는 일반 번호를 의심하지 않도록 둘을 함께 본다.
    // 새 버전도 연도와 달로 시작하면(`26.12.0`에서 `2026.12.1`) 표기만 바뀐 같은 방식의 번호이다.
    let same_style = version::calendar_month(available).is_some();
    (!same_style && digits(available) != digits(installed) && released < made).then(|| {
        msg!(
            WingetNumberingDiffers,
            latest = version::display_version(available),
            released = released.to_string(),
            installed = version::display_version(installed)
        )
    })
}

/// 설치가 정상으로 끝났는데 버전이 바뀌지 않은 업데이트를 기록에서 찾아 표시한다.
/// 실패한 기록은 다시 해서 될 수 있으므로 쓰지 않는다.
pub(crate) fn mark_unchanged(apps: &mut [AppEntry], history: &[HistoryRecord]) {
    for app in apps {
        let installed = app.installed_version_raw.clone();
        let Some(winget) = &mut app.winget else { continue };
        winget.unchanged_by = winget.available_version.clone().filter(|available| {
            history.iter().any(|record| {
                record.method == "winget"
                    && record.exit_code == Some(0)
                    && record.install_state == Some(InstallState::Kept)
                    && record.artifact_name.as_ref().is_some_and(|id| id.eq_ignore_ascii_case(&winget.package_id))
                    && record.target_version.as_ref() == Some(available)
                    && installed.is_some()
                    && record.version_after == installed
            })
        });
    }
}

/// 하나의 프로그램 항목에 대해 상태, 사유, 표시용 최신 버전을 판정한다.
pub fn evaluate_app(app: &mut AppEntry, min_release_age_days: u32, now: DateTime<Utc>) {
    app.choose_winget();
    judge_status(app, min_release_age_days, now);
    evaluate_pin(app);
}

/// 고정한 버전의 상태를 정한다. 화면, CLI, 알림, 업데이트 계획이 모두 이 결과를 쓴다.
/// 상태(`status`)는 바꾸지 않는다. 무시한 것처럼 다루면 새 버전에 있는 보안 수정까지 숨기게 된다.
pub fn evaluate_pin(app: &mut AppEntry) {
    let Some(pin) = app.pin.as_ref().map(|p| &p.pin) else { return };
    let has_update = matches!(app.status, AppStatus::Outdated | AppStatus::Recent);
    let is_same = |installed: &str| {
        version::same_version(installed, &pin.version) || pin.tag.as_deref().is_some_and(|tag| version::same_version(installed, tag))
    };
    let matches = app.installed_version_raw.is_none()
        || [app.current_version(), app.installed_version_raw.as_deref()].into_iter().flatten().any(is_same);
    // 확인된 취약점뿐 아니라 제작자가 보안 수정이라고 적은 것도 알린다.
    let state = if has_update && (app.security.fixed_by_update.is_some() || app.security.maker_statement.is_some()) {
        PinState::SecurityFix
    } else if !matches {
        PinState::Mismatch
    } else if has_update {
        PinState::UpdateAvailable
    } else {
        PinState::Current
    };
    if let Some(pin) = &mut app.pin {
        (pin.state, pin.matches) = (state, matches);
    }
}

fn judge_status(app: &mut AppEntry, min_release_age_days: u32, now: DateTime<Utc>) {
    evaluate_sources(app, min_release_age_days, now);
    app.earlier_result_at = earlier_result_at(app);
    apply_executable_version(app);
    if matches!(app.status, AppStatus::Outdated | AppStatus::Recent)
        && let Some(reason) = portable_entry::updated_itself(app)
    {
        app.status = AppStatus::UpToDate;
        app.status_code = None;
        app.set_status_reason(reason);
    }
    // 파일이 없는 프로그램을 업데이트하면 백신이 막은 것을 다시 받거나, 지운 프로그램을 다시 설치하게 된다.
    if matches!(app.status, AppStatus::Outdated | AppStatus::Recent)
        && let Some(health) = app.install_health.as_ref().filter(|h| h.missing_files)
    {
        let reason = msg!(InstallFilesMissing, path = health.missing.first().map_or("-", |m| m.path.as_str()));
        app.status = AppStatus::NeedsCheck;
        app.status_code = None;
        app.set_status_reason(reason);
    }
    app.itself = product::is_itself(app);
    app.no_update_file = matches!(app.status, AppStatus::Outdated | AppStatus::Recent)
        && matches!(
            runner::choose_update_method(app),
            Ok(UpdateMethod::GithubInstaller | UpdateMethod::GithubPortable | UpdateMethod::GithubDeb)
        )
        && app.release.as_ref().is_some_and(|r| {
            asset::select_for_host(app, &r.assets).1.is_empty()
        });

    // 확정한 winget ID가 설치본과 맞는지 모르면 최신으로 표시하지 않는다.
    if app.received_file.is_none()
        && matches!(app.status, AppStatus::UpToDate | AppStatus::Untracked)
        && let Some(winget) = &app.winget
    {
        let reason = match winget.confirmed_match {
            Some(WingetMatch::NotMatched) => msg!(WingetIdNotMatched, package_id = &winget.package_id),
            Some(WingetMatch::CheckFailed) if app.release.is_none() => {
                msg!(WingetIdCheckFailed, package_id = &winget.package_id)
            }
            _ => return,
        };
        app.status = AppStatus::NeedsCheck;
        app.set_status_reason(reason);
    }
}

/// 상태를 정한 자료를 이번에 조회하지 못해 이전 결과를 썼으면 그 결과를 확인한 시각을 돌려준다.
fn earlier_result_at(app: &AppEntry) -> Option<String> {
    if app.ignored || app.received_file.is_some() || app.status == AppStatus::Untracked {
        return None;
    }
    if let Some(package) = app.system_package.as_ref().filter(|p| !p.local) {
        return package.checked_at.clone().filter(|_| package.lookup_error.is_some());
    }
    if let Some(package) = app.package.as_ref().filter(|_| matches!(app.management, ManagementChannel::Npm | ManagementChannel::Uv)) {
        return package.checked_at.clone().filter(|_| package.lookup_error.is_some() && package.latest_version.is_some());
    }
    let from_release = app.release.as_ref().is_some_and(|r| app.latest_version_raw.as_deref() == Some(r.version_raw()));
    if from_release {
        return app.check_meta.checked_at.clone().filter(|_| app.check_meta.error.is_some());
    }
    // 저장소만 연결되어 있고 릴리스를 확인하지 못한 항목의 상태는 winget의 결과가 아니다.
    let winget = app.winget.as_ref().filter(|w| w.available_version.is_some() || app.github.is_none())?;
    winget.checked_at.clone().filter(|_| winget.lookup_failed)
}

/// 프로그램이 스스로 업데이트하면서 설치 정보를 바꾸지 않은 경우를 실행 파일의 버전으로 가려낸다.
fn apply_executable_version(app: &mut AppEntry) {
    if !matches!(app.status, AppStatus::Outdated | AppStatus::Recent) {
        return;
    }
    let (Some(exe), Some(path), Some(latest)) =
        (&app.executable_version, &app.executable_path, &app.latest_version_raw)
    else {
        return;
    };
    let verdict = version::judge_file_version(&exe.version, latest, exe.same_product);
    let name = path.rsplit(['\\', '/']).next().unwrap_or(path);
    let installed = app.installed_version_raw.as_deref().unwrap_or("-");
    let file = version::display_version(&exe.version);
    let latest = version::display_version(latest);
    let (status, reason) = match verdict {
        FileVersionVerdict::KeepRegistered => return,
        FileVersionVerdict::UpToDate => (
            AppStatus::UpToDate,
            msg!(ExecutableUpToDate, name = name, file = file, latest = latest, installed = installed),
        ),
        FileVersionVerdict::Unclear => (
            AppStatus::NeedsCheck,
            msg!(ExecutableVersionUnclear, name = name, file = file, latest = latest, installed = installed),
        ),
    };
    app.status = status;
    app.status_code = None;
    app.set_status_reason(reason);
}

/// 비교에 쓸 릴리스 버전을 정한다. 태그와 설치 버전의 형식이 달라 비교할 수 없으면 `true`를 돌려준다.
fn choose_release_version(app: &mut AppEntry) -> bool {
    let Some(rel) = &app.release else {
        return false;
    };
    let file = asset::usable_file_version(app, &rel.assets);
    let basis = match (app.installed_version_raw.as_deref(), &file) {
        (Some(installed), Some(file)) => {
            version::release_version_basis(installed, version::tag_version(&rel.tag_name), file)
        }
        _ => ReleaseVersionBasis::Tag,
    };
    if let Some(rel) = app.release.as_mut() {
        rel.file_version = file.filter(|_| basis == ReleaseVersionBasis::File);
        rel.display_version = version::display_version(rel.version_raw());
    }
    basis == ReleaseVersionBasis::Unclear
}

fn evaluate_sources(app: &mut AppEntry, min_release_age_days: u32, now: DateTime<Utc>) {
    app.management = app.management_channel();
    app.status_code = None;

    let installed_raw = app.current_version().map(str::to_string);
    app.own_version = app.installed_version_raw.clone().filter(|own| Some(own) != installed_raw.as_ref());
    app.installed_version_display = installed_raw.as_deref().map(version::display_version);

    let unclear_release_version = choose_release_version(app);
    if let Some(rel) = app.release.as_mut() {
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

    if let Some(received) = &app.received_file {
        let reason = if received.reason == ReceivedReason::Installer {
            msg!(ReceivedInstaller)
        } else {
            msg!(ReceivedCopy)
        };
        app.status = AppStatus::Untracked;
        app.set_status_reason(reason);
        app.suggest_eligible = false;
        app.latest_version_raw = None;
        app.latest_version_display = None;
        return;
    }

    app.suggest_eligible = is_suggest_eligible(app);

    if matches!(app.management, ManagementChannel::Npm | ManagementChannel::Uv) {
        evaluate_package(app, min_release_age_days, now);
        return;
    }

    if app.system_package.as_ref().is_some_and(|p| !p.local || p.unfinished) {
        evaluate_system_package(app);
        return;
    }

    if is_windows_upgrade_tool(app) {
        app.status = AppStatus::Untracked;
        app.set_status_reason(msg!(WindowsUpgradeTool));
        app.suggest_eligible = false;
        app.latest_version_raw = None;
        app.latest_version_display = None;
        return;
    }

    // 새 버전은 다른 항목에 설치되어 있다. 이 항목을 최신이나 업데이트 대상으로 보여 주지 않는다.
    if let Some(newer) = app.superseded_by.clone().filter(|_| app.management == ManagementChannel::Unmanaged) {
        app.status = AppStatus::Untracked;
        app.set_status_reason(msg!(SupersededBySeparate, name = newer.name, version = newer.version.unwrap_or_else(|| "-".into())));
        app.suggest_eligible = false;
        app.latest_version_raw = None;
        app.latest_version_display = None;
        return;
    }

    // 1. GitHub 릴리스가 확인된 경우 우선 판정
    if let Some(rel) = &app.release {
        let latest_raw = rel.version_raw().to_string();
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
            VersionCompare::Equal | VersionCompare::Newer if unclear_release_version => {
                app.status = AppStatus::NeedsCheck;
                app.set_status_reason(msg!(ReleaseVersionFormatDiffers, installed = inst, latest = latest_disp));
            }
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
                    && doubt_winget_version(app, inst, wg_avail, now).is_none()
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
                } else if let Some(reason) = doubt_winget_version(app, inst, &wg_avail, now) {
                    app.status = AppStatus::NeedsCheck;
                    app.set_status_reason(reason);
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
        let package_reason = app.github.as_ref().and_then(|g| match &g.package {
            None if g.packages.len() > 1 => Some(msg!(TagPackageRequired, count = g.packages.len())),
            Some(package) if app.check_meta.checked_at.is_some() => {
                Some(msg!(TagPackageNoRelease, package = package))
            }
            _ => None,
        });
        app.set_status_reason(
            app.check_meta
                .error_message()
                .or(package_reason)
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
    } else if is_game_entry(app)
        && app.winget.as_ref().is_none_or(|w| w.confirmed_match.is_none())
    {
        app.status = AppStatus::Untracked;
        app.set_status_reason(msg!(GameLauncherItem));
    } else if let Some(err) = app.check_meta.error_message()
        && app.winget.as_ref().is_some_and(|w| w.checked_at.is_none() && w.confirmed_match.is_none())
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
        app.set_status_reason(if app.system_package.is_some() { msg!(LocalDebNoSource) } else { msg!(NoUpdateSource) });
    }
}

/// 배포판의 저장소는 새 버전이 나온 날을 알려 주지 않으므로 출시 대기를 적용하지 않는다.
fn evaluate_system_package(app: &mut AppEntry) {
    let Some(package) = app.system_package.clone() else {
        return;
    };
    let manager = package.manager.name();
    let target = package.target(app.installed_version_raw.as_deref());
    app.latest_version_raw = target.clone();
    app.latest_version_display = target.clone();
    let (status, reason) = if package.unfinished {
        (AppStatus::NeedsCheck, msg!(SystemPackageUnfinished))
    } else if let Some(target) = target {
        if is_skipped(app, &target, &target) {
            (AppStatus::Ignored, msg!(VersionSkipped, version = target))
        } else if package.held {
            (AppStatus::Ignored, msg!(SystemPackageHeld, manager = manager))
        } else if package.phased {
            (AppStatus::Recent, msg!(SystemPackagePhased))
        } else if package.waiting_for_close {
            (AppStatus::Outdated, msg!(SnapWaitingForClose))
        } else if package.auto_update {
            (AppStatus::Outdated, msg!(SnapUpdateAvailable))
        } else {
            (AppStatus::Outdated, msg!(SystemUpdateAvailable, manager = manager))
        }
    } else if package.lookup_error.is_some() {
        (AppStatus::NeedsCheck, msg!(SystemCheckFailed, manager = manager))
    } else if package.manager == SystemManager::Apt && package.index_time.is_none() {
        (AppStatus::NeedsCheck, msg!(AptIndexMissing))
    } else if package.manager != SystemManager::Apt && package.checked_at.is_none() {
        (AppStatus::NeedsCheck, msg!(SystemNotChecked, manager = manager))
    } else if package.held {
        (AppStatus::UpToDate, msg!(SystemUpToDateHeld, manager = manager))
    } else {
        (AppStatus::UpToDate, msg!(SystemUpToDate, manager = manager))
    };
    app.status = status;
    app.set_status_reason(reason);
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
        app.latest_version_raw = Some(rel.version_raw().to_string());
        app.latest_version_display = Some(rel.display_version.clone());
    } else if let Some(avail) = app.winget.as_ref().and_then(|w| w.available_version.clone()) {
        app.latest_version_display = Some(version::display_version(&avail));
        app.latest_version_raw = Some(avail);
    } else if let Some(target) = app.system_package.as_ref().and_then(|p| p.target(app.installed_version_raw.as_deref())) {
        app.latest_version_display = Some(target.clone());
        app.latest_version_raw = Some(target);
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
        total: apps.iter().filter(|a| a.received_file.is_none()).count(),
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
        received_files: 0,
        pinned: 0,
        pinned_outdated: 0,
    };
    for app in apps {
        if app.received_file.is_some() {
            s.received_files += 1;
            continue;
        }
        s.pinned += usize::from(app.pin.is_some());
        s.pinned_outdated += usize::from(app.status == AppStatus::Outdated && app.is_quietly_pinned());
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
pub(crate) mod tests {
    use super::*;
    use crate::message::MessageCode;
    use crate::model::{CheckMeta, LinkEvidence, ManagementChannel, ReleaseInfo, RepoLink, SourceKind};
    use chrono::Duration;

    /// WinRust 0.8.7처럼 백신이 실행 파일을 격리해 등록만 남은 프로그램
    #[test]
    fn an_app_without_its_files_is_not_offered_as_an_update() {
        use crate::detect::install_health::{InstallHealth, MissingFile, RegisteredFile};
        let status = |health: Option<InstallHealth>, available: Option<&str>| {
            let mut app = base_app(Some("0.8.7"));
            (app.github, app.release) = (None, None);
            app.winget = Some(crate::model::WingetInfo {
                package_id: "Acme.WinRust".into(),
                available_version: available.map(str::to_string),
                checked_at: Some(Utc::now().to_rfc3339()),
                ..Default::default()
            });
            app.install_health = health;
            evaluate_app(&mut app, 3, Utc::now());
            (app.status, app.status_reason_i18n.map(|m| m.code))
        };
        let health = |missing_files| {
            let missing = vec![MissingFile { role: RegisteredFile::DisplayIcon, path: r"C:\WinRust\WinRust.exe".into() }];
            Some(InstallHealth { missing_files, missing })
        };
        assert_eq!(status(health(true), Some("0.9.0")), (AppStatus::NeedsCheck, Some(MessageCode::InstallFilesMissing)));
        // 일부 파일만 없거나 새 버전이 없으면 상태를 바꾸지 않는다.
        assert_eq!(status(health(false), Some("0.9.0")).0, AppStatus::Outdated);
        assert_eq!(status(health(true), None).0, AppStatus::UpToDate);
    }

    pub(crate) fn base_app(installed: Option<&str>) -> AppEntry {
        AppEntry {
            pin: None,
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
                repo_id: None,
                repo_replaced: false,
                owner: "acme".into(),
                repo: "demo".into(),
                full_name: "acme/demo".into(),
                html_url: "https://github.com/acme/demo".into(),
                original_full_name: None,
                owner_changed: false,
                repo_renamed: false,
                archived: None,
                evidence: LinkEvidence::UserManual,
                package: None,
                packages: Vec::new(),
            }),
            release: None,
            candidates: Vec::new(),
            ignored: false,
            skipped_version: None,
            suggest_checked_at: None,
            earlier_result_at: None,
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
            version_evidence: None,
            downloads_file: None,
            received_file: None,
            received_copies: Vec::new(),
            system_package: None,
            itself: false,
            no_update_file: false,
            executable_version: None,
            installed_release: None,
            own_version: None,
            install_scope: Default::default(),
            install_health: None,
            superseded_by: None,
            winget_unlinked: false,
            unlinked_winget_id: None,
            other_winget: None,
            found_location: None,
            setup: None,
            check_meta: CheckMeta::default(),
        }
    }

    #[test]
    fn distinguishes_recent_from_outdated_by_min_age_days() {
        let now = Utc::now();
        let mut recent = base_app(Some("1.0.0"));
        recent.release = Some(ReleaseInfo {
            id: None,
            tag_name: "v1.2.0".into(),
            display_version: "1.2.0".into(),
            name: None,
            published_at: Some((now - Duration::days(1)).to_rfc3339()),
            age_days: None,
            prerelease: false,
            html_url: "https://github.com/acme/demo/releases/tag/v1.2.0".into(),
            release_notes: None,
            assets: vec![],
            file_version: None,
        });
        evaluate_app(&mut recent, 3, now);
        assert_eq!(recent.status, AppStatus::Recent);

        let mut outdated = base_app(Some("1.0.0"));
        outdated.release = Some(ReleaseInfo {
            id: None,
            tag_name: "v1.2.0".into(),
            display_version: "1.2.0".into(),
            name: None,
            published_at: Some((now - Duration::days(5)).to_rfc3339()),
            age_days: None,
            prerelease: false,
            html_url: "https://github.com/acme/demo/releases/tag/v1.2.0".into(),
            release_notes: None,
            assets: vec![],
            file_version: None,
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
            id: None,
            tag_name: "v1.2.0".into(),
            display_version: "1.2.0".into(),
            name: None,
            published_at: Some((now - Duration::days(10)).to_rfc3339()),
            age_days: None,
            prerelease: false,
            html_url: "https://github.com/acme/demo/releases/tag/v1.2.0".into(),
            release_notes: None,
            assets: vec![],
            file_version: None,
        });
        evaluate_app(&mut skipped, 3, now);
        assert_eq!(skipped.status, AppStatus::Ignored);

        let mut bad = base_app(Some("1.0.0"));
        bad.release = Some(ReleaseInfo {
            id: None,
            tag_name: "nightly-abc".into(),
            display_version: "nightly-abc".into(),
            name: None,
            published_at: Some((now - Duration::days(10)).to_rfc3339()),
            age_days: None,
            prerelease: false,
            html_url: "https://github.com/acme/demo/releases/tag/nightly-abc".into(),
            release_notes: None,
            assets: vec![],
            file_version: None,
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
            confirmed_match: None,
            ..Default::default()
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
        assert_eq!(game.status_reason, "게임 런처로 설치된 프로그램");
        let s = summarize(&[game.clone()]);
        assert_eq!(s.needs_check, 0);
        assert_eq!(s.untracked, 1);

        // 게임 항목에 사용자가 저장소를 연결하면 일반 추적 목록으로 이동
        game.github = Some(RepoLink {
            repo_id: None,
            repo_replaced: false,
            owner: "acme".into(),
            repo: "sample-game".into(),
            full_name: "acme/sample-game".into(),
            html_url: "https://github.com/acme/sample-game".into(),
            original_full_name: None,
            owner_changed: false,
            repo_renamed: false,
            archived: None,
            evidence: LinkEvidence::UserManual,
            package: None,
            packages: Vec::new(),
        });
        game.installed_version_raw = Some("1.0.0".into());
        game.release = Some(ReleaseInfo {
            id: None,
            tag_name: "v1.1.0".into(),
            display_version: "1.1.0".into(),
            name: None,
            published_at: Some((now - Duration::days(10)).to_rfc3339()),
            age_days: None,
            prerelease: false,
            html_url: "https://github.com/acme/sample-game/releases/tag/v1.1.0".into(),
            release_notes: None,
            assets: vec![],
            file_version: None,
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

    /// 이 운영체제에서 쓸 수 있는 단일 실행 파일의 이름
    fn single_file(stem: &str) -> String {
        if cfg!(windows) { format!("{stem}.exe") } else { format!("{stem}-linux-{}", std::env::consts::ARCH) }
    }

    fn release(tag: &str, files: &[&str]) -> ReleaseInfo {
        ReleaseInfo {
            id: None,
            tag_name: tag.into(),
            display_version: String::new(),
            name: None,
            published_at: Some((Utc::now() - Duration::days(30)).to_rfc3339()),
            age_days: None,
            prerelease: false,
            html_url: String::new(),
            release_notes: None,
            assets: files
                .iter()
                .map(|name| crate::model::ReleaseAsset {
                    id: None,
                    name: (*name).into(),
                    size: 1,
                    download_url: format!("https://github.com/acme/demo/releases/download/{tag}/{name}"),
                    digest: None,
                    content_type: None,
                })
                .collect(),
            file_version: None,
        }
    }

    fn confirmed(result: WingetMatch, available: Option<&str>) -> crate::model::WingetInfo {
        crate::model::WingetInfo {
            package_id: "Acme.Demo".into(),
            installed_version: Some("1.0.0".into()),
            available_version: available.map(Into::into),
            source: Some("winget".into()),
            local_identifier: None,
            installed_scope: None,
            installer_category: None,
            confirmed_match: Some(result),
            ..Default::default()
        }
    }

    #[test]
    fn compares_package_tag_by_version_only() {
        for (installed, expected) in [("0.3.52", AppStatus::UpToDate), ("0.3.40", AppStatus::Outdated)] {
            let mut app = base_app(Some(installed));
            app.release = Some(release("@acme/cli@0.3.52", &[]));
            evaluate_app(&mut app, 3, Utc::now());
            assert_eq!(app.status, expected);
            assert_eq!(app.latest_version_display.as_deref(), Some("0.3.52"));
        }
    }

    #[test]
    fn asks_for_a_package_when_the_repo_has_several() {
        let mut app = base_app(Some("1.0.0"));
        let link = app.github.as_mut().unwrap();
        link.packages = vec!["@acme/cli".into(), "@acme/web".into()];
        evaluate_app(&mut app, 3, Utc::now());
        assert_eq!(app.status, AppStatus::NeedsCheck);
        assert_eq!(app.status_reason_i18n.as_ref().unwrap().code, crate::message::MessageCode::TagPackageRequired);

        // 고른 패키지의 릴리스를 찾지 못하면 최신으로 표시하지 않는다.
        app.github.as_mut().unwrap().package = Some("@acme/old".into());
        app.check_meta.checked_at = Some(Utc::now().to_rfc3339());
        evaluate_app(&mut app, 3, Utc::now());
        assert_eq!(app.status, AppStatus::NeedsCheck);
        assert_eq!(app.status_reason_i18n.as_ref().unwrap().code, crate::message::MessageCode::TagPackageNoRelease);
    }

    /// 직접 연결한 저장소의 최신이 설치된 1.1.5인데, winget이 같은 등록에 다른 제작자의 2.1.4를 이어 둔 프로그램
    #[test]
    fn a_repo_the_user_linked_wins_over_another_makers_winget_package() {
        let judge = |latest: Option<&str>, change: &dyn Fn(&mut AppEntry)| {
            let mut app = base_app(Some("1.1.5"));
            app.registry_arp_id = Some(r"ARP\User\X64\{11111111-2222-3333-4444-555555555555}_is1".into());
            app.sources = vec![SourceKind::Registry, SourceKind::Winget];
            app.release = latest.map(|tag| release(tag, &[]));
            app.winget = Some(crate::model::WingetInfo {
                package_id: "OtherMaker.Demo".into(),
                installed_version: Some("1.1.5".into()),
                available_version: Some("2.1.4".into()),
                found_by_id: Some(true),
                ..Default::default()
            });
            change(&mut app);
            evaluate_app(&mut app, 3, Utc::now());
            app
        };
        let own = judge(Some("v1.1.5"), &|_| ());
        assert_eq!((own.status, own.latest_version_display.as_deref()), (AppStatus::UpToDate, Some("1.1.5")));
        assert_eq!((own.management, own.winget.is_none()), (ManagementChannel::Github, true));
        assert_eq!(own.other_winget.as_ref().unwrap().package_id, "OtherMaker.Demo");

        // 새 버전이 있을 때도 winget이 아니라 그 저장소에서 받는다. 릴리스를 아직 읽지 못했으면 winget의 버전으로 채우지 않는다.
        let newer = judge(Some("v1.2.0"), &|_| ());
        assert_eq!((newer.status, newer.latest_version_display.as_deref()), (AppStatus::Outdated, Some("1.2.0")));
        assert_eq!(runner::choose_update_method(&newer).unwrap(), UpdateMethod::GithubInstaller);
        let unread = judge(None, &|_| ());
        assert_eq!((unread.status, unread.latest_version_raw), (AppStatus::NeedsCheck, None));

        // 제작자가 같거나, winget이 그 저장소에서 받거나, 사용자가 ID를 확정했거나, 저장소를 자동으로 찾은 것이면 지금처럼 함께 쓴다.
        let both: [&dyn Fn(&mut AppEntry); 4] = [
            &|a| a.winget.as_mut().unwrap().package_id = "Acme.Demo".into(),
            &|a| a.winget.as_mut().unwrap().installer_repo = Some("acme/demo".into()),
            &|a| a.winget.as_mut().unwrap().confirmed_match = Some(WingetMatch::Matched),
            &|a| a.github.as_mut().unwrap().evidence = LinkEvidence::RegistryUrl { field: "URLInfoAbout".into(), url: "https://github.com/acme/demo".into() },
        ];
        for (at, change) in both.into_iter().enumerate() {
            let app = judge(Some("v1.1.5"), change);
            assert_eq!((app.status, app.latest_version_display.as_deref(), app.management), (AppStatus::Outdated, Some("2.1.4"), ManagementChannel::Both), "{at}");
            assert!(app.other_winget.is_none(), "{at}");
            assert_eq!(runner::choose_update_method(&app).unwrap(), UpdateMethod::Winget, "{at}");
        }
        // 복제한 저장소는 이름이 같으므로 이름만 같은 것은 근거가 아니다. 저장소 연결을 끊으면 winget을 다시 쓴다.
        let copied = judge(Some("v1.1.5"), &|a| a.winget.as_mut().unwrap().installer_repo = Some("othermaker/demo".into()));
        assert_eq!(copied.management, ManagementChannel::Github);
        let mut unlinked = copied;
        (unlinked.github, unlinked.release) = (None, None);
        evaluate_app(&mut unlinked, 3, Utc::now());
        assert_eq!((unlinked.management, unlinked.latest_version_display.as_deref()), (ManagementChannel::Winget, Some("2.1.4")));
    }

    #[test]
    fn shows_when_a_release_or_package_result_is_an_earlier_one() {
        let at = "2026-12-26T00:00:00Z";
        let mut app = base_app(Some("1.0.0"));
        app.release = Some(release("v1.0.0", &[]));
        app.check_meta.checked_at = Some(at.into());
        evaluate_app(&mut app, 3, Utc::now());
        assert_eq!((app.status, app.earlier_result_at.as_deref()), (AppStatus::UpToDate, None));
        app.check_meta.set_error(Some(Message::external("timeout")));
        evaluate_app(&mut app, 3, Utc::now());
        assert_eq!((app.status, app.earlier_result_at.as_deref()), (AppStatus::UpToDate, Some(at)));
        // 상태를 winget의 새 결과로 정했으면 GitHub를 확인하지 못한 것과 관계없다.
        app.winget = Some(crate::model::WingetInfo { package_id: "Acme.Demo".into(), available_version: Some("2.0.0".into()), checked_at: Some(at.into()), ..Default::default() });
        evaluate_app(&mut app, 3, Utc::now());
        assert_eq!((app.status, app.earlier_result_at.as_deref()), (AppStatus::Outdated, None));

        for manager in ["npm", "uv"] {
            let mut tool = base_app(Some("1.0.0"));
            (tool.github, tool.winget) = (None, None);
            tool.package = Some(serde_json::from_value(serde_json::json!({
                "manager": manager, "name": "tool", "origin": "public_registry", "latest_version": "1.0.0",
                "published_at": null, "age_days": null, "checked_at": at, "lookup_error": "timeout",
                "update_command": null, "command_unavailable": null, "command_parts": []
            })).unwrap());
            evaluate_app(&mut tool, 3, Utc::now());
            assert_eq!((tool.status, tool.earlier_result_at.as_deref()), (AppStatus::UpToDate, Some(at)), "{manager}");
            tool.package.as_mut().unwrap().latest_version = None;
            evaluate_app(&mut tool, 3, Utc::now());
            assert_eq!((tool.status, tool.earlier_result_at), (AppStatus::NeedsCheck, None), "{manager}");
        }
    }

    #[test]
    fn compares_build_number_with_the_release_file_version() {
        let check = |tag: &str, file: &str| {
            let mut app = base_app(Some("8.0.5604"));
            app.release = Some(release(tag, &[file]));
            evaluate_app(&mut app, 3, Utc::now());
            (app.status, app.latest_version_display.unwrap_or_default())
        };
        assert_eq!(check("v8.0.5", &single_file("Demo-8.0.5604")), (AppStatus::UpToDate, "8.0.5604".into()));
        // 태그만 보면 8.0.6이 8.0.5604보다 낮아 새 버전을 놓친다.
        assert_eq!(check("v8.0.6", &single_file("Demo-8.0.6012")), (AppStatus::Outdated, "8.0.6012".into()));
        assert_eq!(check("v8.0.6", &single_file("Demo-8.0.6.6012")).0, AppStatus::NeedsCheck);
        // 파일 이름에 버전이 없으면 기존처럼 태그로 비교한다.
        assert_eq!(check("v8.1.0", &single_file("Demo")), (AppStatus::Outdated, "8.1.0".into()));
    }

    #[test]
    fn never_calls_a_confirmed_winget_id_up_to_date_unless_it_matches() {
        let status = |result, available, with_release: bool| {
            let mut app = base_app(Some("1.0.0"));
            app.github = None;
            if with_release {
                app.github = base_app(None).github;
                app.release = Some(release("v1.0.0", &[]));
            }
            app.winget = Some(confirmed(result, available));
            evaluate_app(&mut app, 3, Utc::now());
            app.status
        };
        assert_eq!(status(WingetMatch::Matched, None, false), AppStatus::UpToDate);
        assert_eq!(status(WingetMatch::Matched, Some("1.1.0"), false), AppStatus::Outdated);
        assert_eq!(status(WingetMatch::NotMatched, None, false), AppStatus::NeedsCheck);
        assert_eq!(status(WingetMatch::NotMatched, None, true), AppStatus::NeedsCheck);
        assert_eq!(status(WingetMatch::CheckFailed, None, false), AppStatus::NeedsCheck);
        // GitHub 릴리스로 최신임을 확인했으면 winget 조회 실패만으로 바꾸지 않는다.
        assert_eq!(status(WingetMatch::CheckFailed, None, true), AppStatus::UpToDate);
    }

    #[test]
    fn keeps_received_files_out_of_updates_and_counts() {
        let mut app = base_app(Some("1.0.0"));
        app.release = Some(release("v2.0.0", &[]));
        app.received_file = Some(crate::model::ReceivedFile {
            reason: ReceivedReason::SameRepo,
            program_id: Some("used".into()),
        });
        evaluate_app(&mut app, 3, Utc::now());
        assert_eq!(app.status, AppStatus::Untracked);
        assert_eq!(app.latest_version_display, None);
        let summary = summarize(&[app]);
        assert_eq!((summary.total, summary.outdated, summary.untracked, summary.received_files), (0, 0, 0, 1));
    }

    #[test]
    fn marks_new_release_without_a_usable_file() {
        let check = |files: &[&str]| {
            let mut app = base_app(Some("1.0.0"));
            app.release = Some(release("v2.0.0", files));
            evaluate_app(&mut app, 3, Utc::now());
            (app.status, app.no_update_file)
        };
        assert_eq!(check(&[&single_file("Demo-2.0.0-setup")]), (AppStatus::Outdated, false));
        assert_eq!(check(&["demo-2.0.0-macos.dmg", if cfg!(windows) { "demo-2.0.0.tar.gz" } else { "demo-2.0.0-win-x64.zip" }]), (AppStatus::Outdated, true));
        assert_eq!(check(&[]), (AppStatus::Outdated, true));
    }

    #[test]
    fn uses_the_executable_version_when_registration_is_stale() {
        use crate::message::MessageCode;
        let winget = |installed: &str, latest: &str, file: &str, same_product: bool| {
            let mut app = base_app(Some(installed));
            app.github = None;
            app.winget = Some(crate::model::WingetInfo {
                confirmed_match: None,
                ..confirmed(WingetMatch::Matched, Some(latest))
            });
            app.executable_path = Some(r"D:\Games\Sample\sample_launcher.exe".into());
            app.executable_version = Some(crate::model::ExecutableVersion { version: file.into(), same_product });
            evaluate_app(&mut app, 3, Utc::now());
            app
        };
        let updated = winget("0.0.0.74", "0.0.6.212", "0.0.6.903", true);
        assert_eq!(updated.status, AppStatus::UpToDate);
        let reason = updated.status_reason_i18n.as_ref().unwrap();
        assert_eq!(reason.code, MessageCode::ExecutableUpToDate);
        for part in ["sample_launcher.exe", "0.0.0.74", "0.0.6.212", "0.0.6.903"] {
            assert!(updated.status_reason.contains(part), "{}", updated.status_reason);
        }
        // 설치 정보의 값은 업데이트 계획과 보안 판정이 쓰므로 바꾸지 않는다.
        assert_eq!(updated.installed_version_raw.as_deref(), Some("0.0.0.74"));
        assert_eq!(updated.latest_version_raw.as_deref(), Some("0.0.6.212"));

        let unclear = winget("0.0.0.74", "0.0.6.212", "0.0.6.903", false);
        assert_eq!(unclear.status, AppStatus::NeedsCheck);
        assert_eq!(unclear.status_reason_i18n.unwrap().code, MessageCode::ExecutableVersionUnclear);
        assert_eq!(winget("0.15.6", "0.18.2", "1.0.0.0", true).status, AppStatus::Outdated);
        assert_eq!(winget("0.0.0.74", "0.0.6.212", "0.0.5.1", true).status, AppStatus::Outdated);

        // GitHub 릴리스와 최근 출시에도 같은 기준을 쓰고, 건너뛴 버전과 무시는 그대로 둔다.
        let github = |change: fn(&mut AppEntry)| {
            let mut app = base_app(Some("1.0.0"));
            app.release = Some(release("v1.4.0", &[]));
            app.executable_path = Some(r"C:\Apps\Demo\demo.exe".into());
            app.executable_version = Some(crate::model::ExecutableVersion { version: "1.4.0.0".into(), same_product: true });
            change(&mut app);
            evaluate_app(&mut app, 3, Utc::now());
            app.status
        };
        assert_eq!(github(|_| ()), AppStatus::UpToDate);
        assert_eq!(
            github(|a| a.release.as_mut().unwrap().published_at = Some(Utc::now().to_rfc3339())),
            AppStatus::UpToDate
        );
        assert_eq!(github(|a| a.ignored = true), AppStatus::Ignored);
        assert_eq!(github(|a| a.skipped_version = Some("1.4.0".into())), AppStatus::Ignored);
    }

    #[test]
    fn a_version_that_did_not_change_after_a_clean_install_is_doubted() {
        let mut app = base_app(Some("1.1.2"));
        (app.github, app.management) = (None, ManagementChannel::Winget);
        app.winget = Some(crate::model::WingetInfo {
            package_id: "Acme.Demo".into(),
            installed_version: Some("1.1.2".into()),
            available_version: Some("2.1.4".into()),
            ..Default::default()
        });
        let record = |edit: &dyn Fn(&mut serde_json::Value)| {
            let mut value = serde_json::json!({
                "history_id": "h", "app_id": "demo-12345678", "app_name": "Demo", "timestamp": "2026-12-26T00:00:00Z", "method": "winget",
                "from_version": "1.1.2", "to_version": "2.1.4", "artifact_name": "Acme.Demo", "sha256": null,
                "outcome": "needs_verification", "message": "", "next_action": null, "backup_id": null, "can_rollback": false,
                "install_state": "kept", "exit_code": 0, "version_after": "1.1.2", "target_version": "2.1.4"
            });
            edit(&mut value);
            serde_json::from_value::<HistoryRecord>(value).unwrap()
        };
        let mut status = |history: Vec<HistoryRecord>| {
            mark_unchanged(std::slice::from_mut(&mut app), &history);
            evaluate_app(&mut app, 3, Utc::now());
            app.status
        };
        assert_eq!(status(vec![record(&|_| {})]), AppStatus::NeedsCheck);
        // 실패했거나 다른 버전을 설치한 기록으로는 숨기지 않는다.
        assert_eq!(status(vec![record(&|r| r["exit_code"] = serde_json::json!(-1978335226))]), AppStatus::Outdated);
        assert_eq!(status(vec![record(&|r| r["target_version"] = serde_json::json!("2.1.3"))]), AppStatus::Outdated);
        assert_eq!(status(vec![record(&|r| r["version_after"] = serde_json::json!("1.1.1"))]), AppStatus::Outdated);
        assert_eq!(status(vec![]), AppStatus::Outdated);
    }

    /// 번호가 연도와 달처럼 보여도 일반 번호일 수 있으므로 정상 업데이트를 숨기지 않는다.
    #[test]
    fn ordinary_numbers_that_look_like_a_month_are_not_doubted() {
        let mut app = base_app(None);
        (app.github, app.management) = (None, ManagementChannel::Winget);
        for (installed, available, released, status) in [
            ("29.1.3", "30.0.0", "2026-12-01", AppStatus::Outdated),
            ("26.1.0", "27.0.0", "2025-12-20", AppStatus::Outdated),
            ("29.1.3", "100.0.0", "2026-12-01", AppStatus::Outdated),
            ("26.13.1", "160.0.1", "2026-11-13", AppStatus::Outdated),
            ("26.12.0", "2026.12.1", "2026-11-28", AppStatus::Outdated),
            ("26.12.154.2", "160.0.8193.0", "2026-12-05", AppStatus::Outdated),
            ("26.12.154.2", "160.0.8193.0", "2026-11-13", AppStatus::NeedsCheck),
        ] {
            app.installed_version_raw = Some(installed.into());
            app.winget = Some(crate::model::WingetInfo {
                package_id: "Acme.Demo".into(),
                available_version: Some(available.into()),
                installer: serde_json::from_value(serde_json::json!({ "scope_support": "listed", "released": released })).unwrap(),
                ..Default::default()
            });
            evaluate_app(&mut app, 3, "2026-12-26T00:00:00Z".parse().unwrap());
            assert_eq!(app.status, status, "{installed} {available} {released}");
        }
    }
}
