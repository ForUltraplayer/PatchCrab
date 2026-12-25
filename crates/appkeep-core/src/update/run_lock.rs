//! @file run_lock.rs
//! @brief 앱과 CLI를 통틀어 업데이트 · 삭제 · 되돌리기를 한 번에 하나만 실행하게 하는 파일 잠금

use crate::diagnostics::run;
use crate::state::AppPaths;
use crate::{AppKeepError, Result};
use std::fs::{self, File, TryLockError};

/// 잠금은 파일이 아니라 열린 핸들에 걸린다. 프로세스가 비정상으로 끝나도 Windows가 핸들을 닫으면서 풀어,
/// 파일이 남아 있어도 다음 실행이 막히지 않는다. 데이터 폴더가 다르면 서로 막지 않는다.
#[derive(Debug)]
pub struct RunLock {
    _file: File,
}

impl RunLock {
    /// 다른 창이나 명령이 실행 중이거나, 앱이 꺼진 뒤에도 그때의 설치 프로그램이 실행 중이면 [`AppKeepError::Busy`]이다.
    pub fn acquire(paths: &AppPaths) -> Result<Self> {
        let lock = Self::acquire_for_recovery(paths)?;
        if run::has_live_installer(paths) {
            return Err(AppKeepError::Busy(msg!(InterruptedStillRunning)));
        }
        Ok(lock)
    }

    /// 도중에 꺼진 실행을 확인할 때만 쓴다. 남아 있는 설치 프로그램은 부른 쪽에서 확인한다.
    pub(crate) fn acquire_for_recovery(paths: &AppPaths) -> Result<Self> {
        let path = paths.run_lock_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let file = File::options().create(true).truncate(false).write(true).open(path)?;
        match file.try_lock() {
            Ok(()) => Ok(Self { _file: file }),
            Err(TryLockError::WouldBlock) => Err(AppKeepError::Busy(msg!(AnotherRunActive))),
            Err(TryLockError::Error(e)) => Err(e.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_a_second_holder_and_recovers_without_deleting_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(dir.path().join("a"));
        let first = RunLock::acquire(&paths).unwrap();
        assert!(matches!(RunLock::acquire(&paths), Err(AppKeepError::Busy(_))));
        // 다른 데이터 폴더의 실행은 막지 않는다.
        assert!(RunLock::acquire(&AppPaths::from_root(dir.path().join("b"))).is_ok());
        drop(first);
        assert!(paths.run_lock_path().is_file());
        assert!(RunLock::acquire(&paths).is_ok());
    }
}
