//! @file appimage.rs
//! @brief AppImage를 실행하지 않고 이름, 버전, 업데이트 위치, 아이콘을 읽음
//!
//! AppImage(형식 2)는 실행 파일(ELF) 뒤에 squashfs를 이어 붙인 파일이다. `--appimage-extract`도 받은 파일을 실행하는 것이므로 쓰지 않는다.

use crate::detect::program::{self, Binary};
use crate::version;
use backhand::{FilesystemReader, InnerNode, SquashfsFileReader, kind::Kind, kind::LE_V4_0};
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};

const DESKTOP_FILE_LIMIT: usize = 64 * 1024;
const ICON_LIMIT: usize = 1024 * 1024;
/// 링크가 서로를 가리킬 때 멈추는 횟수
const LINK_DEPTH: usize = 5;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AppImageInfo {
    pub name: Option<String>,
    pub version: Option<String>,
    /// 제작자가 업데이트를 받도록 적어 둔 GitHub 저장소(소유자, 이름)
    pub update_repo: Option<(String, String)>,
}

pub fn read(path: &Path) -> Option<AppImageInfo> {
    if program::read_binary(path)? != Binary::AppImage {
        return None;
    }
    let mut file = File::open(path).ok()?;
    let elf = read_elf(&mut file)?;
    let update_repo = elf.update_info.as_deref().and_then(github_repo_of);
    let desktop = Image::open(file, elf.end).and_then(|image| image.desktop_file());
    let value = |key: &str| desktop.as_deref().and_then(|text| desktop_value(text, key));
    Some(AppImageInfo {
        name: value("Name"),
        // 커밋 해시나 `continuous`처럼 비교할 수 없는 값은 버전으로 쓰지 않는다.
        version: value("X-AppImage-Version").filter(|v| v.contains('.') && version::parse_version(v).is_ok()),
        update_repo,
    })
}

/// 화면에 보여 줄 아이콘(PNG 또는 SVG)
pub fn read_icon(path: &Path) -> Option<Vec<u8>> {
    let mut file = File::open(path).ok()?;
    let end = read_elf(&mut file)?.end;
    let image = Image::open(file, end)?;
    let icon = image.desktop_file().and_then(|text| desktop_value(&text, "Icon"));
    let names = icon.into_iter().flat_map(|name| [format!("/{name}.png"), format!("/{name}.svg")]).chain(["/.DirIcon".into()]);
    names.into_iter().find_map(|name| image.read(Path::new(&name), ICON_LIMIT))
}

struct Elf {
    /// 실행 파일이 끝나고 squashfs가 시작하는 위치
    end: u64,
    update_info: Option<String>,
}

fn read_elf(file: &mut File) -> Option<Elf> {
    let mut head = [0u8; 64];
    file.read_exact(&mut head).ok()?;
    // 64비트, 리틀 엔디언만 읽는다. 지원하는 CPU(x64, ARM64)가 모두 여기에 해당한다.
    if head[4..6] != [2, 1] {
        return None;
    }
    let number = |bytes: &[u8]| bytes.iter().rev().fold(0u64, |n, b| n << 8 | u64::from(*b));
    let (table, size, count, names) =
        (number(&head[0x28..0x30]), number(&head[0x3a..0x3c]), number(&head[0x3c..0x3e]), number(&head[0x3e..0x40]));
    if size != 64 {
        return None;
    }
    let mut read_at = |at: u64, len: u64, limit: u64| {
        let mut bytes = vec![0u8; usize::try_from(len.min(limit)).ok()?];
        file.seek(SeekFrom::Start(at)).ok()?;
        file.read_exact(&mut bytes).ok()?;
        Some(bytes)
    };
    let sections = read_at(table, size * count, 64 * 1024)?;
    let section = |index: u64| sections.get(usize::try_from(index * size).ok()?..)?.get(..64);
    let place = |raw: &[u8]| (number(&raw[0x18..0x20]), number(&raw[0x20..0x28]));
    let update_info = section(names).map(place).and_then(|(at, len)| read_at(at, len, 64 * 1024)).and_then(|names| {
        let wanted = (0..count).filter_map(section).find(|raw| {
            let start = number(&raw[..4]) as usize;
            names.get(start..).is_some_and(|n| n.starts_with(b".upd_info\0"))
        })?;
        let (at, len) = place(wanted);
        let raw = read_at(at, len, 4096)?;
        let text = raw.split(|b| *b == 0).next()?;
        (!text.is_empty()).then(|| String::from_utf8_lossy(text).into_owned())
    });
    Some(Elf { end: table.checked_add(size * count)?, update_info })
}

/// `gh-releases-zsync|소유자|저장소|latest|파일 이름` 형식
fn github_repo_of(update_info: &str) -> Option<(String, String)> {
    let mut parts = update_info.split('|');
    if !matches!(parts.next()?, "gh-releases-zsync" | "gh-releases-direct") {
        return None;
    }
    let full = format!("{}/{}", parts.next()?, parts.next()?);
    crate::split_full_name(&full).map(|(owner, repo)| (owner.to_string(), repo.to_string()))
}

struct Image(FilesystemReader<'static>);

impl Image {
    fn open(mut file: File, offset: u64) -> Option<Self> {
        file.rewind().ok()?;
        // 손상되거나 일부러 꾸민 파일을 읽다가 라이브러리가 멈추더라도 나머지 프로그램은 조회한다.
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let kind = Kind::from_const(LE_V4_0).ok()?;
            FilesystemReader::from_reader_with_offset_and_kind(BufReader::new(file), offset, kind).ok()
        }))
        .ok()
        .flatten()
        .map(Self)
    }

    fn node(&self, path: &Path) -> Option<&InnerNode<SquashfsFileReader>> {
        self.0.files().find(|n| n.fullpath == path).map(|n| &n.inner)
    }

    /// 이미지 안의 링크만 따라간다.
    fn read(&self, path: &Path, limit: usize) -> Option<Vec<u8>> {
        let mut path = path.to_path_buf();
        for _ in 0..LINK_DEPTH {
            match self.node(&path)? {
                InnerNode::File(file) if file.file_len() <= limit => {
                    let mut bytes = Vec::new();
                    self.0.file(file).reader().take(limit as u64).read_to_end(&mut bytes).ok()?;
                    return Some(bytes);
                }
                InnerNode::Symlink(link) => path = join_inside(path.parent()?, &link.link),
                _ => return None,
            }
        }
        None
    }

    fn desktop_file(&self) -> Option<String> {
        let file = self.0.files().find(|n| {
            n.fullpath.parent() == Some(Path::new("/")) && n.fullpath.extension().is_some_and(|e| e == "desktop")
        })?;
        Some(String::from_utf8_lossy(&self.read(&file.fullpath, DESKTOP_FILE_LIMIT)?).into_owned())
    }
}

fn join_inside(dir: &Path, link: &Path) -> PathBuf {
    dir.join(link).components().fold(PathBuf::from("/"), |mut path, part| {
        match part {
            Component::Normal(name) => path.push(name),
            Component::ParentDir => {
                path.pop();
            }
            _ => {}
        }
        path
    })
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

    #[test]
    fn reads_values_of_the_main_entry_only() {
        let text = "# x\n[Desktop Entry]\nName[ko]=표본\nName = Sample App\nExec=AppRun\n\n[Desktop Action new]\nName=New\nIcon=other\n";
        assert_eq!(desktop_value(text, "Name").as_deref(), Some("Sample App"));
        assert_eq!(desktop_value(text, "Icon"), None);
    }

    #[test]
    fn reads_only_github_update_information() {
        assert_eq!(github_repo_of("gh-releases-zsync|acme|sample|latest|Sample-*.zsync"), Some(("acme".into(), "sample".into())));
        for other in ["zsync|https://example.test/x.zsync", "gh-releases-zsync|acme", "gh-releases-zsync|a/b|../x|latest|y", ""] {
            assert_eq!(github_repo_of(other), None, "{other}");
        }
    }

    #[test]
    fn links_never_leave_the_image() {
        assert_eq!(join_inside(Path::new("/usr/share"), Path::new("../../../../etc/passwd")), Path::new("/etc/passwd"));
        assert_eq!(join_inside(Path::new("/"), Path::new("usr/a.desktop")), Path::new("/usr/a.desktop"));
    }

    #[test]
    fn a_broken_image_is_not_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("broken.AppImage");
        let mut bytes = vec![0u8; 256];
        bytes[..11].copy_from_slice(b"\x7fELF\x02\x01\x01\x00AI\x02");
        bytes[0x28] = 64;
        bytes[0x3a] = 64;
        bytes[0x3c] = 1;
        std::fs::write(&path, &bytes).unwrap();
        assert_eq!(read(&path), Some(AppImageInfo::default()));
        assert_eq!(read_icon(&path), None);
    }
}
