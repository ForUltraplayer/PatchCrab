//! @file handoff_child.rs
//! @brief 관리자 권한으로 이어서 하기의 명령줄을 실제 자식 프로세스로 주고받는 시험
//!
//! 권한은 올리지 않는다. 자식은 이 시험 파일을 다시 실행한 것이고, 관리자 권한인지는 환경 변수로 정한다.
//! `main`에서 인자를 읽는 순서까지 확인하려고 시험 도구의 `main`을 쓰지 않는다.

#[cfg(windows)]
mod common;

#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
fn main() {
    windows::main();
}

#[cfg(windows)]
mod windows {
    use crate::common::Pc;
    use patchcrab_core::state::AppPaths;
    use patchcrab_core::update::handoff::{self, Ended, Handoff};
    use patchcrab_core::update::sys::ShellExecOutcome;
    use patchcrab_core::update::{RunControl, RunLock, UpdateExecuteOptions, UpdateRuntime, prepare_admin_plan};
    use std::collections::HashMap;
    use std::fs;
    use std::os::windows::process::CommandExt;
    use std::path::PathBuf;
    use std::process::Command;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    const ADMIN: &str = "PATCHCRAB_TEST_ADMIN";
    const WINGET: &str = "PATCHCRAB_TEST_WINGET";
    const NOT_A_REQUEST: i32 = 99;

    pub fn main() {
        if let Ok(admin) = std::env::var(ADMIN) {
            let runtime = UpdateRuntime {
                mock_running_as_admin: Some(admin == "1"),
                mock_other_account: Some(false),
                mock_internet_lost: Some(false),
                mock_running_processes: Some(vec![]),
                winget_exe: std::env::var(WINGET).ok(),
                read_registry: Some(Arc::new(Vec::new)),
                read_drivers: Some(Arc::new(Vec::new)),
                read_pending_files: Some(Arc::new(Vec::new)),
                leftover_limit: Some(Duration::from_secs(5)),
                settle_grace: Some(Duration::from_millis(100)),
                ..Default::default()
            };
            std::process::exit(handoff::serve(std::env::args_os().skip(1), runtime).unwrap_or(NOT_A_REQUEST));
        }
        carries_the_request_through_a_real_command_line();
        println!("test carries_the_request_through_a_real_command_line ... ok");
    }

    /// 앱과 요청의 경로에 공백, 한글, 셸이 특별하게 읽는 문자가 있어도 그대로 넘어간다.
    fn carries_the_request_through_a_real_command_line() {
        let mut pc = Pc::new();
        let folder = pc.path("한글 폴더 & (1) %TEMP% ^x");
        fs::create_dir_all(&folder).unwrap();
        pc.paths = AppPaths::from_root(folder.join("내 데이터"));
        let exe: PathBuf = folder.join("Patch Crab.exe");
        fs::copy(std::env::current_exe().unwrap(), &exe).unwrap();
        let ran = pc.path("ran.txt");
        let runtime = pc.runtime(&format!("echo %*>>\"{}\"\r\nexit /b 0", ran.display()));
        let app = pc.install_in("Machine", "Sample", None);
        pc.save(vec![app.clone()]);
        let executor = tokio::runtime::Runtime::new().unwrap();
        let plan = executor.block_on(prepare_admin_plan(&pc.paths, &[app.id], &HashMap::new(), Some(&runtime))).unwrap();
        let start = |admin: &str, parameters: &str| {
            let mut child = Command::new(&exe);
            child.raw_arg(parameters).env(ADMIN, admin).env(WINGET, runtime.winget_exe.as_ref().unwrap()).creation_flags(0x0800_0000);
            child.status().unwrap().code().unwrap()
        };
        let hand_over = |admin: &str| -> (Ended, i32, Vec<String>) {
            let handoff = {
                let lock = RunLock::hold(&pc.paths).unwrap();
                Handoff::create(&lock, &pc.paths, &plan, &UpdateExecuteOptions::default()).unwrap()
            };
            let (stages, mut code) = (Mutex::new(Vec::new()), -1);
            let on_progress = |event: patchcrab_core::update::UpdateProgressEvent| stages.lock().unwrap().push(event.stage);
            let ended = handoff.run(&RunControl::default(), &on_progress, |parameters, relay| {
                code = start(admin, parameters);
                relay();
                ShellExecOutcome::Exited(code)
            });
            (ended, code, stages.into_inner().unwrap())
        };

        let (refused, code, _) = hand_over("0");
        assert!(!refused.started && code == 0);
        assert!(refused.result.unwrap_err().to_string().contains("관리자 권한이 없는"));
        assert!(!ran.exists());

        let (ended, code, stages) = hand_over("1");
        let summary = ended.result.unwrap();
        assert_eq!((code, summary.total, summary.plan_id.as_str()), (0, 1, plan.plan_id.as_str()));
        assert!(stages.iter().any(|stage| stage == "apply"), "{stages:?}");
        assert!(fs::read_to_string(&ran).unwrap().contains("--id Acme.Sample"));

        // 인자가 모자라거나 남으면 처리하지 않는다. 요청이 아니면 앱을 그대로 시작한다.
        for (parameters, expected) in [
            ("\"--apply-plan\"", 2),
            ("\"--apply-plan\" \"C:\\a b\\request.json\"", 2),
            ("\"--apply-plan\" \"C:\\a b\\request.json\" \"00\" \"more\"", 2),
            ("\"--apply-plan\" \"C:\\없는 폴더\\request.json\" \"00\"", 1),
            ("", NOT_A_REQUEST),
            ("\"--minimized\" \"--apply-plan\"", NOT_A_REQUEST),
        ] {
            assert_eq!(start("1", parameters), expected, "{parameters}");
        }
    }
}
