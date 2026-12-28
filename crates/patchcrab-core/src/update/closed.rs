//! @file closed.rs
//! @brief 닫은 프로세스를 기억해, 다른 프로그램이 곧바로 다시 실행한 프로세스를 알아봄
//!
//! 브라우저 확장이 쓰는 보조 프로그램(`extension-host.exe` 등)은 끝내도 브라우저가 다시 실행한다.
//! 닫는 창과 업데이트를 실행하는 창이 서로 다른 프로세스일 수 있어 파일에 적어 둔다.

use crate::state::{AppPaths, normalize_exe_path_key, write_json_atomic};
use crate::update::close::CloseOutcome;
use crate::update::running::RunningProcess;
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use std::fs;

/// 닫은 뒤 이 안에 다시 시작한 것만 스스로 다시 실행된 것으로 본다. 나중에 시작한 것은 사용자가 열었을 수 있다.
const RESTART_WITHIN: Duration = Duration::minutes(10);
/// 다시 실행된 프로세스가 계속 떠 있는 동안에는 이 기록으로 알아본다.
const KEEP: Duration = Duration::hours(24);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClosedProcess {
    pub app_id: String,
    pub path: String,
    pub closed_at: DateTime<Utc>,
}

fn file(paths: &AppPaths) -> std::path::PathBuf {
    paths.cache_dir.join("closed-processes.json")
}

pub(crate) fn load(paths: &AppPaths) -> Vec<ClosedProcess> {
    let saved = fs::read(file(paths)).ok().and_then(|text| serde_json::from_slice::<Vec<ClosedProcess>>(&text).ok());
    saved.unwrap_or_default().into_iter().filter(|c| Utc::now() - c.closed_at < KEEP).collect()
}

/// 저장하지 못하면 다시 실행된 것을 알아보지 못할 뿐이므로 오류를 알리지 않는다.
pub(crate) fn record(paths: &AppPaths, outcome: &CloseOutcome) {
    if outcome.ended.is_empty() {
        return;
    }
    let now = Utc::now();
    let ended = |c: &ClosedProcess| c.app_id == outcome.app_id && outcome.ended.iter().any(|p| same_path(&p.path, &c.path));
    let mut all: Vec<ClosedProcess> = load(paths).into_iter().filter(|c| !ended(c)).collect();
    all.extend(outcome.ended.iter().map(|p| ClosedProcess { app_id: outcome.app_id.clone(), path: p.path.clone(), closed_at: now }));
    let _ = write_json_atomic(&file(paths), &all);
}

fn same_path(a: &str, b: &str) -> bool {
    normalize_exe_path_key(a) == normalize_exe_path_key(b)
}

/// Windows의 시각은 1601년부터 100나노초 단위로 센다.
fn started_at(process: &RunningProcess) -> Option<DateTime<Utc>> {
    let ticks = process.started_at.as_ref()?.parse::<i64>().ok()?.checked_sub(116_444_736_000_000_000)?;
    DateTime::from_timestamp_micros(ticks / 10)
}

/// 닫은 뒤 곧바로 다시 시작했고, 실행한 프로그램이 따로 있는 프로세스를 표시한다.
/// 사용자가 바탕 화면이나 시작 메뉴에서 열었으면 실행한 프로그램을 적지 않으므로 표시하지 않는다.
pub(crate) fn mark(processes: &mut [RunningProcess], app_id: &str, closed: &[ClosedProcess]) {
    for process in processes.iter_mut().filter(|p| p.parent_name.is_some()) {
        let Some(started) = started_at(process) else { continue };
        // 끝난 것을 확인한 뒤에 적으므로, 다시 실행된 시각이 적은 시각보다 조금 이를 수 있다.
        let restarted = |c: &&ClosedProcess| {
            c.app_id == app_id
                && same_path(&c.path, &process.path)
                && (-Duration::seconds(30)..RESTART_WITHIN).contains(&(started - c.closed_at))
        };
        process.respawned |= closed.iter().any(|c| restarted(&c));
    }
}

/// 닫는 동안 이미 다시 실행된 프로세스를 표시한다. `before`는 닫기 전에 있던 프로세스이다.
pub(crate) fn mark_since(now: &mut [RunningProcess], before: &[RunningProcess]) {
    for process in now.iter_mut().filter(|p| p.parent_name.is_some()) {
        process.respawned |= !before.iter().any(|b| b.is_same(process)) && before.iter().any(|b| same_path(&b.path, &process.path));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOST: &str = r"C:\Program Files\WindowsApps\OpenAI.ChatGPT_1.0_x64__a\app\extension-host.exe";

    fn host(pid: u32, started: DateTime<Utc>, parent: Option<&str>) -> RunningProcess {
        RunningProcess {
            pid,
            started_at: Some((started.timestamp_micros() * 10 + 116_444_736_000_000_000).to_string()),
            name: "extension-host.exe".into(),
            path: HOST.into(),
            parent_pid: parent.map(|_| 100),
            parent_name: parent.map(Into::into),
            ..Default::default()
        }
    }

    #[test]
    fn recognizes_only_what_another_program_started_again_right_away() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf());
        let now = Utc::now();
        let outcome = CloseOutcome {
            app_id: "chatgpt".into(),
            app_name: "ChatGPT".into(),
            closed: true,
            close_block: None,
            phase: None,
            remaining: Vec::new(),
            reopen: None,
            ended: vec![host(1, now - Duration::hours(1), Some("chrome.exe"))],
        };
        record(&paths, &outcome);
        record(&paths, &outcome);
        let closed = load(&paths);
        assert_eq!(closed.len(), 1);

        let respawned = |app: &str, started, parent| {
            let mut found = [host(2, started, parent)];
            mark(&mut found, app, &closed);
            found[0].respawned
        };
        assert!(respawned("chatgpt", now + Duration::seconds(2), Some("chrome.exe")));
        assert!(respawned("chatgpt", now - Duration::seconds(1), Some("chrome.exe")));
        assert!(!respawned("chatgpt", now + Duration::seconds(2), None));
        assert!(!respawned("other", now + Duration::seconds(2), Some("chrome.exe")));
        // 닫기 전부터 있던 것과 한참 뒤에 연 것
        assert!(!respawned("chatgpt", now - Duration::hours(1), Some("chrome.exe")));
        assert!(!respawned("chatgpt", now + Duration::hours(2), Some("chrome.exe")));
    }

    #[test]
    fn recognizes_a_restart_while_closing() {
        let now = Utc::now();
        let before = [host(1, now, Some("chrome.exe"))];
        let mut after = [host(1, now, Some("chrome.exe")), host(2, now + Duration::seconds(1), Some("chrome.exe"))];
        mark_since(&mut after, &before);
        assert_eq!([after[0].respawned, after[1].respawned], [false, true]);
    }
}
