//! @file product.rs
//! @brief 제품 이름과 이름에서 나온 값. 이름을 바꿀 때 고칠 곳은 `docs/releasing.md`의 목록에 있음

use crate::model::AppEntry;
use crate::state::normalize_exe_path_key;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

/// 화면에 보이는 이름. 언어 파일의 `app_name`과 `tauri.conf.json`의 `productName`도 같아야 한다(`tests/product.rs`가 확인).
pub const NAME: &str = "PatchCrab";
/// 터미널에서 쓰는 명령어. 짧게 치기 위해 제품 이름과 다르게 정했다.
pub const COMMAND: &str = "pcrab";
/// 설정과 자료를 두는 폴더의 이름
pub const DATA_FOLDER: &str = if cfg!(windows) { "PatchCrab" } else { "patchcrab" };
/// 2026-12-26에 이름을 바꾸기 전의 자료 폴더. 처음 켤 때 지금 이름으로 옮긴다.
pub const OLD_DATA_FOLDER: &str = if cfg!(windows) { "AppKeep" } else { "appkeep" };
/// 이름을 바꾸기 전에 만든 임시 폴더의 앞부분. 남은 것을 정리할 때만 쓴다.
pub const OLD_PROTECTED_PREFIX: &str = "AppKeep-";
/// 관리자 권한으로 받은 파일을 두는 임시 폴더의 앞부분
pub const PROTECTED_PREFIX: &str = "PatchCrab-";
/// GitHub 저장소. 새 이슈 화면의 주소에 쓴다.
pub const REPOSITORY: &str = "https://github.com/ForUltraplayer/PatchCrab";
/// `.deb`의 패키지 이름. Tauri가 제품 이름에서 만든다.
pub const DEB_PACKAGE: &str = "patch-crab";
/// 외부에 요청할 때 보내는 프로그램 이름과 버전
pub const USER_AGENT: &str = concat!("PatchCrab/", env!("CARGO_PKG_VERSION"));

static OWN_EXE: LazyLock<Option<PathBuf>> = LazyLock::new(|| std::env::current_exe().ok());

/// 목록에 있는 이 프로그램 자신. 실행 중인 자기 파일을 스스로 바꾸거나 지우지 않게 할 때 쓴다.
pub fn is_itself(app: &AppEntry) -> bool {
    if let Some(package) = &app.system_package {
        return package.name == DEB_PACKAGE;
    }
    app.name.eq_ignore_ascii_case(NAME)
        || OWN_EXE.as_ref().is_some_and(|own| {
            // 넓은 폴더를 설치 위치로 등록한 다른 프로그램을 자신으로 보지 않도록, 앱의 폴더와 CLI가 든 `bin`의 위 폴더까지만 본다.
            let folder = own.parent();
            let above = folder.filter(|f| f.ends_with("bin")).and_then(Path::parent);
            [Some(own.as_path()), folder, above].into_iter().flatten().any(|path| {
                let path = normalize_exe_path_key(&path.to_string_lossy());
                [&app.executable_path, &app.install_location].into_iter().flatten().any(|p| normalize_exe_path_key(p) == path)
            })
        })
}
