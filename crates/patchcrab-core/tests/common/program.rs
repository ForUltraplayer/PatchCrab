//! @file program.rs
//! @brief 두 운영체제의 시험이 함께 쓰는 예시 프로그램 파일
#![allow(dead_code)]

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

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

// 아래 둘은 만든 뒤 실행할 파일에 쓴다. Linux에서는 시험 프로세스가 그 파일을 쓰기로 연 사이에 다른 시험이 프로세스를 만들면,
// 새 프로세스가 핸들을 잠시 물려받아 실행이 `Text file busy`로 실패한다. 다른 프로세스가 쓰게 해 시험 프로세스는 열지 않는다.

/// 실행할 프로그램을 복사한다.
pub fn copy_program(from: &str, to: &Path) {
    if cfg!(windows) {
        fs::copy(from, to).unwrap();
        return;
    }
    let status = Command::new("install").args(["-m", "755", from]).arg(to).status().unwrap();
    assert!(status.success(), "install {from}: {status}");
}

/// 실행할 셸 스크립트를 쓴다. Linux 시험에서만 쓴다.
pub fn write_script(path: &Path, text: &str) {
    let mut shell = Command::new("/bin/sh")
        .args(["-c", r#"cat > "$1" && chmod 755 "$1""#, "sh"])
        .arg(path)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    shell.stdin.take().unwrap().write_all(text.as_bytes()).unwrap();
    let status = shell.wait().unwrap();
    assert!(status.success(), "{}: {status}", path.display());
}
