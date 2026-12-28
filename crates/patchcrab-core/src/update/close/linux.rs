//! @file linux.rs
//! @brief Linux에서 프로그램에 끝내기를 요청하는 방법
//!
//! 창에 닫기를 요청하는 방법이 화면 환경마다 달라(X11, Wayland) 프로세스에 `SIGTERM`을 한 번 보낸다. 창이 없는 프로그램에도 보낼 수 있다.
//! 저장 여부를 묻는 창이 떴는지는 알 수 없으므로 끝나지 않은 프로그램은 모두 "기다리는 중"으로 둔다.

use super::{ClosePhase, FORCE_LIMIT_MS, POLL, RunningProcess};
use crate::paths;
use crate::update::sys;
use std::time::{Duration, Instant};

pub struct Window {
    pub pid: u32,
    process: RunningProcess,
}

/// 요청을 받을 프로세스. 같은 프로그램의 프로세스가 실행한 하위 프로세스는 부모가 정리하도록 뺀다.
pub fn visible(processes: &[RunningProcess]) -> Vec<Window> {
    let parents = sys::process_ids();
    let parent = |pid: u32| parents.iter().find(|(id, _)| *id == pid).map(|(_, parent)| *parent);
    processes
        .iter()
        .filter(|p| parent(p.pid).is_none_or(|parent| processes.iter().all(|other| other.pid != parent)))
        .map(|p| Window { pid: p.pid, process: p.clone() })
        .collect()
}

pub fn request_close(window: &Window) {
    signal(&window.process, libc::SIGTERM);
}

pub fn phase(_processes: &[RunningProcess], _before: &[Window]) -> ClosePhase {
    ClosePhase::Waiting
}

/// 소유자, 시작 시각, 실행 파일을 다시 대조한 뒤 신호를 보낸다. 그사이 ID가 다시 쓰였으면 다른 프로그램이므로 보내지 않는다.
/// 보냈으면 시작 시각을 돌려준다.
fn signal(process: &RunningProcess, signal: i32) -> Option<u64> {
    // 대조하기 전에 프로세스를 붙잡아 두면, 대조한 뒤 끝나고 ID가 다시 쓰여도 다른 프로그램에 가지 않는다.
    let target = sys::SignalTarget::open(process.pid)?;
    let started_at = sys::process_started_at(process.pid)?;
    let same = process.started_at.as_deref() == Some(started_at.to_string().as_str())
        && sys::process_image_path(process.pid).is_some_and(|p| paths::key(&p) == paths::key(&process.path))
        && sys::is_installed_file(process.pid) == Some(true)
        && sys::is_own_process(process.pid);
    (same && target.send(signal)).then_some(started_at)
}

pub fn terminate(process: &RunningProcess) {
    let Some(started_at) = signal(process, libc::SIGKILL) else { return };
    let began = Instant::now();
    while sys::is_still_running(process.pid, started_at) && began.elapsed() < Duration::from_millis(u64::from(FORCE_LIMIT_MS)) {
        std::thread::sleep(POLL);
    }
}

#[cfg(test)]
mod tests {
    use super::super::{force_close, request_close};
    use super::*;
    use crate::detect::merge::merge_sources;
    use crate::detect::registry::RegistryRawEntry;
    use crate::model::{AppConfig, AppEntry, InstallerKind};
    use crate::update::running::{CloseBlock, RunningScope};
    use std::collections::HashMap;
    use std::path::Path;
    use std::process::{Child, Command, Stdio};

    struct Running(Child);

    impl Drop for Running {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    fn app(dir: &Path) -> AppEntry {
        let raw = RegistryRawEntry {
            arp_id: "test".into(),
            subkey: "test".into(),
            display_name: "Sample".into(),
            display_version: Some("1.0".into()),
            publisher: None,
            install_location: Some(dir.to_string_lossy().into_owned()),
            install_date: None,
            executable_path: Some(dir.join("sample").to_string_lossy().into_owned()),
            display_icon: None,
            installer_kind: InstallerKind::Exe,
            github_repo: None,
            github_owner: None,
            zone_github: None,
            site_origin: None,
        };
        merge_sources(vec![raw], vec![], vec![], &HashMap::new(), &AppConfig::default()).remove(0)
    }

    /// `bash`를 다른 이름으로 복사해 실행한다. `ignores`이면 끝내기 요청을 무시한다.
    fn start(dir: &Path, ignores: bool) -> Running {
        let exe = dir.join("sample");
        crate::testing::copy_program("/bin/bash", &exe);
        let ready = dir.join("ready");
        let trap = if ignores { "trap '' TERM;" } else { "" };
        let script = format!("{trap} touch '{}'; for i in $(seq 300); do read -t 0.2 <> <(:); done", ready.display());
        let child = Command::new(&exe).args(["-c", &script]).stdin(Stdio::null()).spawn().unwrap();
        while !ready.exists() {
            std::thread::sleep(Duration::from_millis(20));
        }
        Running(child)
    }

    /// 시험이 실행한 프로세스는 이 프로세스의 하위라 끝나도 거두기 전까지 목록에 남는다. 끝난 상태는 세지 않아야 한다.
    #[test]
    fn asks_once_and_forces_only_what_was_confirmed() {
        let tmp = tempfile::tempdir().unwrap();
        let app = app(tmp.path());
        let config = AppConfig::default();
        let scope = RunningScope { app: &app, apps: &[], config: &config, services: None };

        let _polite = start(tmp.path(), false);
        let closed = request_close(&scope, Duration::from_secs(5), &|| false, &|_| ());
        assert!(closed.closed && closed.close_block.is_none(), "{closed:?}");

        let _stubborn = start(tmp.path(), true);
        let left = request_close(&scope, Duration::from_millis(600), &|| false, &|_| ());
        assert!(!left.closed && left.phase == Some(ClosePhase::Waiting));
        // 확인하지 않은 프로세스는 끝내지 않는다.
        assert!(!force_close(&scope, &[]).closed);
        let mut other = left.remaining.clone();
        other.iter_mut().for_each(|p| p.started_at = Some("1".into()));
        assert!(!force_close(&scope, &other).closed);
        assert!(force_close(&scope, &left.remaining).closed);
    }

    /// 확인한 뒤 끝나고 같은 ID로 다른 프로그램이 시작된 것과 같은 상황
    #[test]
    fn never_asks_a_process_that_took_over_the_id() {
        let tmp = tempfile::tempdir().unwrap();
        let app = app(tmp.path());
        let running = start(tmp.path(), false);
        let found = RunningScope { app: &app, apps: &[], config: &AppConfig::default(), services: None }.check().processes;
        let mut stale = visible(&found).remove(0);
        stale.process.started_at = Some("1".into());
        super::request_close(&stale);
        let mut moved = visible(&found).remove(0);
        moved.process.path = "/usr/bin/other".into();
        super::request_close(&moved);
        std::thread::sleep(Duration::from_millis(500));
        assert!(sys::process_ids().iter().any(|(pid, _)| *pid == running.0.id()));
    }

    /// 실행 중에 파일을 바꾸면 이전 파일은 "(deleted)"로 남는다. 그래도 이 프로그램의 프로세스이다.
    #[test]
    fn a_replaced_file_still_belongs_to_the_program() {
        let tmp = tempfile::tempdir().unwrap();
        let app = app(tmp.path());
        let _running = start(tmp.path(), false);
        let exe = tmp.path().join("sample");
        std::fs::copy("/bin/true", tmp.path().join("new")).unwrap();
        std::fs::rename(tmp.path().join("new"), &exe).unwrap();
        let config = AppConfig::default();
        let scope = RunningScope { app: &app, apps: &[], config: &config, services: None };
        assert_eq!(scope.check().processes.len(), 1);
        assert!(request_close(&scope, Duration::from_secs(5), &|| false, &|_| ()).closed);
    }

    #[test]
    fn leaves_the_program_that_started_patchcrab() {
        let own = std::env::current_exe().unwrap();
        let mut app = app(own.parent().unwrap());
        app.executable_path = Some(own.to_string_lossy().into_owned());
        let outcome = request_close(
            &RunningScope { app: &app, apps: &[], config: &AppConfig::default(), services: None },
            Duration::from_secs(1),
            &|| false,
            &|_| (),
        );
        assert_eq!(outcome.close_block, Some(CloseBlock::ThisApp));
    }
}
