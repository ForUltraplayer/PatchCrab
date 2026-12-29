//! @file staging.rs
//! @brief 받은 파일을 확인하고 실행하는 임시 폴더. 관리자 권한이면 관리자만 바꿀 수 있는 곳에 만듦
//!
//! 관리자 권한으로 실행할 파일을 사용자 폴더에 두면, 해시와 서명을 확인한 뒤 실행하기 전에 일반 권한의 다른 프로그램이
//! 그 파일을 바꿀 수 있다. 그래서 관리자 권한일 때는 SYSTEM과 Administrators만 쓸 수 있는 새 폴더를 항목마다 만든다.

use crate::product::PROTECTED_PREFIX;
use crate::state::AppPaths;
use crate::update::resume::ResumeStore;
use crate::update::sys;
use chrono::Utc;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

/// 관리자만 쓸 수 있는 폴더를 만드는 방법. 시험은 일반 권한으로 실행되어 그런 폴더를 읽을 수 없으므로 바꿔 끼운다.
pub type MakeProtected = Arc<dyn Fn() -> io::Result<PathBuf> + Send + Sync>;

/// 폴더 이름에 넣는 17자리 시각. 비정상 종료로 남은 폴더를 이 모양으로 알아본다.
fn stamp() -> String {
    Utc::now().format("%Y%m%d%H%M%S%3f").to_string()
}

fn is_stamp(text: &str) -> bool {
    text.len() == 17 && text.bytes().all(|b| b.is_ascii_digit())
}

/// 항목 하나의 임시 폴더. 어떻게 끝나든 지운다.
pub(crate) struct Staging(PathBuf);

impl Staging {
    pub fn create(paths: &AppPaths, app_id: &str, running_as_admin: bool, make: Option<&MakeProtected>) -> io::Result<Self> {
        if !running_as_admin || cfg!(not(windows)) {
            return Ok(Self(paths.downloads_staging_dir().join(format!("{app_id}-{}", stamp()))));
        }
        match make {
            Some(make) => make(),
            None => protected_in(&protected_parent()?),
        }
        .map(Self)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    /// 지우지 않고 남긴다. 자체 업데이트의 기록이 가리키는 동안은 남고, 그렇지 않으면 하루 뒤에 지워진다.
    pub fn keep(self) {
        std::mem::forget(self);
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// 받을 폴더가 놓일 위치. 여유 공간을 계산할 때 쓴다.
pub(crate) fn parent(paths: &AppPaths, running_as_admin: bool) -> PathBuf {
    match running_as_admin.then(protected_parent) {
        Some(Ok(parent)) => parent,
        _ => paths.downloads_staging_dir(),
    }
}

/// `C:\ProgramData`. 사용자가 바꿀 수 있는 환경 변수를 쓰지 않고 Windows에 묻는다.
/// 일반 권한에서도 새 폴더를 만들 수는 있지만, 남이 만든 폴더를 지우거나 이름을 바꿀 수는 없다.
#[cfg(windows)]
fn protected_parent() -> io::Result<PathBuf> {
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::{FOLDERID_ProgramData, SHGetKnownFolderPath};
    unsafe {
        let mut raw = std::ptr::null_mut();
        let result = SHGetKnownFolderPath(&FOLDERID_ProgramData, 0, std::ptr::null_mut(), &mut raw);
        if result != 0 || raw.is_null() {
            CoTaskMemFree(raw.cast());
            return Err(io::Error::from_raw_os_error(result));
        }
        let length = (0..).take_while(|i| *raw.add(*i) != 0).count();
        let path = String::from_utf16_lossy(std::slice::from_raw_parts(raw, length));
        CoTaskMemFree(raw.cast());
        Ok(path.into())
    }
}

#[cfg(not(windows))]
fn protected_parent() -> io::Result<PathBuf> {
    Err(io::ErrorKind::Unsupported.into())
}

/// `parent` 아래에 SYSTEM과 Administrators만 쓸 수 있는 새 폴더를 만든다.
/// 만드는 순간부터 권한이 정해져 있고, 같은 이름의 폴더나 링크가 이미 있으면 쓰지 않고 실패한다.
#[cfg(windows)]
fn protected_in(parent: &Path) -> io::Result<PathBuf> {
    use std::hash::{BuildHasher, Hasher};
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
    use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
    use windows_sys::Win32::Storage::FileSystem::CreateDirectoryW;

    // 미리 같은 이름을 만들어 방해하지 못하게 이름을 예측할 수 없는 값으로 끝낸다.
    let unguessable = std::collections::hash_map::RandomState::new().build_hasher().finish();
    let path = parent.join(format!("{PROTECTED_PREFIX}{}-{unguessable:016x}", stamp()));
    // P: 위 폴더의 권한을 물려받지 않음. 소유자는 권한을 바꿀 수 있으므로 소유자도 Administrators로 한다.
    // 관리자 권한이 아니면 소유자를 정할 수 없다. 이때는 만든 사람도 읽거나 쓸 수 없는 폴더가 된다.
    let owner = if sys::is_process_elevated() { "O:BAG:BA" } else { "" };
    let sddl = format!("{owner}D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)");
    let sddl: Vec<u16> = sddl.encode_utf16().chain([0]).collect();
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    unsafe {
        let mut descriptor = std::ptr::null_mut();
        let parsed = ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            std::ptr::null_mut(),
        );
        if parsed == 0 {
            return Err(io::Error::last_os_error());
        }
        let attributes = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        };
        let created = CreateDirectoryW(wide.as_ptr(), &attributes);
        let error = io::Error::last_os_error();
        LocalFree(descriptor);
        if created == 0 { Err(error) } else { Ok(path) }
    }
}

#[cfg(not(windows))]
fn protected_in(_parent: &Path) -> io::Result<PathBuf> {
    Err(io::ErrorKind::Unsupported.into())
}

/// 비정상 종료로 남은 폴더가 있을 수 있는 곳과, 그곳에서 PatchCrab이 만든 이름인지 확인하는 방법
fn places(paths: &AppPaths, protected: Option<PathBuf>) -> Vec<(PathBuf, fn(&str) -> bool)> {
    let ordinary: fn(&str) -> bool = |name| name.rsplit_once('-').is_some_and(|(id, time)| !id.is_empty() && is_stamp(time));
    let admin: fn(&str) -> bool = |name| {
        name.strip_prefix(PROTECTED_PREFIX).and_then(|rest| rest.split_once('-')).is_some_and(|(time, random)| {
            is_stamp(time) && random.len() == 16 && random.bytes().all(|b| b.is_ascii_hexdigit())
        })
    };
    [(paths.downloads_staging_dir(), ordinary)].into_iter().chain(protected.map(|parent| (parent, admin))).collect()
}

fn leftovers(places: Vec<(PathBuf, fn(&str) -> bool)>) -> impl Iterator<Item = fs::DirEntry> {
    places.into_iter().flat_map(|(dir, ours)| {
        fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            // 링크는 `is_dir`가 거짓이라 빠진다.
            .filter(move |e| e.file_type().is_ok_and(|t| t.is_dir()) && e.file_name().to_str().is_some_and(ours))
    })
}

/// 관리자만 쓸 수 있는 폴더는 관리자 권한일 때만 지울 수 있다.
fn protected_if_admin() -> Option<PathBuf> {
    sys::is_process_elevated().then(protected_parent).and_then(Result::ok)
}

pub(crate) fn has_leftovers(paths: &AppPaths) -> bool {
    let ready = crate::self_update::ready_folder(paths);
    leftovers(places(paths, protected_if_admin())).any(|e| Some(e.path()) != ready) || ResumeStore::new(paths).has_stale()
}

/// 비정상 종료로 남은 임시 폴더를 지운다. PatchCrab이 만드는 이름만 대상이다.
/// 이전 버전이나 다른 사용자의 PatchCrab이 받고 있을 수 있어 하루가 지난 것만 지운다.
pub(crate) fn clean_leftovers(paths: &AppPaths) {
    clean(places(paths, protected_if_admin()), crate::self_update::ready_folder(paths).as_deref());
    ResumeStore::new(paths).clean();
}

/// `ready`는 사용자가 나중에 실행하기로 한 설치 파일의 폴더이다.
fn clean(places: Vec<(PathBuf, fn(&str) -> bool)>, ready: Option<&Path>) {
    const KEEP: Duration = Duration::from_secs(24 * 60 * 60);
    leftovers(places)
        .filter(|e| Some(e.path().as_path()) != ready)
        .filter(|e| e.metadata().and_then(|m| m.modified()).is_ok_and(|at| at.elapsed().is_ok_and(|age| age > KEEP)))
        .for_each(|e| drop(fs::remove_dir_all(e.path())));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleans_only_day_old_folders_that_patchcrab_made() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(dir.path().join("data"));
        let protected = dir.path().join("ProgramData");
        let make = |root: &Path, name: &str, hours: u64| {
            let folder = root.join(name);
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join("part.exe"), b"x").unwrap();
            let at = std::time::SystemTime::now() - Duration::from_secs(hours * 3600);
            // Windows에서 폴더의 시각을 바꾸려면 FILE_FLAG_BACKUP_SEMANTICS로 열어야 한다.
            #[cfg(windows)]
            let open = std::os::windows::fs::OpenOptionsExt::custom_flags(fs::File::options().write(true), 0x0200_0000).open(&folder).unwrap();
            #[cfg(not(windows))]
            let open = fs::File::open(&folder).unwrap();
            open.set_modified(at).unwrap();
            folder
        };
        let downloads = paths.downloads_staging_dir();
        let gone = [
            make(&downloads, "한글-앱-11111111-20260101010101123", 25),
            make(&protected, "PatchCrab-20260101010101123-0123456789abcdef", 25),
        ];
        let kept = [
            make(&downloads, "sample-22222222-20260101010101123", 23),
            make(&downloads, "my-folder", 48),
            make(&downloads, "self-update-20260101010101123", 48),
            make(&protected, "PatchCrab-20260101010101123-fedcba9876543210", 23),
            // 다른 프로그램의 폴더와, 모양이 다른 이름
            make(&protected, "sample-22222222-20260101010101123", 48),
            make(&protected, "PatchCrab-backup", 48),
        ];
        clean(places(&paths, Some(protected)), Some(&kept[2]));
        assert!(gone.iter().all(|folder| !folder.exists()));
        assert!(kept.iter().all(|folder| folder.exists()));
    }

    #[test]
    fn admin_runs_never_fall_back_to_the_user_folder() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(dir.path().join("data"));
        let normal = Staging::create(&paths, "sample", false, None).unwrap();
        assert!(normal.path().starts_with(paths.downloads_staging_dir()));
        let refuse: MakeProtected = Arc::new(|| Err(io::ErrorKind::PermissionDenied.into()));
        assert_eq!(Staging::create(&paths, "sample", true, Some(&refuse)).is_err(), cfg!(windows));
    }

    #[cfg(windows)]
    #[test]
    fn the_folder_is_closed_to_normal_programs_from_the_start() {
        let dir = tempfile::tempdir().unwrap();
        let folder = protected_in(dir.path()).unwrap();
        let icacls = || std::process::Command::new(r"C:\Windows\System32\icacls.exe");
        let listed = icacls().arg(&folder).output().unwrap();
        let listed = String::from_utf8_lossy(&listed.stdout).replace(&*folder.to_string_lossy(), "");
        if sys::is_process_elevated() {
            // 두 계정의 항목만 있고 물려받은 항목이 없다.
            assert_eq!(listed.matches("(F)").count(), 2, "{listed}");
            assert!(!listed.contains("(I)"), "{listed}");
        } else {
            assert_eq!(fs::write(folder.join("setup.exe"), b"x").unwrap_err().kind(), io::ErrorKind::PermissionDenied);
            assert_eq!(fs::read_dir(&folder).unwrap_err().kind(), io::ErrorKind::PermissionDenied);
        }
        let other = protected_in(dir.path()).unwrap();
        assert_ne!(other, folder);
        // 만든 사람도 안을 볼 수 없어 임시 폴더와 함께 지워지지 않으므로 권한을 되돌려 둔다.
        for closed in [folder, other] {
            assert!(icacls().arg(closed).arg("/reset").output().unwrap().status.success());
        }
    }
}
