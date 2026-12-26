//! @file user_path.rs
//! @brief 설치 프로그램이 부르는 숨은 명령: CLI가 든 폴더를 사용자 PATH에 넣거나 뺌
//!
//! 설치 창에서 고른 때만 부른다. 다른 항목의 순서, 빈칸, 환경 변수 표기(`%USERPROFILE%`)와 값의 종류를 그대로 둔다.

use std::io;
use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_EXPAND_SZ, REG_SZ};
use winreg::{RegKey, RegValue};

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum PathAction {
    /// 들어 있으면 0, 없으면 1로 끝난다.
    Has,
    Add,
    Remove,
}

fn is_same(entry: &str, folder: &str) -> bool {
    let plain = |text: &str| text.trim().trim_matches('"').trim_end_matches('\\').to_lowercase();
    plain(entry) == plain(folder)
}

fn has(path: &str, folder: &str) -> bool {
    path.split(';').any(|entry| is_same(entry, folder))
}

/// 바꾼 PATH. 바꿀 것이 없으면 `None`이다.
fn changed(path: &str, folder: &str, action: PathAction) -> Option<String> {
    match action {
        PathAction::Add if !has(path, folder) => {
            let separator = if path.is_empty() || path.ends_with(';') { "" } else { ";" };
            Some(format!("{path}{separator}{folder}"))
        }
        PathAction::Remove if has(path, folder) => {
            Some(path.split(';').filter(|entry| !is_same(entry, folder)).collect::<Vec<_>>().join(";"))
        }
        _ => None,
    }
}

fn update(key: &RegKey, folder: &str, action: PathAction) -> io::Result<bool> {
    let invalid = || io::Error::from(io::ErrorKind::InvalidData);
    let (path, kind) = match key.get_raw_value("Path") {
        Ok(value) if matches!(value.vtype, REG_SZ | REG_EXPAND_SZ) => {
            let units: Vec<u16> = value.bytes.chunks_exact(2).map(|pair| u16::from_le_bytes([pair[0], pair[1]])).collect();
            // 읽지 못하는 글자가 있으면 다시 쓸 때 바뀌므로 손대지 않는다.
            let text = String::from_utf16(&units).map_err(|_| invalid())?;
            (text.trim_end_matches('\0').to_string(), value.vtype)
        }
        Ok(_) => return Err(invalid()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => (String::new(), REG_EXPAND_SZ),
        Err(e) => return Err(e),
    };
    if action == PathAction::Has {
        return Ok(has(&path, folder));
    }
    if let Some(text) = changed(&path, folder, action) {
        let bytes = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
        key.set_raw_value("Path", &RegValue { bytes: bytes.into(), vtype: kind })?;
    }
    Ok(true)
}

/// 끝낼 때의 종료 코드를 돌려준다.
pub fn run(action: PathAction) -> u8 {
    let done = std::env::current_exe().and_then(|exe| {
        let folder = exe.parent().and_then(|p| p.to_str()).filter(|p| !p.contains(';')).ok_or(io::ErrorKind::InvalidInput)?;
        let access = if action == PathAction::Has { KEY_READ } else { KEY_READ | KEY_WRITE };
        update(&RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags("Environment", access)?, folder, action)
    });
    u8::from(!done.unwrap_or(false))
}

#[cfg(test)]
mod tests {
    use super::*;

    const FOLDER: &str = r"C:\Users\Kim\AppData\Local\Programs\PatchCrab\bin";

    #[test]
    fn only_its_own_entry_changes() {
        let before = r#"%USERPROFILE%\bin;;C:\Program Files\Git\cmd; "D:\My Tools" ;C:\tail\"#;
        let added = changed(before, FOLDER, PathAction::Add).unwrap();
        assert_eq!(added, format!("{before};{FOLDER}"));
        assert_eq!(changed(&added, FOLDER, PathAction::Add), None);
        assert_eq!(changed(&added, FOLDER, PathAction::Remove).as_deref(), Some(before));
        assert_eq!(changed(before, FOLDER, PathAction::Remove), None);
        let quoted = format!(r#"C:\a;"{}\";C:\b"#, FOLDER.to_uppercase());
        assert!(has(&quoted, FOLDER));
        assert_eq!(changed(&quoted, FOLDER, PathAction::Remove).as_deref(), Some(r"C:\a;C:\b"));
        assert_eq!(changed("", FOLDER, PathAction::Add).as_deref(), Some(FOLDER));
        assert_eq!(changed(r"C:\a;", FOLDER, PathAction::Add), Some(format!(r"C:\a;{FOLDER}")));
        assert!(!has(&format!(r"{FOLDER}\more"), FOLDER));
    }

    /// 실제 PATH가 아니라 시험용 키에서 확인한다.
    #[test]
    fn a_long_value_and_its_type_are_kept() {
        let name = format!(r"Software\PatchCrabTest-Path-{}", std::process::id());
        let root = RegKey::predef(HKEY_CURRENT_USER);
        let (key, _) = root.create_subkey(&name).unwrap();
        let long = (0..600).map(|n| format!(r"%SystemRoot%\도구 {n}")).collect::<Vec<_>>().join(";");
        let raw = |text: &str| text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
        let checked = [REG_EXPAND_SZ, REG_SZ].map(|kind| {
            key.set_raw_value("Path", &RegValue { bytes: raw(&long).into(), vtype: kind.clone() }).unwrap();
            let missing = !update(&key, FOLDER, PathAction::Has).unwrap();
            update(&key, FOLDER, PathAction::Add).unwrap();
            let added = key.get_raw_value("Path").unwrap();
            let grown = added.vtype == kind && added.bytes[..] == raw(&format!("{long};{FOLDER}"))[..];
            update(&key, FOLDER, PathAction::Remove).unwrap();
            let last = key.get_raw_value("Path").unwrap();
            missing && grown && last.vtype == kind && last.bytes[..] == raw(&long)[..]
        });
        key.delete_value("Path").unwrap();
        let created = update(&key, FOLDER, PathAction::Add).unwrap() && key.get_value::<String, _>("Path").unwrap() == FOLDER;
        // PATH가 문자열이 아니면 손대지 않는다.
        key.set_value("Path", &7u32).unwrap();
        let refused = update(&key, FOLDER, PathAction::Add).is_err();
        root.delete_subkey_all(&name).unwrap();
        assert_eq!((checked, created, refused), ([true, true], true, true));
    }
}
