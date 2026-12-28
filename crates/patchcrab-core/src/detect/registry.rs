//! @file registry.rs
//! @brief Windows 제거 목록 레지스트리(HKLM 64/32비트, HKCU) 스캔

#[cfg(windows)]
use crate::detect::zone::{self, GitHubUrlMatch};
#[cfg(windows)]
use crate::model::SiteOriginEvidence;
use crate::model::{InstallerKind, SiteOrigin};
#[cfg(windows)]
use chrono::NaiveDate;
use chrono::{DateTime, Utc};
#[cfg(windows)]
use std::collections::HashSet;
#[cfg(windows)]
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistryRawEntry {
    pub arp_id: String,
    pub subkey: String,
    pub display_name: String,
    pub display_version: Option<String>,
    pub publisher: Option<String>,
    pub install_location: Option<String>,
    pub install_date: Option<String>,
    pub executable_path: Option<String>,
    pub display_icon: Option<String>,
    pub installer_kind: InstallerKind,
    pub github_repo: Option<(String, String, String, String)>, // (owner, repo, field, url)
    pub github_owner: Option<(String, String, String)>,        // (owner, field, url)
    pub zone_github: Option<(String, String, String, String)>, // (owner, repo, file_path, url)
    pub site_origin: Option<SiteOrigin>,
}

/// 제거 목록에서 삭제에 필요한 값만 읽은 결과.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UninstallInfo {
    pub subkey: String,
    pub uninstall_string: Option<String>,
    pub windows_installer: bool,
    /// Windows 설정에서도 제거 단추를 막는 표시(`NoRemove`)
    pub no_remove: bool,
}

impl UninstallInfo {
    /// Windows Installer로 설치한 프로그램이면 `{제품 코드}`를 돌려준다.
    pub fn msi_product_code(&self) -> Option<String> {
        let command = self.uninstall_string.as_deref().unwrap_or_default();
        if !self.windows_installer && !command.to_ascii_lowercase().contains("msiexec") {
            return None;
        }
        let in_command = command
            .find('{')
            .and_then(|start| command.get(start..start + 38))
            .filter(|code| is_pure_guid_subkey(code));
        in_command
            .or_else(|| Some(self.subkey.as_str()).filter(|s| is_pure_guid_subkey(s)))
            .map(str::to_string)
    }
}

/// `ARP\Machine\X64\키` 형식의 ID가 가리키는 제거 정보를 다시 읽는다. 등록이 없으면 `None`이다.
#[cfg(windows)]
pub fn read_uninstall_info(arp_id: &str) -> Option<UninstallInfo> {
    let key = open_uninstall_key(arp_id)?;
    let flag = |name: &str| key.get_value::<u32, _>(name).is_ok_and(|v| v == 1);
    Some(UninstallInfo {
        subkey: arp_id.splitn(4, '\\').nth(3)?.to_string(),
        uninstall_string: read_reg_str(&key, "UninstallString"),
        windows_installer: flag("WindowsInstaller"),
        no_remove: flag("NoRemove"),
    })
}

#[cfg(windows)]
pub(crate) fn open_uninstall_key(arp_id: &str) -> Option<winreg::RegKey> {
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY, KEY_WOW64_64KEY};
    let mut parts = arp_id.splitn(4, '\\');
    let (_, scope, arch, subkey) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
    let root = if scope.eq_ignore_ascii_case("user") { HKEY_CURRENT_USER } else { HKEY_LOCAL_MACHINE };
    let view = if arch.eq_ignore_ascii_case("x86") { KEY_WOW64_32KEY } else { KEY_WOW64_64KEY };
    RegKey::predef(root)
        .open_subkey_with_flags(
            format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{subkey}"),
            KEY_READ | view,
        )
        .ok()
}

#[cfg(not(windows))]
pub fn read_uninstall_info(_arp_id: &str) -> Option<UninstallInfo> {
    None
}

/// 등록을 마지막으로 쓴 시각
#[cfg(windows)]
pub fn written_at(arp_id: &str) -> Option<DateTime<Utc>> {
    key_written_at(&open_uninstall_key(arp_id)?)
}

#[cfg(not(windows))]
pub fn written_at(_arp_id: &str) -> Option<DateTime<Utc>> {
    None
}

#[cfg(windows)]
fn key_written_at(key: &winreg::RegKey) -> Option<DateTime<Utc>> {
    let t = key.query_info().ok()?.get_last_write_time_system();
    let day = NaiveDate::from_ymd_opt(t.wYear.into(), t.wMonth.into(), t.wDay.into())?;
    Some(day.and_hms_milli_opt(t.wHour.into(), t.wMinute.into(), t.wSecond.into(), t.wMilliseconds.into())?.and_utc())
}

/// 레지스트리 `InstallDate` (`YYYYMMDD` 또는 `YYYY-MM-DD`)를 `YYYY-MM-DD`로 정규화한다.
pub fn parse_install_date(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.len() == 8 && trimmed.bytes().all(|b| b.is_ascii_digit()) {
        let y = &trimmed[0..4];
        let m = &trimmed[4..6];
        let d = &trimmed[6..8];
        let mv: u32 = m.parse().ok()?;
        let dv: u32 = d.parse().ok()?;
        let yv: u32 = y.parse().ok()?;
        if (1990..=2100).contains(&yv) && (1..=12).contains(&mv) && (1..=31).contains(&dv) {
            return Some(format!("{y}-{m}-{d}"));
        }
        return None;
    }
    if trimmed.len() >= 10
        && trimmed.as_bytes().get(4) == Some(&b'-')
        && trimmed.as_bytes().get(7) == Some(&b'-')
    {
        let date_part = &trimmed[..10];
        let yv: u32 = date_part[0..4].parse().ok()?;
        let mv: u32 = date_part[5..7].parse().ok()?;
        let dv: u32 = date_part[8..10].parse().ok()?;
        if (1990..=2100).contains(&yv) && (1..=12).contains(&mv) && (1..=31).contains(&dv) {
            return Some(date_part.to_string());
        }
    }
    None
}

/// 레지스트리 하위 키가 접미사 없는 순수 GUID(`{xxxxxxxx-...}`)인지 판별한다.
pub fn is_pure_guid_subkey(subkey: &str) -> bool {
    let s = subkey.trim();
    if s.len() != 38 || !s.starts_with('{') || !s.ends_with('}') {
        return false;
    }
    let bytes = s.as_bytes();
    for (idx, &b) in bytes[1..37].iter().enumerate() {
        if matches!(idx, 8 | 13 | 18 | 23) {
            if b != b'-' {
                return false;
            }
        } else if !b.is_ascii_hexdigit() {
            return false;
        }
    }
    true
}

fn uninstall_str_looks_like_exe_non_msi(uninstall_str: Option<&str>) -> bool {
    let Some(raw) = uninstall_str else {
        return false;
    };
    let lower = raw.to_ascii_lowercase();
    if lower.contains("msiexec") {
        return false;
    }
    lower.contains(".exe")
}

pub fn classify_registry_installer_kind(
    subkey: &str,
    windows_installer_flag: u32,
    uninstall_string: Option<&str>,
) -> InstallerKind {
    if windows_installer_flag == 1 {
        return InstallerKind::Msi;
    }
    if is_pure_guid_subkey(subkey) && !uninstall_str_looks_like_exe_non_msi(uninstall_string) {
        return InstallerKind::Msi;
    }
    InstallerKind::Exe
}

#[cfg(windows)]
pub fn scan_registry() -> Vec<RegistryRawEntry> {
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY, KEY_WOW64_64KEY};

    let targets = [
        (
            HKEY_LOCAL_MACHINE,
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
            KEY_READ | KEY_WOW64_64KEY,
            "ARP\\Machine\\X64",
        ),
        (
            HKEY_LOCAL_MACHINE,
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
            KEY_READ | KEY_WOW64_32KEY,
            "ARP\\Machine\\X86",
        ),
        (
            HKEY_CURRENT_USER,
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
            KEY_READ | KEY_WOW64_64KEY,
            "ARP\\User\\X64",
        ),
        (
            HKEY_CURRENT_USER,
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
            KEY_READ | KEY_WOW64_32KEY,
            "ARP\\User\\X86",
        ),
    ];

    let mut out = Vec::new();
    let mut seen_hkcu = HashSet::new();

    for (root_hkey, path, flags, arp_prefix) in targets {
        let root = RegKey::predef(root_hkey);
        let Ok(uninstall) = root.open_subkey_with_flags(path, flags) else {
            continue;
        };
        let is_hkcu = arp_prefix.starts_with("ARP\\User");
        for subkey_name in uninstall.enum_keys().flatten() {
            if is_hkcu && !seen_hkcu.insert(subkey_name.to_ascii_lowercase()) {
                continue;
            }
            let Ok(key) = uninstall.open_subkey_with_flags(&subkey_name, flags) else {
                continue;
            };
            let display_name = read_reg_str(&key, "DisplayName").unwrap_or_default();
            if display_name.is_empty() {
                continue;
            }
            let sys_comp: u32 = key.get_value("SystemComponent").unwrap_or(0);
            if sys_comp == 1 {
                continue;
            }
            if read_reg_str(&key, "ParentKeyName").is_some_and(|s| !s.is_empty()) {
                continue;
            }
            if let Some(rel_type) = read_reg_str(&key, "ReleaseType") {
                let lower = rel_type.to_ascii_lowercase();
                if lower == "update" || lower == "hotfix" || lower == "security update" {
                    continue;
                }
            }

            let display_version = read_reg_str(&key, "DisplayVersion");
            let publisher = read_reg_str(&key, "Publisher");
            let install_location = read_reg_str(&key, "InstallLocation").map(|s| clean_dir_path(&s));
            let install_date = read_reg_str(&key, "InstallDate").and_then(|s| parse_install_date(&s));
            let display_icon = read_reg_str(&key, "DisplayIcon");
            let windows_installer_flag: u32 = key.get_value("WindowsInstaller").unwrap_or(0);
            let uninstall_string = read_reg_str(&key, "UninstallString");
            let installer_kind = classify_registry_installer_kind(
                &subkey_name,
                windows_installer_flag,
                uninstall_string.as_deref(),
            );
            let executable_path =
                guess_executable(display_icon.as_deref(), install_location.as_deref());

            let url_fields = [
                ("URLUpdateInfo", read_reg_str(&key, "URLUpdateInfo")),
                ("URLInfoAbout", read_reg_str(&key, "URLInfoAbout")),
                ("HelpLink", read_reg_str(&key, "HelpLink")),
                ("Publisher", publisher.clone()),
            ];
            let mut github_repo = None;
            let mut github_owner = None;
            let mut site_from_reg = None;
            for (field, val) in url_fields {
                let Some(url) = val else { continue };
                match zone::extract_github_url(&url) {
                    Some(GitHubUrlMatch::Repo {
                        owner,
                        repo,
                        original_url,
                    }) if github_repo.is_none() => {
                        github_repo = Some((owner, repo, field.to_string(), original_url));
                    }
                    Some(GitHubUrlMatch::OwnerOnly {
                        owner,
                        original_url,
                    }) if github_owner.is_none() => {
                        github_owner = Some((owner, field.to_string(), original_url));
                    }
                    _ => {
                        if site_from_reg.is_none()
                            && field != "Publisher"
                            && url.trim().starts_with("https://")
                            && let Some(clean) = zone::sanitize_origin_url(&url)
                            && let Some(host) = zone::extract_url_host(&clean)
                        {
                            site_from_reg = Some(SiteOrigin {
                                host,
                                url: clean,
                                evidence: SiteOriginEvidence::RegistryUrl {
                                    field: field.to_string(),
                                },
                            });
                        }
                    }
                }
            }

            let mut site_from_zone = None;
            let zone_github = executable_path.as_deref().and_then(|exe| {
                let p = Path::new(exe);
                let z = zone::read_zone_identifier(p)?;
                if let Some((owner, repo, url)) = zone::github_repo_from_zone(&z) {
                    return Some((owner, repo, exe.to_string(), url));
                }
                if let Some((host, clean_url)) = zone::site_origin_from_zone(&z) {
                    site_from_zone = Some(SiteOrigin {
                        host,
                        url: clean_url,
                        evidence: SiteOriginEvidence::ZoneIdentifier {
                            file_path: exe.to_string(),
                        },
                    });
                }
                None
            });
            let site_origin = site_from_zone.or(site_from_reg);

            out.push(RegistryRawEntry {
                arp_id: format!("{arp_prefix}\\{subkey_name}"),
                subkey: subkey_name,
                display_name,
                display_version,
                publisher,
                install_location,
                install_date,
                executable_path,
                display_icon,
                installer_kind,
                github_repo,
                github_owner,
                zone_github,
                site_origin,
            });
        }
    }

    out
}

#[cfg(not(windows))]
pub fn scan_registry() -> Vec<RegistryRawEntry> {
    Vec::new()
}

#[cfg(windows)]
pub(crate) fn read_reg_str(key: &winreg::RegKey, name: &str) -> Option<String> {
    let val: String = key.get_value(name).ok()?;
    let cleaned = val.trim().trim_matches('\0').trim().to_string();
    if cleaned.is_empty() {
        None
    } else {
        Some(cleaned)
    }
}

pub fn clean_dir_path(raw: &str) -> String {
    raw.trim()
        .trim_matches('"')
        .trim_end_matches(['\\', '/'])
        .to_string()
}

#[cfg(windows)]
fn guess_executable(display_icon: Option<&str>, install_location: Option<&str>) -> Option<String> {
    if let Some(icon) = display_icon {
        let stripped = icon.trim();
        // `"C:\path\app.exe",0` 또는 `C:\path\app.exe,0` 처리
        let path_part = if let Some(rest) = stripped.strip_prefix('"') {
            rest.split('"').next().unwrap_or("")
        } else {
            stripped.split(',').next().unwrap_or("")
        }
        .trim();
        if path_part.to_ascii_lowercase().ends_with(".exe")
            && !path_part.to_ascii_lowercase().contains("bootstrapper")
            && !path_part.to_ascii_lowercase().contains("package cache")
            && Path::new(path_part).is_file()
        {
            return Some(path_part.to_string());
        }
    }
    if let Some(dir) = install_location {
        let p = PathBuf::from(dir);
        if p.is_dir()
            && let Ok(entries) = std::fs::read_dir(&p)
        {
            let mut best: Option<(u64, String)> = None;
            for entry in entries.flatten() {
                let path = entry.path();
                if !path.is_file() {
                    continue;
                }
                let ext = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.to_ascii_lowercase())
                    .unwrap_or_default();
                if ext != "exe" {
                    continue;
                }
                let stem = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .map(|s| s.to_ascii_lowercase())
                    .unwrap_or_default();
                if stem.starts_with("unins")
                    || stem.starts_with("uninstall")
                    || stem.starts_with("setup")
                    || stem.starts_with("crash")
                {
                    continue;
                }
                let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
                if best.as_ref().is_none_or(|(b, _)| size > *b) {
                    best = Some((size, path.to_string_lossy().to_string()));
                }
            }
            return best.map(|(_, s)| s);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 이 PC의 레지스트리가 아니라 시험용 파일에 만든 하이브에서 확인한다.
    #[cfg(windows)]
    #[test]
    fn the_write_time_moves_only_when_something_changes() {
        use winreg::enums::KEY_ALL_ACCESS;
        let tmp = tempfile::tempdir().unwrap();
        let hive = winreg::RegKey::load_app_key_with_flags(tmp.path().join("t.hiv"), KEY_ALL_ACCESS, 0).unwrap();
        let write = |version: &str| {
            std::thread::sleep(std::time::Duration::from_millis(30));
            let (key, _) = hive.create_subkey("app").unwrap();
            key.set_value("DisplayVersion", &version).unwrap();
            key_written_at(&key).unwrap()
        };
        let first = write("1.2");
        assert!((Utc::now() - first).num_seconds().abs() < 60);
        assert_eq!(write("1.2"), first);
        let changed = write("1.3");
        assert!(changed > first);
        hive.delete_subkey("app").unwrap();
        assert!(write("1.3") > changed);
    }

    #[test]
    fn parses_registry_install_dates() {
        assert_eq!(parse_install_date("20261128"), Some("2026-11-28".into()));
        assert_eq!(parse_install_date("2026-03-09"), Some("2026-03-09".into()));
        assert_eq!(parse_install_date("20261399"), None);
        assert_eq!(parse_install_date("invalid"), None);
        assert_eq!(parse_install_date(""), None);
    }

    #[test]
    fn classifies_msi_and_exe_registry_keys() {
        assert!(is_pure_guid_subkey("{C4D0C93A-6445-4A74-A4E1-133F1589994B}"));
        assert!(!is_pure_guid_subkey("{C4D0C93A-6445-4A74-A4E1-133F1589994B}_is1"));
        assert!(!is_pure_guid_subkey("SampleApp"));

        assert_eq!(
            classify_registry_installer_kind("SampleApp", 1, None),
            InstallerKind::Msi
        );
        assert_eq!(
            classify_registry_installer_kind(
                "{C4D0C93A-6445-4A74-A4E1-133F1589994B}",
                0,
                Some(r"MsiExec.exe /X{C4D0C93A-6445-4A74-A4E1-133F1589994B}"),
            ),
            InstallerKind::Msi
        );
        assert_eq!(
            classify_registry_installer_kind(
                "{7B1E5C3A-3B9E-4F0B-9C6D-2F1D0C0A0C47}_is1",
                0,
                Some(r#""C:\Apps\Sample\unins000.exe""#),
            ),
            InstallerKind::Exe
        );
        assert_eq!(
            classify_registry_installer_kind(
                "{7B1E5C3A-3B9E-4F0B-9C6D-2F1D0C0A0C47}",
                0,
                Some(r#""C:\Apps\Sample\uninstall.exe""#),
            ),
            InstallerKind::Exe
        );
    }
}
