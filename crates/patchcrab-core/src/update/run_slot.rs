//! @file run_slot.rs
//! @brief 데스크톱 앱에서 실행 중인 작업의 자리. 파일 잠금과 멈추기 · 취소에 쓰는 제어 값을 함께 가진다

use super::{RunControl, RunLock};
use crate::diagnostics::run::Interruption;
use crate::state::AppPaths;
use crate::{PatchCrabError, Result};
use std::sync::{Mutex, MutexGuard, PoisonError};

/// 설치는 도중에 취소되지 않으므로, 실행 중이면 새 실행으로 바꾸지 않고 거절한다.
#[derive(Default)]
pub struct RunSlot(Mutex<Option<RunControl>>);

/// 실행이 끝나거나 오류로 빠져나가면 자리를 비운다. 자리를 잡은 실행만 가지므로 다른 실행의 제어 값을 지우지 않는다.
pub struct Seat<'a>(&'a RunSlot);

pub struct RunGuard<'a> {
    seat: Seat<'a>,
    lock: RunLock,
    interrupted: Option<Interruption>,
}

impl RunSlot {
    /// 이 앱이나 다른 창, CLI가 실행 중이면 [`PatchCrabError::Busy`]이다.
    pub async fn begin(&self, paths: &AppPaths, control: RunControl) -> Result<RunGuard<'_>> {
        let seat = {
            let mut running = self.lock();
            if running.is_some() {
                return Err(PatchCrabError::Busy(msg!(DesktopChangeRunning)));
            }
            *running = Some(control);
            Seat(self)
        };
        let (lock, interrupted) = RunLock::acquire(paths).await?;
        Ok(RunGuard { seat, lock, interrupted })
    }

    /// 지금 실행 중인 작업의 제어 값
    pub fn current(&self) -> Option<RunControl> {
        self.lock().clone()
    }

    fn lock(&self) -> MutexGuard<'_, Option<RunControl>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl<'a> RunGuard<'a> {
    pub fn lock(&self) -> &RunLock {
        &self.lock
    }

    /// 관리자 권한의 다른 프로세스가 이어서 잠글 수 있게 파일 잠금만 놓는다. 이 앱의 자리와 멈춤 신호는 그대로 둔다.
    pub fn hand_over(self) -> Seat<'a> {
        self.seat
    }

    /// 이 실행을 시작하기 전에 확인한, 도중에 꺼진 실행. 이 실행이 실패해도 따로 알린다.
    pub fn interrupted(&self) -> Option<&Interruption> {
        self.interrupted.as_ref()
    }
}

impl Drop for Seat<'_> {
    fn drop(&mut self) {
        *self.0.lock() = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;

    #[tokio::test]
    async fn refuses_a_second_run_and_keeps_the_controls_of_the_first() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(dir.path().to_path_buf());
        let slot = RunSlot::default();
        let first = RunControl::default();
        let running = slot.begin(&paths, first.clone()).await.unwrap();
        let second = slot.begin(&paths, RunControl::default()).await;
        assert!(second.is_err(), "실행 중인데 새 실행을 시작함");
        drop(second);
        assert!(!first.cancel.load(Ordering::Relaxed), "거절한 실행이 먼저 시작한 실행을 취소함");
        // 거절당한 쪽이 끝난 뒤에도 멈추기가 먼저 시작한 실행에 닿는다.
        slot.current().unwrap().stop_after_current.store(true, Ordering::Relaxed);
        assert!(first.stop_after_current.load(Ordering::Relaxed));
        drop(running);
        assert!(slot.current().is_none());
        // CLI가 실행 중이면 앱에서도 시작하지 않고, 멈추기가 닿을 제어 값도 남기지 않는다.
        let cli = RunLock::hold(&paths).unwrap();
        assert!(slot.begin(&paths, RunControl::default()).await.is_err() && slot.current().is_none());
        drop(cli);
        assert!(slot.begin(&paths, RunControl::default()).await.is_ok());
    }
}
