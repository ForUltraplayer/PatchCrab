//! @file swap.rs
//! @brief 자신의 파일을 새 파일로 바꾸고, 도중에 실패하거나 꺼지면 이전 파일로 되돌림
//!
//! 이전 파일은 작업 폴더에 하드 링크나 사본으로 먼저 남기고, 새 파일의 이름을 제자리로 바꿔 덮어쓴다. 이름 바꾸기는 한 번에 끝나므로
//! 어디에서 꺼지든 그 자리에는 이전 파일이나 새 파일이 있다. Linux의 AppImage와 Windows에서 실행 중이 아닌 파일이 이렇게 바뀐다.
//!
//! 실행 중인 파일을 덮어쓸 수 없고 이름만 바꿀 수 있는 Windows에서는 비켜 놓고 새 파일을 놓는 사이가 남는다. 이때도 앱과 CLI를
//! 차례로 바꾸므로 둘 가운데 하나는 언제나 제자리에 있고, 어느 쪽을 실행하든 [`recover`]가 나머지를 되돌린다.
//!
//! 작업 폴더에는 누가 무엇을 바꾸는지 적은 기록을 가장 먼저 만들고 가장 나중에 지운다. 기록을 읽을 수 없거나 다른 위치의 것이면
//! 이전 파일이 들어 있을 수 있으므로 아무것도 지우지 않는다.

use crate::product;
use crate::state::write_json_atomic;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

const WORK_FOLDER: &str = ".patchcrab-update";
const JOURNAL: &str = "journal.json";
/// 작업 폴더에 만드는 폴더. 정리할 때는 이것만 지운다.
const PARTS: [&str; 4] = ["download", "unpacked", "new", "old"];

/// 바꾸는 파일의 목록. 도중에 꺼지면 다음에 시작할 때 이것으로 되돌린다.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Journal {
    files: Vec<PathBuf>,
    finished: bool,
    /// 이 작업 폴더를 만든 제품과, 바꾸는 설치 폴더나 AppImage. 0.2.0-rc.1의 기록에는 없다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    owner: Option<Owner>,
    /// `files` 가운데 이전 버전에 없던 파일
    #[serde(default)]
    added: Vec<PathBuf>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Owner {
    product: String,
    target: PathBuf,
}

/// 작업 폴더를 정리하거나 새로 쓸 수 없는 이유. 어느 경우에도 폴더의 내용은 그대로 둔다.
#[derive(Debug)]
pub(super) enum Trouble {
    /// 기록이 없거나 읽을 수 없어, 들어 있는 파일이 무엇인지 알 수 없음
    Unclear,
    /// 다른 위치에 설치한 것을 바꾸던 기록임
    Foreign,
    /// 이전 파일로 되돌리지 못함
    Io(io::Error),
}

/// 설치 폴더나 AppImage가 있는 폴더. 작업 폴더는 바꿀 파일과 같은 드라이브인 이곳에 둔다.
pub(super) fn root_of(target: &Path) -> &Path {
    if target.is_dir() { target } else { target.parent().unwrap_or(target) }
}

pub(super) fn work_folder(target: &Path) -> PathBuf {
    root_of(target).join(WORK_FOLDER)
}

/// 새 파일을 두는 폴더. 되돌릴 때 새 파일이 옮겨졌는지 확인하는 데도 쓴다.
pub(super) fn new_dir(work: &Path) -> PathBuf {
    work.join("new")
}

/// 바꿀 파일과 같은 드라이브에 만드는 작업 폴더
pub(super) struct Work {
    root: PathBuf,
    dir: PathBuf,
    owner: Owner,
}

impl Work {
    fn at(target: &Path) -> Self {
        let owner = Owner { product: product::NAME.into(), target: target.to_path_buf() };
        Self { root: root_of(target).to_path_buf(), dir: work_folder(target), owner }
    }

    /// 받는 도중에 꺼져도 다음에 알아볼 수 있도록 기록부터 만든다. [`recover`]가 성공한 뒤에만 부른다.
    pub fn new(target: &Path) -> io::Result<Self> {
        let work = Self::at(target);
        fs::create_dir_all(&work.dir)?;
        work.save(&work.journal(Vec::new()))?;
        Ok(work)
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn kept(&self, file: &Path) -> PathBuf {
        self.dir.join("old").join(file)
    }

    fn journal(&self, files: Vec<PathBuf>) -> Journal {
        let added = files.iter().filter(|file| self.root.join(file).symlink_metadata().is_err()).cloned().collect();
        Journal { files, finished: false, owner: Some(self.owner.clone()), added }
    }

    /// `new` 폴더의 파일을 같은 상대 위치에 놓는다. `last`는 마지막에 바꾼다. 하나라도 실패하면 모두 되돌린다.
    pub fn replace(&self, new: &Path, last: &Path) -> io::Result<()> {
        self.replace_in_steps(new, last, &|| ())
    }

    /// `step`은 디스크의 파일을 하나 바꾸기 직전마다 부른다. 시험에서 그 순간에 꺼진 상황을 만든다.
    fn replace_in_steps(&self, new: &Path, last: &Path, step: &dyn Fn()) -> io::Result<()> {
        let mut files = files_in(new, Path::new(""))?;
        files.sort_by_key(|file| (file == last, file.clone()));
        let _ = fs::remove_dir_all(self.dir.join("old"));
        let mut journal = self.journal(files);
        self.save(&journal)?;
        let placed = journal.files.iter().try_for_each(|file| {
            let (target, kept, fresh) = (self.root.join(file), self.kept(file), new.join(file));
            flush(&fresh);
            if target.symlink_metadata().is_ok() {
                step();
                keep(&target, &kept)?;
            }
            make_parent(&target)?;
            put(&fresh, &target, &kept.with_added_extension("running"), step)
        });
        if let Err(e) = placed {
            self.undo(&journal)?;
            self.save(&Journal { finished: true, ..journal })?;
            return Err(e);
        }
        step();
        journal.finished = true;
        self.save(&journal)
    }

    fn save(&self, journal: &Journal) -> io::Result<()> {
        write_json_atomic(&self.dir.join(JOURNAL), journal).map_err(io::Error::other)
    }

    /// 파일의 위치만 보고 되돌리므로 어디에서 멈추었든, 여러 번 실행하든 결과가 같다.
    fn undo(&self, journal: &Journal) -> io::Result<()> {
        let new = new_dir(&self.dir);
        journal.files.iter().rev().try_for_each(|file| {
            let (target, kept, fresh) = (self.root.join(file), self.kept(file), new.join(file));
            // 새 파일이 아직 작업 폴더에 있으면 그 자리의 파일은 이전 파일이다.
            let is_new = !fresh.exists() && target.exists();
            make_parent(&fresh)?;
            // 0.2.0-rc.1의 기록은 새로 생긴 파일을 구분하지 않아, 새 파일을 먼저 작업 폴더로 되돌려 표시로 삼는다.
            if is_new && (journal.owner.is_none() || journal.added.contains(file)) {
                fs::rename(&target, &fresh)?;
            }
            if kept.exists() && (is_new || !target.exists()) { put(&kept, &target, &fresh, &|| ()) } else { Ok(()) }
        })
    }

    /// 만든 폴더만 지우고, 다 지워졌을 때만 기록과 작업 폴더를 지운다.
    /// 아직 실행 중인 이전 파일은 지워지지 않으므로 기록과 함께 남겨 두고 다음에 다시 지운다.
    fn clear(&self) {
        PARTS.iter().for_each(|name| drop(fs::remove_dir_all(self.dir.join(name))));
        let only_journal = fs::read_dir(&self.dir).is_ok_and(|entries| entries.flatten().all(|entry| entry.file_name() == JOURNAL));
        if only_journal && fs::remove_file(self.dir.join(JOURNAL)).is_ok() {
            let _ = fs::remove_dir(&self.dir);
        }
    }

    fn read(&self) -> Option<Journal> {
        let journal: Journal = serde_json::from_str(&fs::read_to_string(self.dir.join(JOURNAL)).ok()?).ok()?;
        let inside = |file: &PathBuf| file.components().next().is_some() && file.components().all(|c| matches!(c, Component::Normal(_)));
        let ours = match &journal.owner {
            Some(owner) => owner.product == product::NAME,
            // 0.2.0-rc.1의 기록은 이 프로그램의 실행 파일을 바꾸는 것만 인정한다.
            None => journal.files.iter().any(|file| file == Path::new(&product::app_file()) || self.owner.target.file_name() == Some(file.as_os_str())),
        };
        (ours && journal.files.iter().chain(&journal.added).all(inside)).then_some(journal)
    }

    fn is_for_this_copy(&self, journal: &Journal) -> bool {
        let key = |path: &Path| crate::paths::key(&path.to_string_lossy());
        journal.owner.as_ref().is_none_or(|owner| key(&owner.target) == key(&self.owner.target))
    }

    /// 0.2.0-rc.1은 끝난 교체를 정리할 때 기록부터 지워, 그때 실행 중이던 이전 파일만 `old`에 남을 수 있다.
    /// 남은 것이 모두 이 프로그램의 파일이고 앱과 CLI가 제자리에 있을 때만 그 상태로 본다.
    fn is_left_by_rc1(&self) -> bool {
        let old = self.dir.join("old");
        let (app, cli) = (PathBuf::from(product::app_file()), Path::new("bin").join(product::cli_file()));
        let ours = |file: &PathBuf| (*file == app || *file == cli || file.starts_with("licenses")) && self.root.join(file).is_file();
        self.dir.join(JOURNAL).symlink_metadata().is_err()
            && [&app, &cli].iter().all(|file| self.root.join(file).is_file())
            && files_in(&self.dir, Path::new("")).is_ok_and(|files| files.iter().all(|file| file.starts_with("old")))
            && files_in(&old, Path::new("")).is_ok_and(|files| !files.is_empty() && files.iter().all(ours))
    }
}

/// 이전 파일을 작업 폴더에 남긴다. 제자리의 파일은 그대로 있다. 하드 링크를 만들 수 없는 드라이브에서는 복사한다.
fn keep(target: &Path, kept: &Path) -> io::Result<()> {
    if !target.is_file() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, format!("{}: not a file", target.display())));
    }
    make_parent(kept)?;
    if fs::hard_link(target, kept).is_err() {
        fs::copy(target, kept)?;
        flush(kept);
    }
    Ok(())
}

/// 전원이 꺼져도 이름만 바뀌고 내용이 비어 있는 파일이 남지 않게 한다. 쓰기 권한이 없는 파일은 그대로 둔다.
fn flush(file: &Path) {
    let _ = fs::File::options().append(true).open(file).and_then(|file| file.sync_all());
}

/// `from`을 `to`에 덮어쓴다. Windows에서 `to`가 실행 중이라 덮어쓸 수 없으면 `aside`로 비켜 놓고 놓는다.
fn put(from: &Path, to: &Path, aside: &Path, step: &dyn Fn()) -> io::Result<()> {
    step();
    match fs::rename(from, to) {
        Err(e) if cfg!(windows) && to.exists() => put_aside(from, to, aside, step).map_err(|_| e),
        done => done,
    }
}

fn put_aside(from: &Path, to: &Path, aside: &Path, step: &dyn Fn()) -> io::Result<()> {
    fs::rename(to, aside)?;
    step();
    fs::rename(from, to).inspect_err(|_| drop(fs::rename(aside, to)))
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

pub(super) fn has_work(target: &Path) -> bool {
    work_folder(target).symlink_metadata().is_ok()
}

/// 도중에 꺼진 교체가 있어 이전 파일로 되돌려야 하는지. 파일을 바꾸지 않고 확인만 한다.
pub(super) fn is_interrupted(target: &Path) -> bool {
    let work = Work::at(target);
    work.read().is_some_and(|journal| !journal.finished && !journal.files.is_empty() && work.is_for_this_copy(&journal))
}

/// 도중에 꺼진 교체를 되돌리고, 끝난 교체가 남긴 이전 파일을 지운다. 되돌렸으면 참이다.
/// 오류를 돌려주면 이전 파일이 작업 폴더에 남아 있을 수 있으므로 새로 바꾸면 안 된다.
pub(super) fn recover(target: &Path) -> Result<bool, Trouble> {
    let work = Work::at(target);
    if !has_work(target) {
        return Ok(false);
    }
    let Some(journal) = work.read() else {
        if !work.is_left_by_rc1() {
            return Err(Trouble::Unclear);
        }
        work.clear();
        let _ = fs::remove_dir(&work.dir);
        return Ok(false);
    };
    if !journal.finished && !journal.files.is_empty() {
        if !work.is_for_this_copy(&journal) {
            return Err(Trouble::Foreign);
        }
        work.undo(&journal).and_then(|()| work.save(&Journal { finished: true, ..journal })).map_err(Trouble::Io)?;
        work.clear();
        return Ok(true);
    }
    work.clear();
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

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

    /// 파일을 `steps`번 바꾼 순간에 꺼진 상황. 끝까지 가면 거짓이다.
    fn crash_after(work: &Work, new: &Path, last: &str, steps: usize) -> bool {
        let left = Cell::new(steps);
        let step = || match left.get() {
            0 => std::panic::resume_unwind(Box::new("꺼짐")),
            n => left.set(n - 1),
        };
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work.replace_in_steps(new, Path::new(last), &step))).is_err()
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
        // 파일이 있어야 할 자리에 폴더가 있으면 바꾸지 않는다. `app`은 마지막이라 앞의 파일은 이미 바뀐 뒤이다.
        fs::remove_file(dir.path().join("app")).unwrap();
        write(dir.path(), &[("app/inside", "1")]);
        assert!(work.replace(&new, Path::new("app")).is_err());
        assert_eq!((read(dir.path(), "bin/cli").as_deref(), read(dir.path(), "app/inside").as_deref()), (Some("1"), Some("1")));
        assert_eq!(read(dir.path(), "licenses/b.txt"), None);
        assert!(!recover(dir.path()).unwrap() && !work.dir().exists());
    }

    /// 어느 순간에 꺼졌든 앱이 제자리에 있고, 다음에 시작할 때 이전 파일로 돌아온다. 되돌리는 도중에 다시 꺼져도 같다.
    #[test]
    fn a_crash_at_any_point_keeps_the_app_and_is_undone_at_the_next_start() {
        let mut crashes = 0;
        for steps in 0.. {
            let (dir, work, new) = setup();
            if !crash_after(&work, &new, "app", steps) {
                break;
            }
            crashes += 1;
            assert!(["1", "2"].contains(&read(dir.path(), "app").unwrap().as_str()) && read(dir.path(), "bin/cli").is_some(), "{steps}");
            assert!(is_interrupted(dir.path()));
            let journal = work.read().unwrap();
            work.undo(&journal).unwrap();
            assert!(recover(dir.path()).unwrap());
            assert!(is_old(dir.path()), "{steps}");
            assert!(!work.dir().exists() && !is_interrupted(dir.path()));
        }
        assert!(crashes > NEW.len(), "{crashes}");
    }

    /// AppImage는 파일이 하나뿐이라, 그 자리가 한순간이라도 비면 다시 시작할 방법이 없다.
    #[test]
    fn an_app_image_is_never_missing() {
        for steps in 0.. {
            let dir = tempfile::tempdir().unwrap();
            let file = dir.path().join("PatchCrab.AppImage");
            write(dir.path(), &[("PatchCrab.AppImage", "1"), ("my-notes.txt", "mine")]);
            let work = Work::new(&file).unwrap();
            let new = new_dir(work.dir());
            write(&new, &[("PatchCrab.AppImage", "2")]);
            let crashed = crash_after(&work, &new, "PatchCrab.AppImage", steps);
            assert!(["1", "2"].contains(&fs::read_to_string(&file).unwrap().as_str()), "{steps}");
            assert_eq!(recover(&file).unwrap(), crashed);
            assert_eq!(fs::read_to_string(&file).unwrap(), if crashed { "1" } else { "2" });
            assert_eq!(read(dir.path(), "my-notes.txt").as_deref(), Some("mine"));
            if !crashed {
                break;
            }
        }
    }

    /// 비켜 놓고 놓는 사이에 꺼지면 앱이 없다. CLI가 남아 있고, 다음 시작에서 이전 앱을 되돌린다.
    #[test]
    fn a_crash_between_the_two_renames_is_undone() {
        let (dir, work, new) = setup();
        let app = dir.path().join("app");
        assert!(crash_after(&work, &new, "app", 6), "CLI와 고지를 바꾸고 앱의 이전 파일까지 남긴 순간");
        assert_eq!((read(dir.path(), "bin/cli").as_deref(), read(work.dir(), "old/app").as_deref()), (Some("2"), Some("1")));
        let stopped = std::panic::catch_unwind(|| put_aside(&new.join("app"), &app, &work.dir().join("old/app.running"), &|| std::panic::resume_unwind(Box::new("꺼짐"))));
        assert!(stopped.is_err() && !app.exists() && is_interrupted(dir.path()));
        assert!(recover(dir.path()).unwrap() && is_old(dir.path()) && !work.dir().exists());

        // 새 파일을 놓지 못하면 비켜 놓은 파일을 제자리에 돌려놓는다.
        let aside = dir.path().join("aside");
        assert!(put_aside(&dir.path().join("missing"), &app, &aside, &|| ()).is_err());
        assert!(is_old(dir.path()) && !aside.exists());
    }

    /// 앱을 실행한 채 바꾼다. Windows의 버전에 따라 바로 덮어쓰거나 비켜 놓으며, 비는 순간이 있어도 CLI는 남아 있어야 한다.
    #[cfg(windows)]
    #[test]
    fn a_running_app_and_the_cli_are_never_both_missing() {
        use std::process::{Command, Stdio};
        let shell = PathBuf::from(std::env::var("SystemRoot").unwrap()).join(r"System32\cmd.exe");
        let mut gaps = 0;
        for steps in 0.. {
            let dir = tempfile::tempdir().unwrap();
            write(dir.path(), &[("bin/cli.exe", "1")]);
            let app = dir.path().join("app.exe");
            fs::copy(&shell, &app).unwrap();
            let size = fs::metadata(&app).unwrap().len();
            let mut running = Command::new(&app).arg("/k").stdin(Stdio::piped()).stdout(Stdio::null()).spawn().unwrap();
            let work = Work::new(dir.path()).unwrap();
            let new = new_dir(work.dir());
            write(&new, &[("app.exe", "2"), ("bin/cli.exe", "2")]);
            let crashed = crash_after(&work, &new, "app.exe", steps);
            assert!(read(dir.path(), "bin/cli.exe").is_some(), "{steps}");
            gaps += usize::from(!app.exists());
            let undone = recover(dir.path()).unwrap();
            drop(running.stdin.take());
            running.wait().unwrap();
            assert_eq!(undone, crashed, "{steps}");
            assert_eq!(fs::metadata(&app).unwrap().len(), if crashed { size } else { 1 }, "{steps}");
            assert_eq!(read(dir.path(), "bin/cli.exe").as_deref(), Some(if crashed { "1" } else { "2" }));
            // 실행 중이라 지우지 못한 이전 파일은 끝난 뒤에 지운다.
            assert!(!recover(dir.path()).unwrap() && !work.dir().exists(), "{steps}");
            if !crashed {
                break;
            }
        }
        assert!(gaps <= 1, "앱이 비는 순간은 이름을 두 번 바꾸는 사이뿐이다.");
    }

    fn inside(dir: &Path) -> Vec<PathBuf> {
        let mut files = files_in(dir, Path::new("")).unwrap();
        files.sort();
        files
    }

    #[test]
    fn a_folder_without_a_readable_journal_is_never_deleted() {
        for journal in [None, Some("not json"), Some("{\"files\":[\"app\"]"), Some("{\"files\":[\"app\"],\"finished\":true,\"owner\":{\"product\":\"Other\",\"target\":\"x\"}}")] {
            let (dir, work, _) = setup();
            write(work.dir(), &[("old/app", "original"), ("mine.txt", "mine")]);
            match journal {
                Some(text) => write(work.dir(), &[(JOURNAL, text)]),
                None => fs::remove_file(work.dir().join(JOURNAL)).unwrap(),
            }
            let before = inside(work.dir());
            assert!(matches!(recover(dir.path()), Err(Trouble::Unclear)), "{journal:?}");
            assert_eq!(inside(work.dir()), before);
            assert!(is_old(dir.path()) && !is_interrupted(dir.path()));
        }
    }

    #[test]
    fn an_unfinished_journal_of_another_location_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), &[("a.AppImage", "1"), ("b.AppImage", "1")]);
        let (a, b) = (dir.path().join("a.AppImage"), dir.path().join("b.AppImage"));
        let work = Work::new(&a).unwrap();
        write(&new_dir(work.dir()), &[("a.AppImage", "2")]);
        assert!(crash_after(&work, &new_dir(work.dir()), "a.AppImage", 2));
        assert!(matches!(recover(&b), Err(Trouble::Foreign)) && !is_interrupted(&b));
        assert!(recover(&a).unwrap());
        assert_eq!(read(dir.path(), "a.AppImage").as_deref(), Some("1"));
    }

    #[test]
    fn only_what_the_update_made_is_cleaned_up() {
        let (dir, work, new) = setup();
        write(work.dir(), &[("mine.txt", "mine")]);
        work.replace(&new, Path::new("app")).unwrap();
        assert!(!recover(dir.path()).unwrap());
        assert_eq!(inside(work.dir()), [Path::new(JOURNAL), Path::new("mine.txt")]);
        // 받는 도중에 꺼지면 받던 것만 지운다.
        let (dir, work, _) = setup();
        write(work.dir(), &[("download/file.zip.part", "x")]);
        assert!(!recover(dir.path()).unwrap() && !work.dir().exists() && is_old(dir.path()));
    }

    #[test]
    fn a_journal_cannot_point_outside_the_folder() {
        let (dir, work, _) = setup();
        work.save(&Journal { files: vec![PathBuf::from("../elsewhere")], ..work.journal(Vec::new()) }).unwrap();
        assert!(matches!(recover(dir.path()), Err(Trouble::Unclear)));
        assert!(is_old(dir.path()));
    }

    /// 0.2.0-rc.1은 이전 파일을 옮긴 뒤 새 파일을 옮겼고, 기록에 만든 위치를 적지 않았다.
    #[test]
    fn an_interrupted_update_by_rc1_is_undone() {
        let (app, cli) = (product::app_file(), format!("bin/{}", product::cli_file()));
        let files = [cli.as_str(), "licenses/a.txt", "licenses/b.txt", app.as_str()];
        for stop_after in 0..=files.len() * 2 {
            let dir = tempfile::tempdir().unwrap();
            write(dir.path(), &[(&app, "1"), (&cli, "1"), ("licenses/a.txt", "1"), ("my-notes.txt", "mine")]);
            let work = Work::at(dir.path());
            let new = new_dir(work.dir());
            files.iter().for_each(|file| write(&new, &[(file, "2")]));
            write(work.dir(), &[(JOURNAL, &serde_json::json!({ "files": files, "finished": false }).to_string())]);
            let moves = files.iter().flat_map(|file| {
                make_parent(&work.kept(Path::new(file))).unwrap();
                [(dir.path().join(file), work.kept(Path::new(file))), (new.join(file), dir.path().join(file))]
            });
            moves.take(stop_after).filter(|(from, _)| from.exists()).for_each(|(from, to)| fs::rename(from, to).unwrap());
            let journal = work.read().unwrap();
            work.undo(&journal).unwrap();
            assert!(recover(dir.path()).unwrap());
            assert!([&app, &cli, "licenses/a.txt"].iter().all(|file| read(dir.path(), file).as_deref() == Some("1")), "{stop_after}");
            assert!(read(dir.path(), "licenses/b.txt").is_none() && !work.dir().exists());
        }
    }

    /// rc.1로 업데이트한 Windows의 무설치 폴더에는 그때 실행 중이던 이전 파일만 기록 없이 남는다.
    #[test]
    fn what_rc1_leaves_after_a_finished_update_does_not_block_the_next_one() {
        let (app, cli) = (product::app_file(), format!("bin/{}", product::cli_file()));
        let make = |extra: &[(&str, &str)]| {
            let dir = tempfile::tempdir().unwrap();
            write(dir.path(), &[(&app, "2"), (&cli, "2"), ("licenses/a.txt", "2")]);
            let work = Work::at(dir.path());
            write(work.dir(), &[(&format!("old/{app}"), "1"), ("old/licenses/a.txt", "1")]);
            write(work.dir(), extra);
            fs::create_dir_all(work.dir().join("unpacked")).unwrap();
            (dir, work)
        };
        let (dir, work) = make(&[]);
        assert!(!recover(dir.path()).unwrap() && !work.dir().exists());
        assert_eq!(read(dir.path(), &app).as_deref(), Some("2"));
        for extra in [&[("old/my-notes.txt", "mine")][..], &[("new/licenses/b.txt", "2")][..]] {
            let (dir, work) = make(extra);
            assert!(matches!(recover(dir.path()), Err(Trouble::Unclear)) && read(work.dir(), extra[0].0).is_some());
        }
        let (dir, work) = make(&[]);
        fs::remove_file(dir.path().join(&app)).unwrap();
        assert!(matches!(recover(dir.path()), Err(Trouble::Unclear)) && read(work.dir(), &format!("old/{app}")).is_some());
    }
}
