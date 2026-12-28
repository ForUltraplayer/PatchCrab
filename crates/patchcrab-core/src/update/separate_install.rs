//! @file separate_install.rs
//! @brief 새 버전이 기존 등록을 바꾸지 않고 다른 항목으로 설치되었는지 찾음
//!
//! Slicer처럼 버전마다 폴더와 등록을 새로 만들거나, Unity Hub처럼 설치 파일이 스토어 형식(MSIX)으로 바뀌면 기존 등록은 그대로 남는다.
//! winget은 설치한 뒤 패키지와 연결한 항목의 이름을 로그에 적으므로 그 이름을 먼저 믿고, 없으면 새로 생긴 등록에서 찾는다.

use crate::detect::registry::RegistryRawEntry;
use crate::detect::winget::WingetRawEntry;
use crate::detect::zone;
use crate::diagnostics::winget_log::Associated;
use crate::model::AppEntry;
use crate::version;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// 기존 항목과 따로 설치된 새 버전
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeparateInstall {
    pub name: String,
    pub version: Option<String>,
    /// 새 항목의 식별자(`ARP\Machine\X64\...` 또는 `MSIX\...`)
    pub identifier: String,
    /// 두 항목에 공통인 winget 패키지 ID
    pub package_id: String,
    /// 기존 항목이 그대로 남아 있음
    pub previous_remains: bool,
}

/// 실행하기 전 등록의 이름(소문자)과 버전
pub type EntryVersions = HashMap<String, Option<String>>;

pub fn versions(entries: &[RegistryRawEntry]) -> EntryVersions {
    entries.iter().map(|e| (e.arp_id.to_ascii_lowercase(), e.display_version.clone())).collect()
}

/// 이 실행에 관해 아는 것
pub struct Ran<'a> {
    pub app: &'a AppEntry,
    pub package_id: &'a str,
    pub target: &'a str,
    pub before: &'a EntryVersions,
    /// winget이 패키지와 연결했다고 로그에 적은 항목
    pub associated: Option<&'a Associated>,
}

impl Ran<'_> {
    fn is_own(&self, identifier: &str) -> bool {
        self.app.registry_arp_id.as_deref().is_some_and(|own| own.eq_ignore_ascii_case(identifier))
    }

    fn found(&self, name: &str, version: &Option<String>, identifier: &str, after: &[RegistryRawEntry]) -> SeparateInstall {
        SeparateInstall {
            name: name.to_string(),
            version: version.clone(),
            identifier: identifier.to_string(),
            package_id: self.package_id.to_string(),
            previous_remains: after.iter().any(|e| self.is_own(&e.arp_id)),
        }
    }

    fn reached(&self, version: &Option<String>) -> bool {
        version.as_deref().is_some_and(|v| version::reaches(v, self.target))
    }

    /// 제거 목록에서 새 버전이 들어 있는 다른 등록을 찾는다. 버전이 목표에 닿지 않으면 돌려주지 않는다.
    pub fn in_registry(&self, after: &[RegistryRawEntry]) -> Option<SeparateInstall> {
        let same_text = |a: &str, b: &str| a.trim().to_lowercase() == b.trim().to_lowercase();
        let others = after.iter().filter(|e| !self.is_own(&e.arp_id) && self.reached(&e.display_version));
        let known = |e: &&RegistryRawEntry| match (self.associated.and_then(|a| a.publisher.as_deref()), &e.publisher) {
            (Some(a), Some(b)) => same_text(a, b),
            _ => true,
        };
        if let Some(named) = self.associated {
            // 같은 새 버전이 이미 있던 채로 다시 설치했을 수 있어, 이름이 맞으면 새로 생긴 등록이 아니어도 된다.
            let entry = others.filter(|e| same_text(&e.display_name, &named.name)).find(known)?;
            return Some(self.found(&entry.display_name, &entry.display_version, &entry.arp_id, after));
        }
        let changed = |e: &&RegistryRawEntry| self.before.get(&e.arp_id.to_ascii_lowercase()) != Some(&e.display_version);
        let same_publisher = |e: &RegistryRawEntry| {
            matches!((&self.app.publisher, &e.publisher), (Some(a), Some(b)) if !a.trim().is_empty() && same_text(a, b))
        };
        let related = |e: &&RegistryRawEntry| {
            zone::same_program_name(&e.display_name, &self.app.name)
                || (same_publisher(e) && shares_name(&e.display_name, &self.app.name))
        };
        match others.filter(changed).filter(related).collect::<Vec<_>>().as_slice() {
            [only] => Some(self.found(&only.display_name, &only.display_version, &only.arp_id, after)),
            _ => None,
        }
    }

    /// winget의 `--id --exact` 조회 결과에서 스토어 형식으로 설치된 새 버전을 찾는다. ID가 같으므로 이름은 보지 않는다.
    pub fn in_store_packages(&self, listed: &[WingetRawEntry], after: &[RegistryRawEntry]) -> Option<SeparateInstall> {
        let packaged = |e: &&WingetRawEntry| e.local_identifier.as_deref().is_some_and(|id| id.starts_with(r"MSIX\") && !self.is_own(id));
        let entry = listed.iter().filter(|e| e.id.eq_ignore_ascii_case(self.package_id)).filter(packaged).find(|e| self.reached(&e.version))?;
        Some(self.found(&entry.name, &entry.version, entry.local_identifier.as_deref()?, after))
    }
}

/// 버전과 기호를 뺀 이름의 낱말이 한쪽에 모두 들어 있는지 본다(`Slicer 5.8.1`과 `3D Slicer 5.12.4`).
fn shares_name(a: &str, b: &str) -> bool {
    let words = |name: &str| -> Vec<String> {
        name.to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| w.chars().any(char::is_alphabetic))
            .map(str::to_string)
            .collect()
    };
    let (a, b) = (words(a), words(b));
    let (short, long) = if a.len() <= b.len() { (&a, &b) } else { (&b, &a) };
    !short.is_empty() && zone::is_distinct_name(&short.concat()) && short.iter().all(|w| long.contains(w))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detect::merge::merge_sources;
    use crate::model::{AppConfig, InstallerKind};

    fn entry(subkey: &str, name: &str, version: &str, publisher: &str) -> RegistryRawEntry {
        RegistryRawEntry {
            arp_id: format!(r"ARP\Machine\X64\{subkey}"),
            subkey: subkey.into(),
            display_name: name.into(),
            display_version: Some(version.into()),
            publisher: Some(publisher.into()),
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

    fn find(
        old: &RegistryRawEntry,
        target: &str,
        associated: Option<(&str, &str)>,
        after: &[RegistryRawEntry],
    ) -> Option<(String, Option<String>, bool)> {
        let app = merge_sources(vec![old.clone()], vec![], vec![], &HashMap::new(), &AppConfig::default()).remove(0);
        let associated = associated.map(|(name, publisher)| Associated { name: name.into(), publisher: Some(publisher.into()) });
        let before = versions(&[old.clone(), entry("Other", "Other", target, "Someone")]);
        let ran = Ran { app: &app, package_id: "Acme.App", target, before: &before, associated: associated.as_ref() };
        ran.in_registry(after).map(|found| (found.name, found.version, found.previous_remains))
    }

    #[test]
    fn finds_the_separate_entries_seen_on_a_real_pc() {
        let slicer = entry("Slicer 5.8.1", "Slicer 5.8.1", "5.8.1", "Slicer Community");
        let new_slicer = entry("3D Slicer 5.12.4", "3D Slicer 5.12.4", "5.12.4", "Slicer Community");
        let expected = Some(("3D Slicer 5.12.4".to_string(), Some("5.12.4".to_string()), true));
        let after = [slicer.clone(), new_slicer.clone(), entry("Other", "Other", "5.12.4", "Someone")];
        assert_eq!(find(&slicer, "5.12.4", Some(("3D Slicer 5.12.4", "Slicer Community")), &after), expected);
        // 로그가 없어도 새로 생긴 등록 하나로 알 수 있다.
        assert_eq!(find(&slicer, "5.12.4", None, &after), expected);

        let python = entry("{A}", "Python Launcher", "3.11.7966.0", "Python Software Foundation");
        let new_python = entry("{B}", "Python Launcher", "3.15.3150.0", "Python Software Foundation");
        let found = find(&python, "3.15.3150.0", None, &[python.clone(), new_python.clone()]);
        assert_eq!(found, Some(("Python Launcher".into(), Some("3.15.3150.0".into()), true)));
        // 기존 등록은 없어졌다.
        assert_eq!(find(&python, "3.15.3150.0", None, &[new_python]).map(|f| f.2), Some(false));
    }

    #[test]
    fn does_not_take_an_unrelated_or_older_entry_for_the_new_version() {
        let old = entry("Slicer 5.8.1", "Slicer 5.8.1", "5.8.1", "Slicer Community");
        let with = |new: RegistryRawEntry| find(&old, "5.12.4", None, &[old.clone(), new]);
        assert_eq!(with(entry("Tool", "Mesh Tool", "5.12.4", "Slicer Community")), None, "이름이 다름");
        assert_eq!(with(entry("Slicer Lite", "Slicer Lite", "5.12.4", "Other Maker")), None, "게시자가 다름");
        assert_eq!(with(entry("3D Slicer 5.10", "3D Slicer 5.10", "5.10.0", "Slicer Community")), None, "목표 버전이 아님");
        // 실행하기 전부터 있던 등록은 winget이 이름을 알려 준 때만 쓴다.
        let other = entry("Other", "Other", "5.12.4", "Someone");
        assert_eq!(find(&old, "5.12.4", None, &[old.clone(), other.clone()]), None);
        assert!(find(&old, "5.12.4", Some(("other", "SOMEONE")), &[old.clone(), other.clone()]).is_some());
        // winget이 알려 준 이름이 기존 등록이면 다른 항목으로 바꿔 읽지 않는다.
        assert_eq!(find(&old, "5.12.4", Some(("Slicer 5.8.1", "Slicer Community")), &[old.clone(), other]), None);
    }

    #[test]
    fn finds_a_store_package_that_replaced_the_installer() {
        let old = entry("UnityHub", "Unity Hub 2.4.4", "2.4.4", "Unity Technologies Inc.");
        let app = merge_sources(vec![old.clone()], vec![], vec![], &HashMap::new(), &AppConfig::default()).remove(0);
        let before = versions(std::slice::from_ref(&old));
        let ran = Ran { app: &app, package_id: "UnityTechnologies.UnityHub", target: "4.0.4.65535", before: &before, associated: None };
        let listed = |identifier: &str, version: &str| WingetRawEntry {
            id: "UnityTechnologies.UnityHub".into(),
            name: "Unity Hub".into(),
            version: Some(version.into()),
            local_identifier: Some(identifier.into()),
            ..Default::default()
        };
        let packaged = r"MSIX\UnityTechnologies.UnityHub_4.0.4.65535_x64__abc";
        let all = [listed(r"ARP\Machine\X64\UnityHub", "2.4.4"), listed(packaged, "4.0.4.65535")];
        let found = ran.in_store_packages(&all, std::slice::from_ref(&old)).unwrap();
        assert_eq!((found.name.as_str(), found.identifier.as_str(), found.previous_remains), ("Unity Hub", packaged, true));
        assert_eq!(ran.in_store_packages(&[listed(packaged, "3.0.0")], &[old]), None);
    }
}
