//! @file archive.rs
//! @brief Linux 배포용 압축 파일(tar.gz, tar.xz)을 정해진 폴더 안에만 풀고, 압축 안의 실행 파일 이름을 읽음

use crate::detect::program;
use crate::update::verify::ZipLimits;
use crate::{PatchCrabError, Result};
use std::fs::{self, File};
use std::io::{BufReader, Read, Write};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Component, Path, PathBuf};
use tar::EntryType;

/// 실행 파일인지 알아볼 때 읽는 항목 수의 상한
const LIST_LIMIT: usize = 20_000;

/// 압축을 푼 뒤 나오는 파일. 이름은 [`is_tar_name`]으로 확인한다.
fn open_tar(path: &Path) -> Result<tar::Archive<Box<dyn Read>>> {
    let file = BufReader::new(File::open(path)?);
    let name = path.file_name().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
    let reader: Box<dyn Read> = if name.ends_with(".xz") || name.ends_with(".txz") {
        Box::new(liblzma::read::XzDecoder::new_multi_decoder(file))
    } else {
        Box::new(flate2::read::MultiGzDecoder::new(file))
    };
    Ok(tar::Archive::new(reader))
}

pub fn is_tar_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    [".tar.gz", ".tgz", ".tar.xz", ".txz"].iter().any(|ext| lower.ends_with(ext))
}

/// 압축을 풀지 않고 실행 파일의 이름만 읽는다. 실행 권한이 있는 파일 가운데 공유 라이브러리와 스크립트는 뺀다.
pub fn program_names(path: &Path) -> Vec<String> {
    let name = path.file_name().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
    let files: Vec<(String, u32)> = if name.ends_with(".zip") {
        let Some(mut zip) = File::open(path).ok().and_then(|f| zip::ZipArchive::new(f).ok()) else {
            return Vec::new();
        };
        (0..zip.len().min(LIST_LIMIT))
            .filter_map(|i| {
                let entry = zip.by_index_raw(i).ok()?;
                Some((entry.name().ok()?.to_string(), entry.unix_mode().unwrap_or(0)))
            })
            .collect()
    } else if is_tar_name(&name) {
        let Ok(mut tar) = open_tar(path) else { return Vec::new() };
        let Ok(entries) = tar.entries() else { return Vec::new() };
        entries
            .take(LIST_LIMIT)
            .map_while(|entry| entry.ok())
            .filter(|entry| entry.header().entry_type().is_file())
            .filter_map(|entry| Some((entry.path().ok()?.to_string_lossy().into_owned(), entry.header().mode().ok()?)))
            .collect()
    } else {
        return Vec::new();
    };
    let mut names: Vec<String> = files
        .into_iter()
        .filter(|(name, mode)| mode & 0o111 != 0 && !name.ends_with('/'))
        .filter_map(|(name, _)| name.rsplit('/').next().map(str::to_string))
        .filter(|name| !name.contains(".so") && ![".sh", ".py", ".pl", ".desktop"].iter().any(|ext| name.ends_with(ext)))
        .collect();
    names.sort();
    names.dedup();
    names
}

/// 압축을 `dest` 안에만 푼다. 폴더 밖을 가리키는 경로와 링크, 장치 파일이 하나라도 있으면 푼 것을 모두 지우고 멈춘다.
pub fn extract_tar(path: &Path, dest: &Path, limits: &ZipLimits) -> Result<PathBuf> {
    if dest.exists() {
        fs::remove_dir_all(dest)?;
    }
    fs::create_dir_all(dest)?;
    let root = extract_entries(path, dest, limits).and_then(|links| {
        let root = program_root(dest)?;
        // 맨 위 폴더를 벗기면 링크가 놓이는 깊이가 하나 줄어, 폴더 안을 가리키던 링크가 밖을 가리킬 수 있다.
        let top = root.strip_prefix(dest).unwrap_or(Path::new(""));
        match links.iter().find(|(place, to)| !place.strip_prefix(top).is_ok_and(|place| link_stays_inside(place, to))) {
            Some((place, _)) => Err(PatchCrabError::InvalidInput(msg!(ZipSymlink, path = place.display()))),
            None => Ok(root),
        }
    });
    if root.is_err() {
        let _ = fs::remove_dir_all(dest);
    }
    root
}

enum Link {
    Symbolic(PathBuf),
    /// 압축 안의 다른 파일과 같은 내용. 링크로 만들지 않고 복사한다.
    Copy(PathBuf),
}

/// 만든 심볼릭 링크의 위치와 대상을 돌려준다.
fn extract_entries(path: &Path, dest: &Path, limits: &ZipLimits) -> Result<Vec<(PathBuf, PathBuf)>> {
    let unreadable = |e: std::io::Error| PatchCrabError::InvalidInput(msg!(ZipEntryUnreadable, detail = e));
    let mut tar = open_tar(path)?;
    let mut links = Vec::new();
    let (mut count, mut total) = (0usize, 0u64);
    for entry in tar.entries().map_err(unreadable)? {
        let mut entry = entry.map_err(unreadable)?;
        let kind = entry.header().entry_type();
        if matches!(kind, EntryType::XGlobalHeader | EntryType::XHeader) {
            continue;
        }
        count += 1;
        if count > limits.max_files {
            return Err(PatchCrabError::InvalidInput(msg!(ZipTooManyFiles, max = limits.max_files)));
        }
        let raw = entry.path().map_err(unreadable)?.into_owned();
        let Some(relative) = inside(&raw) else {
            return Err(PatchCrabError::InvalidInput(msg!(ZipPathEscape, path = raw.display())));
        };
        if relative.as_os_str().is_empty() {
            continue;
        }
        let target = dest.join(&relative);
        let mode = entry.header().mode().unwrap_or(0o644);
        match kind {
            EntryType::Directory => fs::create_dir_all(&target)?,
            EntryType::Regular | EntryType::Continuous | EntryType::GNUSparse => {
                if let Some(parent) = target.parent() {
                    fs::create_dir_all(parent)?;
                }
                let mut out = File::create(&target)?;
                let mut buffer = vec![0u8; 64 * 1024];
                loop {
                    let read = entry.read(&mut buffer).map_err(unreadable)?;
                    if read == 0 {
                        break;
                    }
                    total += read as u64;
                    if total > limits.max_total_bytes {
                        return Err(PatchCrabError::InvalidInput(msg!(ZipTotalTooLarge)));
                    }
                    out.write_all(&buffer[..read])?;
                }
                set_mode(&target, mode)?;
            }
            EntryType::Symlink | EntryType::Link => {
                let link = entry.link_name().map_err(unreadable)?.unwrap_or_default().into_owned();
                let link = if kind == EntryType::Symlink {
                    link_stays_inside(&relative, &link).then(|| Link::Symbolic(link.clone()))
                } else {
                    inside(&link).map(Link::Copy)
                };
                let Some(link) = link else {
                    return Err(PatchCrabError::InvalidInput(msg!(ZipSymlink, path = raw.display())));
                };
                links.push((relative, link));
            }
            _ => return Err(PatchCrabError::InvalidInput(msg!(ArchiveSpecialFile, path = raw.display()))),
        }
    }
    // 링크를 먼저 만들면 뒤에 오는 파일이 링크를 지나 다른 곳에 쓰일 수 있어, 파일을 모두 쓴 뒤에 만든다.
    let blocked = |path: &Path| PatchCrabError::InvalidInput(msg!(ZipSymlink, path = path.display()));
    let mut symbolic = Vec::new();
    for (relative, link) in links {
        let target = dest.join(&relative);
        // 폴더를 만드는 것도 앞서 만든 링크를 지나 다른 곳에 만들 수 있다.
        if passes_link(dest, &relative) || target.symlink_metadata().is_ok() {
            return Err(blocked(&relative));
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        match link {
            Link::Symbolic(to) => {
                symlink(&to, &target)?;
                symbolic.push((relative, to));
            }
            Link::Copy(from) => {
                let source = dest.join(&from);
                let Some(meta) = source.symlink_metadata().ok().filter(|m| m.is_file() && !passes_link(dest, &from)) else {
                    return Err(blocked(&relative));
                };
                total += meta.len();
                if total > limits.max_total_bytes {
                    return Err(PatchCrabError::InvalidInput(msg!(ZipTotalTooLarge)));
                }
                fs::copy(&source, &target)?;
            }
        }
    }
    Ok(symbolic)
}

/// `./`를 뺀 상대 경로. 절대 경로이거나 `..`가 있으면 `None`이다.
fn inside(path: &Path) -> Option<PathBuf> {
    path.components()
        .filter(|c| *c != Component::CurDir)
        .map(|c| match c {
            Component::Normal(name) => Some(name),
            _ => None,
        })
        .collect()
}

/// `..`는 맨 앞에만 허용한다. 다른 링크를 지난 뒤의 `..`는 적힌 글자와 다른 폴더로 갈 수 있다.
fn link_stays_inside(place: &Path, link: &Path) -> bool {
    let depth = place.components().count() - 1;
    let up = link.components().take_while(|c| *c == Component::ParentDir).count();
    let rest = link.components().skip(up);
    link.components().next().is_some()
        && up <= depth
        && rest.into_iter().all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
}

fn passes_link(root: &Path, relative: &Path) -> bool {
    relative.ancestors().skip(1).any(|dir| root.join(dir).is_symlink())
}

/// 소유자 외의 특수 권한(setuid, setgid)은 받지 않는다.
fn set_mode(path: &Path, mode: u32) -> std::io::Result<()> {
    fs::set_permissions(path, fs::Permissions::from_mode((mode & 0o755) | 0o600))
}

/// ZIP에서 푼 파일에 압축에 적힌 실행 권한을 준다.
pub fn set_zip_mode(path: &Path, mode: Option<u32>) -> std::io::Result<()> {
    // Windows에서 만든 ZIP에는 권한이 없으므로, 내용이 프로그램이면 실행 권한을 준다.
    let mode = mode.filter(|m| m & 0o777 != 0).unwrap_or_else(|| if program::read_binary(path).is_some() { 0o755 } else { 0o644 });
    set_mode(path, mode)
}

/// 맨 위에 폴더 하나만 있으면 그 폴더를 프로그램 폴더로 본다. `bin`처럼 안쪽 구조인 폴더는 벗기지 않는다.
pub fn program_root(dest: &Path) -> Result<PathBuf> {
    let mut top = fs::read_dir(dest)?.flatten();
    match (top.next(), top.next()) {
        (Some(only), None)
            if only.file_type().is_ok_and(|t| t.is_dir())
                && !["bin", "lib", "share", "usr", "opt", "etc"].iter().any(|name| only.file_name() == *name) =>
        {
            Ok(only.path())
        }
        _ => Ok(dest.to_path_buf()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(kind: EntryType, size: u64, mode: u32) -> tar::Header {
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(kind);
        header.set_size(size);
        header.set_mode(mode);
        header
    }

    /// (종류, 이름, 내용이나 링크 대상, 권한). 이름은 검사를 거치지 않고 그대로 적는다.
    fn archive(path: &Path, entries: &[(EntryType, &str, &str, u32)]) {
        let mut out = tar::Builder::new(Vec::new());
        for (kind, name, body, mode) in entries {
            let is_link = matches!(kind, EntryType::Symlink | EntryType::Link);
            let mut header = header(*kind, if is_link { 0 } else { body.len() as u64 }, *mode);
            let gnu = header.as_gnu_mut().unwrap();
            gnu.name[..name.len()].copy_from_slice(name.as_bytes());
            if is_link {
                gnu.linkname[..body.len()].copy_from_slice(body.as_bytes());
            }
            header.set_cksum();
            out.append(&header, if is_link { &b""[..] } else { body.as_bytes() }).unwrap();
        }
        let tar = out.into_inner().unwrap();
        let file = File::create(path).unwrap();
        if path.extension().is_some_and(|e| e == "xz") {
            let mut xz = liblzma::write::XzEncoder::new(file, 1);
            xz.write_all(&tar).unwrap();
            xz.finish().unwrap();
        } else {
            let mut gz = flate2::write::GzEncoder::new(file, flate2::Compression::fast());
            gz.write_all(&tar).unwrap();
            gz.finish().unwrap();
        }
    }

    const FILE: EntryType = EntryType::Regular;
    const LINK: EntryType = EntryType::Symlink;

    #[test]
    fn keeps_modes_and_links_and_unwraps_the_only_folder() {
        for name in ["sample.tar.gz", "sample.tar.xz"] {
            let tmp = tempfile::tempdir().unwrap();
            let path = tmp.path().join(name);
            archive(
                &path,
                &[
                    (EntryType::Directory, "sample-1.2/", "", 0o755),
                    (FILE, "sample-1.2/lib/sample", "program", 0o4755),
                    (FILE, "sample-1.2/README", "text", 0o644),
                    (LINK, "sample-1.2/bin/sample", "../lib/sample", 0o777),
                    (EntryType::Link, "sample-1.2/lib/same", "sample-1.2/lib/sample", 0o755),
                ],
            );
            let root = extract_tar(&path, &tmp.path().join("out"), &ZipLimits::default()).unwrap();
            assert_eq!(root, tmp.path().join("out/sample-1.2"));
            let mode = |p: &str| fs::symlink_metadata(root.join(p)).unwrap().permissions().mode() & 0o7777;
            // setuid는 지운다.
            assert_eq!((mode("lib/sample"), mode("README")), (0o755, 0o644));
            assert_eq!(fs::read_link(root.join("bin/sample")).unwrap(), Path::new("../lib/sample"));
            assert_eq!(fs::read(root.join("lib/same")).unwrap(), b"program");
            assert_eq!(program_names(&path), ["sample"]);
        }
    }

    #[test]
    fn stops_at_anything_that_reaches_outside_the_folder() {
        let cases: &[&[(EntryType, &str, &str, u32)]] = &[
            &[(FILE, "../escape", "x", 0o644)],
            &[(FILE, "/tmp/escape", "x", 0o644)],
            &[(FILE, "a/../../escape", "x", 0o644)],
            &[(LINK, "a", "/etc/passwd", 0o777)],
            &[(LINK, "a/b", "../../x", 0o777)],
            &[(LINK, "a", "b/../../x", 0o777)],
            &[(LINK, "a", "", 0o777)],
            &[(LINK, "a", "b", 0o777), (LINK, "a/c", "x", 0o777)],
            // 맨 위 폴더를 벗기면 밖을 가리킨다.
            &[(FILE, "app-1.0/run", "x", 0o755), (LINK, "app-1.0/link", "../outside", 0o777)],
            &[(FILE, "app-1.0/run", "x", 0o755), (LINK, "app-1.0/lib/link", "../../outside", 0o777)],
            &[(LINK, "a", "b", 0o777), (LINK, "a/c/d", "x", 0o777)],
            &[(EntryType::Link, "a", "../x", 0o777)],
            &[(EntryType::Link, "a", "missing", 0o777)],
            &[(EntryType::Char, "null", "", 0o666)],
            &[(EntryType::Block, "disk", "", 0o666)],
            &[(EntryType::Fifo, "pipe", "", 0o666)],
        ];
        for entries in cases {
            let tmp = tempfile::tempdir().unwrap();
            let path = tmp.path().join("bad.tar.gz");
            archive(&path, entries);
            let out = tmp.path().join("deep/out");
            assert!(extract_tar(&path, &out, &ZipLimits::default()).is_err(), "{entries:?}");
            assert!(!out.exists() && !tmp.path().join("deep/escape").exists(), "{entries:?}");
        }
    }

    #[test]
    fn stops_when_the_content_is_too_large_or_cut_off() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("big.tar.gz");
        archive(&path, &[(FILE, "a", &"x".repeat(5000), 0o644), (FILE, "b", "y", 0o644)]);
        let out = tmp.path().join("out");
        let small = |max_files, max_total_bytes| ZipLimits { max_files, max_total_bytes, ..ZipLimits::default() };
        assert!(extract_tar(&path, &out, &small(1, 10_000)).is_err());
        // 하드 링크로 같은 파일을 여러 번 늘리는 압축은 복사하기 전에 멈춘다.
        let linked = tmp.path().join("linked.tar.gz");
        let same = (EntryType::Link, "b", "a", 0o644);
        archive(&linked, &[(FILE, "a", &"x".repeat(5000), 0o644), same]);
        assert!(extract_tar(&linked, &out, &small(10, 9_000)).is_err());
        assert!(extract_tar(&linked, &out, &small(10, 10_000)).is_ok());
        assert!(extract_tar(&path, &out, &small(10, 4_000)).is_err());
        assert_eq!(extract_tar(&path, &out, &small(10, 10_000)).unwrap(), out);
        let bytes = fs::read(&path).unwrap();
        fs::write(&path, &bytes[..bytes.len() / 2]).unwrap();
        assert!(extract_tar(&path, &out, &small(10, 10_000)).is_err());
        assert!(!out.exists());
    }
}
