//! @file product.rs
//! @brief 제품 이름과 이름에서 나온 값. 이름을 바꿀 때 고칠 곳은 `docs/releasing.md`의 목록에 있음

use crate::model::{AppEntry, SystemManager};
use crate::state::normalize_exe_path_key;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

/// 화면에 보이는 이름. 언어 파일의 `app_name`과 `tauri.conf.json`의 `productName`도 같아야 한다(`tests/product.rs`가 확인).
pub const NAME: &str = "PatchCrab";
/// 터미널에서 쓰는 명령어. 짧게 치기 위해 제품 이름과 다르게 정했다.
pub const COMMAND: &str = "pcrab";
/// 설정과 자료를 두는 폴더의 이름
pub const DATA_FOLDER: &str = if cfg!(windows) { "PatchCrab" } else { "patchcrab" };
/// 관리자 권한으로 받은 파일을 두는 임시 폴더의 앞부분
pub const PROTECTED_PREFIX: &str = "PatchCrab-";
/// GitHub 저장소. 새 이슈 화면의 주소에 쓴다.
pub const REPOSITORY: &str = "https://github.com/ForUltraplayer/PatchCrab";
/// `.deb`의 패키지 이름. Tauri가 제품 이름에서 만든다.
pub const DEB_PACKAGE: &str = "patch-crab";
/// 외부에 요청할 때 보내는 프로그램 이름과 버전
pub const USER_AGENT: &str = concat!("PatchCrab/", env!("CARGO_PKG_VERSION"));

/// 공식 릴리스가 아닌 빌드의 표시(`dev · <커밋 7자>`). 공식 릴리스이면 비어 있다. 버전을 비교하거나 진단 파일에 적을 때는 쓰지 않는다.
pub const BUILD_LABEL: &str = env!("PATCHCRAB_BUILD_LABEL");
pub const IS_OFFICIAL_RELEASE: bool = BUILD_LABEL.is_empty();
/// `pcrab --version`에 적는 버전. 공식 릴리스가 아니면 뒤에 [`BUILD_LABEL`]이 붙는다.
pub const VERSION_LINE: &str = env!("PATCHCRAB_VERSION_LINE");

/// 앱의 실행 파일 이름. Windows에서는 뒤에 `.exe`가 붙는다.
const APP_FILE: &str = "patchcrab-desktop";

pub(crate) fn app_file() -> String {
    format!("{APP_FILE}{}", std::env::consts::EXE_SUFFIX)
}

pub(crate) fn cli_file() -> String {
    format!("{COMMAND}{}", std::env::consts::EXE_SUFFIX)
}

/// 실행 중인 자기 파일. AppImage로 실행했으면 임시로 풀린 파일이 아니라 AppImage 파일이다.
pub(crate) static OWN_EXE: LazyLock<Option<PathBuf>> = LazyLock::new(|| {
    #[cfg(not(windows))]
    if let Some(path) = crate::update::sys::process_image_path(std::process::id()) {
        return Some(PathBuf::from(path));
    }
    std::env::current_exe().ok()
});

/// 목록에 있는 이 프로그램 자신. 실행 중인 자기 파일을 스스로 바꾸거나 지우지 않게 할 때 쓴다.
pub fn is_itself(app: &AppEntry) -> bool {
    if let Some(package) = &app.system_package {
        // 이 PC의 기본 CPU와 다른 패키지에는 이름 뒤에 `:arm64`처럼 CPU가 붙는다.
        return package.manager == SystemManager::Apt && package.bare_name() == DEB_PACKAGE;
    }
    app.name.eq_ignore_ascii_case(NAME)
        || app.executable_path.as_deref().is_some_and(is_own_appimage)
        || OWN_EXE.as_ref().zip(app.executable_path.as_ref()).is_some_and(|(own, exe)| is_own_file(own, exe))
}

/// 파일 이름과 등록한 이름을 바꾼 이 앱의 AppImage. 이름은 파일 안에 적힌 것으로 확인한다.
/// 목록을 다룰 때마다 부르므로, 바뀌지 않은 파일은 다시 읽지 않는다.
#[cfg(not(windows))]
fn is_own_appimage(exe: &str) -> bool {
    use std::collections::HashMap;
    use std::sync::Mutex;
    use std::time::SystemTime;
    type Seen = HashMap<String, (u64, SystemTime, bool)>;
    static SEEN: LazyLock<Mutex<Seen>> = LazyLock::new(Mutex::default);
    let Some((len, at)) = std::fs::metadata(exe).ok().filter(|m| m.is_file()).and_then(|m| Some((m.len(), m.modified().ok()?))) else {
        return false;
    };
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, _, own)) = seen.get(exe).filter(|(l, t, _)| (*l, *t) == (len, at)) {
        return *own;
    }
    let own = crate::detect::appimage::read(Path::new(exe)).is_some_and(|info| info.name.as_deref() == Some(NAME));
    seen.insert(exe.to_string(), (len, at, own));
    own
}

#[cfg(windows)]
fn is_own_appimage(_exe: &str) -> bool {
    false
}

/// 실행 중인 파일이거나 그 파일과 함께 설치한 앱이나 CLI인지 본다.
/// 같은 폴더에 둔 다른 프로그램을 자신으로 보지 않도록 폴더가 아니라 파일로 비교한다.
fn is_own_file(own: &Path, exe: &str) -> bool {
    let (app, cli) = (app_file(), cli_file());
    let folder = own.parent().unwrap_or(own);
    // 설치하면 CLI는 앱이 든 폴더의 `bin`에 있다.
    let top = if folder.ends_with("bin") { folder.parent().unwrap_or(folder) } else { folder };
    let exe = normalize_exe_path_key(exe);
    [own.to_path_buf(), folder.join(&app), folder.join(&cli), top.join(&app), top.join("bin").join(&cli)]
        .iter()
        .any(|file| normalize_exe_path_key(&file.to_string_lossy()) == exe)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::sample;

    #[test]
    fn only_its_own_files_are_itself() {
        let suffix = std::env::consts::EXE_SUFFIX;
        let file = |path: &str| sample(&format!(r"C:\Tools\{path}")) + suffix;
        let is_own = |own: &str, exe: &str| is_own_file(Path::new(&file(own)), &file(exe));
        for (own, exe) in [
            ("patchcrab-desktop", "patchcrab-desktop"),
            ("patchcrab-desktop", r"bin\pcrab"),
            (r"bin\pcrab", "patchcrab-desktop"),
            ("pcrab", "patchcrab-desktop"),
            ("renamed", "renamed"),
        ] {
            assert!(is_own(own, exe), "{own} {exe}");
        }
        for (own, exe) in [("patchcrab-desktop", "other"), (r"bin\pcrab", "other"), (r"bin\pcrab", r"bin\other"), ("pcrab", r"PatchCrab\patchcrab-desktop")] {
            assert!(!is_own(own, exe), "{own} {exe}");
        }
    }
}
