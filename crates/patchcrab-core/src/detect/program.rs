//! @file program.rs
//! @brief 실행할 수 있는 프로그램 파일인지 판정하고, 실행하지 않고 읽을 수 있는 정보를 읽음

use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// 파일의 앞부분에서 알 수 있는 형식
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Binary {
    Elf,
    AppImage,
}

/// 파일 형식을 앞 16바이트로 판정한다. AppImage는 ELF이면서 9번째 바이트부터 `AI`와 형식 번호가 있다.
pub fn read_binary(path: &Path) -> Option<Binary> {
    let mut head = [0u8; 16];
    File::open(path).ok()?.read_exact(&mut head).ok()?;
    if !head.starts_with(b"\x7fELF") {
        return None;
    }
    Some(if matches!(head[8..11], [b'A', b'I', 1 | 2]) { Binary::AppImage } else { Binary::Elf })
}

/// 실행 파일이 만들어진 CPU 구조. 아는 것이 아니면 `None`이다.
pub fn arch(path: &Path) -> Option<&'static str> {
    let mut head = [0u8; 20];
    File::open(path).ok()?.read_exact(&mut head).ok()?;
    if !head.starts_with(b"\x7fELF") || head[5] != 1 {
        return None;
    }
    match u16::from_le_bytes([head[18], head[19]]) {
        0x3e => Some("x86_64"),
        0xb7 => Some("aarch64"),
        0x03 => Some("x86"),
        0x28 => Some("arm"),
        0xf3 => Some("riscv64"),
        _ => None,
    }
}

/// C 라이브러리를 함께 담았거나 musl을 쓰는 64비트 실행 파일
pub fn is_static(path: &Path) -> bool {
    read_interpreter(path).is_some_and(|interpreter| interpreter.is_empty() || interpreter.contains("musl"))
}

/// 이 PC의 CPU용이고, 파일이 요구하는 로더가 이 PC에 있는지 확인한다.
/// glibc용 파일은 musl만 있는 PC에서 로더를 찾지 못해 실행되지 않는다.
pub fn runs_on_this_pc(path: &Path) -> bool {
    arch(path) == Some(std::env::consts::ARCH) && read_interpreter(path).is_none_or(|loader| loader.is_empty() || Path::new(&loader).exists())
}

/// 이 PC에서 glibc용 프로그램을 실행할 수 없는지 확인한다.
/// 로더를 표준 위치에 두지 않는 배포판도 있어, 지금 실행 중인 PatchCrab이 glibc를 쓰면 쓸 수 있는 것으로 본다.
pub fn is_musl_only() -> bool {
    let standard = ["/lib64/ld-linux-x86-64.so.2", "/lib/ld-linux-aarch64.so.1"].iter().any(|loader| Path::new(loader).exists());
    !standard && read_interpreter(Path::new("/proc/self/exe")).is_none_or(|loader| loader.is_empty() || loader.contains("musl"))
}

/// 프로그램 헤더에 적힌 로더의 경로. 로더가 필요 없으면 빈 문자열이고, 읽지 못하면 `None`이다.
fn read_interpreter(path: &Path) -> Option<String> {
    let mut file = File::open(path).ok()?;
    let mut head = [0u8; 64];
    file.read_exact(&mut head).ok()?;
    if !head.starts_with(b"\x7fELF\x02\x01") {
        return None;
    }
    let number = |bytes: &[u8]| bytes.iter().rev().fold(0u64, |n, b| n << 8 | u64::from(*b));
    let (table, size, count) = (number(&head[0x20..0x28]), number(&head[0x36..0x38]), number(&head[0x38..0x3a]));
    if size != 56 {
        return None;
    }
    let mut headers = vec![0u8; usize::try_from(size * count).ok()?];
    file.seek(SeekFrom::Start(table)).ok()?;
    file.read_exact(&mut headers).ok()?;
    let Some(found) = headers.chunks_exact(56).find(|h| number(&h[..4]) == 3) else {
        return Some(String::new());
    };
    let mut name = vec![0u8; usize::try_from(number(&found[32..40]).min(4096)).ok()?];
    file.seek(SeekFrom::Start(number(&found[8..16]))).ok()?;
    file.read_exact(&mut name).ok()?;
    Some(String::from_utf8_lossy(&name).trim_end_matches('\0').to_string())
}

/// 무설치 프로그램으로 볼 수 있는 실행 파일. Windows는 확장자로, Linux는 실행 권한과 파일 형식으로 판정한다.
pub fn is_program_file(path: &Path) -> bool {
    if cfg!(windows) {
        return path.is_file() && path.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe"));
    }
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    // 공유 라이브러리에도 실행 권한이 붙어 있을 때가 많다.
    fs::metadata(path).is_ok_and(|m| m.is_file() && is_executable(&m))
        && !name.ends_with(".so")
        && !name.contains(".so.")
        && read_binary(path).is_some()
}

#[cfg(windows)]
pub fn is_executable(_meta: &fs::Metadata) -> bool {
    true
}

#[cfg(not(windows))]
pub fn is_executable(meta: &fs::Metadata) -> bool {
    std::os::unix::fs::PermissionsExt::mode(&meta.permissions()) & 0o111 != 0
}

/// 확장자를 뺀 파일 이름. Linux의 실행 파일에는 대개 확장자가 없어, `tool-1.2.3`에서 `.3`을 떼지 않도록 아는 것만 뺀다.
pub fn stem(path: &Path) -> String {
    if cfg!(windows) {
        return path.file_stem().and_then(|s| s.to_str()).unwrap_or("app").to_string();
    }
    let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("app");
    let known = [".appimage", ".bin", ".run", ".x86_64", ".amd64", ".aarch64", ".arm64"];
    let lower = name.to_ascii_lowercase();
    if let Some(name) = archive_stem(name) {
        return name.to_string();
    }
    let len = known.iter().find(|ext| lower.ends_with(**ext) && lower.len() > ext.len()).map_or(name.len(), |ext| name.len() - ext.len());
    name[..len].to_string()
}

/// 압축 파일이면 확장자를 뺀 이름
pub fn archive_stem(name: &str) -> Option<&str> {
    let lower = name.to_ascii_lowercase();
    [".tar.gz", ".tgz", ".tar.xz", ".txz", ".tar.bz2", ".tar.zst", ".zip", ".deb", ".7z"]
        .iter()
        .find_map(|ext| lower.strip_suffix(ext))
        .filter(|rest| !rest.is_empty())
        .map(|rest| &name[..rest.len()])
}

/// 배포 파일 이름에 붙는 운영체제와 CPU 표시
const PLATFORM_WORDS: [&str; 21] = [
    "linux", "linux64", "linux32", "x86_64", "x86-64", "x86", "x64", "amd64", "aarch64", "arm64", "arm-64", "arm_64", "armv7", "gnu", "musl", "unknown", "static",
    "portable", "glibc", "appimage", "64bit",
];

/// `nvim-linux-x86_64`처럼 이름 끝에 붙은 운영체제와 CPU를 뺀다. 남는 이름이 없으면 그대로 둔다.
pub fn without_platform(name: &str) -> String {
    // 표시는 모두 영문과 숫자라 소문자로 바꿔도 위치가 같다.
    let lower = name.to_ascii_lowercase();
    let mut kept = lower.len();
    while let Some(at) = PLATFORM_WORDS.iter().find_map(|word| {
        let before = lower[..kept].strip_suffix(word)?.strip_suffix(['-', '_', '.', ' '])?;
        (!before.is_empty()).then_some(before.len())
    }) {
        kept = at;
    }
    name[..kept].to_string()
}

/// `[Desktop Entry]`의 값. 언어별 이름(`Name[ko]`)은 화면 언어와 다를 수 있어 쓰지 않는다.
pub fn desktop_value(text: &str, key: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .skip_while(|line| *line != "[Desktop Entry]")
        .skip(1)
        .take_while(|line| !line.starts_with('['))
        .find_map(|line| line.split_once('=').filter(|(name, _)| name.trim() == key).map(|(_, value)| value.trim().to_string()))
        .filter(|value| !value.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 로더의 경로만 바꾼 이 시험 프로그램. 경로는 원래보다 길 수 없다.
    #[cfg(not(windows))]
    #[test]
    fn a_program_needs_its_loader_on_this_pc() {
        let own = std::env::current_exe().unwrap();
        assert!(runs_on_this_pc(&own));
        let loader = read_interpreter(&own).unwrap();
        let mut bytes = fs::read(&own).unwrap();
        let at = bytes.windows(loader.len()).position(|w| w == loader.as_bytes()).unwrap();
        bytes[at + 1] = b'x';
        let tmp = tempfile::tempdir().unwrap();
        let other = tmp.path().join("other");
        fs::write(&other, &bytes).unwrap();
        assert_eq!(arch(&other), Some(std::env::consts::ARCH));
        assert!(!runs_on_this_pc(&other));
        fs::write(&other, "#!/bin/sh\n").unwrap();
        assert!(!runs_on_this_pc(&other));
    }

    #[test]
    fn reads_values_of_the_main_entry_only() {
        let text = "# x\n[Desktop Entry]\nName[ko]=표본\nName = Sample App\nExec=AppRun\n\n[Desktop Action new]\nName=New\nIcon=other\n";
        assert_eq!(desktop_value(text, "Name").as_deref(), Some("Sample App"));
        assert_eq!(desktop_value(text, "Icon"), None);
    }

    #[test]
    fn drops_platform_words_only_at_the_end() {
        for (name, expected) in [
            ("nvim-linux-x86_64", "nvim"),
            ("ripgrep-x86_64-unknown-linux-musl", "ripgrep"),
            ("Obsidian", "Obsidian"),
            ("linux-tool", "linux-tool"),
            ("x86_64", "x86_64"),
            ("linux", "linux"),
        ] {
            assert_eq!(without_platform(name), expected);
        }
    }

    #[cfg(not(windows))]
    #[test]
    fn needs_both_permission_and_a_program_format() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let make = |name: &str, head: &[u8], mode: u32| {
            let path = tmp.path().join(name);
            fs::write(&path, [head, &[0u8; 32]].concat()).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
            path
        };
        let elf = b"\x7fELF\x02\x01\x01\x00";
        assert!(is_program_file(&make("tool", elf, 0o755)));
        assert!(!is_program_file(&make("data", elf, 0o644)));
        assert!(!is_program_file(&make("libfoo.so.1", elf, 0o755)));
        assert!(!is_program_file(&make("script", b"#!/bin/sh\n", 0o755)));
        let appimage = make("App.AppImage", b"\x7fELF\x02\x01\x01\x00AI\x02", 0o755);
        assert_eq!((is_program_file(&appimage), read_binary(&appimage)), (true, Some(Binary::AppImage)));
        assert_eq!(stem(Path::new("/x/tool-1.2.3")), "tool-1.2.3");
        assert_eq!(stem(Path::new("/x/Obsidian-1.5.3.AppImage")), "Obsidian-1.5.3");
        assert_eq!(stem(Path::new("/x/tool-1.2.3-linux-x86_64.tar.gz")), "tool-1.2.3-linux-x86_64");
    }

    #[cfg(not(windows))]
    #[test]
    fn reads_the_cpu_and_loader_of_this_program() {
        let own = std::env::current_exe().unwrap();
        assert_eq!(arch(&own), Some(std::env::consts::ARCH));
        assert_eq!(is_static(&own), cfg!(target_env = "musl"));
        assert_eq!((arch(Path::new("/etc/passwd")), is_static(Path::new("/etc/passwd"))), (None, false));
    }
}
