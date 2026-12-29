//! @file merge.rs
//! @brief 레지스트리 · winget · 무설치(포터블) 목록 병합 및 사용자 설정 오버라이드 적용

use crate::detect::portable::PortableRawEntry;
use crate::detect::registry::RegistryRawEntry;
use crate::detect::system::SystemRawEntry;
use crate::detect::tool_command::ToolRawEntry;
use crate::detect::winget::{self, WingetRawEntry};
use crate::detect::zone::{self, DownloadsOrigin, GitHubUrlMatch};
use crate::message::Message;
use crate::model::{
    AppConfig, AppEntry, AppStatus, CheckMeta, InstallerKind, LinkEvidence, ManagementChannel,
    OriginSummary, OwnerUrlHint, PackageManager, PinState, PinStatus, RepoLink, SourceKind, SystemManager,
    UntrustedText, VersionEvidence, WingetInfo, sentence, stable_app_id,
};
use crate::origin;
use crate::paths::{HOST, PathStyle, folder_key, key as normalize_path_key};
use crate::split_full_name;
use crate::version;
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// 시스템 런타임·프레임워크 MSIX 패키지는 업데이트가 없을 때 일반 목록 잡음으로 제외한다.
fn is_noise_msix(w: &WingetRawEntry) -> bool {
    if w.available_version.is_some() || winget::is_catalog_package_id(&w.id) {
        return false;
    }
    let id = w.id.to_ascii_lowercase();
    id.starts_with("msix\\microsoft.vclibs.")
        || id.starts_with("msix\\microsoft.ui.xaml.")
        || id.starts_with("msix\\microsoft.net.native.")
        || id.starts_with("msix\\microsoft.windowsappruntime.")
        || id.starts_with("msix\\microsoft.directx")
        || id.starts_with("msix\\microsoft.services.store.")
        || id.starts_with("msix\\microsoft.heif")
        || id.starts_with("msix\\microsoft.hevc")
        || id.starts_with("msix\\microsoft.webp")
        || id.starts_with("msix\\microsoft.vp9")
        || id.starts_with("msix\\microsoft.av1")
        || id.starts_with("msix\\microsoft.rawimage")
        || id.starts_with("msix\\microsoft.languageexperiencepack")
}

/// 레지스트리, winget, 무설치 소스를 중복 없이 한 목록으로 병합한다.
pub fn merge_sources(
    registry_apps: Vec<RegistryRawEntry>,
    winget_apps: Vec<WingetRawEntry>,
    portable_apps: Vec<PortableRawEntry>,
    downloads_map: &HashMap<String, DownloadsOrigin>,
    config: &AppConfig,
) -> Vec<AppEntry> {
    let mut apps: Vec<AppEntry> = Vec::new();
    let mut arp_index: HashMap<String, usize> = HashMap::new();
    let mut subkey_index: HashMap<String, usize> = HashMap::new();
    let mut dir_index: HashMap<String, usize> = HashMap::new();

    for reg in registry_apps {
        let canonical_key = format!("reg:{}", reg.arp_id.to_ascii_lowercase());
        let id = stable_app_id(&reg.display_name, &canonical_key);
        let github = build_registry_repo_link(&reg);
        let owner_url_hint = if github.is_none() {
            reg.github_owner.as_ref().map(|(owner, field, url)| OwnerUrlHint {
                field: field.clone(),
                url: url.clone(),
                owner: owner.clone(),
            })
        } else {
            None
        };
        let installed_raw = reg.display_version.clone();
        let installed_disp = installed_raw.as_deref().map(version::display_version);

        let idx = apps.len();
        arp_index.insert(reg.arp_id.to_ascii_lowercase(), idx);
        subkey_index.entry(reg.subkey.to_ascii_lowercase()).or_insert(idx);
        if let Some(loc) = &reg.install_location {
            let norm = normalize_path_key(loc);
            if !norm.is_empty() {
                dir_index.entry(norm).or_insert(idx);
            }
        }
        apps.push(AppEntry {
            pin: None,
            id,
            canonical_key,
            name: reg.display_name,
            publisher: reg.publisher,
            installed_version_raw: installed_raw,
            installed_version_display: installed_disp,
            latest_version_raw: None,
            latest_version_display: None,
            status: AppStatus::NeedsCheck,
            status_reason: String::new(),
            status_reason_i18n: None,
            management: if github.is_some() {
                ManagementChannel::Github
            } else {
                ManagementChannel::Unmanaged
            },
            sources: vec![SourceKind::Registry],
            install_location: reg.install_location,
            executable_path: reg.executable_path,
            display_icon: reg.display_icon,
            registry_arp_id: Some(reg.arp_id),
            installer_kind: reg.installer_kind,
            owner_url_hint,
            winget: None,
            github,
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
            installed_at: reg.install_date,
            first_seen_at: None,
            signature: None,
            origin: OriginSummary::default(),
            origin_site: reg.site_origin,
            origin_candidates: Vec::new(),
            note: None,
            descriptions: Vec::new(),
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
        });
    }

    // winget 항목 병합: ARP ID -> Product Code -> InstallLocation + 이름 유사 순서
    for w in winget_apps {
        if is_noise_msix(&w) {
            continue;
        }
        let match_idx = w
            .local_identifier
            .as_deref()
            .and_then(|lid| arp_index.get(&lid.to_ascii_lowercase()).copied())
            .or_else(|| {
                w.product_code
                    .as_deref()
                    .and_then(|pc| subkey_index.get(&pc.to_ascii_lowercase()).copied())
            })
            .or_else(|| {
                let loc = w.installed_location.as_deref()?;
                let norm_loc = normalize_path_key(loc);
                let idx = *dir_index.get(&norm_loc)?;
                // 같은 폴더(예: obs-studio 플러그인)에 여러 앱이 있을 수 있으므로 이름 유사성도 확인한다.
                let target_name = zone::normalize_match_key(&apps[idx].name);
                let winget_name = zone::normalize_match_key(&w.name);
                if !target_name.is_empty()
                    && (target_name == winget_name
                        || target_name.contains(&winget_name)
                        || winget_name.contains(&target_name))
                {
                    Some(idx)
                } else {
                    None
                }
            });

        let winget_info = WingetInfo {
            package_id: if winget::is_catalog_package_id(&w.id) {
                w.id.clone()
            } else {
                String::new()
            },
            installed_version: w.version.clone(),
            available_version: w.available_version.clone(),
            source: w.upgrade_source.clone().or_else(|| w.origin_source.clone()),
            local_identifier: w.local_identifier.clone(),
            installed_scope: w.installed_scope.clone(),
            installer_category: w.installer_category.clone(),
            installed_architecture: w.installed_architecture.clone(),
            confirmed_match: None,
            ..Default::default()
        };

        if let Some(idx) = match_idx {
            let app = &mut apps[idx];
            if !app.sources.contains(&SourceKind::Winget) {
                app.sources.push(SourceKind::Winget);
            }
            if app.installed_version_raw.is_none() && w.version.is_some() {
                app.installed_version_raw = w.version.clone();
                app.installed_version_display = w.version.as_deref().map(version::display_version);
            }
            if app.install_location.is_none() && w.installed_location.is_some() {
                app.install_location = w.installed_location.clone();
            }
            if app.publisher.is_none() && w.publisher.is_some() {
                app.publisher = w.publisher.clone();
            }
            // 실제 카탈로그 ID 또는 업그레이드 정보가 있을 때만 winget 관리 정보를 부착한다.
            if !winget_info.package_id.is_empty() || winget_info.available_version.is_some() {
                app.winget = Some(winget_info);
            }
        } else if winget::is_catalog_package_id(&w.id) || w.available_version.is_some() {
            let canonical_key = format!("winget:{}", w.id.to_ascii_lowercase());
            // 제거 목록에 없는 같은 ID가 두 범위로 나와도 설정을 저장하는 키는 하나이므로 한 번만 넣는다.
            if apps.iter().any(|a| a.canonical_key == canonical_key) {
                continue;
            }
            let id = stable_app_id(&w.name, &canonical_key);
            let installed_raw = w.version.clone();
            let installed_disp = installed_raw.as_deref().map(version::display_version);
            if let Some(loc) = &w.installed_location {
                let norm = normalize_path_key(loc);
                if !norm.is_empty() {
                    dir_index.entry(norm).or_insert(apps.len());
                }
            }
            apps.push(AppEntry {
                pin: None,
                id,
                canonical_key,
                name: w.name,
                publisher: w.publisher,
                installed_version_raw: installed_raw,
                installed_version_display: installed_disp,
                latest_version_raw: None,
                latest_version_display: None,
                status: AppStatus::NeedsCheck,
                status_reason: String::new(),
                status_reason_i18n: None,
                management: ManagementChannel::Winget,
                sources: vec![SourceKind::Winget],
                install_location: w.installed_location,
                executable_path: None,
                display_icon: None,
                registry_arp_id: w.local_identifier,
                installer_kind: InstallerKind::Unknown,
                owner_url_hint: None,
                winget: Some(winget_info),
                github: None,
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
                origin: OriginSummary::default(),
                origin_site: None,
                origin_candidates: Vec::new(),
                note: None,
                descriptions: Vec::new(),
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
            });
        }
    }

    // 무설치(포터블) 항목 병합: 기존 설치 경로와 겹치면 근거/실행파일만 보강
    let mut existing_exes: HashSet<String> = HashSet::new();
    for a in &apps {
        if let Some(ep) = a.executable_path.as_deref() {
            existing_exes.insert(normalize_path_key(ep));
        }
        if let Some(icon_exe) = a.display_icon.as_deref().and_then(extract_exe_from_icon) {
            existing_exes.insert(normalize_path_key(&icon_exe));
        }
    }

    for p in portable_apps {
        let exe_key = normalize_path_key(&p.executable_path);
        let dir_key = p
            .install_location
            .as_deref()
            .or_else(|| Path::new(&p.executable_path).parent().and_then(|d| d.to_str()))
            .map(normalize_path_key);
        if existing_exes.contains(&exe_key) {
            continue;
        }
        // 다른 포터블 항목의 폴더는 부모 컨테이너로 보지 않는다(Desktop 등 루트 exe 충돌 방지).
        let parent_match = dir_key
            .as_deref()
            .and_then(|dk| {
                apps.iter().position(|a| {
                    if a.sources.contains(&SourceKind::Portable) {
                        return false;
                    }
                    let icon_parent = a
                        .display_icon
                        .as_deref()
                        .and_then(extract_exe_from_icon)
                        .and_then(|ep| Path::new(&ep).parent().map(|p| p.to_string_lossy().to_string()));
                    let loc_candidates = [
                        a.install_location.as_deref(),
                        a.executable_path
                            .as_deref()
                            .and_then(|ep| Path::new(ep).parent().and_then(|p| p.to_str())),
                        icon_parent.as_deref(),
                    ];
                    loc_candidates.into_iter().flatten().any(|loc| {
                        let norm_loc = normalize_path_key(loc);
                        !norm_loc.is_empty()
                            && !is_generic_parent_dir(&norm_loc)
                            && (dk == norm_loc || dk.starts_with(&folder_key(&norm_loc)))
                    })
                })
            })
            // InstallLocation이 비어 있는 MSI 설치본(예: 동일 이름·동일 버전)을 중복 제거한다.
            .or_else(|| {
                let p_name = zone::normalize_match_key(&p.name);
                if p_name.len() < 4 {
                    return None;
                }
                apps.iter().position(|a| {
                    if a.sources.contains(&SourceKind::Portable) {
                        return false;
                    }
                    let a_name = zone::normalize_match_key(&a.name);
                    if a_name != p_name {
                        return false;
                    }
                    match (a.installed_version_raw.as_deref(), p.version.as_deref()) {
                        (Some(av), Some(pv)) => {
                            version::compare_versions(av, pv) == version::VersionCompare::Equal
                        }
                        _ => false,
                    }
                })
            });
        if let Some(idx) = parent_match {
            let app = &mut apps[idx];
            if app.executable_path.is_none() {
                app.executable_path = Some(p.executable_path.clone());
                existing_exes.insert(exe_key);
            }
            if app.install_location.is_none() && p.install_location.is_some() {
                app.install_location = p.install_location.clone();
            }
            if app.github.is_none() {
                app.github = build_portable_repo_link(&p);
            }
            if app.origin_site.is_none() && p.site_origin.is_some() {
                app.origin_site = p.site_origin.clone();
            }
            if p.manual_registered {
                app.manual_registered = true;
            }
            continue;
        }

        let canonical_key = format!("portable:{exe_key}");
        let id_seed = p.id_seed_name.as_deref().unwrap_or(&p.name);
        let id = stable_app_id(id_seed, &canonical_key);
        let github = build_portable_repo_link(&p);
        let installed_raw = p.version.clone();
        let installed_disp = installed_raw.as_deref().map(version::display_version);
        existing_exes.insert(exe_key);

        apps.push(AppEntry {
            pin: None,
            id,
            canonical_key,
            name: p.name,
            publisher: p.publisher,
            installed_version_raw: installed_raw,
            installed_version_display: installed_disp,
            latest_version_raw: None,
            latest_version_display: None,
            status: AppStatus::NeedsCheck,
            status_reason: String::new(),
            status_reason_i18n: None,
            management: if github.is_some() {
                ManagementChannel::Github
            } else {
                ManagementChannel::Unmanaged
            },
            sources: vec![SourceKind::Portable],
            install_location: p.install_location,
            executable_path: Some(p.executable_path),
            display_icon: None,
            registry_arp_id: None,
            installer_kind: InstallerKind::Portable,
            owner_url_hint: None,
            winget: None,
            github,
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
            origin: OriginSummary::default(),
            origin_site: p.site_origin,
            origin_candidates: Vec::new(),
            note: None,
            descriptions: Vec::new(),
            origin_hidden: false,
            unknown_origin_exclusion: None,
            manual_registered: p.manual_registered,
            package: None,
            security: Default::default(),
            status_code: None,
            version_evidence: None,
            downloads_file: p.downloads_file,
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
        });
    }

    let _ = downloads_map;
    for app in &mut apps {
        apply_config_overrides(app, config);
    }
    assign_disambiguators(&mut apps);

    apps
}

/// npm · uv 도구를 목록에 더한다. 이름이 같아도 설치 폴더가 같은 항목만 한 프로그램으로 합친다.
pub fn add_tool_packages(apps: &mut Vec<AppEntry>, tools: Vec<ToolRawEntry>, config: &AppConfig) {
    for tool in tools {
        let source = match tool.info.manager {
            PackageManager::Npm => SourceKind::Npm,
            PackageManager::Uv => SourceKind::Uv,
        };
        let path = tool.install_path.to_string_lossy().into_owned();
        let path_key = normalize_path_key(&path);
        let same_folder = apps.iter_mut().find(|a| {
            a.package.is_none()
                && a.install_location.as_deref().is_some_and(|l| normalize_path_key(l) == path_key)
        });
        if let Some(app) = same_folder {
            app.sources.push(source);
            app.package = Some(tool.info);
            apply_config_overrides(app, config);
            continue;
        }
        let canonical_key = format!(
            "{}:{}",
            if source == SourceKind::Npm { "npm" } else { "uv" },
            tool.info.name.to_ascii_lowercase()
        );
        let mut app = AppEntry {
            installed_version_display: tool.version.clone(),
            installed_version_raw: tool.version,
            install_location: Some(path),
            package: Some(tool.info.clone()),
            ..new_entry(&tool.info.name, canonical_key, source)
        };
        apply_config_overrides(&mut app, config);
        apps.push(app);
    }
    assign_disambiguators(apps);
}

/// 관리 도구의 목록에서 얻은 프로그램의 빈 항목. 아는 값은 부르는 쪽에서 채운다.
pub(crate) fn new_entry(name: &str, canonical_key: String, source: SourceKind) -> AppEntry {
    AppEntry {
        pin: None,
        id: stable_app_id(name, &canonical_key),
        canonical_key,
        name: name.to_string(),
        publisher: None,
        installed_version_display: None,
        installed_version_raw: None,
        latest_version_raw: None,
        latest_version_display: None,
        status: AppStatus::NeedsCheck,
        status_reason: String::new(),
        status_reason_i18n: None,
        management: ManagementChannel::Unmanaged,
        sources: vec![source],
        install_location: None,
        executable_path: None,
        display_icon: None,
        registry_arp_id: None,
        installer_kind: InstallerKind::Unknown,
        owner_url_hint: None,
        winget: None,
        github: None,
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
        origin: OriginSummary::default(),
        origin_site: None,
        origin_candidates: Vec::new(),
        note: None,
        descriptions: Vec::new(),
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

/// 배포판 패키지를 목록에 더한다. `.deb`로 받아 설치한 프로그램은 제작자가 적은 홈페이지가 GitHub이면 그 저장소에 연결한다.
pub fn add_system_packages(apps: &mut Vec<AppEntry>, packages: Vec<SystemRawEntry>, config: &AppConfig) {
    for entry in packages {
        let info = entry.info;
        let source = match info.manager {
            SystemManager::Apt => SourceKind::Apt,
            SystemManager::Flatpak => SourceKind::Flatpak,
            SystemManager::Snap => SourceKind::Snap,
        };
        let scope = match (info.manager, info.user_install) {
            (SystemManager::Flatpak, true) => "user:",
            (SystemManager::Flatpak, false) => "system:",
            _ => "",
        };
        let branch = info.branch.as_deref().filter(|b| *b != "stable").map(|b| format!("//{b}")).unwrap_or_default();
        let canonical_key = format!("{}:{scope}{}{branch}", info.manager.name(), info.name);
        let github = entry
            .homepage
            .as_deref()
            .filter(|_| info.local)
            .and_then(zone::extract_github_url)
            .and_then(|found| match found {
                GitHubUrlMatch::Repo { owner, repo, original_url: url } => {
                    Some(make_link(&owner, &repo, LinkEvidence::RegistryUrl { field: "Homepage".into(), url }))
                }
                _ => None,
            });
        let mut app = AppEntry {
            installed_version_display: entry.version.clone(),
            installed_version_raw: entry.version,
            publisher: entry.publisher,
            install_location: entry.install_location,
            executable_path: entry.executable_path,
            descriptions: entry.description.map(UntrustedText::system_package_description).into_iter().collect(),
            github,
            // ID는 화면에 보일 이름이 바뀌어도 그대로여야 하므로 패키지 이름으로 정한다.
            ..new_entry(&info.name, canonical_key, source)
        };
        if let Some(title) = entry.title {
            app.name = title;
        }
        app.system_package = Some(info);
        apply_config_overrides(&mut app, config);
        apps.push(app);
    }
    assign_disambiguators(apps);
}

fn is_generic_parent_dir(norm_path: &str) -> bool {
    if HOST == PathStyle::Unix {
        return is_generic_unix_dir(norm_path, &std::env::var("HOME").unwrap_or_default());
    }
    let trimmed = norm_path.trim_end_matches('\\');
    if trimmed.len() <= 2 || trimmed.ends_with(':') {
        return true;
    }
    let generic_suffixes = [
        r"\windows",
        r"\windows\system32",
        r"\windows\syswow64",
        r"\windows\installer",
        r"\program files",
        r"\program files (x86)",
        r"\programdata",
        r"\appdata\local",
        r"\appdata\local\programs",
        r"\appdata\roaming",
        r"\desktop",
        r"\downloads",
        r"\tools",
    ];
    if generic_suffixes.iter().any(|s| trimmed.ends_with(s)) {
        return true;
    }
    // `c:\users\<name>` 형태는 공용 사용자 루트이므로 부모 컨테이너로 쓰지 않는다.
    let segs: Vec<&str> = trimmed.split('\\').collect();
    segs.len() == 3 && segs[1] == "users"
}

/// 여러 프로그램이 함께 있는 폴더. 여기에 있다는 것만으로 같은 프로그램으로 보지 않는다.
fn is_generic_unix_dir(path: &str, home: &str) -> bool {
    let shared = ["", "/bin", "/sbin", "/lib", "/opt", "/usr", "/usr/bin", "/usr/sbin", "/usr/lib", "/usr/share", "/usr/games", "/usr/local", "/usr/local/bin", "/home", "/root", "/snap/bin"];
    let in_home = ["", "/bin", "/.local", "/.local/bin", "/.local/share", "/.config", "/Applications", "/Desktop", "/Downloads"];
    shared.contains(&path)
        || (!home.is_empty() && path.strip_prefix(home.trim_end_matches('/')).is_some_and(|rest| in_home.contains(&rest)))
}

/// 동일한 표시 이름을 가진 별도 설치 항목에 구분용 짧은 한국어 보조 표시를 부여한다.
pub fn assign_disambiguators(apps: &mut [AppEntry]) {
    for app in apps.iter_mut() {
        (app.disambiguator, app.disambiguator_i18n) = (None, None);
    }
    let mut groups: HashMap<String, Vec<usize>> = HashMap::new();
    for (idx, app) in apps.iter().enumerate() {
        let key = app.name.trim().to_lowercase();
        if !key.is_empty() {
            groups.entry(key).or_default().push(idx);
        }
    }
    for indices in groups.into_values() {
        if indices.len() < 2 {
            continue;
        }
        let base_labels: Vec<Message> = indices
            .iter()
            .map(|&i| build_disambiguator_base(&apps[i]))
            .collect();
        let mut counts: HashMap<String, usize> = HashMap::new();
        for lbl in &base_labels {
            *counts.entry(lbl.to_string()).or_insert(0) += 1;
        }
        for (pos, &idx) in indices.iter().enumerate() {
            let base = &base_labels[pos];
            let label = if counts.get(&base.to_string()).copied().unwrap_or(0) > 1 {
                let extra = apps[idx]
                    .install_location
                    .as_deref()
                    .or(apps[idx].executable_path.as_deref())
                    .and_then(|p| Path::new(p).file_name().and_then(|n| n.to_str()))
                    .map(|s| s.to_string())
                    .or_else(|| apps[idx].installed_version_display.clone());
                match extra {
                    Some(e) if !e.is_empty() => msg!(InstallWithExtra, base = base, extra = e),
                    _ => base.clone(),
                }
            } else {
                base.clone()
            };
            (apps[idx].disambiguator, apps[idx].disambiguator_i18n) = sentence(Some(label));
        }
    }
}

fn build_disambiguator_base(app: &AppEntry) -> Message {
    if app.sources == [SourceKind::Portable] {
        let dir = app
            .install_location
            .as_deref()
            .map(Path::new)
            .or_else(|| app.executable_path.as_deref().and_then(|p| Path::new(p).parent()));
        let part = |p: Option<&Path>| p.and_then(Path::file_name).and_then(|n| n.to_str()).map(str::to_string);
        // 폴더 이름이 프로그램 이름과 같으면 어디에 있는지 알 수 없으므로 위 폴더까지 적는다.
        let folder = part(dir).map(|own| match part(dir.and_then(Path::parent)) {
            Some(parent)
                if app.install_location.is_some()
                    && (app.downloads_file.is_some() || own.eq_ignore_ascii_case(&app.name)) =>
            {
                format!("{parent}{}{own}", HOST.separator())
            }
            _ => own,
        });
        return match folder {
            Some(f) => msg!(InstallPortableFolder, folder = f),
            None => msg!(InstallPortable),
        };
    }
    if let ([SourceKind::Npm | SourceKind::Uv], Some(pkg)) = (app.sources.as_slice(), &app.package) {
        let label = match pkg.manager {
            PackageManager::Npm => "npm",
            PackageManager::Uv => "uv",
        };
        return match app.install_location.as_deref() {
            Some(path) => Message::external(format_args!("{label} · {path}")),
            None => Message::external(label),
        };
    }
    if let Some(package) = &app.system_package {
        let manager = package.manager.name();
        return match (package.user_install, package.branch.as_deref().filter(|b| *b != "stable")) {
            (true, _) => msg!(InstallWithExtra, base = manager, extra = msg!(InstallUser)),
            (false, Some(branch)) => msg!(InstallWithExtra, base = manager, extra = branch),
            (false, None) => Message::external(manager),
        };
    }
    if let Some(arp) = app.registry_arp_id.as_deref() {
        let lower = arp.to_ascii_lowercase();
        if lower.contains("steam app ") {
            return Message::external("Steam");
        }
        if lower.contains(r"\user\") {
            return msg!(InstallUser);
        }
        if lower.contains(r"\machine\") {
            return msg!(InstallSystem);
        }
    }
    if app.sources == [SourceKind::Winget] {
        return Message::external("winget");
    }
    msg!(InstallGeneric)
}

/// 사용자 수동 연결, 자동 연결 해제, 무시, 버전 건너뛰기를 앱 항목에 반영한다.
pub fn apply_config_overrides(app: &mut AppEntry, config: &AppConfig) {
    if let Some(manual_full) = config.links.get(&app.canonical_key)
        && let Some((owner, repo)) = split_full_name(manual_full)
    {
        let already_same = app
            .github
            .as_ref()
            .is_some_and(|g| g.full_name.eq_ignore_ascii_case(manual_full));
        if already_same {
            // 자동으로 찾은 저장소를 사용자가 다시 고른 것도 직접 연결한 것이다.
            if let Some(link) = &mut app.github {
                link.evidence = LinkEvidence::UserManual;
            }
        } else {
            app.github = Some(RepoLink {
                repo_id: None,
                repo_replaced: false,
                owner: owner.to_string(),
                repo: repo.to_string(),
                full_name: format!("{owner}/{repo}"),
                html_url: format!("https://github.com/{owner}/{repo}"),
                original_full_name: None,
                owner_changed: false,
                repo_renamed: false,
                archived: None,
                evidence: LinkEvidence::UserManual,
                package: None,
                packages: Vec::new(),
            });
            app.release = None;
            app.check_meta = CheckMeta::default();
        }
    } else if config.unlinked.contains(&app.canonical_key) {
        app.github = None;
        app.owner_url_hint = None;
        app.release = None;
    }

    if let Some(link) = &mut app.github {
        let package = config.link_packages.get(&app.canonical_key).cloned();
        if link.package != package {
            link.package = package;
            app.release = None;
            app.check_meta = CheckMeta::default();
        }
    }
    // 해시로 정한 버전은 그 저장소에 연결되어 있을 때만 근거가 있다.
    if let Some(VersionEvidence::ReleaseDigest { repo, .. }) = &app.version_evidence
        && !app.github.as_ref().is_some_and(|g| g.is_repo(repo))
    {
        app.version_evidence = None;
        app.installed_version_raw = None;
        app.installed_version_display = None;
    }
    app.choose_winget();
    // 연결을 끊었거나, 확정을 취소했거나, 다른 ID로 바꾼 경우 winget의 조회 결과를 지운다.
    app.winget_unlinked = config.unlinked_winget.contains(&app.canonical_key);
    if app.listed_winget().is_some_and(|w| {
        app.winget_unlinked
            || w.confirmed_match.is_some() && config.winget_ids.get(&app.canonical_key) != Some(&w.package_id)
    }) {
        let removed = app.winget.take().or(app.other_winget.take());
        app.unlinked_winget_id = removed.map(|w| w.package_id).filter(|id| !id.is_empty());
        app.descriptions.retain(|d| d.source != "winget_package_description");
    }

    app.unlinked_winget_id = app.unlinked_winget_id.take().filter(|_| app.winget_unlinked);

    app.ignored = config.ignored.contains(&app.canonical_key);
    app.protected = config.protected.contains(&app.canonical_key);
    app.skipped_version = config.skipped_versions.get(&app.canonical_key).cloned();
    app.note = config.notes.get(&app.canonical_key).cloned();
    // 상태는 `status::evaluate_pin`이 정한다.
    app.pin = config.pinned_versions.get(&app.canonical_key).map(|pin| PinStatus { pin: pin.clone(), state: PinState::default(), matches: true });
    app.setup = config.setups.get(&app.canonical_key).cloned();
    if let Some(link) = app.github.as_mut().filter(|link| link.repo_id.is_none())
        && let Some(installed) = app.setup.as_ref().and_then(|s| s.installed.as_ref())
        && link.is_repo(&installed.repo)
    {
        link.repo_id = installed.repo_id;
    }
    // 무설치 프로그램에는 등록된 설치 날짜가 없으므로 이 프로그램으로 설치한 날짜를 쓴다.
    let installed_at = app.setup.as_ref().and_then(|s| s.installed.as_ref()?.installed_at.get(..10).map(str::to_string));
    app.installed_at = app.installed_at.take().or(installed_at);
    app.origin_hidden = config.origin_hidden.contains(&app.canonical_key);

    app.management = app.management_channel();
    app.origin = origin::compute_origin_summary(app);
    app.unknown_origin_exclusion =
        origin::compute_unknown_origin_exclusion(app, &config.origin_hidden);
}

fn build_registry_repo_link(reg: &RegistryRawEntry) -> Option<RepoLink> {
    if let Some((owner, repo, field, url)) = &reg.github_repo {
        return Some(make_link(
            owner,
            repo,
            LinkEvidence::RegistryUrl {
                field: field.clone(),
                url: url.clone(),
            },
        ));
    }
    if let Some((owner, repo, file_path, url)) = &reg.zone_github {
        return Some(make_link(
            owner,
            repo,
            LinkEvidence::ZoneIdentifier {
                file_path: file_path.clone(),
                url: url.clone(),
            },
        ));
    }
    None
}

fn build_portable_repo_link(p: &PortableRawEntry) -> Option<RepoLink> {
    if let Some((owner, repo, file_path, url)) = &p.github_zone {
        return Some(make_link(
            owner,
            repo,
            LinkEvidence::ZoneIdentifier {
                file_path: file_path.clone(),
                url: url.clone(),
            },
        ));
    }
    if let Some((owner, repo)) = &p.update_repo {
        let evidence = LinkEvidence::AppImageUpdate {
            file_path: p.executable_path.clone(),
            url: format!("https://github.com/{owner}/{repo}"),
        };
        return Some(make_link(owner, repo, evidence));
    }
    None
}

pub(crate) fn make_link(owner: &str, repo: &str, evidence: LinkEvidence) -> RepoLink {
    let full = format!("{owner}/{repo}");
    RepoLink {
        repo_id: None,
        repo_replaced: false,
        owner: owner.to_string(),
        repo: repo.to_string(),
        html_url: format!("https://github.com/{full}"),
        full_name: full,
        original_full_name: None,
        owner_changed: false,
        repo_renamed: false,
        archived: None,
        evidence,
        package: None,
        packages: Vec::new(),
    }
}

fn extract_exe_from_icon(display_icon: &str) -> Option<String> {
    let trimmed = display_icon.trim();
    let path_part = if let Some(rest) = trimmed.strip_prefix('"') {
        rest.split('"').next().unwrap_or("")
    } else {
        trimmed.split(',').next().unwrap_or("")
    }
    .trim();
    if path_part.to_ascii_lowercase().ends_with(".exe") {
        Some(path_part.to_string())
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::sample;

    /// winget은 ARM64 PC에서 64비트 등록 항목을 `ARP\Machine\Arm64\...`로 적는다. PatchCrab의 ID는 `X64`이다.
    #[test]
    fn merges_winget_arm64_identifiers_by_product_code() {
        let reg = RegistryRawEntry {
            arp_id: r"ARP\Machine\X64\SampleEditor".into(),
            subkey: "SampleEditor".into(),
            display_name: "Sample Editor".into(),
            display_version: Some("1.0.0".into()),
            publisher: None,
            install_location: None,
            install_date: None,
            executable_path: None,
            display_icon: None,
            installer_kind: InstallerKind::Exe,
            github_repo: None,
            github_owner: None,
            zone_github: None,
            site_origin: None,
        };
        let wg = WingetRawEntry {
            id: "Acme.SampleEditor".into(),
            name: "Sample Editor".into(),
            local_identifier: Some(r"ARP\Machine\Arm64\SampleEditor".into()),
            product_code: Some("sampleeditor".into()),
            ..WingetRawEntry::default()
        };
        let merged = merge_sources(vec![reg], vec![wg], vec![], &HashMap::new(), &AppConfig::default());
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].sources, [SourceKind::Registry, SourceKind::Winget]);
    }

    #[test]
    fn merges_registry_and_winget_into_single_both_entry() {
        let reg = vec![RegistryRawEntry {
            arp_id: r"ARP\Machine\X86\{demo-id}_is1".into(),
            subkey: "{demo-id}_is1".into(),
            display_name: "Demo Overlay 5.0.0".into(),
            display_version: Some("5.0.0".into()),
            publisher: Some("Acme".into()),
            install_location: Some(r"C:\Program Files\HostApp".into()),
            install_date: None,
            executable_path: None,
            display_icon: None,
            installer_kind: InstallerKind::Exe,
            github_repo: Some((
                "acme".into(),
                "demo-overlay".into(),
                "URLInfoAbout".into(),
                "https://github.com/acme/demo-overlay".into(),
            )),
            github_owner: None,
            zone_github: None,
            site_origin: None,
        }];
        let wg = vec![WingetRawEntry {
            id: "Acme.DemoOverlay".into(),
            name: "Demo Overlay".into(),
            version: Some("5.0.0".into()),
            local_identifier: Some(r"ARP\Machine\X86\{demo-id}_is1".into()),
            available_version: Some("5.1.3".into()),
            upgrade_source: Some("winget".into()),
            ..WingetRawEntry::default()
        }];

        let merged = merge_sources(reg, wg, vec![], &HashMap::new(), &AppConfig::default());
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].management, ManagementChannel::Both);
        assert_eq!(merged[0].sources, vec![SourceKind::Registry, SourceKind::Winget]);
        assert_eq!(
            merged[0].winget.as_ref().and_then(|w| w.available_version.as_deref()),
            Some("5.1.3")
        );
        assert_eq!(
            merged[0].github.as_ref().map(|g| g.full_name.as_str()),
            Some("acme/demo-overlay")
        );
    }

    #[test]
    fn deduplicates_portable_inside_registered_install_dir() {
        let reg = vec![RegistryRawEntry {
            arp_id: r"ARP\User\X64\SampleApp".into(),
            subkey: "SampleApp".into(),
            display_name: "SampleApp".into(),
            display_version: Some("1.0.0".into()),
            publisher: None,
            install_location: Some(r"C:\Apps\SampleApp".into()),
            install_date: None,
            executable_path: None,
            display_icon: None,
            installer_kind: InstallerKind::Exe,
            github_repo: None,
            github_owner: None,
            zone_github: None,
            site_origin: None,
        }];
        let port = vec![PortableRawEntry {
            name: "SampleApp".into(),
            id_seed_name: None,
            version: Some("1.0.0".into()),
            publisher: None,
            install_location: Some(r"C:\Apps\SampleApp".into()),
            executable_path: r"C:\Apps\SampleApp\sample.exe".into(),
            github_zone: Some((
                "acme".into(),
                "sample-app".into(),
                r"C:\Apps\SampleApp\sample.exe".into(),
                "https://github.com/acme/sample-app".into(),
            )),
            update_repo: None,
            downloads_origin: None,
            site_origin: None,
            manual_registered: false,
            downloads_file: None,
        }];

        let merged = merge_sources(reg, vec![], port, &HashMap::new(), &AppConfig::default());
        assert_eq!(merged.len(), 1);
        assert_eq!(
            merged[0].executable_path.as_deref(),
            Some(r"C:\Apps\SampleApp\sample.exe")
        );
        assert!(merged[0].github.is_some());
    }

    #[test]
    fn applies_unlink_ignore_and_skip_overrides() {
        let key = "reg:arp\\user\\x64\\sample";
        let mut cfg = AppConfig::default();
        cfg.unlinked.insert(key.into());
        cfg.ignored.insert(key.into());
        cfg.skipped_versions.insert(key.into(), "2.0.0".into());

        let reg = vec![RegistryRawEntry {
            arp_id: r"ARP\User\X64\Sample".into(),
            subkey: "Sample".into(),
            display_name: "Sample".into(),
            display_version: Some("1.0.0".into()),
            publisher: None,
            install_location: None,
            install_date: None,
            executable_path: None,
            display_icon: None,
            installer_kind: InstallerKind::Exe,
            github_repo: Some((
                "acme".into(),
                "sample".into(),
                "URLInfoAbout".into(),
                "https://github.com/acme/sample".into(),
            )),
            github_owner: None,
            zone_github: None,
            site_origin: None,
        }];

        let merged = merge_sources(reg, vec![], vec![], &HashMap::new(), &cfg);
        assert!(merged[0].github.is_none());
        assert!(merged[0].ignored);
        assert_eq!(merged[0].skipped_version.as_deref(), Some("2.0.0"));
        assert_eq!(merged[0].management, ManagementChannel::Unmanaged);
    }

    #[test]
    fn standalone_portable_does_not_absorb_sibling_subfolder_app() {
        let port = vec![
            PortableRawEntry {
                name: "RootTool".into(),
                id_seed_name: None,
                version: None,
                publisher: None,
                install_location: None,
                executable_path: r"C:\Portable\RootTool.exe".into(),
                github_zone: None,
                update_repo: None,
                downloads_origin: None,
                site_origin: None,
                manual_registered: false,
                downloads_file: None,
            },
            PortableRawEntry {
                name: "ChildFolderApp".into(),
                id_seed_name: None,
                version: Some("1.0.1".into()),
                publisher: None,
                install_location: Some(r"C:\Portable\ChildFolderApp-v1.0.1".into()),
                executable_path: r"C:\Portable\ChildFolderApp-v1.0.1\ChildFolderApp.exe".into(),
                github_zone: Some((
                    "acme".into(),
                    "child-app".into(),
                    r"C:\Portable\ChildFolderApp-v1.0.1\ChildFolderApp.exe".into(),
                    "https://github.com/acme/child-app".into(),
                )),
                update_repo: None,
                downloads_origin: None,
                site_origin: None,
                manual_registered: false,
                downloads_file: None,
            },
        ];

        let merged = merge_sources(vec![], vec![], port, &HashMap::new(), &AppConfig::default());
        assert_eq!(merged.len(), 2);
        let root = merged.iter().find(|a| a.name == "RootTool").unwrap();
        let child = merged.iter().find(|a| a.name == "ChildFolderApp").unwrap();
        assert!(root.github.is_none());
        assert_eq!(
            child.github.as_ref().map(|g| g.full_name.as_str()),
            Some("acme/child-app")
        );
    }

    #[test]
    fn merges_portable_via_registry_executable_parent_and_disambiguates_distinct_installs() {
        let reg = vec![RegistryRawEntry {
            arp_id: r"ARP\Machine\X64\SampleViewer".into(),
            subkey: "SampleViewer".into(),
            display_name: "SampleViewer".into(),
            display_version: Some("1.5.0".into()),
            publisher: Some("Acme".into()),
            install_location: None,
            install_date: None,
            executable_path: Some(sample(r"C:\Apps\SampleViewer\viewer.exe")),
            display_icon: None,
            installer_kind: InstallerKind::Exe,
            github_repo: None,
            github_owner: None,
            zone_github: None,
            site_origin: None,
        }];
        let port = vec![
            PortableRawEntry {
                name: "SampleViewer".into(),
                id_seed_name: None,
                version: Some("1.5.0".into()),
                publisher: Some("Acme".into()),
                install_location: Some(sample(r"C:\Apps\SampleViewer")),
                executable_path: sample(r"C:\Apps\SampleViewer\sub\helper_viewer.exe"),
                github_zone: None,
                update_repo: None,
                downloads_origin: None,
                site_origin: None,
                manual_registered: false,
                downloads_file: None,
            },
            PortableRawEntry {
                name: "SampleViewer".into(),
                id_seed_name: None,
                version: Some("2.0.0".into()),
                publisher: Some("Acme".into()),
                install_location: Some(sample(r"C:\Portable\SampleViewer-v2")),
                executable_path: sample(r"C:\Portable\SampleViewer-v2\viewer.exe"),
                github_zone: None,
                update_repo: None,
                downloads_origin: None,
                site_origin: None,
                manual_registered: false,
                downloads_file: None,
            },
        ];

        let merged = merge_sources(reg, vec![], port, &HashMap::new(), &AppConfig::default());
        assert_eq!(merged.len(), 2);
        let reg_entry = merged.iter().find(|a| a.registry_arp_id.is_some()).unwrap();
        let port_entry = merged.iter().find(|a| a.registry_arp_id.is_none()).unwrap();
        assert_eq!(reg_entry.disambiguator.as_deref(), Some("모든 사용자용"));
        assert_eq!(
            port_entry.disambiguator.as_deref(),
            Some("무설치 · SampleViewer-v2")
        );
    }

    #[test]
    fn preserves_stable_id_and_manual_link_when_folder_version_is_stripped() {
        let exe_path = r"C:\Portable\mirror-win64-v5.1\mirror.exe";
        let canonical_key = format!("portable:{}", normalize_path_key(exe_path));
        let mut cfg = AppConfig::default();
        cfg.links.insert(canonical_key.clone(), "example/mirror".into());

        let old_entry = PortableRawEntry {
            name: "mirror-win64-v5.1".into(),
            id_seed_name: None,
            version: Some("5.1".into()),
            publisher: None,
            install_location: Some(r"C:\Portable\mirror-win64-v5.1".into()),
            executable_path: exe_path.into(),
            github_zone: None,
            update_repo: None,
            downloads_origin: None,
            site_origin: None,
            manual_registered: false,
            downloads_file: None,
        };
        let new_entry = PortableRawEntry {
            name: "mirror-win64".into(),
            id_seed_name: Some("mirror-win64-v5.1".into()),
            version: Some("v5.2".into()),
            publisher: None,
            install_location: Some(r"C:\Portable\mirror-win64-v5.1".into()),
            executable_path: exe_path.into(),
            github_zone: None,
            update_repo: None,
            downloads_origin: None,
            site_origin: None,
            manual_registered: false,
            downloads_file: None,
        };

        let merged_old = merge_sources(vec![], vec![], vec![old_entry], &HashMap::new(), &cfg);
        let merged_new = merge_sources(vec![], vec![], vec![new_entry], &HashMap::new(), &cfg);

        assert_eq!(merged_new[0].name, "mirror-win64");
        assert_eq!(merged_new[0].id, merged_old[0].id);
        assert_eq!(merged_new[0].canonical_key, merged_old[0].canonical_key);
        assert_eq!(
            merged_new[0].github.as_ref().map(|g| g.full_name.as_str()),
            Some("example/mirror")
        );
    }

    #[test]
    fn deduplicates_portable_matching_display_icon_or_registered_install_dir() {
        let reg = vec![RegistryRawEntry {
            arp_id: r"ARP\Machine\X64\IconApp".into(),
            subkey: "IconApp".into(),
            display_name: "IconApp".into(),
            display_version: Some("1.0.0".into()),
            publisher: Some("Example".into()),
            install_location: None,
            install_date: None,
            executable_path: None,
            display_icon: Some(format!("\"{}\",0", sample(r"C:\CustomApps\IconApp\iconapp.exe"))),
            installer_kind: InstallerKind::Exe,
            github_repo: None,
            github_owner: None,
            zone_github: None,
            site_origin: None,
        }];
        let port = vec![
            PortableRawEntry {
                name: "IconApp".into(),
                id_seed_name: None,
                version: Some("1.0.0".into()),
                publisher: None,
                install_location: None,
                executable_path: sample(r"C:\CustomApps\IconApp\iconapp.exe"),
                github_zone: None,
                update_repo: None,
                downloads_origin: None,
                site_origin: None,
                manual_registered: false,
                downloads_file: None,
            },
            PortableRawEntry {
                name: "Helper".into(),
                id_seed_name: None,
                version: Some("1.0.0".into()),
                publisher: None,
                install_location: None,
                executable_path: sample(r"C:\CustomApps\IconApp\sub\helper.exe"),
                github_zone: None,
                update_repo: None,
                downloads_origin: None,
                site_origin: None,
                manual_registered: false,
                downloads_file: None,
            },
        ];

        let merged = merge_sources(reg, vec![], port, &HashMap::new(), &AppConfig::default());
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].name, "IconApp");
    }

    #[test]
    fn downloads_map_does_not_auto_link_but_exe_zone_and_registry_url_do() {
        let mut dl_map = HashMap::new();
        dl_map.insert(
            "downloadedtool-v1.0.0".to_string(),
            DownloadsOrigin {
                archive_path: r"C:\Users\Demo\Downloads\DownloadedTool-v1.0.0.zip".into(),
                archive_stem: "DownloadedTool-v1.0.0".into(),
                normalized_stem: "downloadedtool".into(),
                owner: "acme".into(),
                repo: "downloaded-tool".into(),
                source_url: "https://github.com/acme/downloaded-tool/releases/tag/v1.0.0".into(),
                extracted_version: Some("1.0.0".into()),
            },
        );
        let reg_from_dl = RegistryRawEntry {
            arp_id: r"ARP\User\X64\DownloadedTool".into(),
            subkey: "DownloadedTool".into(),
            display_name: "DownloadedTool".into(),
            display_version: Some("1.0.0".into()),
            publisher: None,
            install_location: Some(r"C:\Apps\DownloadedTool-v1.0.0".into()),
            install_date: Some("2026-12-01".into()),
            executable_path: None,
            display_icon: None,
            installer_kind: InstallerKind::Exe,
            github_repo: None,
            github_owner: None,
            zone_github: None,
            site_origin: None,
        };
        let port_from_dl = PortableRawEntry {
            name: "DownloadedPortable".into(),
            id_seed_name: None,
            version: Some("1.0.0".into()),
            publisher: None,
            install_location: Some(r"C:\Portable\DownloadedPortable-v1.0.0".into()),
            executable_path: r"C:\Portable\DownloadedPortable-v1.0.0\dp.exe".into(),
            github_zone: None,
            update_repo: None,
            downloads_origin: dl_map.values().next().cloned(),
            site_origin: None,
            manual_registered: false,
            downloads_file: None,
        };
        let reg_with_zone = RegistryRawEntry {
            arp_id: r"ARP\User\X64\DirectZoneApp".into(),
            subkey: "DirectZoneApp".into(),
            display_name: "DirectZoneApp".into(),
            display_version: Some("1.0.0".into()),
            publisher: None,
            install_location: None,
            install_date: None,
            executable_path: Some(r"C:\Apps\DirectZoneApp\dza.exe".into()),
            display_icon: None,
            installer_kind: InstallerKind::Exe,
            github_repo: None,
            github_owner: None,
            zone_github: Some((
                "acme".into(),
                "direct-zone-app".into(),
                r"C:\Apps\DirectZoneApp\dza.exe".into(),
                "https://github.com/acme/direct-zone-app".into(),
            )),
            site_origin: None,
        };

        let merged = merge_sources(
            vec![reg_from_dl, reg_with_zone],
            vec![],
            vec![port_from_dl],
            &dl_map,
            &AppConfig::default(),
        );
        let dl_reg = merged.iter().find(|a| a.registry_arp_id.as_deref() == Some(r"ARP\User\X64\DownloadedTool")).unwrap();
        assert!(dl_reg.github.is_none(), "Downloads map must not auto-link");
        assert_eq!(dl_reg.installed_at.as_deref(), Some("2026-12-01"));

        let dl_port = merged.iter().find(|a| a.sources == [SourceKind::Portable]).unwrap();
        assert!(dl_port.github.is_none(), "Portable downloads_origin must not auto-link");

        let direct = merged.iter().find(|a| a.name == "DirectZoneApp").unwrap();
        assert_eq!(direct.github.as_ref().map(|g| g.full_name.as_str()), Some("acme/direct-zone-app"));
    }

    #[test]
    fn drops_results_that_no_longer_match_the_settings() {
        let mut app = merge_sources(
            vec![],
            vec![],
            vec![PortableRawEntry {
                name: "SampleBlocker".into(),
                id_seed_name: None,
                version: None,
                publisher: None,
                install_location: None,
                executable_path: r"D:\Tools\SampleBlocker.exe".into(),
                github_zone: None,
                update_repo: None,
                downloads_origin: None,
                site_origin: None,
                manual_registered: false,
                downloads_file: None,
            }],
            &HashMap::new(),
            &AppConfig::default(),
        )
        .remove(0);
        let key = app.canonical_key.clone();
        let mut config = AppConfig::default();
        config.link_repo(&key, "acme/blocker".into(), None);
        config.winget_ids.insert(key.clone(), "Acme.Blocker".into());
        apply_config_overrides(&mut app, &config);
        app.installed_version_raw = Some("v2.2.4".into());
        app.version_evidence = Some(VersionEvidence::ReleaseDigest {
            repo: "acme/blocker".into(),
            tag: "v2.2.4".into(),
            file_name: "blocker.exe".into(),
        });
        app.winget = Some(WingetInfo {
            package_id: "Acme.Blocker".into(),
            installed_version: None,
            available_version: None,
            source: None,
            local_identifier: None,
            installed_scope: None,
            installer_category: None,
            confirmed_match: Some(crate::model::WingetMatch::Matched),
            ..Default::default()
        });
        apply_config_overrides(&mut app, &config);
        assert!(app.version_evidence.is_some() && app.winget.is_some());

        // 다른 저장소로 바꾸면 해시로 정한 버전의 근거가 없어지고, 확정을 취소하면 winget 정보도 지운다.
        config.link_repo(&key, "other/blocker".into(), Some("@other/blocker".into()));
        config.winget_ids.clear();
        apply_config_overrides(&mut app, &config);
        assert_eq!(app.installed_version_raw, None);
        assert!(app.version_evidence.is_none() && app.winget.is_none());
        assert_eq!(app.github.unwrap().package.as_deref(), Some("@other/blocker"));
    }
}
