//! @file user_path.rs
//! @brief 설치 프로그램이 부르는 숨은 명령: CLI가 든 폴더를 사용자 PATH에 넣거나 뺌
//!
//! 설치 창에서 고른 때만 부른다. 다른 항목의 순서, 빈칸, 환경 변수 표기(`%USERPROFILE%`)와 값의 종류를 그대로 둔다.

use std::io;
use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_EXPAND_SZ, REG_SZ};
use winreg::{RegKey, RegValue};

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum PathAction {
    Has,
    Add,
    Remove,
}

/// 종료 코드. 설치 프로그램은 `DONE`일 때만 바뀐 PATH를 다른 프로그램에 알린다.
/// 2는 명령을 잘못 썼을 때의 종료 코드라 쓰지 않는다.
const DONE: u8 = 0;
const FAILED: u8 = 1;
/// PATH에 없거나(`has`), 이미 원하는 상태라 쓰지 않았다(`add`, `remove`).
const NOTHING: u8 = 3;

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

/// `has`는 들어 있는지, 나머지는 PATH를 썼는지 돌려준다.
fn update(key: &RegKey, folder: &str, action: PathAction) -> io::Result<bool> {
    let invalid = || io::Error::from(io::ErrorKind::InvalidData);
    let (path, kind) = match key.get_raw_value("Path") {
        Ok(value) if matches!(value.vtype, REG_SZ | REG_EXPAND_SZ) => {
            // 읽지 못하는 글자가 있거나 끝이 잘려 있으면 다시 쓸 때 바뀌므로 손대지 않는다.
            let pairs = value.bytes.chunks_exact(2);
            if !pairs.remainder().is_empty() {
                return Err(invalid());
            }
            let units: Vec<u16> = pairs.map(|pair| u16::from_le_bytes([pair[0], pair[1]])).collect();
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
    let Some(text) = changed(&path, folder, action) else { return Ok(false) };
    let bytes = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
    key.set_raw_value("Path", &RegValue { bytes: bytes.into(), vtype: kind })?;
    Ok(true)
}

/// `folder`를 주지 않으면 이 CLI가 든 폴더이다. 다른 폴더에 다시 설치할 때 이전 폴더를 빼려고 받는다.
pub fn run(action: PathAction, folder: Option<String>) -> u8 {
    let done = std::env::current_exe().and_then(|exe| {
        let folder = folder
            .or_else(|| exe.parent()?.to_str().map(str::to_string))
            .filter(|p| !p.is_empty() && !p.contains(';'))
            .ok_or(io::ErrorKind::InvalidInput)?;
        let access = if action == PathAction::Has { KEY_READ } else { KEY_READ | KEY_WRITE };
        update(&RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags("Environment", access)?, &folder, action)
    });
    match done {
        Ok(true) => DONE,
        Ok(false) => NOTHING,
        Err(_) => FAILED,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use winreg::enums::REG_DWORD;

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
            let missing = !update(&key, FOLDER, PathAction::Has).unwrap() && !update(&key, FOLDER, PathAction::Remove).unwrap();
            let added = update(&key, FOLDER, PathAction::Add).unwrap() && !update(&key, FOLDER, PathAction::Add).unwrap();
            let value = key.get_raw_value("Path").unwrap();
            let grown = added && value.vtype == kind && value.bytes[..] == raw(&format!("{long};{FOLDER}"))[..];
            let removed = update(&key, FOLDER, PathAction::Remove).unwrap();
            let last = key.get_raw_value("Path").unwrap();
            missing && grown && removed && last.vtype == kind && last.bytes[..] == raw(&long)[..]
        });
        key.delete_value("Path").unwrap();
        let created = update(&key, FOLDER, PathAction::Add).unwrap() && key.get_value::<String, _>("Path").unwrap() == FOLDER;
        // PATH가 문자열이 아니거나 글자로 읽을 수 없으면 손대지 않는다. 0xD800은 짝이 없는 글자이다.
        let broken = [(vec![7, 0, 0, 0], REG_DWORD), (vec![b'C', 0, b':'], REG_SZ), (vec![0x00, 0xD8, 0, 0], REG_EXPAND_SZ)];
        let refused = broken.map(|(bytes, kind)| {
            key.set_raw_value("Path", &RegValue { bytes: bytes.into(), vtype: kind }).unwrap();
            // Windows가 문자열의 끝을 고쳐 돌려줄 수 있어, 넣은 값이 아니라 읽은 값과 비교한다.
            let before = key.get_raw_value("Path").unwrap();
            let failed = [PathAction::Has, PathAction::Add, PathAction::Remove].iter().all(|action| update(&key, FOLDER, *action).is_err());
            let after = key.get_raw_value("Path").unwrap();
            failed && after == before
        });
        root.delete_subkey_all(&name).unwrap();
        assert_eq!((checked, created, refused), ([true, true], true, [true; 3]));
    }
}
