//! @file run_lock.rs
//! @brief 앱과 CLI를 통틀어 업데이트 · 삭제 · 되돌리기를 한 번에 하나만 실행하게 하는 파일 잠금

use crate::diagnostics::run::{self, Interruption};
use crate::state::AppPaths;
use crate::{PatchCrabError, Result};
use std::fs::{self, File, TryLockError};
use std::time::Duration;

/// 잠금은 파일이 아니라 열린 핸들에 걸린다. 프로세스가 비정상으로 끝나도 운영체제가 핸들을 닫으면서 풀어,
/// 파일이 남아 있어도 다음 실행이 막히지 않는다. 데이터 폴더가 다르면 서로 막지 않는다.
#[derive(Debug)]
pub struct RunLock {
    _file: File,
}

impl RunLock {
    /// 새 실행을 시작할 때 쓴다. 도중에 꺼진 실행이 남아 있으면 그 결과부터 확인해 기록하고 함께 돌려준다.
    /// 새 실행이 이전 표시를 덮어쓰지 않도록, 확인한 뒤에도 잠금을 놓지 않는다.
    /// 다른 창이나 명령이 실행 중이거나, 앱이 꺼진 뒤에도 그때의 설치 프로그램이 실행 중이면 [`PatchCrabError::Busy`]이다.
    pub async fn acquire(paths: &AppPaths) -> Result<(Self, Option<Interruption>)> {
        let lock = Self::hold(paths)?;
        match run::settle(&lock, paths).await {
            Some(found) if found.still_running => Err(PatchCrabError::Busy(found.message_i18n)),
            found => Ok((lock, found)),
        }
    }

    /// 도중에 꺼진 실행을 확인하지 않고 잠그기만 한다. 새 실행은 [`Self::acquire`]로 시작한다.
    pub fn hold(paths: &AppPaths) -> Result<Self> {
        let path = paths.run_lock_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let file = File::options().create(true).truncate(false).write(true).open(path)?;
        let mut locked = file.try_lock();
        // Linux에서는 다른 명령을 시작하는 짧은 동안 그 프로세스도 방금 닫은 잠금을 함께 갖는다.
        for _ in 0..if cfg!(windows) { 0 } else { 10 } {
            if matches!(locked, Err(TryLockError::WouldBlock)) {
                std::thread::sleep(Duration::from_millis(20));
                locked = file.try_lock();
            }
        }
        match locked {
            Ok(()) => Ok(Self { _file: file }),
            Err(TryLockError::WouldBlock) => Err(PatchCrabError::Busy(msg!(AnotherRunActive))),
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
        let first = RunLock::hold(&paths).unwrap();
        assert!(matches!(RunLock::hold(&paths), Err(PatchCrabError::Busy(_))));
        // 다른 데이터 폴더의 실행은 막지 않는다.
        assert!(RunLock::hold(&AppPaths::from_root(dir.path().join("b"))).is_ok());
        drop(first);
        assert!(paths.run_lock_path().is_file());
        assert!(RunLock::hold(&paths).is_ok());
    }
}
