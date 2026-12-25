//! @file pe_version.rs
//! @brief Windows PE 실행 파일 버전 리소스 조회 · 파일/폴더명 버전 추출

use regex::Regex;
use std::path::Path;
use std::sync::LazyLock;

static NAME_VERSION_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:^|[-_\s])(?:release[-_\s]*)?v?\.?(\d+\.\d+(?:\.\d+){0,2})(?:$|[-_\s])")
        .unwrap()
});

static STRIP_VERSION_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)(?P<before>^|[-_\s]+)(?:release[-_\s]*)?v?\.?\d+\.\d+(?:\.\d+){0,2}(?:[-._](?:alpha|beta|rc|pre|dev|preview)(?:[-._]?\d+)?)?(?P<after>$|[-_\s]+)",
    )
    .unwrap()
});

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PeMetadata {
    pub product_version: Option<String>,
    pub file_version: Option<String>,
    pub product_name: Option<String>,
    pub file_description: Option<String>,
    pub company_name: Option<String>,
    pub original_filename: Option<String>,
    pub internal_name: Option<String>,
}

impl PeMetadata {
    pub fn best_version(&self) -> Option<String> {
        self.product_version
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                self.file_version
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
            })
            .map(|s| s.trim().to_string())
    }
}

/// 폴더명이나 파일 스템에서 `1.2.3` 형식 버전을 추출한다.
pub fn extract_version_from_name(name: &str) -> Option<String> {
    NAME_VERSION_RE
        .captures(name.trim())
        .map(|c| c[1].to_string())
}

/// 폴더명이나 파일 스템에서 버전 꼬리표(및 선택적 사전 릴리스 꼬리표)를 제거한다.
pub fn strip_version_from_name(name: &str) -> String {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let replaced = STRIP_VERSION_RE.replace_all(trimmed, |caps: &regex::Captures<'_>| {
        let before = caps.name("before").map(|m| m.as_str()).unwrap_or("");
        let after = caps.name("after").map(|m| m.as_str()).unwrap_or("");
        if !before.is_empty() && !after.is_empty() {
            before
                .chars()
                .next()
                .map(|c| c.to_string())
                .unwrap_or_default()
        } else {
            String::new()
        }
    });
    let cleaned = replaced
        .trim_matches(|c: char| c.is_whitespace() || matches!(c, '-' | '_' | '.'))
        .to_string();
    if cleaned.is_empty() {
        trimmed.to_string()
    } else {
        cleaned
    }
}

#[cfg(windows)]
pub fn read_pe_metadata(path: &Path) -> Option<PeMetadata> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileVersionInfoSizeW, GetFileVersionInfoW, VS_FIXEDFILEINFO, VerQueryValueW,
    };

    if !path.is_file() {
        return None;
    }
    let wide: Vec<u16> = OsStr::new(path)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut handle: u32 = 0;
    let size = unsafe { GetFileVersionInfoSizeW(wide.as_ptr(), &mut handle) };
    if size == 0 {
        return None;
    }

    let mut buffer = vec![0u8; size as usize];
    let ok = unsafe {
        GetFileVersionInfoW(wide.as_ptr(), handle, size, buffer.as_mut_ptr().cast())
    };
    if ok == 0 {
        return None;
    }

    let mut meta = PeMetadata::default();

    // 언어·코드페이지 목록을 읽어 StringFileInfo에서 메타데이터를 추출한다.
    let mut lang_cp: Option<(u16, u16)> = None;
    let trans_key: Vec<u16> = "\\VarFileInfo\\Translation\0".encode_utf16().collect();
    let mut trans_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
    let mut trans_len: u32 = 0;
    let has_trans = unsafe {
        VerQueryValueW(
            buffer.as_ptr().cast(),
            trans_key.as_ptr(),
            &mut trans_ptr,
            &mut trans_len,
        )
    };
    if has_trans != 0 && !trans_ptr.is_null() && trans_len >= 4 {
        let pair = unsafe { std::slice::from_raw_parts(trans_ptr.cast::<u16>(), 2) };
        lang_cp = Some((pair[0], pair[1]));
    }

    if let Some((lang, cp)) = lang_cp {
        let query = |field: &str| -> Option<String> {
            let sub = format!("\\StringFileInfo\\{lang:04x}{cp:04x}\\{field}\0");
            let sub_w: Vec<u16> = sub.encode_utf16().collect();
            let mut ptr: *mut std::ffi::c_void = std::ptr::null_mut();
            let mut len: u32 = 0;
            let ok = unsafe {
                VerQueryValueW(buffer.as_ptr().cast(), sub_w.as_ptr(), &mut ptr, &mut len)
            };
            if ok == 0 || ptr.is_null() || len == 0 {
                return None;
            }
            let slice = unsafe { std::slice::from_raw_parts(ptr.cast::<u16>(), len as usize) };
            let end = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
            let s = String::from_utf16_lossy(&slice[..end]).trim().to_string();
            if s.is_empty() { None } else { Some(s) }
        };
        meta.product_version = query("ProductVersion");
        meta.file_version = query("FileVersion");
        meta.product_name = query("ProductName");
        meta.file_description = query("FileDescription");
        meta.company_name = query("CompanyName");
        meta.original_filename = query("OriginalFilename");
        meta.internal_name = query("InternalName");
    }

    // StringFileInfo에 버전이 없으면 VS_FIXEDFILEINFO로 보완한다.
    if meta.best_version().is_none() {
        let root_w: Vec<u16> = "\\\0".encode_utf16().collect();
        let mut ptr: *mut std::ffi::c_void = std::ptr::null_mut();
        let mut len: u32 = 0;
        let ok = unsafe {
            VerQueryValueW(buffer.as_ptr().cast(), root_w.as_ptr(), &mut ptr, &mut len)
        };
        if ok != 0 && !ptr.is_null() && len as usize >= std::mem::size_of::<VS_FIXEDFILEINFO>() {
            let info = unsafe { &*(ptr.cast::<VS_FIXEDFILEINFO>()) };
            let maj = (info.dwProductVersionMS >> 16) & 0xffff;
            let min = info.dwProductVersionMS & 0xffff;
            let pat = (info.dwProductVersionLS >> 16) & 0xffff;
            let bld = info.dwProductVersionLS & 0xffff;
            if (maj, min, pat, bld) != (0, 0, 0, 0) {
                meta.product_version = Some(format!("{maj}.{min}.{pat}.{bld}"));
            }
        }
    }

    Some(meta)
}

#[cfg(not(windows))]
pub fn read_pe_metadata(_path: &Path) -> Option<PeMetadata> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_version_from_folder_or_archive_names() {
        assert_eq!(
            extract_version_from_name("MyTool-v1.0.1-win-x64"),
            Some("1.0.1".into())
        );
        assert_eq!(
            extract_version_from_name("SensorMon-0.9.6"),
            Some("0.9.6".into())
        );
        assert_eq!(extract_version_from_name("PlainFolder"), None);
    }

    #[test]
    fn strips_version_suffix_from_folder_and_stem_names() {
        assert_eq!(strip_version_from_name("mirror-win64-v5.1"), "mirror-win64");
        assert_eq!(
            strip_version_from_name("MyTool-v1.0.1-win-x64"),
            "MyTool-win-x64"
        );
        assert_eq!(strip_version_from_name("SensorMon-0.9.6"), "SensorMon");
        assert_eq!(strip_version_from_name("SampleTool_v.3.5.2"), "SampleTool");
        assert_eq!(
            strip_version_from_name("SampleTool-release-5.3.2"),
            "SampleTool"
        );
        assert_eq!(
            strip_version_from_name("SampleTool-v5.1-beta.1"),
            "SampleTool"
        );
        assert_eq!(
            strip_version_from_name("SampleTool-v1.2.3-rc1-win64"),
            "SampleTool-win64"
        );
        assert_eq!(strip_version_from_name("7-Zip"), "7-Zip");
        assert_eq!(strip_version_from_name("PlainFolder"), "PlainFolder");
        assert_eq!(strip_version_from_name("Notepad++"), "Notepad++");
        assert_eq!(strip_version_from_name("App2.0"), "App2.0");
        assert_eq!(strip_version_from_name("v5.1"), "v5.1");
    }
}
