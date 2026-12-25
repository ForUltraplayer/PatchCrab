//! @file winget_log.rs
//! @brief 실행한 winget 명령의 로그를 찾아 필요한 줄만 가린 사본으로 보관
//!
//! winget은 로그를 7일 또는 128MB까지만 둔다. 나중에 원인을 찾을 수 있도록 실패한 때 바로 옮겨 적는다.

use super::log::log_dir;
use super::redact::Redactor;
use crate::state::AppPaths;
use std::collections::HashSet;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

const KEEP_FILES: usize = 20;
/// 실패 한 건의 원본이 50줄쯤이다. 길어지면 시작 부분과 끝부분만 남긴다.
const HEAD_LINES: usize = 20;
const TAIL_LINES: usize = 100;
const MAX_SOURCE_BYTES: u64 = 4 * 1024 * 1024;

pub fn excerpt_dir(paths: &AppPaths) -> PathBuf {
    log_dir(paths).join("winget")
}

/// winget이 로그를 쓰는 폴더. 다른 방식으로 설치한 winget은 위치가 다르며, 그때는 보관하지 않는다.
pub fn system_dir() -> Option<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA")?;
    Some(PathBuf::from(local).join(r"Packages\Microsoft.DesktopAppInstaller_8wekyb3d8bbwe\LocalState\DiagOutputDir"))
}

/// 명령을 실행하기 전에 있던 로그의 이름
pub struct Before {
    dir: Option<PathBuf>,
    names: HashSet<OsString>,
}

fn log_names(dir: &Path) -> impl Iterator<Item = OsString> {
    fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.file_name())
}

impl Before {
    pub fn read(dir: Option<PathBuf>) -> Self {
        let names = dir.as_deref().map(|d| log_names(d).collect()).unwrap_or_default();
        Self { dir, names }
    }

    /// 새로 생긴 로그 가운데 이 명령(`verb`)과 패키지의 것을 골라 사본을 만들고 파일 이름을 돌려준다.
    /// 같은 때 실행된 `winget list`의 로그도 섞여 있어 내용으로 고른다.
    pub fn save_excerpt(
        &self,
        paths: &AppPaths,
        redactor: &Redactor,
        name: &str,
        verb: &str,
        package_id: &str,
    ) -> Option<String> {
        let dir = self.dir.as_deref()?;
        let invoked = |text: &str| {
            text.lines()
                .find(|l| l.contains("WinGet invoked with arguments:"))
                .is_some_and(|l| l.contains(&format!("'{verb}'")) && l.contains(&format!("'{package_id}'")))
        };
        let text = log_names(dir)
            .filter(|n| !self.names.contains(n))
            .map(|n| dir.join(n))
            .filter(|p| fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() <= MAX_SOURCE_BYTES))
            .filter_map(|p| fs::read(p).ok())
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
            .find(|text| invoked(text))?;
        let lines: Vec<&str> = text.lines().filter(|l| useful(l)).collect();
        let kept: Vec<&str> = if lines.len() > HEAD_LINES + TAIL_LINES {
            let (head, tail) = (&lines[..HEAD_LINES], &lines[lines.len() - TAIL_LINES..]);
            head.iter().chain([&"..."]).chain(tail).copied().collect()
        } else {
            lines
        };
        let target = excerpt_dir(paths);
        fs::create_dir_all(&target).ok()?;
        let file = format!("{name}.log");
        fs::write(target.join(&file), redactor.apply(&kept.join("\n")).text).ok()?;
        prune(&target);
        Some(file)
    }
}

/// 설치 판단과 결과는 `[CLI ]`에, 원인은 경고와 오류에 있다. 목록 조회 내용인 `[REPO]`의 일반 줄은 뺀다.
fn useful(line: &str) -> bool {
    line.contains("[CLI ]")
        || ["<W>", "<E>", "<C>", "[FAIL]"].iter().any(|mark| line.contains(mark))
        || line.contains("WinGet, version")
        || line.contains("downloading from url")
}

/// 이름이 실행 시각으로 시작하므로 이름 순서가 곧 시간 순서이다.
fn prune(dir: &Path) {
    let mut names: Vec<OsString> = log_names(dir).filter(|n| n.to_string_lossy().ends_with(".log")).collect();
    names.sort();
    let extra = names.len().saturating_sub(KEEP_FILES);
    names[..extra].iter().for_each(|n| drop(fs::remove_file(dir.join(n))));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_the_log_of_this_command_and_keeps_the_cause() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(dir.path().join("data"));
        let logs = dir.path().join("diag");
        fs::create_dir_all(&logs).unwrap();
        let log = |name: &str, args: &str| {
            let text = format!(
                "1 <I> [CORE] WinGet, version [1.30.320]\n2 <I> [CLI ] WinGet invoked with arguments: {args}\n\
                 3 <I> [REPO] Opening database at 'C:\\Users\\someone\\installed.db'\n\
                 4 <W> [REPO] Pin warning\n5 <E> [CLI ] Terminating context: 0x8a150006 C:\\Users\\someone\\x\n"
            );
            fs::write(logs.join(name), text).unwrap();
        };
        log("old.log", "'upgrade' '--id' 'Acme.Tool'");
        let before = Before::read(Some(logs.clone()));
        log("list.log", "'list' '--id' 'Acme.Tool'");
        log("other.log", "'upgrade' '--id' 'Acme.Tool.Beta'");
        let save = |name: &str| before.save_excerpt(&paths, &Redactor::default(), name, "upgrade", "Acme.Tool");
        assert_eq!(save("none"), None);
        log("mine.log", "'upgrade' '--id' 'Acme.Tool' '--exact'");
        assert_eq!(save("run-1").as_deref(), Some("run-1.log"));
        let kept = fs::read_to_string(excerpt_dir(&paths).join("run-1.log")).unwrap();
        assert!(kept.contains("0x8a150006 C:\\Users\\<user>\\x") && kept.contains("Pin warning"), "{kept}");
        assert!(!kept.contains("installed.db"));
        (0..30).for_each(|n| drop(save(&format!("run-2-{n:02}"))));
        assert_eq!(log_names(&excerpt_dir(&paths)).count(), KEEP_FILES);
        assert_eq!(Before::read(None).save_excerpt(&paths, &Redactor::default(), "x", "upgrade", "Acme.Tool"), None);
    }
}
