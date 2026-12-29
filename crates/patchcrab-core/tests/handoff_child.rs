//! @file handoff_child.rs
//! @brief 관리자 권한으로 이어서 하기의 명령줄을 실제 자식 프로세스로 주고받는 시험
//!
//! 권한은 올리지 않는다. 자식은 이 시험 파일을 다시 실행한 것이고, 관리자 권한인지는 환경 변수로 정한다.
//! `main`에서 인자를 읽는 순서까지 확인하려고 시험 도구의 `main`을 쓰지 않는다.
//! `PATCHCRAB_TEST_PROMPT`를 정하면 Windows의 보안 경고를 실제로 띄워 확인한다. 화면이 있는 PC에서만 된다.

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
    use crate::common::{Pc, entry};
    use patchcrab_core::model::{ManagementChannel, SourceKind};
    use patchcrab_core::state::AppPaths;
    use patchcrab_core::update::handoff::{self, Ended, Handoff};
    use patchcrab_core::update::services::{ServiceControl, ServiceInfo, ServiceRestore, ServiceState};
    use patchcrab_core::update::sys::{self, ShellExecOutcome};
    use patchcrab_core::update::{
        AppConsents, BlockCode, HistoryOutcome, ProgressWait, RunControl, RunLock, UpdateExecuteOptions, UpdateRuntime, prepare_admin_plan,
    };
    use sha2::{Digest, Sha256};
    use std::collections::HashMap;
    use std::fs;
    use std::io::{Read, Write};
    use std::net::{Shutdown, TcpListener};
    use std::os::windows::process::CommandExt;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};
    use windows_sys::Win32::Foundation::{CloseHandle, HWND, LPARAM};
    use windows_sys::Win32::System::Threading::{
        GetStartupInfoW, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW, STARTUPINFOW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetClassNameW, GetWindowThreadProcessId, IDCANCEL, IsWindowVisible, PostMessageW, SW_SHOWNORMAL,
        WM_COMMAND,
    };

    const ADMIN: &str = "PATCHCRAB_TEST_ADMIN";
    const WINGET: &str = "PATCHCRAB_TEST_WINGET";
    /// 자식이 받은 창 표시 값을 종료 코드로 돌려주게 한다.
    const SHOW: &str = "PATCHCRAB_TEST_SHOW";
    /// 시험용 PC의 폴더. 정하면 자식이 그 폴더의 제거 목록과 가짜 서비스를 쓴다.
    const PC: &str = "PATCHCRAB_TEST_PC";
    const PROMPT_AFTER: &str = "PATCHCRAB_TEST_PROMPT_AFTER";
    const NOT_A_REQUEST: i32 = 99;
    /// 보안 경고의 `실행` 단추. 이 PC에서 읽은 번호이다.
    const RUN: i32 = 4426;

    pub fn main() {
        if std::env::var_os(SHOW).is_some() {
            let mut info = STARTUPINFOW::default();
            unsafe { GetStartupInfoW(&mut info) };
            std::process::exit(info.wShowWindow.into());
        }
        if let Ok(admin) = std::env::var(ADMIN) {
            let pc = std::env::var_os(PC).map(PathBuf::from);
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
            let runtime = match pc {
                None => runtime,
                Some(pc) => UpdateRuntime {
                    allow_insecure_localhost: true,
                    mock_running_processes: None,
                    services: Some(Arc::new(FlagService(pc.join("Sample")))),
                    prompt_limit: std::env::var(PROMPT_AFTER).ok().map(|ms| Duration::from_millis(ms.parse().unwrap())),
                    make_protected: Some(Arc::new({
                        let folder = pc.join("protected");
                        move || fs::create_dir(&folder).map(|()| folder.clone())
                    })),
                    read_registry: Some(Arc::new(move || vec![entry("Sample", &fs::read_to_string(pc.join("arp/Sample")).unwrap())])),
                    ..runtime
                },
            };
            std::process::exit(handoff::serve(std::env::args_os().skip(1), runtime).unwrap_or(NOT_A_REQUEST));
        }
        carries_the_request_through_a_real_command_line();
        println!("test carries_the_request_through_a_real_command_line ... ok");
        starts_the_admin_process_so_that_windows_prompts_are_visible();
        println!("test starts_the_admin_process_so_that_windows_prompts_are_visible ... ok");
        if std::env::var_os("PATCHCRAB_TEST_PROMPT").is_some() {
            shows_the_security_warning_and_handles_both_answers();
            println!("test shows_the_security_warning_and_handles_both_answers ... ok");
        }
    }

    /// 콘솔 창을 띄우지 않도록 창 프로그램으로 바꾼 내용
    fn as_window_program(exe: &Path) -> Vec<u8> {
        let mut bytes = fs::read(exe).unwrap();
        let header = u32::from_le_bytes(bytes[0x3C..0x40].try_into().unwrap()) as usize;
        assert_eq!(&bytes[header..header + 4], b"PE\0\0");
        bytes[header + 0x5C..header + 0x5E].copy_from_slice(&2u16.to_le_bytes());
        bytes
    }

    fn set_env(values: &[(&str, &str)]) {
        // 이 시험은 값을 바꾸는 동안 다른 스레드를 실행하지 않는다.
        values.iter().for_each(|(name, value)| unsafe { std::env::set_var(name, value) });
    }

    /// 숨김으로 시작하면 그 안에서 Windows가 띄운 보안 경고도 숨어 업데이트가 멈춘다.
    fn starts_the_admin_process_so_that_windows_prompts_are_visible() {
        let pc = Pc::new();
        let exe = pc.path("PatchCrab.exe");
        fs::write(&exe, as_window_program(&std::env::current_exe().unwrap())).unwrap();
        set_env(&[(SHOW, "1")]);
        assert_eq!(sys::run_self("open", &exe, "", &mut || {}), ShellExecOutcome::Exited(SW_SHOWNORMAL));
        unsafe { std::env::remove_var(SHOW) };
    }

    /// 켜고 끈 것을 파일에 적는 가짜 서비스
    struct FlagService(PathBuf);

    impl FlagService {
        fn log(&self) -> PathBuf {
            self.0.join("service.log")
        }

        fn record(&self, line: &str) -> Result<(), u32> {
            let mut file = fs::File::options().create(true).append(true).open(self.log()).unwrap();
            writeln!(file, "{line}").unwrap();
            Ok(())
        }
    }

    impl ServiceControl for FlagService {
        fn list(&self) -> Option<Vec<ServiceInfo>> {
            let stopped = fs::read_to_string(self.log()).is_ok_and(|log| log.ends_with("stop\n"));
            Some(vec![ServiceInfo {
                name: "SampleService".into(),
                display_name: "Sample Service".into(),
                image: Some(self.0.join("sample-svc.exe")),
                state: if stopped { ServiceState::Stopped } else { ServiceState::Running },
                // 이 번호의 프로세스는 없다. 프로세스는 번호가 4의 배수이다.
                pid: 999_999_999,
                accepts_stop: true,
                auto_start: true,
            }])
        }

        fn has_dependents(&self, _name: &str) -> Option<bool> {
            Some(false)
        }

        fn state(&self, _name: &str) -> Option<ServiceState> {
            self.list().map(|all| all[0].state)
        }

        fn stop(&self, _name: &str) -> Result<(), u32> {
            self.record("stop")
        }

        fn start(&self, _name: &str) -> Result<(), u32> {
            self.record("start")
        }
    }

    /// `exe`가 띄운 대화 상자
    fn dialog_of(exe: &Path) -> Option<HWND> {
        unsafe extern "system" fn collect(window: HWND, found: LPARAM) -> i32 {
            unsafe { (*(found as *mut Vec<HWND>)).push(window) };
            1
        }
        let mut all: Vec<HWND> = Vec::new();
        unsafe { EnumWindows(Some(collect), &mut all as *mut _ as LPARAM) };
        all.into_iter().find(|window| unsafe {
            let (mut class, mut pid, mut path, mut len) = ([0u16; 32], 0, [0u16; 1024], 1024);
            let class_len = GetClassNameW(*window, class.as_mut_ptr(), 32) as usize;
            if String::from_utf16_lossy(&class[..class_len]) != "#32770" {
                return false;
            }
            GetWindowThreadProcessId(*window, &mut pid);
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            let read = !process.is_null() && QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut len) != 0;
            CloseHandle(process);
            read && Path::new(&String::from_utf16_lossy(&path[..len as usize])) == exe
        })
    }

    fn serve_file(body: Vec<u8>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let _ = stream.read(&mut [0; 4096]);
                let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = stream.write_all(head.as_bytes()).and_then(|()| stream.write_all(&body));
                // 다 읽기 전에 닫으면 연결이 끊긴다.
                let _ = stream.shutdown(Shutdown::Write).and_then(|()| stream.read(&mut [0; 16]));
            }
        });
        format!("http://{address}/Sample-2.0.0-setup.exe")
    }

    /// 받은 파일에는 `Zone.Identifier`가 있어 실행할 때 Windows가 묻는다. 받은 파일은 `ping.exe`이고 인자 없이 실행되면 1로 끝난다.
    fn shows_the_security_warning_and_handles_both_answers() {
        for accept in [false, true] {
            let pc = Pc::new();
            let exe = pc.path("PatchCrab.exe");
            fs::write(&exe, as_window_program(&std::env::current_exe().unwrap())).unwrap();
            let program = as_window_program(Path::new(r"C:\Windows\System32\ping.exe"));
            let mut app = pc.install_in("Machine", "Sample", None);
            app.install_location = Some(pc.path("Sample").to_string_lossy().into());
            (app.winget, app.management, app.sources) = (None, ManagementChannel::Github, vec![SourceKind::Registry]);
            app.github = Some(
                serde_json::from_value(serde_json::json!({
                    "owner": "acme", "repo": "sample", "full_name": "acme/sample", "html_url": "https://github.com/acme/sample",
                    "original_full_name": null, "owner_changed": false, "repo_renamed": false, "archived": null,
                    "evidence": { "kind": "user_manual" }, "package": null, "packages": []
                }))
                .unwrap(),
            );
            app.release = Some(
                serde_json::from_value(serde_json::json!({
                    "tag_name": "v2.0.0", "display_version": "2.0.0", "name": null, "published_at": "2026-12-01T00:00:00Z",
                    "age_days": 20, "prerelease": false, "html_url": "https://github.com/acme/sample/releases/tag/v2.0.0",
                    "assets": [{
                        "name": "Sample-2.0.0-setup.exe", "size": program.len(), "download_url": serve_file(program.clone()),
                        "digest": format!("sha256:{}", hex::encode(Sha256::digest(&program))), "content_type": null
                    }]
                }))
                .unwrap(),
            );
            app.latest_version_raw = Some("v2.0.0".into());
            set_env(&[
                (ADMIN, "1"),
                (PC, &pc.dir.path().to_string_lossy()),
                (WINGET, &pc.winget("exit /b 0").to_string_lossy()),
                // 취소할 때는 실제 기준인 10초를 그대로 확인한다.
                (PROMPT_AFTER, if accept { "1500" } else { "10000" }),
            ]);
            pc.save(vec![app.clone()]);
            let planning = UpdateRuntime {
                mock_running_processes: None,
                services: Some(Arc::new(FlagService(pc.path("Sample")))),
                allow_insecure_localhost: true,
                ..pc.runtime("exit /b 0")
            };
            let executor = tokio::runtime::Runtime::new().unwrap();
            let plan = executor.block_on(prepare_admin_plan(&pc.paths, &[app.id], &HashMap::new(), None, Some(&planning))).unwrap();
            assert_eq!((plan.items[0].block_code, plan.items[0].services.len()), (None, 1), "{:?}", plan.items[0]);
            let options = UpdateExecuteOptions { allow_stop_services: true, ..Default::default() };
            let consents = AppConsents(HashMap::from([(plan.items[0].app_id.clone(), options)]));
            let handoff = {
                let lock = RunLock::hold(&pc.paths).unwrap();
                Handoff::create(&lock, &pc.paths, &plan, &consents).unwrap()
            };

            let (events, told, over) = (Mutex::new(Vec::new()), AtomicBool::new(false), AtomicBool::new(false));
            let on_progress = |event: patchcrab_core::update::UpdateProgressEvent| {
                told.fetch_or(event.waiting_for == Some(ProgressWait::WindowsPrompt), Ordering::Relaxed);
                events.lock().unwrap().push((event.stage, event.waiting_for));
            };
            let (ended, visible) = std::thread::scope(|scope| {
                let answering = scope.spawn(|| {
                    let window = loop {
                        if let Some(window) = dialog_of(&exe) {
                            break window;
                        }
                        if over.load(Ordering::Relaxed) {
                            return false;
                        }
                        std::thread::sleep(Duration::from_millis(100));
                    };
                    let opened = Instant::now();
                    while !told.load(Ordering::Relaxed) && opened.elapsed() < Duration::from_secs(15) {
                        std::thread::sleep(Duration::from_millis(100));
                    }
                    let visible = unsafe { IsWindowVisible(window) } != 0;
                    println!("  보안 경고: 보임={visible}, 안내까지 {:.1}초", opened.elapsed().as_secs_f32());
                    let answer = if accept { RUN } else { IDCANCEL };
                    unsafe { PostMessageW(window, WM_COMMAND, answer as usize, 0) };
                    std::thread::sleep(Duration::from_secs(1));
                    // 답을 받지 않는 창이 남으면 시험이 끝나지 않는다.
                    if let Some(left) = dialog_of(&exe) {
                        unsafe { PostMessageW(left, WM_COMMAND, IDCANCEL as usize, 0) };
                    }
                    visible
                });
                let ended = handoff.run(&RunControl::default(), &on_progress, |parameters, relay| {
                    sys::run_self("open", &exe, parameters, relay)
                });
                over.store(true, Ordering::Relaxed);
                (ended, answering.join().unwrap())
            });

            assert!(visible, "보안 경고가 뜨지 않았거나 숨어 있음: {ended:?}");
            let summary = ended.result.unwrap();
            let result = &summary.results[0];
            let events = events.into_inner().unwrap();
            let waits: Vec<_> = events.iter().filter_map(|(_, wait)| *wait).collect();
            let (installer, prompt) = (ProgressWait::InstallerWindow, ProgressWait::WindowsPrompt);
            if accept {
                assert_eq!((result.outcome, result.exit_code), (HistoryOutcome::Failed, Some(1)), "{result:?}");
                assert_eq!(waits, [installer, prompt, installer], "{events:?}");
            } else {
                assert_eq!((result.outcome, result.block_code), (HistoryOutcome::UserCancelled, Some(BlockCode::UserCancelled)), "{result:?}");
                assert_eq!((summary.user_cancelled, result.exit_code), (1, None));
                assert_eq!(waits, [installer, prompt], "{events:?}");
                let history = fs::read_to_string(pc.paths.history_path()).unwrap();
                assert!(history.contains("user_cancelled") && history.contains("result_prompt_cancelled"), "{history}");
            }
            // 어느 쪽이든 멈춘 서비스를 다시 켠다.
            assert_eq!(result.services[0].restore, ServiceRestore::Running);
            assert_eq!(fs::read_to_string(pc.path("Sample/service.log")).unwrap(), "stop\nstart\n");
            assert!(events.iter().any(|(stage, _)| stage == "start_services"));
            assert!(!pc.path("protected").exists());
        }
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
        let plan = executor.block_on(prepare_admin_plan(&pc.paths, &[app.id], &HashMap::new(), None, Some(&runtime))).unwrap();
        let start = |admin: &str, parameters: &str| {
            let mut child = Command::new(&exe);
            child.raw_arg(parameters).env(ADMIN, admin).env(WINGET, runtime.winget_exe.as_ref().unwrap()).creation_flags(0x0800_0000);
            child.status().unwrap().code().unwrap()
        };
        let hand_over = |admin: &str| -> (Ended, i32, Vec<String>) {
            let handoff = {
                let lock = RunLock::hold(&pc.paths).unwrap();
                Handoff::create(&lock, &pc.paths, &plan, &AppConsents::default()).unwrap()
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
