//! @file scope.rs
//! @brief 프로그램이 모든 사용자용인지 현재 사용자용인지 판정
//!
//! 제거 목록의 위치, winget의 설치 범위, 실제 파일 위치를 본다. "설치할 때 관리자 권한으로 실행했는지"는 Windows에 남지 않아 판정하지 않는다.

use crate::model::{AppEntry, InstallScope, InstallScopeInfo, ScopeEvidence, ScopeSource, SourceKind};
use crate::paths::folder_key;
use std::sync::OnceLock;

/// [`folder_key`]로 바꾼 경로
#[derive(Debug, Clone, Default)]
pub struct KnownFolders {
    pub machine: Vec<String>,
    pub user: Vec<String>,
    /// 설치하고 남은 설치 파일이 있는 곳. 무설치가 아니면 프로그램의 위치를 알려 주지 않는다.
    pub downloads: Vec<String>,
}

impl KnownFolders {
    /// Windows가 알려 주는 위치. 설치 드라이브가 `C:`가 아니거나 폴더를 옮긴 PC에서도 맞다.
    pub fn system() -> &'static Self {
        static FOLDERS: OnceLock<KnownFolders> = OnceLock::new();
        FOLDERS.get_or_init(read_known_folders)
    }

    pub fn of(&self, path: &str) -> Option<InstallScope> {
        // 스토어 앱은 현재 사용자용이어도 Program Files\WindowsApps에 있어 근거가 되지 않는다.
        if cfg!(windows) && folder_key(path).contains(r"\windowsapps\") {
            None
        } else if within(&self.machine, path) {
            Some(InstallScope::Machine)
        } else {
            within(&self.user, path).then_some(InstallScope::User)
        }
    }
}

fn within(roots: &[String], path: &str) -> bool {
    let path = folder_key(path);
    roots.iter().any(|root| path.starts_with(root.as_str()))
}

#[cfg(windows)]
fn read_known_folders() -> KnownFolders {
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::{
        FOLDERID_Downloads, FOLDERID_LocalAppData, FOLDERID_Profile, FOLDERID_ProgramData, FOLDERID_ProgramFiles, FOLDERID_ProgramFilesX64,
        FOLDERID_ProgramFilesX86, FOLDERID_RoamingAppData, FOLDERID_Windows, SHGetKnownFolderPath,
    };
    use windows_sys::core::{GUID, PWSTR};
    let read = |id: &GUID| unsafe {
        let mut raw: PWSTR = std::ptr::null_mut();
        let ok = SHGetKnownFolderPath(id, 0, std::ptr::null_mut(), &mut raw) == 0 && !raw.is_null();
        let path = ok.then(|| {
            let len = (0..).take_while(|i| *raw.add(*i) != 0).count();
            String::from_utf16_lossy(std::slice::from_raw_parts(raw, len))
        });
        CoTaskMemFree(raw.cast());
        path.map(|p| folder_key(&p))
    };
    KnownFolders {
        machine: [
            FOLDERID_ProgramFiles,
            FOLDERID_ProgramFilesX64,
            FOLDERID_ProgramFilesX86,
            FOLDERID_ProgramData,
            FOLDERID_Windows,
        ]
        .iter()
        .filter_map(read)
        .collect(),
        user: [FOLDERID_Profile, FOLDERID_LocalAppData, FOLDERID_RoamingAppData].iter().filter_map(read).collect(),
        downloads: read(&FOLDERID_Downloads).into_iter().collect(),
    }
}

#[cfg(not(windows))]
fn read_known_folders() -> KnownFolders {
    let home = std::env::var("HOME").ok().filter(|h| h.starts_with('/') && h.len() > 1);
    KnownFolders {
        machine: ["/usr", "/opt", "/snap", "/var", "/bin", "/sbin", "/lib", "/etc"].map(folder_key).to_vec(),
        user: home.iter().map(|h| folder_key(h)).collect(),
        downloads: super::zone::downloads_dir().iter().map(|d| folder_key(&d.to_string_lossy())).collect(),
    }
}

/// 제거 목록에서 읽은 등록 이름(`ARP\Machine\X64\키`)의 위치
pub fn of_entry(arp_id: &str) -> Option<InstallScope> {
    let mut parts = arp_id.split('\\');
    match (parts.next()?.to_ascii_lowercase().as_str(), parts.next()?.to_ascii_lowercase().as_str()) {
        ("arp", "machine") => Some(InstallScope::Machine),
        ("arp", "user") => Some(InstallScope::User),
        _ => None,
    }
}

/// 근거가 하나라도 서로 다르면 어느 쪽이 맞는지 정하지 않는다.
pub fn judge(app: &AppEntry, folders: &KnownFolders) -> InstallScopeInfo {
    let winget = app.winget.as_ref().and_then(|w| w.installed_scope.as_deref()).and_then(|scope| {
        match scope.trim().to_ascii_lowercase().as_str() {
            "machine" => Some(InstallScope::Machine),
            "user" => Some(InstallScope::User),
            _ => None,
        }
    });
    let package = app
        .system_package
        .as_ref()
        .map(|p| if p.user_install { InstallScope::User } else { InstallScope::Machine });
    let evidence: Vec<ScopeEvidence> = [
        (ScopeSource::SystemPackage, package),
        (ScopeSource::UninstallEntry, app.registry_arp_id.as_deref().and_then(of_entry)),
        (ScopeSource::Winget, winget),
        // 제거 목록의 실행 파일은 다운로드 폴더에 남은 설치 파일일 때가 있어, 설치 폴더를 모를 때만 쓰고 다운로드 폴더는 뺀다.
        // 무설치는 실행 파일이 곧 프로그램이므로 다운로드 폴더도 쓴다.
        (
            ScopeSource::FileLocation,
            app.install_location
                .as_deref()
                .or(app.executable_path.as_deref())
                .filter(|p| app.sources == [SourceKind::Portable] || !within(&folders.downloads, p))
                .and_then(|p| folders.of(p)),
        ),
    ]
    .into_iter()
    .filter_map(|(source, scope)| Some(ScopeEvidence { source, scope: scope? }))
    .collect();
    let scope = match evidence.split_first() {
        Some((first, rest)) if rest.iter().all(|e| e.scope == first.scope) => first.scope,
        _ => InstallScope::Unknown,
    };
    InstallScopeInfo { scope, evidence }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detect::merge::merge_sources;
    use crate::model::{AppConfig, WingetInfo};
    use crate::paths::sample;
    use std::collections::HashMap;

    fn app(arp: Option<&str>, winget: Option<&str>, path: Option<&str>) -> AppEntry {
        let raw = crate::detect::winget::WingetRawEntry {
            id: "Acme.Sample".into(),
            name: "샘플".into(),
            available_version: Some("2".into()),
            ..Default::default()
        };
        let mut app = merge_sources(vec![], vec![raw], vec![], &HashMap::new(), &AppConfig::default()).remove(0);
        app.registry_arp_id = arp.map(Into::into);
        app.install_location = path.map(Into::into);
        app.winget = winget.map(|s| WingetInfo { installed_scope: Some(s.into()), ..Default::default() });
        app
    }

    #[test]
    fn agrees_or_stays_unknown() {
        let folders = KnownFolders {
            machine: vec![folder_key(&sample(r"D:\Program Files\"))],
            user: vec![folder_key(&sample(r"D:\Users\홍길동\"))],
            downloads: vec![folder_key(&sample(r"D:\Users\홍길동\Downloads\")), folder_key(&sample(r"E:\받은 파일\"))],
        };
        let scope = |arp, winget, path: Option<&str>| judge(&app(arp, winget, path.map(sample).as_deref()), &folders);
        let machine = Some(r"ARP\Machine\X64\Sample");
        assert_eq!(scope(machine, Some("Machine"), Some(r"D:/Program Files/Sample")).scope, InstallScope::Machine);
        assert_eq!(scope(Some(r"ARP\User\X64\Sample"), None, None).scope, InstallScope::User);
        assert_eq!(scope(None, None, Some(r"D:\Users\홍길동\AppData\Local\Sample")).scope, InstallScope::User);
        // 스토어 앱의 폴더와 알 수 없는 폴더는 근거로 세지 않는다.
        #[cfg(windows)]
        {
            let store = scope(None, Some("User"), Some(r"D:\Program Files\WindowsApps\Acme"));
            assert_eq!((store.scope, store.evidence.len()), (InstallScope::User, 1));
        }
        assert_eq!(scope(None, None, Some(r"E:\Games\Sample")).scope, InstallScope::Unknown);
        // 모든 사용자용으로 등록했지만 파일은 사용자 폴더에 있는 프로그램
        let conflict = scope(machine, None, Some(r"D:\Users\홍길동\Sample"));
        assert_eq!((conflict.scope, conflict.evidence.len()), (InstallScope::Unknown, 2));
        // 등록된 실행 파일이 사용자 폴더에 남은 설치 파일인 프로그램
        let mut leftover = app(machine, None, Some(&sample(r"D:\Program Files\Sample")));
        leftover.executable_path = Some(sample(r"D:\Users\홍길동\Downloads\sample-setup.exe"));
        assert_eq!(judge(&leftover, &folders).scope, InstallScope::Machine);
        // 설치 위치를 모르고 설치 파일의 위치만 있으면 근거로 세지 않는다.
        for (arp, scope) in [(machine, InstallScope::Machine), (None, InstallScope::Unknown)] {
            for setup in [r"D:\Users\홍길동\Downloads\sample-setup.exe", r"E:\받은 파일\sample-setup.exe"] {
                let mut unplaced = app(arp, None, None);
                unplaced.executable_path = Some(sample(setup));
                let judged = judge(&unplaced, &folders);
                assert_eq!((judged.scope, judged.evidence.len()), (scope, usize::from(arp.is_some())), "{setup}");
            }
        }
        // 무설치 프로그램은 다운로드 폴더의 실행 파일이 곧 프로그램이다. 다른 출처가 함께 있으면 남은 설치 파일일 수 있다.
        let mut portable = app(None, None, None);
        portable.executable_path = Some(sample(r"D:\Users\홍길동\Downloads\sample.exe"));
        portable.sources = vec![SourceKind::Portable];
        assert_eq!(judge(&portable, &folders).scope, InstallScope::User);
        portable.sources.push(SourceKind::Winget);
        assert_eq!(judge(&portable, &folders).scope, InstallScope::Unknown);
    }

    #[cfg(windows)]
    #[test]
    fn reads_the_folders_of_this_pc() {
        let folders = KnownFolders::system();
        let windows = std::env::var("SystemRoot").unwrap();
        assert_eq!(folders.of(&format!(r"{windows}\System32")), Some(InstallScope::Machine));
        assert_eq!(folders.of(&std::env::var("LOCALAPPDATA").unwrap()), Some(InstallScope::User));
    }

    #[cfg(not(windows))]
    #[test]
    fn reads_the_folders_of_this_pc() {
        let folders = KnownFolders::system();
        assert_eq!(folders.of("/usr/local/bin/sample"), Some(InstallScope::Machine));
        assert_eq!(folders.of("/opt/Sample/sample"), Some(InstallScope::Machine));
        assert_eq!(folders.of(&format!("{}/Applications/sample", std::env::var("HOME").unwrap())), Some(InstallScope::User));
        assert_eq!(folders.of("/srv/sample"), None);
    }
}
