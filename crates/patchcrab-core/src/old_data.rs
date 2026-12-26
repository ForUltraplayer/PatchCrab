//! @file old_data.rs
//! @brief 제품 이름을 바꾸기 전의 자료 폴더를 지금 이름으로 한 번 옮김
//!
//! 폴더의 이름만 바꾸므로 파일을 복사하거나 지우지 않는다. 앱과 CLI가 함께 켜져도 이름을 바꾸는 데 성공하는 것은 하나뿐이다.
//! 옮기지 못하면 이전 폴더를 그대로 쓰고(`folder_in`), 다음에 켤 때 다시 옮긴다.

use crate::message::Message;
use crate::product::{DATA_FOLDER, OLD_DATA_FOLDER};
use crate::state::base_folders;
use std::fs::{self, File, TryLockError};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// 지금 쓸 자료 폴더. 아직 옮기지 못했으면 이전 폴더이다.
pub(crate) fn folder_in(base: &Path) -> PathBuf {
    let (new, old) = (base.join(DATA_FOLDER), base.join(OLD_DATA_FOLDER));
    if !new.exists() && old.is_dir() { old } else { new }
}

/// 앱과 CLI가 시작할 때 자료를 읽기 전에 부른다. 사용자가 알아야 할 것이 있으면 문장을 돌려준다.
/// 자료 폴더를 환경 변수로 정했으면 아무것도 하지 않는다.
pub fn move_to_new_name() -> Option<Message> {
    move_in(base_folders()?)
}

enum Left {
    /// 두 이름의 폴더가 모두 있어 새 폴더를 쓴다.
    Both(PathBuf),
    /// 옮기지 못해 이전 폴더를 쓴다.
    NotMoved(PathBuf),
}

fn move_in(mut bases: Vec<PathBuf>) -> Option<Message> {
    bases.sort();
    bases.dedup();
    let left: Vec<_> = bases.iter().filter_map(|base| move_one(base)).collect();
    let paths = |pick: fn(&Left) -> Option<&PathBuf>| {
        let found: Vec<_> = left.iter().filter_map(pick).map(|p| p.display().to_string()).collect();
        (!found.is_empty()).then(|| found.join(", "))
    };
    let not_moved = paths(|l| if let Left::NotMoved(p) = l { Some(p) } else { None });
    let both = paths(|l| if let Left::Both(p) = l { Some(p) } else { None });
    not_moved.map(|path| msg!(OldDataNotMoved, path = path)).or_else(|| both.map(|path| msg!(OldDataKept, path = path)))
}

fn move_one(base: &Path) -> Option<Left> {
    let (new, old) = (base.join(DATA_FOLDER), base.join(OLD_DATA_FOLDER));
    if !old.is_dir() {
        return None;
    }
    // 비어 있을 때만 지워진다.
    let _ = fs::remove_dir(&new);
    // 백신이나 함께 켜진 다른 프로세스가 파일을 잠깐 열고 있을 수 있어 몇 번 더 해 본다.
    let moved = !new.exists()
        && (0..5)
            .find_map(|n| {
                std::thread::sleep(Duration::from_millis(100 * n));
                if !old.is_dir() { Some(false) } else { (!is_working(&old) && fs::rename(&old, &new).is_ok()).then_some(true) }
            })
            .unwrap_or(false);
    if moved {
        rename_logs(&new.join("logs"));
        return None;
    }
    // 이전 폴더가 없으면 그사이 다른 프로세스가 옮긴 것이다.
    old.is_dir().then(|| if new.exists() { Left::Both(old) } else { Left::NotMoved(old) })
}

/// 이전 버전이 업데이트나 삭제를 하는 중이면 그 폴더의 `run.lock`을 잠그고 있다.
/// 함께 켜진 프로세스끼리 서로를 작업 중으로 보지 않도록 공유 잠금으로 확인한다.
fn is_working(folder: &Path) -> bool {
    File::open(folder.join("run.lock")).is_ok_and(|file| matches!(file.try_lock_shared(), Err(TryLockError::WouldBlock)))
}

/// 진단 파일과 용량 제한이 이전 로그도 다루게 이름을 맞춘다.
fn rename_logs(folder: &Path) {
    let old = OLD_DATA_FOLDER.to_lowercase();
    fs::read_dir(folder).into_iter().flatten().flatten().for_each(|entry| {
        if let Some(rest) = entry.file_name().to_str().and_then(|name| name.strip_prefix(&old)).filter(|rest| rest.ends_with(".jsonl")) {
            let _ = fs::rename(entry.path(), folder.join(format!("{}{rest}", DATA_FOLDER.to_lowercase())));
        }
    });
}

/// 기록의 안내 문장에 남은 이전 폴더의 절대 경로를 옮긴 위치로 바꾼다. 백업은 실제로 읽은 폴더의 위치를 쓰므로 바꿀 것이 없다.
pub(crate) fn fix_paths(json: String, file: &Path) -> String {
    let Some(folder) = file.parent().filter(|f| f.file_name().is_some_and(|n| n == DATA_FOLDER)) else {
        return json;
    };
    let old = folder.with_file_name(OLD_DATA_FOLDER);
    if old.exists() {
        return json;
    }
    // JSON 안에서는 `\\`가 두 글자로 적힌다. 이름이 이어지는 다른 폴더를 바꾸지 않도록 구분자까지 맞춘다.
    let written = |path: &Path| {
        let text = serde_json::to_string(&format!("{}{}", path.display(), std::path::MAIN_SEPARATOR)).unwrap_or_default();
        text.trim_matches('"').to_string()
    };
    json.replace(&written(&old), &written(folder))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Barrier};

    fn old_with_data(base: &Path) -> (PathBuf, PathBuf) {
        let old = base.join(OLD_DATA_FOLDER);
        fs::create_dir_all(old.join("backups/app/b1/payload")).unwrap();
        fs::create_dir_all(old.join("logs")).unwrap();
        fs::write(old.join("config.json"), b"{}").unwrap();
        fs::write(old.join("run.lock"), b"").unwrap();
        fs::write(old.join("backups/app/b1/payload/tool.exe"), b"old").unwrap();
        for name in ["", ".1"] {
            fs::write(old.join("logs").join(format!("{}{name}.jsonl", OLD_DATA_FOLDER.to_lowercase())), b"{}").unwrap();
        }
        (old, base.join(DATA_FOLDER))
    }

    #[test]
    fn moves_once_and_keeps_everything() {
        let dir = tempfile::tempdir().unwrap();
        let (old, new) = old_with_data(dir.path());
        assert_eq!(folder_in(dir.path()), old);
        assert_eq!(move_in(vec![dir.path().into(), dir.path().into()]), None);
        assert!(!old.exists());
        assert_eq!(folder_in(dir.path()), new);
        assert_eq!(fs::read(new.join("backups/app/b1/payload/tool.exe")).unwrap(), b"old");
        assert!(new.join("logs/patchcrab.jsonl").is_file() && new.join("logs/patchcrab.1.jsonl").is_file());
        assert_eq!(move_in(vec![dir.path().into()]), None);
    }

    #[test]
    fn a_backup_made_before_the_move_still_restores() {
        use crate::update::backup::{create_portable_backup, find_backup, restore_portable_backup};
        let dir = tempfile::tempdir().unwrap();
        let (old, new) = old_with_data(dir.path());
        let tool = dir.path().join("tool.exe");
        fs::write(&tool, b"1.0").unwrap();
        let made = create_portable_backup("sample", "Sample", Some("1.0"), &tool, &old.join("backups")).unwrap();
        assert!(Path::new(&made.payload_dir).starts_with(&old));
        fs::write(&tool, b"2.0").unwrap();
        assert_eq!(move_in(vec![dir.path().into()]), None);
        let mut found = find_backup(&new.join("backups"), "sample", None).unwrap();
        assert!(Path::new(&found.payload_dir).starts_with(&new));
        found.overwritten_files = vec!["tool.exe".into()];
        restore_portable_backup(&found).unwrap();
        assert_eq!(fs::read(&tool).unwrap(), b"1.0");
    }

    #[test]
    fn an_empty_new_folder_does_not_hide_the_old_data() {
        let dir = tempfile::tempdir().unwrap();
        let (old, new) = old_with_data(dir.path());
        fs::create_dir(&new).unwrap();
        assert_eq!(move_in(vec![dir.path().into()]), None);
        assert!(!old.exists() && new.join("config.json").is_file());
    }

    #[test]
    fn two_folders_are_both_kept_and_reported() {
        let dir = tempfile::tempdir().unwrap();
        let (old, new) = old_with_data(dir.path());
        fs::create_dir(&new).unwrap();
        fs::write(new.join("config.json"), b"new").unwrap();
        assert_eq!(move_in(vec![dir.path().into()]), Some(msg!(OldDataKept, path = old.display())));
        assert_eq!(fs::read(old.join("config.json")).unwrap(), b"{}");
        assert_eq!(fs::read(new.join("config.json")).unwrap(), b"new");
        assert_eq!(folder_in(dir.path()), new);
    }

    #[test]
    fn waits_for_the_next_start_while_the_old_version_is_working() {
        let dir = tempfile::tempdir().unwrap();
        let (old, new) = old_with_data(dir.path());
        let lock = File::options().write(true).open(old.join("run.lock")).unwrap();
        lock.lock().unwrap();
        assert_eq!(move_in(vec![dir.path().into()]), Some(msg!(OldDataNotMoved, path = old.display())));
        assert!(old.join("config.json").is_file() && !new.exists());
        assert_eq!(folder_in(dir.path()), old);
        drop(lock);
        assert_eq!(move_in(vec![dir.path().into()]), None);
        assert!(!old.exists());
    }

    #[test]
    fn many_starts_at_once_move_it_once() {
        for _ in 0..20 {
            let dir = tempfile::tempdir().unwrap();
            let (old, new) = old_with_data(dir.path());
            let ready = Arc::new(Barrier::new(8));
            let results: Vec<_> = (0..8)
                .map(|_| {
                    let (ready, base) = (Arc::clone(&ready), dir.path().to_path_buf());
                    std::thread::spawn(move || {
                        ready.wait();
                        move_in(vec![base.clone()]).or_else(|| (folder_in(&base) != base.join(DATA_FOLDER)).then(|| Message::external("old folder")))
                    })
                })
                .collect::<Vec<_>>()
                .into_iter()
                .map(|t| t.join().unwrap())
                .collect();
            assert!(results.iter().all(Option::is_none), "{results:?}");
            assert!(!old.exists() && new.join("config.json").is_file());
        }
    }

    #[test]
    fn only_paths_inside_the_old_folder_are_rewritten() {
        let dir = tempfile::tempdir().unwrap();
        let (old, new) = (dir.path().join(OLD_DATA_FOLDER), dir.path().join(DATA_FOLDER));
        let text = |at: &Path| serde_json::to_string(&[at.join("backups").display().to_string(), format!("{}2", old.display()), OLD_DATA_FOLDER.into()]).unwrap();
        assert_eq!(fix_paths(text(&old), &new.join("history.json")), text(&new));
        fs::create_dir(&old).unwrap();
        assert_eq!(fix_paths(text(&old), &new.join("history.json")), text(&old));
        assert_eq!(fix_paths(text(&old), &dir.path().join("history.json")), text(&old));
    }
}
