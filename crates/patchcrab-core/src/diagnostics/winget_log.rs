//! @file winget_log.rs
//! @brief 실행한 winget 명령의 로그를 찾아 필요한 줄만 가린 사본으로 보관
//!
//! winget은 로그를 7일 또는 128MB까지만 둔다. 나중에 원인을 찾을 수 있도록 실패했거나 결과를 확인하지 못한 때 바로 옮겨 적는다.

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

    /// 새로 생긴 로그 가운데 이 명령(`verb`)과 패키지의 것을 고른다.
    /// 같은 때 실행된 `winget list`의 로그도 섞여 있어 내용으로 고른다.
    pub fn find(&self, verb: &str, package_id: &str) -> Option<PathBuf> {
        let dir = self.dir.as_deref()?;
        let (verb, package) = (format!("'{verb}'"), format!("'{package_id}'"));
        log_names(dir)
            .filter(|n| !self.names.contains(n))
            .map(|n| dir.join(n))
            .find(|path| {
                read(path).is_some_and(|text| {
                    let invoked = text.lines().find(|l| l.contains("WinGet invoked with arguments:"));
                    invoked.is_some_and(|l| l.contains(&verb) && l.contains(&package))
                })
            })
    }

    /// 이 명령의 로그 전체
    pub fn text(&self, verb: &str, package_id: &str) -> Option<String> {
        read(&self.find(verb, package_id)?)
    }

    /// winget이 실행한 설치 파일의 로그. winget은 같은 폴더에 `<패키지 ID>.<버전>-<시각>.log`로 받고, 설치 파일이 여러 개를 남기기도 한다.
    pub fn installer_texts(&self, package_id: &str) -> Vec<String> {
        let Some(dir) = self.dir.as_deref() else { return Vec::new() };
        let prefix = format!("{}.", package_id.to_ascii_lowercase());
        log_names(dir)
            .filter(|n| !self.names.contains(n) && n.to_string_lossy().to_ascii_lowercase().starts_with(&prefix))
            .filter_map(|n| crate::update::failure::read_log(&dir.join(n)))
            .collect()
    }

    /// 이 명령의 로그에서 필요한 줄만 옮긴 사본을 만들고 파일 이름을 돌려준다.
    pub fn save_excerpt(
        &self,
        paths: &AppPaths,
        redactor: &Redactor,
        name: &str,
        verb: &str,
        package_id: &str,
    ) -> Option<String> {
        let text = self.text(verb, package_id)?;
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

fn read(path: &Path) -> Option<String> {
    fs::metadata(path).ok().filter(|m| m.is_file() && m.len() <= MAX_SOURCE_BYTES)?;
    Some(String::from_utf8_lossy(&fs::read(path).ok()?).into_owned())
}

/// winget이 설치한 뒤 이 패키지의 것으로 정한 제거 목록의 항목
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Associated {
    pub name: String,
    pub publisher: Option<String>,
}

/// `The entry determined to be associated with the package is '3D Slicer 5.12.4', with publisher '...'`를 읽는다.
/// 스토어 형식으로 설치했거나 항목을 하나로 정하지 못했으면 이 줄이 없다.
pub fn associated_entry(log: &str) -> Option<Associated> {
    let mark = "The entry determined to be associated with the package is '";
    let rest = log.lines().rev().find_map(|line| Some(line.split_once(mark)?.1.trim_end()))?;
    let (name, publisher) = match rest.rsplit_once("', with publisher '") {
        Some((name, publisher)) => (name, publisher.strip_suffix('\'')),
        None => (rest.strip_suffix('\'')?, None),
    };
    let publisher = publisher.map(str::to_string).filter(|p| !p.is_empty());
    (!name.is_empty()).then(|| Associated { name: name.to_string(), publisher })
}

/// 설치 판단과 결과는 `[CLI ]`에, 원인은 경고와 오류에 있다. 목록 조회 내용인 `[REPO]`의 일반 줄은 뺀다.
/// 스토어 형식의 설치는 `[CORE]`에만 적힌다.
fn useful(line: &str) -> bool {
    line.contains("[CLI ]")
        || (line.contains("[CORE] Starting ") && line.contains("Package"))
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
    fn reads_the_entry_that_winget_associated() {
        let line = |text: &str| associated_entry(&format!("1 <I> [CLI ] Installer hash verified\r\n2 <I> [CLI ] {text}\r\n3 <I> [CLI ] Done\r\n"));
        let start = "The entry determined to be associated with the package is";
        let found = |name: &str, publisher: Option<&str>| Some(Associated { name: name.into(), publisher: publisher.map(Into::into) });
        assert_eq!(line(&format!("{start} '3D Slicer 5.12.4', with publisher 'Slicer Community'")), found("3D Slicer 5.12.4", Some("Slicer Community")));
        assert_eq!(line(&format!("{start} '3D Slicer 5.12.4'")), found("3D Slicer 5.12.4", None));
        assert_eq!(line(&format!("{start} 'Tom's Tool', with publisher ''")), found("Tom's Tool", None));
        assert_eq!(line("No single entry was determined to be associated with the package"), None);
    }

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
