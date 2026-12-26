//! @file install_state.rs
//! @brief 업데이트를 시도한 뒤 프로그램이 지금도 설치되어 있는지 다시 읽어 판정
//!
//! 이전 등록 하나만 보고 "삭제됨"으로 판정하지 않는다. 설치 파일의 종류가 바뀌면 등록 이름도 바뀌고,
//! 폴더가 남아 있어도 프로그램은 지워졌을 수 있다. 신호가 서로 어긋나면 확인하지 못한 것으로 둔다.

use crate::detect::pe_version;
use crate::detect::registry::RegistryRawEntry;
use crate::detect::winget::{self, WingetRawEntry};
use crate::detect::zone;
use crate::message::Message;
use crate::model::{AppEntry, SourceKind};
use crate::state::normalize_exe_path_key;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::Path;

/// 성공으로 끝나지 않은 항목의 실제 설치 상태.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstallState {
    /// 기존 버전이 그대로 있음
    Kept,
    /// 설치되어 있으나 버전이 바뀜
    Changed,
    /// 프로그램이 없어짐
    Removed,
    /// 확인하지 못함
    Unknown,
}

/// 설치 상태를 정한 근거. 문장과 따로 결과에 남긴다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StateBasis {
    /// 제거 목록에 같은 등록이 있음
    RegistryEntry,
    /// 같은 프로그램의 새 등록으로 바뀜
    RegistryReplaced,
    /// 제거 목록에 등록도 실행 파일도 없음
    RegistryMissing,
    /// 이어질 수 있는 새 등록이 있으나 하나로 정하지 못함
    RegistryAmbiguous,
    RegistryUnreadable,
    /// 제거 목록과 실행 파일 또는 winget의 답이 서로 다름
    Conflict,
    WingetFound,
    WingetMissing,
    WingetUnavailable,
    FileFound,
    FileMissing,
    /// 실행 파일의 위치나 드라이브를 확인할 수 없음
    FileUnreachable,
    /// npm · uv가 알려 준 설치 목록
    ToolList,
    /// apt · flatpak · snap이 알려 준 설치 목록
    SystemPackageList,
    /// 제거 · 설치 프로그램이 아직 실행 중임
    StillRunning,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Probe {
    Installed {
        version: Option<String>,
        /// 등록은 있으나 실행 파일이 없음
        exe_missing: bool,
    },
    Gone,
    Unknown,
}

impl Probe {
    pub fn version(&self) -> Option<&str> {
        match self {
            Self::Installed { version, .. } => version.as_deref(),
            _ => None,
        }
    }

    pub fn state(&self, from_version: Option<&str>) -> InstallState {
        match self {
            Self::Gone => InstallState::Removed,
            Self::Unknown | Self::Installed { exe_missing: true, .. } => InstallState::Unknown,
            Self::Installed { version: Some(now), .. } if from_version.is_some_and(|from| from != now) => {
                InstallState::Changed
            }
            Self::Installed { .. } => InstallState::Kept,
        }
    }
}

/// 제거 목록에서 찾은 이 프로그램의 등록.
#[derive(Debug, Clone, Copy)]
pub enum Registered<'a> {
    Same(&'a RegistryRawEntry),
    /// 이름이 다른 새 등록으로 바뀜(예: MSI에서 EXE 설치 파일로 바뀜, 등록 이름에 버전이 들어감)
    Replaced(&'a RegistryRawEntry),
    /// 이어질 수 있는 새 등록이 둘 이상
    Ambiguous,
    Missing,
}

/// `known`은 업데이트하기 전 목록에 있던 등록 이름(소문자)이다. 원래 있던 다른 프로그램을 새 등록으로 보지 않는다.
pub fn find_registered<'a>(
    app: &AppEntry,
    known: &HashSet<String>,
    entries: &'a [RegistryRawEntry],
) -> Registered<'a> {
    let own = app.registry_arp_id.as_deref().unwrap_or_default();
    if let Some(same) = entries.iter().find(|e| e.arp_id.eq_ignore_ascii_case(own)) {
        return Registered::Same(same);
    }
    let path = |raw: &Option<String>| raw.as_deref().map(normalize_exe_path_key).filter(|p| !p.is_empty());
    // 여러 프로그램이 함께 쓰는 제거 도우미는 같은 프로그램이라는 근거가 되지 않는다.
    let main_exe = |raw: &Option<String>| path(raw).filter(|p| !pe_version::is_helper_exe(Path::new(p)));
    let (own_dir, own_exe) = (path(&app.install_location), main_exe(&app.executable_path));
    let new: Vec<_> = entries
        .iter()
        .filter(|e| !known.contains(&e.arp_id.to_ascii_lowercase()))
        .collect();
    let same_place: Vec<_> = new
        .iter()
        .filter(|e| {
            (own_dir.is_some() && path(&e.install_location) == own_dir)
                || (own_exe.is_some() && main_exe(&e.executable_path) == own_exe)
        })
        .collect();
    let publisher = |raw: &Option<String>| raw.as_deref().map(|p| p.trim().to_lowercase()).filter(|p| !p.is_empty());
    let own_publisher = publisher(&app.publisher);
    let same_name: Vec<_> = new
        .iter()
        .filter(|e| zone::same_program_name(&e.display_name, &app.name))
        .filter(|e| match (&own_publisher, publisher(&e.publisher)) {
            (Some(own), Some(other)) => *own == other,
            _ => true,
        })
        .collect();
    // 폴더도 여러 프로그램이 함께 쓸 수 있어 이름이나 게시자까지 같아야 이어진 것으로 본다.
    let related = |e: &RegistryRawEntry| {
        let same_publisher = own_publisher.is_some() && publisher(&e.publisher) == own_publisher;
        same_publisher || zone::same_program_name(&e.display_name, &app.name)
    };
    let certain = |e: &RegistryRawEntry| {
        own_publisher.is_some() && publisher(&e.publisher).is_some() && zone::is_distinct_name(&app.name)
    };
    match (same_place.as_slice(), same_name.as_slice()) {
        ([one], _) if related(one) => Registered::Replaced(one),
        ([], [one]) if certain(one) => Registered::Replaced(one),
        ([], []) => Registered::Missing,
        // 위치만 같거나, 이름만 같고 게시자를 모르면 같은 프로그램인지 정하지 않는다.
        _ => Registered::Ambiguous,
    }
}

/// 설치 등록이 있는 프로그램을 제거 목록으로 판정한다.
pub fn probe_registered(app: &AppEntry, known: &HashSet<String>, entries: &[RegistryRawEntry]) -> (Probe, StateBasis) {
    // 제거 목록 자체를 읽지 못하면 빈 목록이 온다.
    if entries.is_empty() {
        return (Probe::Unknown, StateBasis::RegistryUnreadable);
    }
    let main_exe = app
        .executable_path
        .as_deref()
        .map(Path::new)
        .filter(|p| !pe_version::is_helper_exe(p));
    match find_registered(app, known, entries) {
        Registered::Same(entry) => {
            let exe_missing = main_exe.is_some_and(|p| !p.is_file());
            let basis = if exe_missing { StateBasis::Conflict } else { StateBasis::RegistryEntry };
            (Probe::Installed { version: entry.display_version.clone(), exe_missing }, basis)
        }
        Registered::Replaced(entry) => {
            let exe_missing = entry.executable_path.as_deref().is_some_and(|p| !Path::new(p).is_file());
            let basis = if exe_missing { StateBasis::Conflict } else { StateBasis::RegistryReplaced };
            (Probe::Installed { version: entry.display_version.clone(), exe_missing }, basis)
        }
        // 등록만 없어지고 실행 파일이 남았으면 지워졌다고 단정하지 않는다.
        Registered::Missing if !main_exe.is_some_and(Path::is_file) => (Probe::Gone, StateBasis::RegistryMissing),
        Registered::Missing => (Probe::Unknown, StateBasis::Conflict),
        Registered::Ambiguous => (Probe::Unknown, StateBasis::RegistryAmbiguous),
    }
}

/// 제거 목록에 없는 winget 패키지(MSIX 등)를 `--id --exact` 조회로 판정한다.
/// 이 조회는 설치된 패키지도 찾지 못할 때가 있어, 업데이트 전에 같은 조회로 찾았던 것만 "없어짐"으로 본다.
pub fn probe_winget(found_before: Option<bool>, result: Result<Vec<WingetRawEntry>, Message>) -> (Probe, StateBasis) {
    match result {
        Ok(entries) => match entries.into_iter().next() {
            Some(entry) => {
                (Probe::Installed { version: entry.version, exe_missing: false }, StateBasis::WingetFound)
            }
            None if found_before == Some(true) => (Probe::Gone, StateBasis::WingetMissing),
            None => (Probe::Unknown, StateBasis::WingetMissing),
        },
        Err(_) => (Probe::Unknown, StateBasis::WingetUnavailable),
    }
}

/// 무설치 프로그램은 실행 파일이 곧 설치 상태이다.
pub fn probe_portable(app: &AppEntry) -> (Probe, StateBasis) {
    let Some(exe) = app.executable_path.as_deref().map(Path::new) else {
        return (Probe::Unknown, StateBasis::FileUnreachable);
    };
    if exe.is_file() {
        let version = pe_version::read_pe_metadata(exe).and_then(|m| m.best_version());
        (Probe::Installed { version, exe_missing: false }, StateBasis::FileFound)
    } else if exe.ancestors().last().is_some_and(Path::exists) {
        (Probe::Gone, StateBasis::FileMissing)
    } else {
        // 드라이브가 분리되었으면 파일이 지워진 것이 아니다.
        (Probe::Unknown, StateBasis::FileUnreachable)
    }
}

pub async fn probe(
    app: &AppEntry,
    known: &HashSet<String>,
    found_before: Option<bool>,
    read_registry: impl FnOnce() -> Vec<RegistryRawEntry>,
    winget_exe: &str,
) -> (Probe, StateBasis) {
    if app.sources == [SourceKind::Portable] {
        return probe_portable(app);
    }
    let in_registry = app.sources.contains(&SourceKind::Registry);
    let registered = if in_registry {
        probe_registered(app, known, &read_registry())
    } else {
        (Probe::Unknown, StateBasis::WingetUnavailable)
    };
    let Some(info) = app.winget.as_ref().filter(|w| winget::is_catalog_package_id(&w.package_id)) else {
        return registered;
    };
    // 등록에서 버전까지 읽었으면 그대로 쓴다. 그 밖에는 winget의 답과 대조한다.
    if matches!(registered.0, Probe::Installed { version: Some(_), .. }) {
        return registered;
    }
    let source = info.confirmed_match.map(|_| "winget");
    let result = winget::query_installed_id_with(winget_exe, &info.package_id, source).await;
    let asked = probe_winget(found_before, result);
    match (&registered.0, &asked.0) {
        (Probe::Installed { exe_missing, .. }, Probe::Installed { version, .. }) => {
            (Probe::Installed { version: version.clone(), exe_missing: *exe_missing }, registered.1)
        }
        // 등록은 없는데 winget은 설치되어 있다고 하면 지워졌다고 단정하지 않는다.
        (Probe::Gone, Probe::Installed { .. }) => (Probe::Unknown, StateBasis::Conflict),
        (Probe::Installed { .. } | Probe::Gone, _) => registered,
        // 제거 목록의 신호가 어긋난 프로그램은 winget의 "없음"만으로 판정하지 않는다.
        (Probe::Unknown, Probe::Installed { .. }) => asked,
        (Probe::Unknown, _) if in_registry => registered,
        (Probe::Unknown, _) => asked,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detect::merge::merge_sources;
    use crate::model::{AppConfig, InstallerKind};
    use std::collections::HashMap;

    fn entry(arp_id: &str, name: &str, version: &str) -> RegistryRawEntry {
        RegistryRawEntry {
            arp_id: arp_id.into(),
            subkey: arp_id.rsplit('\\').next().unwrap().into(),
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

    fn app(raw: &RegistryRawEntry) -> AppEntry {
        merge_sources(vec![raw.clone()], vec![], vec![], &HashMap::new(), &AppConfig::default()).remove(0)
    }

    fn known(entries: &[&RegistryRawEntry]) -> HashSet<String> {
        entries.iter().map(|e| e.arp_id.to_ascii_lowercase()).collect()
    }

    /// 실제로 겪은 세 가지 상태를 이름만 바꿔 그대로 옮겼다.
    #[test]
    fn judges_the_three_states_seen_on_a_real_pc() {
        let dir = tempfile::tempdir().unwrap();
        let other = entry(r"ARP\Machine\X64\Other", "Other", "9");

        // 1. 등록과 제거 프로그램은 없어졌고, 사용 중이던 파일 때문에 폴더는 남았다.
        let folder = dir.path().join("snake3");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("python.exe"), b"locked").unwrap();
        let mut snake = entry(r"ARP\Machine\X64\Snake3 2025.12-1 (Python 3.13)", "Snake3 2025.12-1 (Python 3.13)", "2025.12-1");
        snake.executable_path = Some(folder.join("Uninstall-Snake3.exe").to_string_lossy().into());
        let (probe, _) = probe_registered(&app(&snake), &known(&[&snake, &other]), std::slice::from_ref(&other));
        assert_eq!(probe, Probe::Gone);
        assert_eq!(probe.state(Some("2025.12-1")), InstallState::Removed);

        // 2. MSI에서 EXE 설치 파일로 바뀌어 등록 이름이 달라졌다.
        let location = dir.path().join("Tracker");
        std::fs::create_dir_all(&location).unwrap();
        std::fs::write(location.join("tracker.exe"), b"x").unwrap();
        let mut old = entry(r"ARP\Machine\X64\{F2EA0000-0000-0000-0000-000000000000}", "맵 트래커", "1.5.3");
        old.install_location = Some(location.to_string_lossy().into());
        old.executable_path = Some(location.join("tracker.exe").to_string_lossy().into());
        let mut new = entry(r"ARP\Machine\X64\Tracker", "맵 트래커", "2.3.1");
        new.install_location = Some(format!("{}\\", location.display()));
        new.executable_path = old.executable_path.clone();
        let (probe, _) = probe_registered(&app(&old), &known(&[&old, &other]), &[other.clone(), new]);
        assert_eq!(probe.version(), Some("2.3.1"));
        assert_eq!(probe.state(Some("1.5.3")), InstallState::Changed);

        // 3. 제거 목록에는 있으나 winget의 `--id --exact` 조회로는 찾지 못한다.
        let shell = entry(r"ARP\Machine\X86\{23A3C2D3-0000-0000-0000-000000000000}", "Shell 7.6.11.0-x64", "7.6.11.0");
        let (probe, _) = probe_registered(&app(&shell), &known(&[&shell]), std::slice::from_ref(&shell));
        assert_eq!(probe.state(Some("7.6.11.0")), InstallState::Kept);
        assert_eq!(probe_winget(None, Ok(Vec::new())).0, Probe::Unknown);
        assert_eq!(probe_winget(Some(false), Ok(Vec::new())).0, Probe::Unknown);
        assert_eq!(probe_winget(Some(true), Ok(Vec::new())).0, Probe::Gone);
        assert_eq!(probe_winget(Some(true), Err(Message::external("x"))).0, Probe::Unknown);
    }

    #[test]
    fn follows_a_version_in_the_registered_name_only_when_one_new_entry_fits() {
        let old = entry(r"ARP\Machine\X64\Suite 1.0", "Suite 1.0", "1.0");
        let new = entry(r"ARP\Machine\X64\Suite 2.0", "Suite 2.0", "2.0");
        let side = entry(r"ARP\User\X64\Suite 2.0", "Suite 2.0", "2.0");
        let read = |known: HashSet<String>, entries: &[RegistryRawEntry]| probe_registered(&app(&old), &known, entries).0;
        assert_eq!(read(known(&[&old]), std::slice::from_ref(&new)).version(), Some("2.0"));
        // 후보가 둘이면 어느 쪽인지 정하지 않는다.
        assert_eq!(read(known(&[&old]), &[new.clone(), side]), Probe::Unknown);
        // 원래 있던 다른 설치본은 이어진 것이 아니다.
        assert_eq!(read(known(&[&old, &new]), std::slice::from_ref(&new)), Probe::Gone);
        // 게시자가 다르면 이름이 같아도 다른 프로그램이다.
        let mut stranger = new.clone();
        stranger.publisher = Some("Someone".into());
        assert_eq!(read(known(&[&old]), &[stranger]), Probe::Gone);
        // 제거 목록을 읽지 못했다.
        assert_eq!(read(known(&[&old]), &[]), Probe::Unknown);
    }

    /// 이름만 같고 같은 프로그램인지 확인할 수 없는 새 등록이 있으면 지워졌다고 단정하지 않는다.
    #[test]
    fn a_new_entry_with_the_same_name_is_never_reported_as_removed() {
        let other = entry(r"ARP\Machine\X64\Other", "Other", "1.0");
        let read = |old: &RegistryRawEntry, new: RegistryRawEntry| {
            probe_registered(&app(old), &known(&[old, &other]), &[other.clone(), new])
        };
        // 게시자가 없는 등록
        let mut old = entry(r"ARP\Machine\X64\{1}", "Sample Tool", "1.0");
        old.publisher = None;
        let new = entry(r"ARP\Machine\X64\SampleTool", "Sample Tool", "2.0");
        assert_eq!(read(&old, new), (Probe::Unknown, StateBasis::RegistryAmbiguous));
        // 게시자가 같아도 우연히 같을 수 있는 짧은 이름
        for name in ["Qv", "맵"] {
            let old = entry(r"ARP\Machine\X64\{2}", name, "1.0");
            let new = entry(r"ARP\Machine\X64\Renamed", name, "2.0");
            assert_eq!(read(&old, new).0, Probe::Unknown, "{name}");
        }
    }

    /// 등록 키와 설치 폴더가 함께 바뀌어도 이름과 게시자로 이어지는지 본다.
    #[test]
    fn follows_names_that_are_not_english() {
        let moved = |old_name: &str, new_name: &str, publisher: Option<&str>| {
            let mut old = entry(r"ARP\Machine\X64\{3}", old_name, "1.5.3");
            old.install_location = Some(r"C:\Apps\Old".into());
            old.publisher = publisher.map(Into::into);
            let mut new = entry(r"ARP\User\X64\Renamed", new_name, "2.3.1");
            new.install_location = Some(r"C:\Users\me\AppData\Local\Programs\New".into());
            new.publisher = publisher.map(Into::into);
            let other = entry(r"ARP\Machine\X64\Other", "Other", "1.0");
            probe_registered(&app(&old), &known(&[&old, &other]), &[other.clone(), new])
        };
        let replaced = (Probe::Installed { version: Some("2.3.1".into()), exe_missing: false }, StateBasis::RegistryReplaced);
        for (old, new) in [
            ("맵 트래커", "맵 트래커"),
            ("꿀뷰", "꿀뷰"),
            ("맵 트래커 1.5.3", "맵 트래커 2.3.1 (64비트)"),
            ("マップトラッカー", "マップトラッカー"),
            ("地図 ビューア 1.5", "地図 ビューア 2.3"),
        ] {
            assert_eq!(moved(old, new, Some("예시 회사")), replaced, "{old} > {new}");
        }
        // 게시자를 모르면 정하지 않고, 영문 부분만 같은 다른 이름은 이어진 것으로 보지 않는다.
        assert_eq!(moved("맵 트래커", "맵 트래커", None).1, StateBasis::RegistryAmbiguous);
        assert_eq!(moved("지도 Viewer", "사진 Viewer", Some("예시 회사")).0, Probe::Gone);
    }

    /// 여러 프로그램이 함께 쓰는 폴더나 제거 도우미가 같다고 다른 프로그램의 설정을 이어받지 않는다.
    #[test]
    fn a_shared_place_alone_does_not_make_the_same_program() {
        let other = entry(r"ARP\Machine\X64\Other", "Other", "1.0");
        let read = |place: &dyn Fn(&mut RegistryRawEntry), name: &str, publisher: Option<&str>| {
            let mut old = entry(r"ARP\Machine\X64\{4}", "Alpha Tool", "1.0");
            let mut new = entry(r"ARP\Machine\X64\New", name, "2.0");
            new.publisher = publisher.map(Into::into);
            place(&mut old);
            place(&mut new);
            let app = app(&old);
            let known = known(&[&old, &other]);
            let entries = [other.clone(), new];
            match find_registered(&app, &known, &entries) {
                Registered::Replaced(_) => "replaced",
                Registered::Ambiguous => "ambiguous",
                Registered::Missing => "missing",
                Registered::Same(_) => "same",
            }
        };
        let folder = |e: &mut RegistryRawEntry| e.install_location = Some(r"C:\Tools\".into());
        let main = |e: &mut RegistryRawEntry| e.executable_path = Some(r"C:\Tools\launcher.exe".into());
        let helper = |e: &mut RegistryRawEntry| e.executable_path = Some(r"C:\Common\uninstall.exe".into());
        for place in [&folder as &dyn Fn(&mut RegistryRawEntry), &main] {
            assert_eq!(read(place, "Beta Player", Some("Someone")), "ambiguous");
            assert_eq!(read(place, "Beta Player", None), "ambiguous");
            // 이름이 바뀌었어도 게시자가 같거나, 게시자 표기가 달라졌어도 이름이 같으면 이어진 것이다.
            assert_eq!(read(place, "Alpha Studio", Some("Acme")), "replaced");
            assert_eq!(read(place, "Alpha Tool 2.0", Some("Acme Inc.")), "replaced");
        }
        assert_eq!(read(&helper, "Beta Player", Some("Someone")), "missing");
        assert_eq!(read(&helper, "Beta Player", Some("Acme")), "missing");
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn asks_winget_before_reporting_an_app_as_removed() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("winget.cmd");
        let ask = async |body: &str| {
            std::fs::write(&exe, format!("@echo off\r\n{body}\r\n")).unwrap();
            let old = entry(r"ARP\Machine\X64\Sample", "Sample", "1.0");
            let mut target = app(&old);
            target.winget = Some(crate::model::WingetInfo { package_id: "Acme.Sample".into(), ..Default::default() });
            let left = vec![entry(r"ARP\Machine\X64\Other", "Other", "1.0")];
            probe(&target, &known(&[&old]), Some(true), || left, &exe.to_string_lossy()).await
        };
        let found = "echo Sample [Acme.Sample]\r\necho Version: 1.0\r\necho Origin Source: winget";
        assert_eq!(ask(found).await, (Probe::Unknown, StateBasis::Conflict));
        assert_eq!(ask("exit /b -1978335212").await, (Probe::Gone, StateBasis::RegistryMissing));
    }

    #[test]
    fn conflicting_signals_stay_unknown() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("app.exe");
        std::fs::write(&exe, b"x").unwrap();
        let mut raw = entry(r"ARP\User\X64\App", "App", "1.0");
        raw.executable_path = Some(exe.to_string_lossy().into());
        let other = entry(r"ARP\User\X64\Other", "Other", "1.0");
        // 등록은 없고 실행 파일은 있다.
        let without = [other];
        assert_eq!(probe_registered(&app(&raw), &known(&[&raw]), &without).0, Probe::Unknown);
        // 등록은 있고 실행 파일은 없다.
        std::fs::remove_file(&exe).unwrap();
        let (probe, _) = probe_registered(&app(&raw), &known(&[&raw]), std::slice::from_ref(&raw));
        assert_eq!(probe.state(Some("1.0")), InstallState::Unknown);
    }
}
