//! @file run_slot.rs
//! @brief 데스크톱 앱에서 실행 중인 작업의 자리. 파일 잠금과 멈추기 · 취소에 쓰는 제어 값을 함께 가진다

use super::{RunControl, RunLock};
use crate::state::AppPaths;
use crate::{AppKeepError, Result};
use std::sync::{Mutex, MutexGuard, PoisonError};

/// 설치는 도중에 취소되지 않으므로, 실행 중이면 새 실행으로 바꾸지 않고 거절한다.
#[derive(Default)]
pub struct RunSlot(Mutex<Option<RunControl>>);

/// 실행이 끝나거나 오류로 빠져나가면 자리를 비운다. 자리를 잡은 실행만 가지므로 다른 실행의 제어 값을 지우지 않는다.
pub struct RunGuard<'a> {
    slot: &'a RunSlot,
    lock: RunLock,
}

impl RunSlot {
    /// 이 앱이나 다른 창, CLI가 실행 중이면 [`AppKeepError::Busy`]이다.
    pub fn begin(&self, paths: &AppPaths, control: RunControl) -> Result<RunGuard<'_>> {
        let mut running = self.lock();
        if running.is_some() {
            return Err(AppKeepError::Busy(msg!(DesktopChangeRunning)));
        }
        let lock = RunLock::acquire(paths)?;
        *running = Some(control);
        Ok(RunGuard { slot: self, lock })
    }

    /// 지금 실행 중인 작업의 제어 값
    pub fn current(&self) -> Option<RunControl> {
        self.lock().clone()
    }

    fn lock(&self) -> MutexGuard<'_, Option<RunControl>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl RunGuard<'_> {
    pub fn lock(&self) -> &RunLock {
        &self.lock
    }
}

impl Drop for RunGuard<'_> {
    fn drop(&mut self) {
        *self.slot.lock() = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;

    #[test]
    fn refuses_a_second_run_and_keeps_the_controls_of_the_first() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(dir.path().to_path_buf());
        let slot = RunSlot::default();
        let first = RunControl::default();
        let running = slot.begin(&paths, first.clone()).unwrap();
        let second = slot.begin(&paths, RunControl::default());
        assert!(second.is_err(), "실행 중인데 새 실행을 시작함");
        drop(second);
        assert!(!first.cancel.load(Ordering::Relaxed), "거절한 실행이 먼저 시작한 실행을 취소함");
        // 거절당한 쪽이 끝난 뒤에도 멈추기가 먼저 시작한 실행에 닿는다.
        slot.current().unwrap().stop_after_current.store(true, Ordering::Relaxed);
        assert!(first.stop_after_current.load(Ordering::Relaxed));
        drop(running);
        assert!(slot.current().is_none());
        // CLI가 실행 중이면 앱에서도 시작하지 않고, 멈추기가 닿을 제어 값도 남기지 않는다.
        let cli = RunLock::acquire(&paths).unwrap();
        assert!(slot.begin(&paths, RunControl::default()).is_err() && slot.current().is_none());
        drop(cli);
        assert!(slot.begin(&paths, RunControl::default()).is_ok());
    }
}
