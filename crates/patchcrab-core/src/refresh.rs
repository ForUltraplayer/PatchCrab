//! @file refresh.rs
//! @brief 설치된 프로그램을 다시 읽고 이전 확인 결과 · 설정 · ID를 이어 붙임
//!
//! 업데이트하면 제거 목록의 이름과 등록 키가 바뀔 수 있다(이름에 버전이 들어감, MSI에서 EXE로 바뀜).
//! 키를 기준으로 저장하는 저장소 연결 · 메모 · 무시 같은 설정이 끊기지 않도록 새 키로 옮긴다.

use crate::detect::merge::apply_config_overrides;
use crate::detect::registry::{self, RegistryRawEntry};
use crate::installed_release::InstalledReleaseStore;
use crate::message::{Message, MessageCode};
use crate::model::{AppConfig, AppEntry, InventorySnapshot, PackageManager, PackageOrigin, SourceKind, SystemManager, WingetInfo, WingetMatch};
use crate::origin::{self, OriginRecordStore};
use crate::security::cache::SecurityCacheStore;
use crate::state::{AppPaths, InventoryStore};
use crate::update::HistoryStore;
use crate::update::install_state::{Registered, find_registered};
use crate::{detect, PatchCrabError, Result, dedup_warnings, edit_config, load_config, same_repo, security, sort_apps, upsert_description};
use chrono::{DateTime, Utc};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// 새 버전은 조회하지 않고 설치 상태만 다시 읽어 저장한다. 업데이트를 실행한 뒤에 쓴다.
/// 파일이 바뀌었을 수 있는 `attempted` 항목만 서명을 다시 읽고, 나머지는 이전 결과를 쓴다.
pub async fn refresh_inventory(paths: &AppPaths, attempted: &[String]) -> Result<InventorySnapshot> {
    let store = InventoryStore::new(paths.inventory_path());
    let previous = store.load()?.ok_or_else(|| PatchCrabError::InvalidInput(msg!(ScanRequired)))?;
    let mut config = load_config(paths)?;
    let (checked_at, warnings) = (previous.checked_at.clone(), previous.warnings_i18n.clone());
    let now = Utc::now();
    let (mut snapshot, scan_warnings, moves) = rescan(paths, &mut config, previous, now, false).await?;
    let origin_store = OriginRecordStore::new(paths.origin_records_path());
    let mut loaded = origin_store.load_or_recover_for_write(now);
    for app in snapshot.apps.iter_mut().filter(|a| attempted.contains(&a.id)) {
        app.signature = None;
        origin::populate_signatures_with_cache(std::slice::from_mut(app), &mut loaded.data.signature_cache, false);
    }
    if loaded.can_save {
        // 저장하지 못하면 다음 확인 때 서명을 다시 읽을 뿐이다.
        let _ = origin_store.save(&loaded.data);
    }
    let security_cache = SecurityCacheStore::new(paths.security_cache_path()).load();
    let history = HistoryStore::new(paths.history_path()).load().unwrap_or_default();
    crate::status::mark_unchanged(&mut snapshot.apps, &history);
    InstalledReleaseStore::new(paths.installed_releases_path()).apply(&mut snapshot.apps, &history, now, registry::written_at, &chrono::Local);
    crate::detect::portable_entry::mark_modified(&mut snapshot.apps, &crate::detect::portable_entry::read);
    for app in &mut snapshot.apps {
        app.origin = origin::compute_origin_summary(app);
        security::refresh_app(app, &security_cache, config.min_release_age_days, now);
    }
    sort_apps(&mut snapshot.apps);
    snapshot.checked_at = checked_at;
    snapshot.warnings_i18n = dedup_warnings(warnings.into_iter().chain(scan_warnings).collect());
    snapshot.warnings = snapshot.warnings_i18n.iter().map(Message::to_string).collect();
    crate::save_scanned(paths, &mut snapshot, &config, &moves)?;
    Ok(snapshot)
}

/// 다시 탐지한 목록에 이전 목록의 확인 결과를 이어 붙인다. 등록 키가 바뀐 프로그램은 설정도 새 키로 옮긴다.
/// 저장할 때 [`crate::save_scanned`]에 넘기도록 바뀐 키의 목록을 함께 돌려준다.
pub async fn rescan(
    paths: &AppPaths,
    config: &mut AppConfig,
    previous: InventorySnapshot,
    now: DateTime<Utc>,
    read_files: bool,
) -> Result<(InventorySnapshot, Vec<Message>, Vec<(String, String)>)> {
    let mut renames = find_renames(&previous.apps, &registry::scan_registry());
    save_moves(paths, config, &renames, now)?;
    let (mut snapshot, warnings) = crate::scan_inventory_with(paths, config, now, read_files).await;
    let by_id = find_moves_by_id(&previous.apps, &renames, &snapshot.apps);
    if !by_id.is_empty() {
        save_moves(paths, config, &by_id, now)?;
        let moved: HashSet<&str> = by_id.iter().map(|(_, new)| new.as_str()).collect();
        for app in snapshot.apps.iter_mut().filter(|a| moved.contains(a.canonical_key.as_str())) {
            apply_config_overrides(app, config);
        }
        renames.extend(by_id);
    }
    carry_over(&mut snapshot, previous, &renames);
    // 상태는 이어받기 전에 정한 것이므로 다시 정한다.
    let history = HistoryStore::new(paths.history_path()).load().unwrap_or_default();
    // 기록은 이어받은 ID로 적혀 있다.
    detect::superseded::mark(&mut snapshot.apps, &history, config);
    crate::status::mark_unchanged(&mut snapshot.apps, &history);
    InstalledReleaseStore::new(paths.installed_releases_path()).apply(&mut snapshot.apps, &history, now, registry::written_at, &chrono::Local);
    let security_cache = SecurityCacheStore::new(paths.security_cache_path()).load();
    for app in &mut snapshot.apps {
        app.origin = origin::compute_origin_summary(app);
        security::refresh_app(app, &security_cache, config.min_release_age_days, now);
    }
    // 이어받은 업데이트 방식과 최신 버전도 영향 판정에 쓴다.
    crate::finish_judgements(&mut snapshot.apps, config);
    sort_apps(&mut snapshot.apps);
    Ok((snapshot, warnings, renames))
}

/// 시작할 때 읽은 `config`가 아니라 지금 저장된 설정에서 옮긴다. 그사이 기록한 내용을 덮어쓰지 않는다.
fn save_moves(paths: &AppPaths, config: &mut AppConfig, moves: &[(String, String)], now: DateTime<Utc>) -> Result<()> {
    if moves.is_empty() {
        return Ok(());
    }
    let mut latest = edit_config(paths, false)?;
    if move_settings(&mut latest, moves) {
        latest.write()?;
    }
    config.clone_from(&latest);
    drop(latest);
    // 옮기지 못하면 설치한 릴리스를 업데이트 기록으로 다시 판단한다.
    let _ = InstalledReleaseStore::new(paths.installed_releases_path()).move_keys(moves);
    let origin_store = OriginRecordStore::new(paths.origin_records_path());
    let mut loaded = origin_store.load_or_recover_for_write(now);
    if loaded.can_save {
        for (old, new) in moves {
            move_entry(&mut loaded.data.first_seen_apps, old, new);
        }
        // 처음 발견한 시각만 새로 기록될 뿐이므로 저장하지 못해도 계속한다.
        let _ = origin_store.save(&loaded.data);
    }
    Ok(())
}

/// 제거 목록만으로 이어지지 않은 프로그램을 winget 패키지 ID로 잇는다.
/// 설치 파일이 스토어 형식(MSIX)으로 바뀌어 제거 목록에서 빠지거나, 게시자 이름이 달라진 때이다.
/// 같은 ID가 없어진 쪽과 새로 생긴 쪽에 하나씩만 있을 때 이어진 것으로 본다.
fn find_moves_by_id(previous: &[AppEntry], renames: &[(String, String)], current: &[AppEntry]) -> Vec<(String, String)> {
    let renamed: HashSet<&str> = renames.iter().map(|(old, _)| old.as_str()).collect();
    let taken: HashSet<&str> = renames.iter().map(|(_, new)| new.as_str()).collect();
    let keys = |apps: &[AppEntry]| apps.iter().map(|a| a.canonical_key.clone()).collect::<HashSet<_>>();
    let (before, after) = (keys(previous), keys(current));
    let id = |app: &AppEntry| {
        let winget = app.listed_winget().filter(|w| !matches!(w.confirmed_match, Some(m) if m != WingetMatch::Matched))?;
        Some(winget.package_id.to_ascii_lowercase()).filter(|id| !id.is_empty())
    };
    let gone: Vec<_> = previous
        .iter()
        .filter(|a| !after.contains(&a.canonical_key) && !renamed.contains(a.canonical_key.as_str()))
        .filter_map(|a| Some((id(a)?, &a.canonical_key)))
        .collect();
    let new: Vec<_> = current
        .iter()
        .filter(|a| !before.contains(&a.canonical_key) && !taken.contains(a.canonical_key.as_str()))
        .filter_map(|a| Some((id(a)?, &a.canonical_key)))
        .collect();
    let only = |list: &[(String, &String)], id: &String| list.iter().filter(|(other, _)| other == id).count() == 1;
    gone.iter()
        .filter(|(id, _)| only(&gone, id) && only(&new, id))
        .filter_map(|(id, old)| Some((old.to_string(), new.iter().find(|(other, _)| other == id)?.1.clone())))
        .collect()
}

/// 등록 키가 바뀐 프로그램의 (이전 키, 새 키). 이어지는 등록이 하나로 정해질 때만 넣는다.
fn find_renames(previous: &[AppEntry], entries: &[RegistryRawEntry]) -> Vec<(String, String)> {
    let known: HashSet<String> =
        previous.iter().filter_map(|a| a.registry_arp_id.as_deref()).map(str::to_ascii_lowercase).collect();
    let found: Vec<_> = previous
        .iter()
        .filter(|app| app.registry_arp_id.is_some())
        .filter_map(|app| match find_registered(app, &known, entries) {
            Registered::Replaced(entry) => {
                Some((app.canonical_key.clone(), format!("reg:{}", entry.arp_id.to_ascii_lowercase())))
            }
            _ => None,
        })
        .collect();
    // 두 등록이 하나로 합쳐졌으면 어느 쪽 설정을 쓸지 정할 수 없다.
    let shared = |key: &String| found.iter().filter(|(_, new)| new == key).count() > 1;
    found.iter().filter(|(_, new)| !shared(new)).cloned().collect()
}

fn move_entry<V>(map: &mut BTreeMap<String, V>, old: &str, new: &str) -> bool {
    if map.contains_key(new) {
        return false;
    }
    match map.remove(old) {
        Some(value) => map.insert(new.to_string(), value).is_none(),
        None => false,
    }
}

fn move_member(set: &mut BTreeSet<String>, old: &str, new: &str) -> bool {
    let had = set.remove(old);
    if had {
        set.insert(new.to_string());
    }
    had
}

/// 새 키에 이미 설정이 있으면 덮어쓰지 않는다. 바꾼 것이 있으면 참을 돌려준다.
pub(crate) fn move_settings(config: &mut AppConfig, renames: &[(String, String)]) -> bool {
    renames.iter().fold(false, |changed, (old, new)| {
        // 새 등록에서 연결하거나 연결을 끊었으면 그 결정을 따르고, 이전 등록의 연결에 관한 설정은 옮기지 않는다.
        let winget_decided = config.winget_ids.contains_key(new) || config.unlinked_winget.contains(new);
        let decided = config.links.contains_key(new) || config.unlinked.contains(new);
        let moved = [
            !decided && move_entry(&mut config.links, old, new),
            !decided && move_entry(&mut config.link_packages, old, new),
            !decided && move_member(&mut config.unlinked, old, new),
            move_entry(&mut config.skipped_versions, old, new),
            move_entry(&mut config.risk_overrides, old, new),
            move_entry(&mut config.notes, old, new),
            move_entry(&mut config.setups, old, new),
            move_entry(&mut config.pinned_versions, old, new),
            !winget_decided && move_entry(&mut config.winget_ids, old, new),
            !winget_decided && move_member(&mut config.unlinked_winget, old, new),
            move_member(&mut config.ignored, old, new),
            move_member(&mut config.protected, old, new),
            move_member(&mut config.origin_hidden, old, new),
            move_member(&mut config.received_shown, old, new),
        ];
        changed || moved.contains(&true)
    })
}

/// 캐시나 요청 한도 때문에 다시 조회하지 못해도 마지막 결과를 잃지 않게 한다. 백업과 기록이 가리키는 ID도 유지한다.
fn carry_over(snapshot: &mut InventorySnapshot, previous: InventorySnapshot, renames: &[(String, String)]) {
    let new_key: HashMap<&str, &str> = renames.iter().map(|(old, new)| (old.as_str(), new.as_str())).collect();
    let mut old_apps: HashMap<String, AppEntry> = previous
        .apps
        .into_iter()
        .map(|a| (new_key.get(a.canonical_key.as_str()).map_or(a.canonical_key.clone(), |k| k.to_string()), a))
        .collect();
    // 새 버전 목록만 읽지 못했으면 설치 목록은 이번 것이 맞으므로, 거기에 없는 프로그램은 제거된 것이다.
    let winget_list_failed = snapshot.winget_error_i18n.as_ref().is_some_and(|e| e.code != MessageCode::WingetUpgradeListFailed);
    // 이전 형식의 목록에는 프로그램마다 winget을 읽은 시각이 없다. winget을 정상으로 읽었으면 목록을 만든 시각이 그 시각이다.
    let listed_at = previous.winget_error.is_none().then(|| previous.scanned_at.clone());
    let failed_tools: Vec<PackageManager> = snapshot.tool_scan_errors.iter().map(|e| e.manager).collect();
    let failed_systems: Vec<SystemManager> = snapshot.system_scan_errors.iter().map(|e| e.manager).collect();
    let mut used_ids: HashSet<String> = snapshot.apps.iter().map(|a| a.id.clone()).collect();
    for app in &mut snapshot.apps {
        let Some(old) = old_apps.remove(&app.canonical_key) else {
            continue;
        };
        if app.id != old.id && used_ids.insert(old.id.clone()) {
            app.id = old.id.clone();
        }
        if app.release.is_none() && same_repo(&app.github, &old.github) {
            app.release = old.release.clone();
            app.check_meta = old.check_meta.clone();
        }
        if app.signature.is_none() {
            app.signature = old.signature.clone();
        }
        carry_package(app, &old);
        carry_system_package(app, &old);
        if app.descriptions.is_empty() {
            for desc in &old.descriptions {
                let same_gh = desc.source == "github_repo_description" && same_repo(&app.github, &old.github);
                let same_wg = desc.source == "winget_package_description"
                    && app.winget.as_ref().map(|w| w.package_id.as_str())
                        == old.winget.as_ref().map(|w| w.package_id.as_str());
                if same_gh || same_wg {
                    upsert_description(&mut app.descriptions, desc.clone());
                }
            }
        }
        let repo_kept = same_repo(&app.github, &old.github);
        if let (Some(curr_gh), Some(old_gh)) = (&mut app.github, &old.github) {
            if repo_kept {
                if curr_gh.archived.is_none() {
                    curr_gh.archived = old_gh.archived;
                }
                if curr_gh.packages.is_empty() {
                    curr_gh.packages = old_gh.packages.clone();
                }
                curr_gh.repo_id = old_gh.repo_id.or(curr_gh.repo_id);
                curr_gh.repo_replaced = old_gh.repo_replaced;
            }
            if curr_gh.evidence == old_gh.evidence && (old_gh.owner_changed || old_gh.repo_renamed) {
                curr_gh.owner = old_gh.owner.clone();
                curr_gh.repo = old_gh.repo.clone();
                curr_gh.full_name = old_gh.full_name.clone();
                curr_gh.html_url = old_gh.html_url.clone();
                curr_gh.original_full_name = old_gh.original_full_name.clone();
                curr_gh.owner_changed = old_gh.owner_changed;
                curr_gh.repo_renamed = old_gh.repo_renamed;
            }
        }
        if app.github.is_none() {
            if app.candidates.is_empty() {
                app.candidates = old.candidates.clone();
            }
            if app.suggest_checked_at.is_none() {
                app.suggest_checked_at = old.suggest_checked_at.clone();
            }
        }
        let installed = app.installed_version_raw.clone();
        if let (Some(curr), Some(old_winget)) = (app.listed_winget_mut(), old.listed_winget())
            && curr.package_id == old_winget.package_id
        {
            if curr.lookup_failed {
                *curr = earlier_winget(curr, old_winget, &old.installed_version_raw, &installed, &listed_at);
            }
            curr.installer_repo = curr.installer_repo.take().or_else(|| old_winget.installer_repo.clone());
            if curr.available_version == old_winget.available_version
                && curr.installed_version == old_winget.installed_version
            {
                curr.upgrade_behavior = curr.upgrade_behavior.or(old_winget.upgrade_behavior);
                curr.installer = curr.installer.or(old_winget.installer);
                if curr.installer_locales.is_empty() {
                    curr.installer_locales = old_winget.installer_locales.clone();
                }
                curr.found_by_id = curr.found_by_id.or(old_winget.found_by_id);
            }
        }
        if app.winget_unlinked && app.unlinked_winget_id.is_none() {
            app.unlinked_winget_id = old.unlinked_winget_id.clone();
        }
        if winget_list_failed
            && app.listed_winget().is_none()
            && !app.winget_unlinked
            && let Some(before) = old.listed_winget().filter(|w| w.confirmed_match.is_none())
        {
            app.winget = Some(earlier_winget(before, before, &old.installed_version_raw, &app.installed_version_raw, &listed_at));
            if app.github.is_none() {
                app.check_meta.set_error(snapshot.winget_error_i18n.clone());
            }
        }
    }
    for mut old in old_apps.into_values() {
        if used_ids.contains(&old.id) {
            continue;
        }
        // 제거 목록은 다시 읽었으므로, winget에만 나오는 프로그램만 유지한다.
        // 스토어 프로그램에는 winget이 알려 준 `MSIX\...` 식별자가 있으므로 식별자가 있는지로 가리지 않는다.
        let in_registry = old.sources.contains(&SourceKind::Registry);
        let winget_only = old.winget.as_ref().filter(|w| winget_list_failed && !in_registry && w.confirmed_match.is_none());
        if let Some(before) = winget_only {
            let version = &old.installed_version_raw;
            old.winget = Some(earlier_winget(before, before, version, version, &listed_at));
            if old.github.is_none() {
                old.check_meta.set_error(snapshot.winget_error_i18n.clone());
            }
            snapshot.apps.push(old);
        } else if old.package.as_ref().is_some_and(|p| failed_tools.contains(&p.manager))
            || old.system_package.as_ref().is_some_and(|p| failed_systems.contains(&p.manager))
        {
            // 목록 조회만 실패했으므로 마지막으로 확인한 도구를 유지한다.
            snapshot.apps.push(old);
        }
    }
}

/// 이번에 읽지 못한 `now` 대신 쓸 이전 winget 결과. 설치된 버전이 달라졌거나 이전에도 읽지 못했으면 새 버전을 모르는 것으로 둔다.
fn earlier_winget(
    now: &WingetInfo,
    before: &WingetInfo,
    version_before: &Option<String>,
    version: &Option<String>,
    listed_at: &Option<String>,
) -> WingetInfo {
    let was_read = !before.lookup_failed && before.confirmed_match != Some(WingetMatch::CheckFailed);
    // 그때의 새 버전으로 업데이트한 뒤이면 남은 새 버전이 없다.
    let updated = version.is_some() && *version == before.available_version;
    let checked_at = before
        .checked_at
        .clone()
        .or_else(|| listed_at.clone().filter(|_| was_read))
        .filter(|_| updated || version == version_before);
    if checked_at.is_none() {
        return WingetInfo { available_version: None, checked_at: None, lookup_failed: true, ..now.clone() };
    }
    WingetInfo {
        installed_version: if updated { version.clone() } else { before.installed_version.clone() },
        available_version: before.available_version.clone().filter(|_| !updated),
        // 사용자가 그사이 ID를 확정했으면 이번에 대조하지 못한 것이다.
        confirmed_match: now.confirmed_match.map(|failed| before.confirmed_match.unwrap_or(failed)),
        checked_at,
        lookup_failed: true,
        ..before.clone()
    }
}

/// 최신 버전 조회 결과는 설치된 버전별로 저장한다. 그 최신 버전으로 업데이트했으면 다시 조회하지 않아도 최신인 것을 안다.
fn carry_package(app: &mut AppEntry, old: &AppEntry) {
    let version = app.installed_version_raw.clone();
    let (Some(now), Some(before)) = (&mut app.package, &old.package) else {
        return;
    };
    let same_tool = now.manager == before.manager && now.name == before.name;
    let known_version = version == old.installed_version_raw || version == before.latest_version;
    if same_tool && known_version && before.origin.is_public() && now.origin == PackageOrigin::Unconfirmed {
        now.origin = before.origin;
        now.latest_version = before.latest_version.clone();
        now.published_at = before.published_at.clone();
        now.age_days = before.age_days;
        now.checked_at = before.checked_at.clone();
        now.lookup_error = before.lookup_error;
    }
}

/// flatpak과 snap의 새 버전은 저장소에 물어봐야 알 수 있어, 설치본이 그대로이면 마지막으로 확인한 결과를 유지한다.
fn carry_system_package(app: &mut AppEntry, old: &AppEntry) {
    let same_version = app.installed_version_raw == old.installed_version_raw;
    let (Some(now), Some(before)) = (&mut app.system_package, &old.system_package) else {
        return;
    };
    if now.manager == SystemManager::Apt || before.checked_at.is_none() && before.lookup_error.is_none() {
        return;
    }
    now.checked_at = before.checked_at.clone();
    now.lookup_error = before.lookup_error;
    if same_version && now.revision == before.revision {
        now.available_version = before.available_version.clone();
        now.available_revision = before.available_revision.clone();
        now.runtimes = before.runtimes.clone();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detect::merge::merge_sources;
    use crate::model::{AppStatus, InstallerKind, UpgradeBehavior};

    fn entry(subkey: &str, name: &str, version: &str) -> RegistryRawEntry {
        RegistryRawEntry {
            arp_id: format!(r"ARP\Machine\X64\{subkey}"),
            subkey: subkey.into(),
            display_name: name.into(),
            display_version: Some(version.into()),
            publisher: Some("Acme".into()),
            install_location: None,
            install_date: None,
            executable_path: None,
            display_icon: None,
            installer_kind: InstallerKind::Exe,
            github_repo: None,
            github_owner: None,
            zone_github: None,
            site_origin: None,
        }
    }

    fn snapshot(entries: Vec<RegistryRawEntry>, config: &AppConfig) -> InventorySnapshot {
        let apps = merge_sources(entries, vec![], vec![], &HashMap::new(), config);
        serde_json::from_value(serde_json::json!({
            "schema_version": "1", "scanned_at": "2026-12-26T00:00:00Z", "checked_at": null,
            "min_release_age_days": 3, "winget_error": null, "warnings": [], "apps": apps
        }))
        .unwrap()
    }

    const LISTED: &str = "2026-12-26T00:00:00Z";
    const NOW: &str = "2026-12-27T00:00:00Z";

    /// 이번에 읽은 목록에 이전 목록의 결과를 이어 붙이고 상태를 정한다.
    fn after(previous: &InventorySnapshot, mut current: InventorySnapshot) -> InventorySnapshot {
        carry_over(&mut current, previous.clone(), &[]);
        for app in &mut current.apps {
            crate::status::evaluate_app(app, 3, Utc::now());
        }
        current
    }

    fn with_winget(entries: Vec<RegistryRawEntry>, available: impl Fn(&str) -> Option<String>) -> InventorySnapshot {
        let mut read = snapshot(entries, &AppConfig::default());
        for app in &mut read.apps {
            app.winget = Some(WingetInfo {
                package_id: format!("Acme.{}", app.name),
                installed_version: app.installed_version_raw.clone(),
                available_version: available(&app.name),
                checked_at: Some(NOW.into()),
                ..Default::default()
            });
        }
        read
    }

    /// 새 버전 목록만 읽지 못한 목록
    fn failed(entries: Vec<RegistryRawEntry>) -> InventorySnapshot {
        let mut read = with_winget(entries, |_| None);
        let error = msg!(WingetUpgradeListFailed, detail = "0x8A150001");
        (read.winget_error, read.winget_error_i18n) = crate::model::sentence(Some(error.clone()));
        for app in &mut read.apps {
            let winget = app.winget.as_mut().unwrap();
            (winget.checked_at, winget.lookup_failed) = (None, true);
            app.check_meta.set_error(Some(error.clone()));
        }
        read
    }

    fn states(snapshot: &InventorySnapshot) -> Vec<(&str, AppStatus, Option<&str>)> {
        let mut states: Vec<_> =
            snapshot.apps.iter().map(|a| (a.name.as_str(), a.status, a.earlier_result_at.as_deref())).collect();
        states.sort_by_key(|(name, ..)| *name);
        states
    }

    use AppStatus::{NeedsCheck, Outdated, UpToDate};

    #[test]
    fn keeps_the_earlier_result_with_its_time_while_winget_fails() {
        let entries = || vec![entry("Current", "Current", "1.0"), entry("Old", "Old", "1.0")];
        let read = with_winget(entries(), |name| (name == "Old").then(|| "2.0".into()));
        let good = after(&read, read.clone());
        assert_eq!(states(&good), [("Current", UpToDate, None), ("Old", Outdated, None)]);

        let once = after(&good, failed(entries()));
        assert_eq!(states(&once), [("Current", UpToDate, Some(NOW)), ("Old", Outdated, Some(NOW))]);
        assert!(once.apps.iter().all(|a| a.check_meta.error.is_some()), "실패한 것도 함께 남긴다");
        // 계속 실패해도 확인한 시각은 처음 읽은 때 그대로이다.
        assert_eq!(states(&after(&once, failed(entries()))), states(&once));
        // 다시 읽으면 표시가 없어진다.
        assert_eq!(states(&after(&once, read)), states(&good));

        // 항목마다 시각을 적지 않던 이전 형식의 목록
        let mut old_format = good.clone();
        old_format.apps.iter_mut().for_each(|a| a.winget.as_mut().unwrap().checked_at = None);
        assert_eq!(states(&after(&old_format, failed(entries()))), [("Current", UpToDate, Some(LISTED)), ("Old", Outdated, Some(LISTED))]);
        // 그 목록을 만들 때도 실패했으면 이전 결과가 아니다.
        old_format.winget_error = Some("x".into());
        assert_eq!(states(&after(&old_format, failed(entries()))), [("Current", NeedsCheck, None), ("Old", NeedsCheck, None)]);
    }

    #[test]
    fn needs_a_check_when_no_earlier_result_fits_the_installed_version() {
        let read = with_winget(vec![entry("Changed", "Changed", "1.0"), entry("Updated", "Updated", "1.0")], |_| Some("2.0".into()));
        let good = after(&read, read.clone());
        let current = vec![entry("Changed", "Changed", "1.5"), entry("New", "New", "1.0"), entry("Updated", "Updated", "2.0")];
        let result = after(&good, failed(current));
        // `Updated`는 그때 알려 준 새 버전으로 업데이트했다.
        assert_eq!(states(&result), [("Changed", NeedsCheck, None), ("New", NeedsCheck, None), ("Updated", UpToDate, Some(NOW))]);
        assert!(result.apps.iter().all(|a| a.winget.as_ref().unwrap().available_version.is_none()));
    }

    #[test]
    fn keeps_winget_programs_missing_from_a_failed_list() {
        let mut read = with_winget(vec![entry("Desktop", "Desktop", "1.0"), entry("Store", "Store", "1.0")], |_| Some("2.0".into()));
        for app in read.apps.iter_mut().filter(|a| a.name == "Store") {
            (app.sources, app.registry_arp_id) = (vec![SourceKind::Winget], Some(r"MSIX\Store_1.0_x64__acme".into()));
        }
        let good = after(&read, read.clone());
        let mut current = failed(vec![entry("Desktop", "Desktop", "1.0")]);
        // 새 버전 목록만 읽지 못했다. 설치 목록에 없는 `Store`는 제거된 것이다.
        assert_eq!(states(&after(&good, current.clone())), [("Desktop", Outdated, Some(NOW))]);
        current.apps[0].winget = None;
        for error in [msg!(WingetListFailed, detail = "0x8A150001"), msg!(WingetNotInstalled)] {
            (current.winget_error, current.winget_error_i18n) = crate::model::sentence(Some(error));
            assert_eq!(states(&after(&good, current.clone())), [("Desktop", Outdated, Some(NOW)), ("Store", Outdated, Some(NOW))]);
        }
    }

    #[test]
    fn keeps_the_earlier_match_of_a_confirmed_id() {
        let confirm = |mut read: InventorySnapshot, found: WingetMatch| {
            read.winget_error = None;
            read.apps[0].winget.as_mut().unwrap().confirmed_match = Some(found);
            read
        };
        let entries = || vec![entry("App", "App", "1.0")];
        for (found, status) in [(WingetMatch::Matched, UpToDate), (WingetMatch::NotMatched, NeedsCheck)] {
            let good = confirm(with_winget(entries(), |_| None), found);
            let result = after(&good, confirm(failed(entries()), WingetMatch::CheckFailed));
            assert_eq!(states(&result), [("App", status, Some(NOW))]);
        }
        let never = confirm(failed(entries()), WingetMatch::CheckFailed);
        assert_eq!(states(&after(&never, never.clone())), [("App", NeedsCheck, None)]);
    }

    #[test]
    fn keeps_settings_and_ids_when_the_registered_name_changes() {
        // 이름과 키에 버전이 들어 있는 프로그램, MSI에서 EXE로 바뀐 한글 이름 프로그램, 그대로인 프로그램
        let mut msi = entry("{F2EA}", "맵 트래커", "1.5.3");
        msi.install_location = Some(r"C:\Apps\Tracker".into());
        let old = vec![entry("Paint 3.2.6", "Paint 3.2.6", "3.2.6"), msi.clone(), entry("Same", "Same", "1.0")];
        let mut exe = entry("Tracker", "맵 트래커", "2.3.1");
        exe.install_location = Some(r"C:\Apps\Tracker\".into());
        let new = vec![entry("Paint 3.2.8.0", "Paint 3.2.8.0", "3.2.8.0"), exe, entry("Same", "Same", "1.0")];

        let key = |raw: &RegistryRawEntry| format!("reg:{}", raw.arp_id.to_ascii_lowercase());
        let mut config = AppConfig::default();
        config.links.insert(key(&old[1]), "acme/tracker".into());
        config.notes.insert(key(&old[0]), "메모".into());
        config.ignored.insert(key(&old[1]));
        config.protected.insert(key(&old[2]));
        let mut previous = snapshot(old.clone(), &config);
        previous.apps.iter_mut().for_each(|a| {
            a.winget = Some(WingetInfo {
                package_id: "Acme.X".into(),
                upgrade_behavior: Some(UpgradeBehavior::Deny),
                ..Default::default()
            });
        });
        let ids: HashMap<_, _> = previous.apps.iter().map(|a| (a.registry_arp_id.clone().unwrap(), a.id.clone())).collect();

        let renames = find_renames(&previous.apps, &new);
        assert_eq!(renames, [(key(&old[0]), key(&new[0])), (key(&old[1]), key(&new[1]))]);
        assert!(move_settings(&mut config, &renames));
        let mut current = snapshot(new.clone(), &config);
        current.apps.iter_mut().for_each(|a| {
            a.winget = Some(WingetInfo { package_id: "Acme.X".into(), ..Default::default() });
        });
        carry_over(&mut current, previous, &renames);

        let read = |raw: &RegistryRawEntry| current.apps.iter().find(|a| a.registry_arp_id.as_ref() == Some(&raw.arp_id)).unwrap();
        let (paint, tracker, same) = (read(&new[0]), read(&new[1]), read(&new[2]));
        assert_eq!((paint.name.as_str(), paint.note.as_deref()), ("Paint 3.2.8.0", Some("메모")));
        assert_eq!(tracker.github.as_ref().map(|g| g.full_name.as_str()), Some("acme/tracker"));
        assert!(tracker.ignored && same.protected && !config.ignored.contains(&key(&old[1])));
        for (now, before) in [(paint, &old[0]), (tracker, &old[1]), (same, &old[2])] {
            assert_eq!(now.id, ids[&before.arp_id]);
            assert_eq!(now.winget.as_ref().unwrap().upgrade_behavior, Some(UpgradeBehavior::Deny));
        }
        // 바뀐 것이 없으면 설정 파일을 다시 쓰지 않는다.
        assert!(!move_settings(&mut config, &renames));
    }

    /// 한글 · 일본어 이름은 등록 키와 폴더가 함께 바뀌면 이름과 게시자로만 이어진다.
    #[test]
    fn keeps_settings_of_programs_with_korean_and_japanese_names() {
        for name in ["맵 트래커", "マップトラッカー"] {
            let mut old = entry("{F2EA}", name, "1.5.3");
            old.install_location = Some(r"C:\Apps\Old".into());
            let mut new = entry("Tracker", name, "2.3.1");
            new.install_location = Some(r"C:\Apps\New".into());
            let key = |raw: &RegistryRawEntry| format!("reg:{}", raw.arp_id.to_ascii_lowercase());
            let mut config = AppConfig::default();
            config.links.insert(key(&old), "acme/tracker".into());
            config.notes.insert(key(&old), "메모".into());
            config.ignored.insert(key(&old));
            let previous = snapshot(vec![old.clone()], &config);
            let renames = find_renames(&previous.apps, std::slice::from_ref(&new));
            assert_eq!(renames, [(key(&old), key(&new))], "{name}");
            assert!(move_settings(&mut config, &renames));
            let app = &snapshot(vec![new.clone()], &config).apps[0];
            assert_eq!((app.github.as_ref().unwrap().full_name.as_str(), app.note.as_deref(), app.ignored), ("acme/tracker", Some("메모"), true));
        }
    }

    #[test]
    fn a_link_decided_for_the_new_entry_wins_over_the_old_one() {
        let rename = [("reg:old".to_string(), "reg:new".to_string())];
        // 새 등록에 직접 연결했으면 이전의 "연결하지 않음"과 비교할 패키지를 옮기지 않는다.
        let mut config = AppConfig::default();
        config.links.insert("reg:new".into(), "acme/new".into());
        config.unlinked.insert("reg:old".into());
        config.link_packages.insert("reg:old".into(), "old-package".into());
        move_settings(&mut config, &rename);
        assert!(!config.unlinked.contains("reg:new") && !config.link_packages.contains_key("reg:new"), "{config:?}");
        // 새 등록의 연결을 직접 끊었으면 이전 연결을 되살리지 않는다.
        let mut config = AppConfig::default();
        config.unlinked.insert("reg:new".into());
        config.links.insert("reg:old".into(), "acme/old".into());
        move_settings(&mut config, &rename);
        assert!(!config.links.contains_key("reg:new"), "{config:?}");
        // 새 등록에 정한 것이 없으면 옮긴다.
        let mut config = AppConfig::default();
        config.unlinked.insert("reg:old".into());
        assert!(move_settings(&mut config, &rename) && config.unlinked.contains("reg:new"));
    }

    /// 이전 키를 지운 것도 바뀐 것이므로 저장해야 한다.
    #[test]
    fn reports_a_change_when_only_the_old_key_is_dropped() {
        let mut config = AppConfig::default();
        config.ignored.extend(["reg:old".to_string(), "reg:new".to_string()]);
        let changed = move_settings(&mut config, &[("reg:old".into(), "reg:new".into())]);
        assert_eq!((changed, config.ignored.len()), (true, 1));
    }

    #[test]
    fn never_moves_settings_to_an_uncertain_or_configured_program() {
        let old = vec![entry("Suite 1", "Suite 1.0", "1.0"), entry("Suite 1 x86", "Suite 1.0 (x86)", "1.0")];
        let config = AppConfig::default();
        let previous = snapshot(old, &config);
        // 등록 두 개가 하나로 합쳐짐
        assert!(find_renames(&previous.apps, &[entry("Suite 2", "Suite 2.0", "2.0")]).is_empty());
        // 삭제됨
        assert!(find_renames(&previous.apps, &[entry("Other", "Other", "1.0")]).is_empty());

        let mut config = AppConfig::default();
        config.notes.insert("reg:old".into(), "이전".into());
        config.notes.insert("reg:new".into(), "직접 적음".into());
        assert!(!move_settings(&mut config, &[("reg:old".into(), "reg:new".into())]));
        assert_eq!(config.notes["reg:new"], "직접 적음");
        let pin = crate::model::VersionPin { tag: None, version: "1.0".into(), pinned_at: String::new(), reason: None };
        config.pinned_versions.insert("reg:old".into(), pin.clone());
        assert!(move_settings(&mut config, &[("reg:old".into(), "reg:new".into())]));
        assert_eq!((config.pinned_versions.len(), &config.pinned_versions["reg:new"]), (1, &pin));
    }

    #[test]
    fn follows_a_program_that_left_the_uninstall_list_by_its_winget_id() {
        let mut config = AppConfig::default();
        let with_id = |mut app: AppEntry, id: &str| {
            app.winget = Some(WingetInfo { package_id: id.into(), ..Default::default() });
            app
        };
        let apps = |entries: Vec<RegistryRawEntry>| snapshot(entries, &AppConfig::default()).apps;
        let msix = |name: &str, id: &str| {
            let raw = crate::detect::winget::WingetRawEntry { id: id.into(), name: name.into(), ..Default::default() };
            merge_sources(vec![], vec![raw], vec![], &HashMap::new(), &AppConfig::default()).remove(0)
        };
        let old = with_id(apps(vec![entry("Tool", "샘플 도구", "1.0")]).remove(0), "Acme.Tool");
        let new = msix("샘플 도구", "Acme.Tool");
        let moves = find_moves_by_id(std::slice::from_ref(&old), &[], std::slice::from_ref(&new));
        assert_eq!(moves, [(old.canonical_key.clone(), new.canonical_key.clone())]);
        config.links.insert(old.canonical_key.clone(), "acme/tool".into());
        config.notes.insert(old.canonical_key.clone(), "메모".into());
        config.ignored.insert(old.canonical_key.clone());
        assert!(move_settings(&mut config, &moves));
        let mut current = new.clone();
        apply_config_overrides(&mut current, &config);
        assert_eq!(current.github.as_ref().map(|g| g.full_name.as_str()), Some("acme/tool"));
        assert!(current.ignored && current.note.as_deref() == Some("메모"));

        // 둘 다 남아 있거나, 없어진 쪽이 둘이거나, 이미 다른 등록으로 이어졌으면 옮기지 않는다.
        let twin = with_id(apps(vec![entry("Tool x86", "샘플 도구 (x86)", "1.0")]).remove(0), "Acme.Tool");
        assert!(find_moves_by_id(std::slice::from_ref(&old), &[], &[old.clone(), new.clone()]).is_empty());
        assert!(find_moves_by_id(&[old.clone(), twin], &[], std::slice::from_ref(&new)).is_empty());
        let renamed = [(old.canonical_key.clone(), "reg:other".to_string())];
        assert!(find_moves_by_id(std::slice::from_ref(&old), &renamed, std::slice::from_ref(&new)).is_empty());
        // winget 조회에 실패해 새 목록에 ID가 없으면 옮기지 않는다.
        let unknown = apps(vec![entry("Tool2", "샘플 도구", "1.0")]);
        assert!(find_moves_by_id(&[old], &[], &unknown).is_empty());
    }
}
