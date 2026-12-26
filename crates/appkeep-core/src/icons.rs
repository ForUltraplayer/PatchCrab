//! @file icons.rs
//! @brief 프로그램 아이콘을 읽어 저장해 두고 data URI로 반환(Windows는 실행 파일과 ICO, Linux는 icons/linux.rs)

#[cfg(not(windows))]
mod linux;

use crate::model::AppEntry;
use base64::Engine;
use std::fs;
use std::path::Path;
#[cfg(windows)]
use std::path::PathBuf;

/// 프로그램의 아이콘을 작게 줄인 data URI. 찾지 못하면 `None`을 돌려주며 화면은 첫 글자를 표시한다.
pub fn extract_icon_data_uri(app: &AppEntry, cache_dir: &Path) -> Option<String> {
    let safe_id: String = app
        .id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    if safe_id.is_empty() {
        return None;
    }
    let cached = |extension: &str| cache_dir.join(format!("{safe_id}.{extension}"));
    let saved = ["png", "svg"].into_iter().find_map(|extension| Some((extension, fs::read(cached(extension)).ok()?)));
    let (extension, bytes) = match saved {
        Some(saved) => saved,
        None => {
            #[cfg(windows)]
            let (extension, bytes) = ("png", load(app)?);
            #[cfg(not(windows))]
            let (extension, bytes) = linux::load(app)?;
            let _ = fs::create_dir_all(cache_dir);
            let _ = fs::write(cached(extension), &bytes);
            (extension, bytes)
        }
    };
    let kind = if extension == "svg" { "image/svg+xml" } else { "image/png" };
    Some(format!("data:{kind};base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes)))
}

#[cfg(windows)]
fn load(app: &AppEntry) -> Option<Vec<u8>> {
    let source = resolve_icon_source(app.display_icon.as_deref(), app.executable_path.as_deref())?;
    if source
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("ico"))
    {
        load_ico_as_png(&source)
    } else {
        extract_exe_icon_png(&source)
    }
}

#[cfg(windows)]
fn resolve_icon_source(display_icon: Option<&str>, executable_path: Option<&str>) -> Option<PathBuf> {
    if let Some(raw) = display_icon {
        let trimmed = raw.trim();
        let path_part = if let Some(rest) = trimmed.strip_prefix('"') {
            rest.split('"').next().unwrap_or("")
        } else {
            trimmed.split(',').next().unwrap_or("")
        }
        .trim();
        let p = PathBuf::from(path_part);
        if p.is_file() {
            return Some(p);
        }
    }
    executable_path
        .map(PathBuf::from)
        .filter(|p| p.is_file())
}

#[cfg(windows)]
fn load_ico_as_png(path: &Path) -> Option<Vec<u8>> {
    let img = image::open(path).ok()?;
    let resized = img.thumbnail(32, 32).to_rgba8();
    let mut out = Vec::new();
    let mut cursor = std::io::Cursor::new(&mut out);
    image::DynamicImage::ImageRgba8(resized)
        .write_to(&mut cursor, image::ImageFormat::Png)
        .ok()?;
    Some(out)
}

#[cfg(windows)]
fn extract_exe_icon_png(path: &Path) -> Option<Vec<u8>> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Graphics::Gdi::{
        BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, DIB_RGB_COLORS,
        DeleteDC, DeleteObject, GetDIBits, GetObjectW,
    };
    use windows_sys::Win32::UI::Shell::ExtractIconExW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, HICON, ICONINFO};

    let wide: Vec<u16> = OsStr::new(path)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut hicon: HICON = std::ptr::null_mut();
    let count = unsafe { ExtractIconExW(wide.as_ptr(), 0, &mut hicon, std::ptr::null_mut(), 1) };
    if count == 0 || hicon.is_null() {
        return None;
    }

    let result = (|| -> Option<Vec<u8>> {
        let mut info: ICONINFO = unsafe { std::mem::zeroed() };
        if unsafe { GetIconInfo(hicon, &mut info) } == 0 {
            return None;
        }
        let hbm = if !info.hbmColor.is_null() {
            info.hbmColor
        } else {
            info.hbmMask
        };
        let mut bm: BITMAP = unsafe { std::mem::zeroed() };
        let bm_ok = unsafe {
            GetObjectW(
                hbm,
                std::mem::size_of::<BITMAP>() as i32,
                (&mut bm as *mut BITMAP).cast(),
            )
        };
        let width = bm.bmWidth;
        let height = bm.bmHeight.abs();
        let bytes = if bm_ok != 0 && width > 0 && height > 0 && !info.hbmColor.is_null() {
            let hdc = unsafe { CreateCompatibleDC(std::ptr::null_mut()) };
            let mut bi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width,
                    biHeight: -height, // top-down
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    biSizeImage: 0,
                    biXPelsPerMeter: 0,
                    biYPelsPerMeter: 0,
                    biClrUsed: 0,
                    biClrImportant: 0,
                },
                bmiColors: [unsafe { std::mem::zeroed() }],
            };
            let mut pixels = vec![0u8; (width * height * 4) as usize];
            let got = unsafe {
                GetDIBits(
                    hdc,
                    info.hbmColor,
                    0,
                    height as u32,
                    pixels.as_mut_ptr().cast(),
                    &mut bi,
                    DIB_RGB_COLORS,
                )
            };
            unsafe { DeleteDC(hdc) };
            if got == 0 {
                None
            } else {
                // BGRA -> RGBA 변환
                for chunk in pixels.chunks_exact_mut(4) {
                    chunk.swap(0, 2);
                }
                image::RgbaImage::from_raw(width as u32, height as u32, pixels).and_then(|img| {
                    let mut out = Vec::new();
                    let mut cursor = std::io::Cursor::new(&mut out);
                    image::DynamicImage::ImageRgba8(img)
                        .write_to(&mut cursor, image::ImageFormat::Png)
                        .ok()?;
                    Some(out)
                })
            }
        } else {
            None
        };
        unsafe {
            if !info.hbmColor.is_null() {
                DeleteObject(info.hbmColor);
            }
            if !info.hbmMask.is_null() {
                DeleteObject(info.hbmMask);
            }
        }
        bytes
    })();

    unsafe { DestroyIcon(hicon) };
    result
}
