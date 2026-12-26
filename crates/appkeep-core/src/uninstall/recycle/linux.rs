//! @file linux.rs
//! @brief FreeDesktop 휴지통으로 이동(`$XDG_DATA_HOME/Trash`와 다른 파일 시스템의 `.Trash-<uid>`)
//!
//! 이름 바꾸기만 쓴다. 다른 파일 시스템으로 복사한 뒤 지우면 도중에 실패했을 때 파일이 두 곳에 나뉜다.

use super::RecycleError;
use crate::message::Message;
use crate::state::xdg_dir;
use crate::update::host::volume_root;
use chrono::Local;
use std::fs::{self, DirBuilder, File};
use std::io::{ErrorKind, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};

/// 파일을 옮길 휴지통과, 기록에 적을 원래 경로
struct Trash {
    dir: PathBuf,
    recorded: PathBuf,
}

fn trash_for(path: &Path) -> Option<Trash> {
    let path = fs::canonicalize(path.parent()?).ok()?.join(path.file_name()?);
    let device = |p: &Path| fs::metadata(p).ok().map(|m| m.dev());
    let own = fs::symlink_metadata(&path).ok()?.dev();
    let home = xdg_dir("XDG_DATA_HOME", ".local/share")?;
    // 휴지통 폴더만 다른 디스크로 연결해 둔 PC도 있어, 이미 있으면 그 폴더로 확인한다.
    let trash = home.join("Trash/files");
    if device(trash.ancestors().find(|p| p.exists())?) == Some(own) {
        return Some(Trash { dir: home.join("Trash"), recorded: path });
    }
    let top = volume_root(&path)?;
    let dir = top.join(format!(".Trash-{}", unsafe { libc::getuid() }));
    let recorded = path.strip_prefix(&top).ok()?.to_path_buf();
    // 다른 사용자가 만들어 둔 폴더나 링크에는 넣지 않는다.
    let usable = match fs::symlink_metadata(&dir) {
        Ok(meta) => meta.is_dir() && meta.uid() == unsafe { libc::getuid() } && meta.dev() == own,
        Err(_) => can_write(&top),
    };
    usable.then_some(Trash { dir, recorded })
}

fn can_write(dir: &Path) -> bool {
    std::ffi::CString::new(dir.as_os_str().as_bytes()).is_ok_and(|raw| unsafe { libc::access(raw.as_ptr(), libc::W_OK) } == 0)
}

pub fn check_available(path: &Path, _bytes: u64, _longest_path: usize) -> Result<(), Message> {
    trash_for(path).map(|_| ()).ok_or_else(|| msg!(RecycleNoBin))
}

pub fn move_to_recycle_bin(path: &Path) -> Result<(), RecycleError> {
    let trash = trash_for(path).ok_or(RecycleError::Failed(libc::EXDEV))?;
    move_into(path, &trash).map_err(|e| RecycleError::Failed(e.raw_os_error().unwrap_or(-1)))
}

fn move_into(path: &Path, trash: &Trash) -> std::io::Result<()> {
    let make = |dir: &Path| DirBuilder::new().recursive(true).mode(0o700).create(dir);
    let (files, info) = (trash.dir.join("files"), trash.dir.join("info"));
    make(&files)?;
    make(&info)?;
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    // 파일 이름은 255바이트까지이고, 번호(5바이트)와 `.trashinfo`가 뒤에 붙는다. 원래 이름은 기록 안의 경로에 남는다.
    let name = &name[..name.floor_char_boundary(240)];
    // 기록 파일을 먼저 만들어 이름을 차지한다. 같은 이름을 다른 프로그램이 동시에 쓸 수 있다.
    let (record, mut file, target) = (1..10_000)
        .find_map(|n| {
            let unique = if n == 1 { name.to_string() } else { format!("{name}.{n}") };
            let record = info.join(format!("{unique}.trashinfo"));
            let target = files.join(&unique);
            match File::options().write(true).create_new(true).open(&record) {
                Ok(_) if fs::symlink_metadata(&target).is_ok() => {
                    let _ = fs::remove_file(&record);
                    None
                }
                Ok(file) => Some(Ok((record, file, target))),
                Err(e) if e.kind() == ErrorKind::AlreadyExists => None,
                Err(e) => Some(Err(e)),
            }
        })
        .unwrap_or_else(|| Err(ErrorKind::AlreadyExists.into()))?;
    let moved = write!(
        file,
        "[Trash Info]\nPath={}\nDeletionDate={}\n",
        percent_encode(&trash.recorded),
        Local::now().format("%Y-%m-%dT%H:%M:%S")
    )
    .and_then(|()| fs::rename(path, &target));
    if moved.is_err() {
        let _ = fs::remove_file(&record);
    }
    moved
}

fn percent_encode(path: &Path) -> String {
    path.as_os_str()
        .as_bytes()
        .iter()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' => char::from(*b).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_original_path_and_never_overwrites() {
        let tmp = tempfile::tempdir().unwrap();
        let trash = |recorded: &Path| Trash { dir: tmp.path().join("Trash"), recorded: recorded.to_path_buf() };
        let app = tmp.path().join("한글 앱");
        for round in 1..=2 {
            fs::create_dir(&app).unwrap();
            fs::write(app.join("run"), round.to_string()).unwrap();
            move_into(&app, &trash(&app)).unwrap();
            assert!(!app.exists());
        }
        let read = |name: &str| fs::read_to_string(tmp.path().join("Trash").join(name)).unwrap();
        assert_eq!((read("files/한글 앱/run"), read("files/한글 앱.2/run")), ("1".into(), "2".into()));
        assert!(read("info/한글 앱.trashinfo").contains("%ED%95%9C%EA%B8%80%20%EC%95%B1\nDeletionDate="));
        // 옮기지 못하면 기록도 남기지 않는다.
        assert!(move_into(&app, &trash(&app)).is_err());
        assert_eq!(fs::read_dir(tmp.path().join("Trash/info")).unwrap().count(), 2);
    }

    #[test]
    fn long_names_fit_with_the_record_suffix() {
        let tmp = tempfile::tempdir().unwrap();
        // 한글은 글자마다 3바이트이다.
        let app = tmp.path().join("가".repeat(85));
        for _ in 0..2 {
            fs::write(&app, "x").unwrap();
            move_into(&app, &Trash { dir: tmp.path().join("Trash"), recorded: app.clone() }).unwrap();
        }
        let mut names: Vec<_> = fs::read_dir(tmp.path().join("Trash/files")).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        assert_eq!(names, ["가".repeat(80), format!("{}.2", "가".repeat(80))]);
        assert!(fs::read_to_string(tmp.path().join(format!("Trash/info/{}.trashinfo", names[0]))).unwrap().contains(&"%EA%B0%80".repeat(85)));
    }

    #[test]
    fn moves_a_link_without_touching_its_target() {
        let tmp = tempfile::tempdir().unwrap();
        let (target, link) = (tmp.path().join("target"), tmp.path().join("link"));
        fs::write(&target, "x").unwrap();
        std::os::unix::fs::symlink(&target, &link).unwrap();
        move_into(&link, &Trash { dir: tmp.path().join("Trash"), recorded: link.clone() }).unwrap();
        assert!(target.is_file() && fs::symlink_metadata(&link).is_err());
    }
}
