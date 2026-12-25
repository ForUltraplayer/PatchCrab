//! @file run_slot.rs
//! @brief 업데이트 · 삭제 · 되돌리기를 한 번에 하나만 실행하게 하는 자리

use super::RunControl;
use std::sync::{Mutex, MutexGuard, PoisonError};

/// 설치는 도중에 취소되지 않으므로, 실행 중이면 새 실행으로 바꾸지 않고 거절한다.
#[derive(Default)]
pub struct RunSlot(Mutex<Option<RunControl>>);

/// 실행이 끝나거나 오류로 빠져나가면 자리를 비운다. 자리를 잡은 실행만 가지므로 다른 실행의 제어 값을 지우지 않는다.
pub struct RunGuard<'a>(&'a RunSlot);

impl RunSlot {
    /// 다른 작업이 실행 중이면 `None`이다.
    pub fn begin(&self, control: RunControl) -> Option<RunGuard<'_>> {
        let mut running = self.lock();
        if running.is_some() {
            return None;
        }
        *running = Some(control);
        Some(RunGuard(self))
    }

    /// 지금 실행 중인 작업의 제어 값
    pub fn current(&self) -> Option<RunControl> {
        self.lock().clone()
    }

    fn lock(&self) -> MutexGuard<'_, Option<RunControl>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Drop for RunGuard<'_> {
    fn drop(&mut self) {
        *self.0.lock() = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;

    #[test]
    fn refuses_a_second_run_and_keeps_the_controls_of_the_first() {
        let slot = RunSlot::default();
        let first = RunControl::default();
        let running = slot.begin(first.clone()).unwrap();
        let second = slot.begin(RunControl::default());
        assert!(second.is_none(), "실행 중인데 새 실행을 시작함");
        drop(second);
        assert!(!first.cancel.load(Ordering::Relaxed), "거절한 실행이 먼저 시작한 실행을 취소함");
        // 거절당한 쪽이 끝난 뒤에도 멈추기가 먼저 시작한 실행에 닿는다.
        slot.current().unwrap().stop_after_current.store(true, Ordering::Relaxed);
        assert!(first.stop_after_current.load(Ordering::Relaxed));
        drop(running);
        assert!(slot.current().is_none() && slot.begin(RunControl::default()).is_some());
    }
}
