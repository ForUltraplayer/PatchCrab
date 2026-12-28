//! @file swap.rs
//! @brief 실행 중인 자신의 파일을 새 파일로 바꾸고, 도중에 실패하거나 꺼지면 이전 파일로 되돌림
//!
//! Windows와 Linux 모두 실행 중인 파일을 지우거나 덮어쓸 수는 없어도 같은 드라이브 안에서 이름은 바꿀 수 있다.
//! 이전 파일을 작업 폴더로 옮긴 뒤 새 파일을 그 자리에 옮긴다. 사용자가 함께 둔 파일은 건드리지 않는다.

use crate::state::write_json_atomic;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

const WORK_FOLDER: &str = ".patchcrab-update";
const JOURNAL: &str = "journal.json";

/// 바꾸는 파일의 목록. 도중에 꺼지면 다음에 시작할 때 이것으로 되돌린다.
#[derive(Debug, Serialize, Deserialize)]
struct Journal {
    files: Vec<PathBuf>,
    finished: bool,
}

/// 바꿀 파일과 같은 드라이브에 만드는 작업 폴더
pub(super) struct Work {
    root: PathBuf,
    dir: PathBuf,
}

impl Work {
    pub fn new(root: &Path) -> io::Result<Self> {
        let work = Self { root: root.to_path_buf(), dir: root.join(WORK_FOLDER) };
        fs::create_dir_all(&work.dir)?;
        Ok(work)
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn kept(&self, file: &Path) -> PathBuf {
        self.dir.join("old").join(file)
    }

    /// `new` 폴더의 파일을 같은 상대 위치에 놓는다. `last`는 마지막에 바꾼다. 하나라도 실패하면 모두 되돌린다.
    pub fn replace(&self, new: &Path, last: &Path) -> io::Result<()> {
        let mut files = files_in(new, Path::new(""))?;
        files.sort_by_key(|file| (file == last, file.clone()));
        let _ = fs::remove_dir_all(self.dir.join("old"));
        let mut journal = Journal { files, finished: false };
        self.save(&journal)?;
        let placed = journal.files.iter().try_for_each(|file| {
            let (target, kept) = (self.root.join(file), self.kept(file));
            if target.symlink_metadata().is_ok() {
                make_parent(&kept)?;
                fs::rename(&target, &kept)?;
            }
            make_parent(&target)?;
            fs::rename(new.join(file), &target)
        });
        if let Err(e) = placed {
            self.undo(&journal, new)?;
            let _ = fs::remove_file(self.dir.join(JOURNAL));
            return Err(e);
        }
        journal.finished = true;
        self.save(&journal)
    }

    fn save(&self, journal: &Journal) -> io::Result<()> {
        write_json_atomic(&self.dir.join(JOURNAL), journal).map_err(io::Error::other)
    }

    /// 파일의 위치만 보고 되돌리므로 어디에서 멈추었든, 여러 번 실행하든 결과가 같다.
    fn undo(&self, journal: &Journal, new: &Path) -> io::Result<()> {
        journal.files.iter().rev().try_for_each(|file| {
            let (target, kept, fresh) = (self.root.join(file), self.kept(file), new.join(file));
            // 새 파일이 아직 작업 폴더에 있으면 그 자리의 파일은 이전 파일이다.
            if !fresh.exists() && target.exists() {
                make_parent(&fresh)?;
                fs::rename(&target, &fresh)?;
            }
            if kept.exists() { fs::rename(&kept, &target) } else { Ok(()) }
        })
    }
}

fn make_parent(path: &Path) -> io::Result<()> {
    path.parent().map_or(Ok(()), fs::create_dir_all)
}

fn files_in(root: &Path, under: &Path) -> io::Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    for entry in fs::read_dir(root.join(under))? {
        let entry = entry?;
        let path = under.join(entry.file_name());
        if entry.file_type()?.is_dir() { found.extend(files_in(root, &path)?) } else { found.push(path) }
    }
    Ok(found)
}

pub(super) fn has_work(root: &Path) -> bool {
    root.join(WORK_FOLDER).is_dir()
}

/// 새 파일을 두는 폴더. 되돌릴 때 새 파일이 옮겨졌는지 확인하는 데도 쓴다.
pub(super) fn new_dir(work: &Path) -> PathBuf {
    work.join("new")
}

/// 도중에 꺼진 교체를 되돌리고, 끝난 교체가 남긴 이전 파일을 지운다. 되돌렸으면 참이다.
/// 아직 실행 중인 이전 파일은 지워지지 않으므로 남겨 두고 다음에 다시 지운다.
pub(super) fn recover(root: &Path) -> io::Result<bool> {
    let work = Work { root: root.to_path_buf(), dir: root.join(WORK_FOLDER) };
    if !work.dir.is_dir() {
        return Ok(false);
    }
    let journal: Option<Journal> = fs::read_to_string(work.dir.join(JOURNAL)).ok().and_then(|text| serde_json::from_str(&text).ok());
    let inside = |file: &PathBuf| file.components().all(|c| matches!(c, Component::Normal(_)));
    let unfinished = journal.filter(|j| !j.finished && j.files.iter().all(inside));
    if let Some(journal) = &unfinished {
        work.undo(journal, &new_dir(&work.dir))?;
        fs::remove_file(work.dir.join(JOURNAL))?;
    }
    let _ = fs::remove_dir_all(&work.dir);
    Ok(unfinished.is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(root: &Path, files: &[(&str, &str)]) {
        for (name, text) in files {
            let path = root.join(name);
            make_parent(&path).unwrap();
            fs::write(path, text).unwrap();
        }
    }

    fn read(root: &Path, name: &str) -> Option<String> {
        fs::read_to_string(root.join(name)).ok()
    }

    const OLD: &[(&str, &str)] = &[("app", "1"), ("bin/cli", "1"), ("licenses/a.txt", "1"), ("my-notes.txt", "mine")];
    const NEW: &[(&str, &str)] = &[("app", "2"), ("bin/cli", "2"), ("licenses/a.txt", "2"), ("licenses/b.txt", "2")];

    fn setup() -> (tempfile::TempDir, Work, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), OLD);
        let work = Work::new(dir.path()).unwrap();
        let new = new_dir(work.dir());
        write(&new, NEW);
        (dir, work, new)
    }

    fn is_old(root: &Path) -> bool {
        OLD.iter().all(|(name, text)| read(root, name).as_deref() == Some(*text)) && read(root, "licenses/b.txt").is_none()
    }

    #[test]
    fn replaces_its_own_files_and_leaves_the_users_files() {
        let (dir, work, new) = setup();
        work.replace(&new, Path::new("app")).unwrap();
        assert!(NEW.iter().all(|(name, text)| read(dir.path(), name).as_deref() == Some(*text)));
        assert_eq!(read(dir.path(), "my-notes.txt").as_deref(), Some("mine"));
        assert!(!recover(dir.path()).unwrap() && !work.dir().exists(), "끝난 교체는 되돌리지 않고 이전 파일만 지운다.");
        assert_eq!(read(dir.path(), "app").as_deref(), Some("2"));
    }

    #[test]
    fn a_failure_puts_every_file_back() {
        let (dir, work, new) = setup();
        // 이전 파일을 옮길 자리에 폴더가 있으면 이름을 바꾸지 못한다. `app`은 마지막이라 앞의 파일은 이미 바뀐 뒤이다.
        fs::remove_file(dir.path().join("app")).unwrap();
        write(dir.path(), &[("app/inside", "1")]);
        let blocker = fs::File::open(dir.path().join("app/inside")).unwrap();
        let failed = work.replace(&new, Path::new("app"));
        drop(blocker);
        if failed.is_err() {
            assert_eq!(read(dir.path(), "bin/cli").as_deref(), Some("1"));
            assert_eq!(read(dir.path(), "licenses/b.txt"), None);
        }
        assert_eq!(failed.is_err(), cfg!(windows), "Linux에서는 열린 파일이 있어도 폴더의 이름을 바꿀 수 있다.");
    }

    /// 어느 파일을 옮긴 뒤에 꺼졌든 다음에 시작할 때 이전 파일로 돌아온다.
    #[test]
    fn a_crash_at_any_point_is_undone_at_the_next_start() {
        for stop_after in 0..=NEW.len() * 2 {
            let (dir, work, new) = setup();
            let files: Vec<PathBuf> = NEW.iter().map(|(name, _)| PathBuf::from(name)).collect();
            work.save(&Journal { files: files.clone(), finished: false }).unwrap();
            let moves = files.iter().flat_map(|file| {
                make_parent(&work.kept(file)).unwrap();
                [(dir.path().join(file), work.kept(file)), (new.join(file), dir.path().join(file))]
            });
            moves.take(stop_after).filter(|(from, _)| from.exists()).for_each(|(from, to)| fs::rename(from, to).unwrap());
            assert!(recover(dir.path()).unwrap());
            assert!(is_old(dir.path()), "{stop_after}");
            assert!(!work.dir().exists());
        }
    }

    #[test]
    fn a_journal_cannot_point_outside_the_folder() {
        let (dir, work, _) = setup();
        write(dir.path().parent().unwrap(), &[]);
        work.save(&Journal { files: vec![PathBuf::from("../elsewhere")], finished: false }).unwrap();
        assert!(!recover(dir.path()).unwrap());
        assert!(is_old(dir.path()));
    }
}
