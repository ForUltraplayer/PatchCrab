//! @file tests.rs
//! @brief 닫기 요청 · 저장 확인 대기 · 응답 없음 · 트레이 · 강제 종료 시험
//!
//! 화면에 창을 띄우지 않도록 따로 만든 Windows 데스크톱에서 예시 창을 연다. 예시 창은 이 시험 실행 파일을 다시 실행해 만든다.

use super::*;
use crate::detect::merge::merge_sources;
use crate::detect::registry::RegistryRawEntry;
use crate::model::{AppConfig, AppEntry, InstallerKind};
use std::collections::HashMap;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::StationsAndDesktops::{CreateDesktopW, SetThreadDesktop};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, MSG, PostQuitMessage, RegisterClassW, SW_HIDE,
    SetTimer, ShowWindow, WM_CLOSE, WM_TIMER, WNDCLASSW, WS_EX_NOACTIVATE,
    WS_OVERLAPPEDWINDOW, WS_VISIBLE,
};

const MODE: &str = "PATCHCRAB_TEST_WINDOW_MODE";
const DESKTOP: &str = "PATCHCRAB_TEST_DESKTOP";
const GENERIC_ALL: u32 = 0x1000_0000;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// 이 스레드가 여는 창과 찾는 창을 따로 만든 데스크톱으로 한정한다.
fn enter_desktop(name: &str) {
    unsafe {
        let desktop = CreateDesktopW(wide(name).as_ptr(), std::ptr::null(), std::ptr::null(), 0, GENERIC_ALL, std::ptr::null());
        assert!(!desktop.is_null() && SetThreadDesktop(desktop) != 0, "{:?} {}", desktop, std::io::Error::last_os_error());
    }
}

unsafe extern "system" fn on_message(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let mode = std::env::var(MODE).unwrap_or_default();
    unsafe {
        match (message, mode.as_str()) {
            (WM_CLOSE, "normal") => PostQuitMessage(0),
            (WM_CLOSE, "ask") => {
                // 저장 확인 창을 띄우고 원래 창은 쓸 수 없게 한다.
                CreateWindowExW(
                    0,
                    wide("PatchCrabTest").as_ptr(),
                    wide("save?").as_ptr(),
                    WS_VISIBLE,
                    0,
                    0,
                    100,
                    100,
                    window,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null(),
                );
                EnableWindow(window, 0);
                SetTimer(window, 1, 100, None);
            }
            // 사용자가 대답한 것을 `answer` 파일로 대신한다.
            (WM_TIMER, "ask") if beside_exe("answer").exists() => PostQuitMessage(0),
            (WM_CLOSE, "hang") => loop {
                std::thread::sleep(Duration::from_secs(1));
            },
            (WM_CLOSE, "tray") => {
                ShowWindow(window, SW_HIDE);
                // 창을 숨길 때 Windows의 한국어 입력 표시 창이 뜬 적이 있어, 입력을 받지 않는 창을 함께 띄운다.
                CreateWindowExW(
                    WS_EX_NOACTIVATE,
                    wide("PatchCrabTest").as_ptr(),
                    wide("indicator").as_ptr(),
                    WS_VISIBLE,
                    0,
                    0,
                    50,
                    50,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null(),
                );
            }
            _ => return DefWindowProcW(window, message, wparam, lparam),
        }
    }
    0
}

fn beside_exe(name: &str) -> PathBuf {
    std::env::current_exe().unwrap().with_file_name(name)
}

/// 시험이 다시 실행하는 예시 프로그램. 직접 실행하면 아무것도 하지 않는다.
#[test]
#[ignore = "다른 시험이 예시 프로그램으로 실행함"]
fn sample_window() {
    let (Ok(mode), Ok(desktop)) = (std::env::var(MODE), std::env::var(DESKTOP)) else {
        return;
    };
    // 부모 시험이 비정상으로 끝나도 남지 않게 한다.
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(60));
        std::process::exit(3);
    });
    if mode == "background" {
        std::fs::write(beside_exe("ready"), "").unwrap();
        std::thread::sleep(Duration::from_secs(60));
        return;
    }
    let window_thread = std::thread::spawn(move || unsafe {
        enter_desktop(&desktop);
        let name = wide("PatchCrabTest");
        let class = WNDCLASSW { lpfnWndProc: Some(on_message), lpszClassName: name.as_ptr(), ..Default::default() };
        RegisterClassW(&class);
        let window = CreateWindowExW(
            0,
            name.as_ptr(),
            wide("sample").as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            0,
            0,
            200,
            200,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null(),
        );
        assert!(!window.is_null());
        std::fs::write(beside_exe("ready"), "").unwrap();
        let mut message: MSG = std::mem::zeroed();
        while GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) > 0 {
            DispatchMessageW(&message);
        }
    });
    window_thread.join().unwrap();
    std::process::exit(0);
}

struct Sample {
    child: Child,
    dir: tempfile::TempDir,
    app: AppEntry,
    config: AppConfig,
}

impl Drop for Sample {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn app_at(dir: &Path, exe: &Path) -> AppEntry {
    let raw = RegistryRawEntry {
        arp_id: r"ARP\User\X64\PatchCrabTest-Window".into(),
        subkey: "PatchCrabTest-Window".into(),
        display_name: "Sample Window".into(),
        display_version: Some("1.0".into()),
        publisher: Some("Acme".into()),
        install_location: Some(dir.to_string_lossy().into()),
        install_date: None,
        executable_path: Some(exe.to_string_lossy().into()),
        display_icon: None,
        installer_kind: InstallerKind::Exe,
        github_repo: None,
        github_owner: None,
        zone_github: None,
        site_origin: None,
    };
    merge_sources(vec![raw], vec![], vec![], &HashMap::new(), &AppConfig::default()).remove(0)
}

impl Sample {
    fn start(mode: &str) -> Self {
        Self::start_with(mode, |_| {})
    }

    fn start_with(mode: &str, prepare: impl FnOnce(&Path)) -> Self {
        // 같은 방식의 시험을 동시에 실행해도 데스크톱을 함께 쓰지 않게 한다.
        static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let desktop = format!("PatchCrabTest-{}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed));
        enter_desktop(&desktop);
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("sample.exe");
        std::fs::copy(std::env::current_exe().unwrap(), &exe).unwrap();
        prepare(&exe);
        let child = Command::new(&exe)
            .args(["--ignored", "--exact", "update::close::tests::sample_window"])
            .env(MODE, mode)
            .env(DESKTOP, desktop)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .unwrap();
        let app = app_at(dir.path(), &exe);
        let sample = Self { child, dir, app, config: AppConfig::default() };
        let deadline = Instant::now() + Duration::from_secs(20);
        while !sample.dir.path().join("ready").exists() {
            assert!(Instant::now() < deadline, "예시 창이 열리지 않음");
            std::thread::sleep(Duration::from_millis(50));
        }
        sample
    }

    fn scope(&self) -> RunningScope<'_> {
        RunningScope { app: &self.app, apps: &[], config: &self.config, services: None }
    }

    fn alive(&mut self) -> bool {
        self.child.try_wait().unwrap().is_none()
    }
}

#[test]
fn closes_a_window_normally() {
    let mut sample = Sample::start("normal");
    let outcome = request_close(&sample.scope(), Duration::from_secs(10), &|| false, &|_| {});
    assert!(outcome.closed && outcome.remaining.is_empty(), "{outcome:?}");
    let exe = sample.dir.path().join("sample.exe").to_string_lossy().into_owned();
    assert_eq!(outcome.reopen, Some(ReopenTarget { path: exe, args: String::new() }));
    sample.child.wait().unwrap();
    assert!(!sample.alive());
}

#[test]
fn waits_for_the_save_question_beyond_the_limit_and_can_be_stopped() {
    let mut sample = Sample::start("ask");
    let phases = Mutex::new(Vec::new());
    let started = Instant::now();
    // 대답을 기다리는 동안에는 제한 시간이 지나도 끝내지 않고, 사용자가 그만두면 바로 돌아온다.
    let stop = || started.elapsed() > Duration::from_secs(3);
    let outcome = request_close(&sample.scope(), Duration::from_millis(600), &stop, &|p| phases.lock().unwrap().push(p.phase));
    assert!(started.elapsed() > Duration::from_secs(3) && !outcome.closed, "{outcome:?}");
    assert_eq!(outcome.phase, Some(ClosePhase::WaitingAnswer));
    assert!(phases.lock().unwrap().contains(&ClosePhase::WaitingAnswer));
    assert!(sample.alive());

    // 다시 기다리는 동안 사용자가 대답하면 닫힌다.
    let answer = sample.dir.path().join("answer");
    let answered = AtomicBool::new(false);
    let outcome = request_close(&sample.scope(), Duration::from_secs(10), &|| false, &|_| {
        if !answered.swap(true, Ordering::Relaxed) {
            std::fs::write(&answer, "").unwrap();
        }
    });
    assert!(outcome.closed, "{outcome:?}");
}

/// 저장 여부를 묻는 창에 아무도 대답하지 않으면 상한에서 그만두고, 강제 종료를 켰어도 끝내지 않는다.
#[test]
fn an_unanswered_question_ends_at_the_total_limit_without_force() {
    let mut sample = Sample::start("ask");
    let started = Instant::now();
    let give_up = || started.elapsed() > Duration::from_secs(10);
    let outcome = request_or_force(&sample.scope(), true, Duration::from_secs(2), &give_up, &|_| {});
    assert!(started.elapsed() < Duration::from_secs(6), "상한이 지나도 기다림: {:?}", started.elapsed());
    assert_eq!((outcome.closed, outcome.phase), (false, Some(ClosePhase::WaitingAnswer)), "{outcome:?}");
    assert!(sample.alive());
}

#[test]
fn reports_a_hung_window_and_ends_it_only_when_confirmed() {
    let mut sample = Sample::start("hang");
    let outcome = request_close(&sample.scope(), Duration::from_secs(8), &|| false, &|_| {});
    assert_eq!((outcome.closed, outcome.phase), (false, Some(ClosePhase::NotResponding)), "{outcome:?}");
    assert!(sample.alive());

    // 확인한 뒤 ID가 다시 쓰였으면(시작 시각이 다르면) 끝내지 않는다.
    let reused: Vec<_> =
        outcome.remaining.iter().map(|p| RunningProcess { started_at: Some("1".into()), ..p.clone() }).collect();
    assert!(!force_close(&sample.scope(), &reused).closed);
    reused.iter().for_each(windows::terminate);
    let moved: Vec<_> =
        outcome.remaining.iter().map(|p| RunningProcess { path: r"C:\other.exe".into(), ..p.clone() }).collect();
    moved.iter().for_each(windows::terminate);
    assert!(sample.alive());

    assert!(force_close(&sample.scope(), &outcome.remaining).closed);
    assert!(!sample.alive());
}

#[test]
fn stops_early_when_the_program_moves_to_the_tray() {
    let mut sample = Sample::start("tray");
    let started = Instant::now();
    let seen = Mutex::new(Vec::new());
    let record = |p: CloseProgress| seen.lock().unwrap().push((started.elapsed().as_millis(), p.phase));
    let outcome = request_close(&sample.scope(), Duration::from_secs(15), &|| started.elapsed() > Duration::from_secs(20), &record);
    assert_eq!((outcome.closed, outcome.phase), (false, Some(ClosePhase::NoWindow)), "{outcome:?} {:?}", seen.lock().unwrap());
    assert!(started.elapsed() < Duration::from_secs(8), "{:?}", seen.lock().unwrap());
    assert!(sample.alive());
}

#[test]
fn never_asks_a_program_without_a_window() {
    let mut sample = Sample::start("background");
    let outcome = request_close(&sample.scope(), Duration::from_secs(15), &|| false, &|_| panic!("기다리지 않아야 함"));
    assert_eq!((outcome.closed, outcome.phase, &outcome.reopen), (false, Some(ClosePhase::NoWindow), &None));
    assert!(sample.alive());
}

/// 트레이에만 있는 프로그램은 창이 없어 강제로 끝내야 하고, 그 뒤에도 다시 열 수 있어야 한다.
#[test]
fn a_tray_program_can_be_reopened_after_it_is_ended() {
    // 시험 프로그램은 콘솔용이므로 실행 파일 헤더의 종류를 창을 쓰는 프로그램으로 바꾼다.
    let mut sample = Sample::start_with("background", |exe| {
        let mut bytes = std::fs::read(exe).unwrap();
        let header = u32::from_le_bytes(bytes[0x3c..0x40].try_into().unwrap()) as usize;
        bytes[header + 92..header + 94].copy_from_slice(&2u16.to_le_bytes());
        std::fs::write(exe, bytes).unwrap();
    });
    let asked = request_close(&sample.scope(), Duration::from_secs(5), &|| false, &|_| {});
    let outcome = force_close(&sample.scope(), &asked.remaining);
    let exe = sample.dir.path().join("sample.exe").to_string_lossy().into_owned();
    assert_eq!((outcome.closed, outcome.reopen), (true, Some(ReopenTarget { path: exe, args: String::new() })));
    assert!(!sample.alive());
}
