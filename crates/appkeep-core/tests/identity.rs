//! @file identity.rs
//! @brief 저장된 설정과 기록을 찾는 ID와 경로 키의 고정값 확인
//!
//! 여기에 적은 값이 달라지면 이미 저장한 메모, 연결한 저장소, 기록이 다른 프로그램의 것이 된다. 값을 코드에 맞춰 고치지 않는다.

use appkeep_core::detect::merge::{add_tool_packages, merge_sources};
use appkeep_core::detect::portable::PortableRawEntry;
use appkeep_core::detect::registry::RegistryRawEntry;
use appkeep_core::detect::tool_command::ToolRawEntry;
use appkeep_core::detect::winget::WingetRawEntry;
use appkeep_core::model::{AppConfig, InstallerKind, PackageInfo, PackageManager, PackageOrigin, stable_app_id};
use appkeep_core::state::normalize_exe_path_key;
use std::collections::HashMap;

fn registry(arp_id: &str, name: &str) -> RegistryRawEntry {
    RegistryRawEntry {
        arp_id: arp_id.into(),
        subkey: arp_id.rsplit('\\').next().unwrap().into(),
        display_name: name.into(),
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
    }
}

fn keys(portable_path: &str) -> Vec<(String, String)> {
    let winget = WingetRawEntry {
        id: "Acme.SampleTool".into(),
        name: "Sample Tool".into(),
        available_version: Some("2.0".into()),
        ..Default::default()
    };
    let portable = PortableRawEntry {
        name: "Mirror".into(),
        id_seed_name: None,
        version: None,
        publisher: None,
        install_location: None,
        executable_path: portable_path.into(),
        github_zone: None,
        downloads_origin: None,
        site_origin: None,
        manual_registered: false,
        downloads_file: None,
    };
    let mut apps = merge_sources(
        vec![registry(r"ARP\Machine\X64\SampleEditor", "Sample Editor"), registry(r"ARP\User\X64\한글 도구", "한글 도구")],
        vec![winget],
        vec![portable],
        &HashMap::new(),
        &AppConfig::default(),
    );
    let tool = |manager, name: &str| ToolRawEntry {
        info: PackageInfo {
            manager,
            name: name.into(),
            origin: PackageOrigin::PublicRegistry,
            latest_version: None,
            published_at: None,
            age_days: None,
            checked_at: None,
            lookup_error: None,
            update_command: None,
            command_unavailable: None,
            command_parts: None,
        },
        version: Some("1.0.0".into()),
        install_path: "tools".into(),
    };
    add_tool_packages(&mut apps, vec![tool(PackageManager::Npm, "@Acme/Cli"), tool(PackageManager::Uv, "Ruff")], &AppConfig::default());
    apps.into_iter().map(|a| (a.id, a.canonical_key)).collect()
}

fn expected(rows: &[(&str, &str)]) -> Vec<(String, String)> {
    rows.iter().map(|(id, key)| (id.to_string(), key.to_string())).collect()
}

/// 13차에서 Linux를 지원하기 전의 코드로 얻은 값이다.
#[cfg(windows)]
#[test]
fn windows_ids_and_keys_do_not_change() {
    assert_eq!(
        keys(r"C:/Tools/Mirror\Mirror.EXE"),
        expected(&[
            ("sample-editor-57fc9ce1", r"reg:arp\machine\x64\sampleeditor"),
            ("app-c1e06586", r"reg:arp\user\x64\한글 도구"),
            ("sample-tool-a8f950b8", "winget:acme.sampletool"),
            ("mirror-6d4acb97", r"portable:c:\tools\mirror\mirror.exe"),
            ("acme-cli-96e64eee", "npm:@acme/cli"),
            ("ruff-a40a0508", "uv:ruff"),
        ])
    );
    assert_eq!(normalize_exe_path_key(r#" "C:/Tools/Mirror\Mirror.EXE" "#), r"c:\tools\mirror\mirror.exe");
    assert_eq!(normalize_exe_path_key(r"C:\도구\Ä\"), r"c:\도구\Ä");
    assert_eq!(normalize_exe_path_key(r"\\Server\Share\App.exe"), r"\\server\share\app.exe");
    assert_eq!(normalize_exe_path_key("/opt/Foo/Bar"), r"\opt\foo\bar");
    assert_eq!(stable_app_id("Mirror", r"portable:C:\Tools\Mirror\Mirror.EXE"), "mirror-6d4acb97");
}
