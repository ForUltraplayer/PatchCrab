//! @file linux.rs
//! @brief 배포판 패키지와 AppImage의 아이콘 파일을 찾아 읽음

use crate::detect::appimage;
use crate::model::{AppEntry, SystemManager};
use image::{ImageFormat, ImageReader, Limits};
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};

const FILE_LIMIT: u64 = 1024 * 1024;
/// 화면에 작게 보이므로 알맞은 크기부터 찾는다.
const SIZES: [&str; 8] = ["48x48", "64x64", "96x96", "128x128", "256x256", "512x512", "32x32", "scalable"];

/// 아이콘 파일의 확장자와 내용. 화면이 그릴 수 있는 PNG와 SVG만 쓴다.
pub fn load(app: &AppEntry) -> Option<(&'static str, Vec<u8>)> {
    let bytes = match &app.system_package {
        None => appimage::read_icon(Path::new(app.executable_path.as_deref()?))?,
        Some(package) => {
            let location = app.install_location.as_deref().map(Path::new);
            let places = match package.manager {
                SystemManager::Apt => theme_files(Path::new("/usr/share"), app.display_icon.as_deref()?),
                // 설치 폴더는 `<설치 위치>/app/<ID>`이고 아이콘은 `<설치 위치>/exports`에 모여 있다.
                SystemManager::Flatpak => theme_files(&location?.ancestors().nth(2)?.join("exports/share"), &package.name),
                SystemManager::Snap => with_extensions(&location?.join("current/meta/gui/icon")),
            };
            let file = places.into_iter().find(|p| fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() <= FILE_LIMIT))?;
            fs::read(file).ok()?
        }
    };
    if !bytes.starts_with(b"\x89PNG") {
        return String::from_utf8_lossy(&bytes[..bytes.len().min(4096)]).contains("<svg").then_some(("svg", bytes));
    }
    let mut reader = ImageReader::with_format(Cursor::new(&bytes), ImageFormat::Png);
    let mut limits = Limits::default();
    (limits.max_image_width, limits.max_image_height) = (Some(2048), Some(2048));
    reader.limits(limits);
    let mut out = Cursor::new(Vec::new());
    reader.decode().ok()?.thumbnail(64, 64).to_rgba8().write_to(&mut out, ImageFormat::Png).ok()?;
    Some(("png", out.into_inner()))
}

/// desktop 파일의 `Icon`은 이름이거나 파일의 전체 경로이다. 상위 폴더로 나가는 값은 읽지 않는다.
fn theme_files(share: &Path, icon: &str) -> Vec<PathBuf> {
    if icon.contains("..") {
        return Vec::new();
    }
    if icon.starts_with('/') {
        return vec![icon.into()];
    }
    SIZES
        .iter()
        .map(|size| share.join("icons/hicolor").join(size).join("apps").join(icon))
        .chain([share.join("pixmaps").join(icon)])
        .flat_map(|path| with_extensions(&path))
        .collect()
}

/// 앱 ID에는 점이 들어가므로 `with_extension`을 쓰지 않고 뒤에 붙인다.
fn with_extensions(path: &Path) -> Vec<PathBuf> {
    ["png", "svg"].map(|extension| PathBuf::from(format!("{}.{extension}", path.display()))).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_icon_by_name_and_keeps_dots_in_app_ids() {
        let files = theme_files(Path::new("/var/lib/flatpak/exports/share"), "io.mpv.Mpv");
        assert_eq!(files[0], Path::new("/var/lib/flatpak/exports/share/icons/hicolor/48x48/apps/io.mpv.Mpv.png"));
        assert!(files.contains(&"/var/lib/flatpak/exports/share/icons/hicolor/scalable/apps/io.mpv.Mpv.svg".into()));
        assert_eq!(theme_files(Path::new("/usr/share"), "/opt/sample/icon.png"), [PathBuf::from("/opt/sample/icon.png")]);
        for icon in ["../../../home/user/photo", "/opt/sample/../../home/user/photo.png"] {
            assert!(theme_files(Path::new("/usr/share"), icon).is_empty(), "{icon}");
        }
    }

    #[test]
    fn reads_package_icons_and_rejects_other_formats() {
        let tmp = tempfile::tempdir().unwrap();
        let gui = tmp.path().join("current/meta/gui");
        fs::create_dir_all(&gui).unwrap();
        let mut app: AppEntry = serde_json::from_value(serde_json::json!({
            "id": "sample", "canonical_key": "snap:sample", "name": "sample", "status": "up_to_date", "status_reason": "",
            "management": "snap", "sources": ["snap"], "candidates": [], "ignored": false,
            "check_meta": { "from_cache": false, "stale_due_to_rate_limit": false },
            "install_location": tmp.path(),
            "system_package": { "manager": "snap", "name": "sample" }
        }))
        .unwrap();
        assert_eq!(load(&app), None);
        fs::write(gui.join("icon.svg"), "<?xml version=\"1.0\"?><svg/>").unwrap();
        assert_eq!(load(&app).unwrap().0, "svg");
        let mut png = Cursor::new(Vec::new());
        image::RgbaImage::new(256, 128).write_to(&mut png, ImageFormat::Png).unwrap();
        fs::write(gui.join("icon.png"), png.into_inner()).unwrap();
        let (kind, bytes) = load(&app).unwrap();
        let small = image::load_from_memory(&bytes).unwrap();
        assert_eq!((kind, small.width(), small.height()), ("png", 64, 32));
        fs::write(gui.join("icon.png"), "/* XPM */").unwrap();
        assert_eq!(load(&app), None);
        // apt 패키지는 desktop 파일에 적힌 아이콘을 쓴다.
        app.system_package.as_mut().unwrap().manager = SystemManager::Apt;
        assert_eq!(load(&app), None);
        app.display_icon = Some(gui.join("icon.svg").to_string_lossy().into_owned());
        assert_eq!(load(&app).unwrap().0, "svg");
    }
}
