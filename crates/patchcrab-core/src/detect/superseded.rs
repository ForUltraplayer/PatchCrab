//! @file superseded.rs
//! @brief 같은 winget 패키지가 두 항목으로 설치되어 있으면 새 버전 쪽에 출처를 두고 이전 버전을 구분함

use crate::detect::scope;
use crate::model::{AppConfig, AppEntry, SourceKind, SupersededBy, WingetInfo, WingetMatch};
use crate::status::is_runtime_entry;
use crate::update::backup::HistoryRecord;
use crate::version::{self, VersionCompare};

fn package_id(app: &AppEntry) -> Option<String> {
    let winget = app.winget.as_ref().filter(|w| matches!(w.confirmed_match, None | Some(WingetMatch::Matched)))?;
    Some(winget.package_id.to_ascii_lowercase()).filter(|id| !id.is_empty())
}

/// winget은 두 항목 가운데 하나에만 패키지를 연결할 때가 있다. 업데이트가 따로 설치한 새 항목을 기록에서 찾아 그쪽으로 옮긴다.
fn move_to_new_entries(apps: &mut [AppEntry], history: &[HistoryRecord], config: &AppConfig) {
    let installs = history.iter().filter_map(|record| Some((&record.app_id, record.separate_install.as_ref()?)));
    for (old_id, installed) in installs {
        let is_new = |app: &AppEntry| app.registry_arp_id.as_deref().is_some_and(|id| id.eq_ignore_ascii_case(&installed.identifier));
        let (Some(old), Some(new)) = (apps.iter().position(|a| a.id == *old_id), apps.iter().position(is_new)) else { continue };
        let wanted = package_id(&apps[old]).as_deref() == Some(installed.package_id.to_ascii_lowercase().as_str());
        if old == new || !wanted || apps[new].winget.is_some() || config.unlinked_winget.contains(&apps[new].canonical_key) {
            continue;
        }
        let moved = apps[old].winget.take();
        let app = &mut apps[new];
        app.winget = moved.map(|winget| WingetInfo {
            installed_version: app.installed_version_raw.clone(),
            local_identifier: app.registry_arp_id.clone(),
            ..winget
        });
        if !app.sources.contains(&SourceKind::Winget) {
            app.sources.push(SourceKind::Winget);
        }
        app.management = app.management_channel();
        let superseded_by = newer(&apps[new]);
        let old = &mut apps[old];
        old.management = old.management_channel();
        // 아래에서 같은 패키지로 알아볼 수 있게 표시한다.
        old.superseded_by = Some(superseded_by);
    }
}

fn newer(app: &AppEntry) -> SupersededBy {
    SupersededBy { app_id: app.id.clone(), name: app.name.clone(), version: app.installed_version_raw.clone() }
}

/// 이전 버전에는 winget이 더 알려 줄 것이 없어 "최신"으로 보인다. 새 버전이 따로 있으면 그렇게 표시하지 않도록 구분한다.
/// 여러 버전을 함께 두는 것이 정상인 실행 환경과, 범위마다 따로 업데이트하는 프로그램은 그대로 둔다.
pub(crate) fn mark(apps: &mut [AppEntry], history: &[HistoryRecord], config: &AppConfig) {
    // 이미 구분한 이전 버전에는 winget 연결이 없어 다시 찾을 수 없다. 새 버전이 아직 있으면 바뀐 ID만 맞춘다.
    let kept: Vec<Option<SupersededBy>> = apps
        .iter()
        .map(|app| {
            let known = app.superseded_by.as_ref()?;
            let same = |a: &&AppEntry| a.id == known.app_id || (a.name == known.name && a.installed_version_raw == known.version);
            apps.iter().filter(|a| a.id != app.id).find(same).map(newer)
        })
        .collect();
    apps.iter_mut().zip(kept).for_each(|(app, kept)| app.superseded_by = kept);
    move_to_new_entries(apps, history, config);
    let scope_of = |app: &AppEntry| app.registry_arp_id.as_deref().and_then(scope::of_entry);
    let is_newer = |new: &AppEntry, old: &AppEntry| {
        let (Some(new_version), Some(old_version)) = (&new.installed_version_raw, &old.installed_version_raw) else { return false };
        version::compare_versions(new_version, old_version) == VersionCompare::Newer
            && old.winget.as_ref().and_then(|w| w.available_version.as_deref()).is_none_or(|v| version::reaches(new_version, v))
    };
    let found: Vec<(usize, SupersededBy)> = apps
        .iter()
        .enumerate()
        .filter(|(_, old)| old.sources.contains(&SourceKind::Registry) && !is_runtime_entry(old))
        .filter_map(|(at, old)| {
            let id = package_id(old)?;
            let same = apps
                .iter()
                .filter(|new| new.id != old.id && package_id(new).as_ref() == Some(&id))
                .filter(|new| scope_of(new).zip(scope_of(old)).is_none_or(|(a, b)| a == b));
            same.filter(|new| is_newer(new, old)).map(|new| (at, newer(new))).next()
        })
        .collect();
    for (at, newer) in found {
        apps[at].winget = None;
        apps[at].management = apps[at].management_channel();
        apps[at].superseded_by = Some(newer);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detect::merge::merge_sources;
    use crate::detect::registry::RegistryRawEntry;
    use crate::detect::winget::{combine_winget_lists, parse_winget_details};
    use crate::model::{AppStatus, InstallerKind};
    use crate::status::evaluate_app;
    use chrono::Utc;
    use std::collections::HashMap;

    fn entry(root: &str, subkey: &str, name: &str, version: &str) -> RegistryRawEntry {
        RegistryRawEntry {
            arp_id: format!(r"ARP\{root}\X64\{subkey}"),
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

    fn scan(registry: Vec<RegistryRawEntry>, listed: &str, history: &[HistoryRecord]) -> Vec<AppEntry> {
        let config = AppConfig::default();
        let winget = combine_winget_lists(parse_winget_details(listed, false).unwrap(), Vec::new());
        let mut apps = merge_sources(registry, winget, vec![], &HashMap::new(), &config);
        for winget in apps.iter_mut().filter_map(|a| a.winget.as_mut()) {
            winget.checked_at = Some(Utc::now().to_rfc3339());
        }
        mark(&mut apps, history, &config);
        apps.iter_mut().for_each(|app| evaluate_app(app, 3, Utc::now()));
        apps
    }

    fn seen(apps: &[AppEntry]) -> Vec<(&str, AppStatus, bool, Option<&str>)> {
        apps.iter()
            .map(|a| (a.name.as_str(), a.status, a.winget.is_some(), a.superseded_by.as_ref().map(|s| s.name.as_str())))
            .collect()
    }

    /// winget은 이름순으로 두 항목을 모두 알려 준다. 예전에는 뒤에 나온 이전 버전이 새 버전을 덮어썼다.
    const SLICER: &str = "\
(1/2) 3D Slicer 5.12.4 [Slicer.Slicer]
Version: 5.12.4
Local Identifier: ARP\\User\\X64\\3D Slicer 5.12.4
Installed Scope: User
Origin Source: winget
(2/2) Slicer 5.8.1 [Slicer.Slicer]
Version: 5.8.1
Local Identifier: ARP\\User\\X64\\Slicer 5.8.1
Installed Scope: User
Origin Source: winget
";

    #[test]
    fn the_new_version_keeps_the_source_and_the_old_one_is_told_apart() {
        let registry = || vec![entry("User", "Slicer 5.8.1", "Slicer 5.8.1", "5.8.1"), entry("User", "3D Slicer 5.12.4", "3D Slicer 5.12.4", "5.12.4")];
        let expected = [
            ("Slicer 5.8.1", AppStatus::Untracked, false, Some("3D Slicer 5.12.4")),
            ("3D Slicer 5.12.4", AppStatus::UpToDate, true, None),
        ];
        assert_eq!(seen(&scan(registry(), SLICER, &[])), expected);

        // winget이 이전 항목에만 패키지를 연결하면 업데이트 기록으로 옮긴다.
        let only_old = format!("(1/1) {}", SLICER.split_once("(2/2) ").unwrap().1);
        let old = scan(registry(), &only_old, &[]);
        assert_eq!(seen(&old)[1], ("3D Slicer 5.12.4", AppStatus::Untracked, false, None));
        let record: HistoryRecord = serde_json::from_value(serde_json::json!({
            "history_id": "h", "app_id": old[0].id, "app_name": "Slicer 5.8.1", "timestamp": "2026-12-28T00:00:00Z", "method": "winget",
            "from_version": "5.8.1", "to_version": "5.12.4", "artifact_name": "Slicer.Slicer", "sha256": null, "outcome": "succeeded",
            "message": "", "next_action": null, "backup_id": null, "can_rollback": false,
            "separate_install": {
                "name": "3D Slicer 5.12.4", "version": "5.12.4", "identifier": r"ARP\User\X64\3D Slicer 5.12.4",
                "package_id": "Slicer.Slicer", "previous_remains": true
            }
        }))
        .unwrap();
        let moved = scan(registry(), &only_old, std::slice::from_ref(&record));
        assert_eq!(seen(&moved), expected);
        assert_eq!(moved[1].winget.as_ref().unwrap().installed_version.as_deref(), Some("5.12.4"));
        // 새 버전을 지우면 원래대로 돌아간다.
        let removed = scan(registry()[..1].to_vec(), &only_old, &[record]);
        assert_eq!(seen(&removed), [("Slicer 5.8.1", AppStatus::UpToDate, true, None)]);
    }

    #[test]
    fn a_store_package_supersedes_the_old_installer_but_other_scopes_and_runtimes_do_not() {
        let hub = "\
(1/2) Unity Hub 2.4.4 [UnityTechnologies.UnityHub]
Version: 2.4.4
Local Identifier: ARP\\Machine\\X64\\UnityHub
Installed Scope: Machine
Available Upgrades:
  winget [4.0.4.65535]
(2/2) Unity Hub [UnityTechnologies.UnityHub]
Version: 4.0.4.65535
Local Identifier: MSIX\\UnityTechnologies.UnityHub_4.0.4.65535_x64__abc
";
        let apps = scan(vec![entry("Machine", "UnityHub", "Unity Hub 2.4.4", "2.4.4")], hub, &[]);
        let expected = [("Unity Hub 2.4.4", AppStatus::Untracked, false, Some("Unity Hub")), ("Unity Hub", AppStatus::UpToDate, true, None)];
        assert_eq!(seen(&apps), expected);

        let two = |id: &str, name: &str, roots: [&str; 2]| {
            let listed = format!(
                "(1/2) {name} [{id}]\nVersion: 1.0\nLocal Identifier: ARP\\{}\\X64\\A\nInstalled Scope: {}\n(2/2) {name} [{id}]\nVersion: 2.0\nLocal Identifier: ARP\\{}\\X64\\B\nInstalled Scope: {}\n",
                roots[0], roots[0], roots[1], roots[1]
            );
            let apps = scan(vec![entry(roots[0], "A", name, "1.0"), entry(roots[1], "B", name, "2.0")], &listed, &[]);
            apps.iter().map(|a| (a.winget.is_some(), a.superseded_by.is_some())).collect::<Vec<_>>()
        };
        assert_eq!(two("Acme.Tool", "Sample Tool", ["Machine", "User"]), [(true, false), (true, false)]);
        assert_eq!(two("Acme.Tool", "Sample Tool", ["User", "User"]), [(false, true), (true, false)]);
        let runtime = "Microsoft Visual C++ 2013 Redistributable (x64)";
        assert_eq!(two("Microsoft.VCRedist.2013.x64", runtime, ["Machine", "Machine"]), [(true, false), (true, false)]);
    }
}
