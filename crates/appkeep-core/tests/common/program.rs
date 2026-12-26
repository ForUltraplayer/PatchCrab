//! @file program.rs
//! @brief 두 운영체제의 시험이 함께 쓰는 예시 프로그램 파일
#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};

/// 배포 파일 이름에 쓰는 이 PC의 운영체제와 CPU 표시
pub const PLATFORM: &str = if cfg!(windows) {
    "win-x64"
} else if cfg!(target_arch = "aarch64") {
    "linux-arm64"
} else {
    "linux-x64"
};

/// 이 운영체제가 프로그램으로 보는 파일의 내용. Linux에서는 확장자가 아니라 ELF 머리로 판정한다.
pub fn program(body: &[u8]) -> Vec<u8> {
    if cfg!(windows) {
        return body.to_vec();
    }
    let machine = if cfg!(target_arch = "aarch64") { 183 } else { 62 };
    let mut bytes = b"\x7fELF\x02\x01\x01".to_vec();
    bytes.resize(64, 0);
    (bytes[16], bytes[18], bytes[20], bytes[52], bytes[54]) = (2, machine, 1, 64, 56);
    bytes.extend(body);
    bytes
}

/// `tool` → Windows에서는 `tool.exe`
pub fn exe_name(stem: &str) -> String {
    format!("{stem}{}", std::env::consts::EXE_SUFFIX)
}

/// 폴더를 만들고 실행할 수 있는 예시 프로그램을 쓴다.
pub fn write_program(dir: &Path, stem: &str, body: &[u8]) -> PathBuf {
    fs::create_dir_all(dir).unwrap();
    let path = dir.join(exe_name(stem));
    fs::write(&path, program(body)).unwrap();
    #[cfg(not(windows))]
    fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    path
}
