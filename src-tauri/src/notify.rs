//! @file notify.rs
//! @brief 정해진 간격의 확인을 창 없이 실행하고, 새 버전이 있으면 바탕 화면 알림을 한 번 표시함

use patchcrab_core::background::{Notice, run_background_check};
use patchcrab_core::load_config;
use patchcrab_core::state::AppPaths;
use patchcrab_i18n::{Lang, tr};

const NAMES_SHOWN: usize = 3;

/// 운영체제가 예약한 시각에 부른다. 확인이 끝나면 프로세스도 끝난다.
pub fn run(paths: &AppPaths) {
    let Ok(runtime) = tokio::runtime::Runtime::new() else { return };
    let lang = Lang::resolve(load_config(paths).map(|c| c.language).unwrap_or_default());
    runtime.block_on(run_background_check(paths, |notice| {
        let (title, body) = texts(lang, notice);
        show(&title, &body)
    }));
}

fn texts(lang: Lang, notice: &Notice) -> (String, String) {
    let count = notice.names.len();
    let names = notice.names.iter().take(NAMES_SHOWN).cloned().collect::<Vec<_>>().join(", ");
    let body = match count.checked_sub(NAMES_SHOWN).filter(|more| *more > 0) {
        Some(more) => tr!(lang, "notification.more", names = names, count = more),
        None => tr!(lang, "notification.names", names = names),
    };
    (tr!(lang, "notification.title", count = count), body)
}

#[cfg(not(windows))]
fn show(title: &str, body: &str) -> bool {
    use patchcrab_core::update::sys;
    let mut command = std::process::Command::new("/usr/bin/notify-send");
    // 프로그램 이름을 옵션이나 서식으로 읽지 않게 한다.
    let body = body.replace('&', "&amp;").replace('<', "&lt;");
    command.args(["--app-name", patchcrab_core::product::NAME, "--icon", "patchcrab-desktop", "--", title, &body]);
    sys::outside_app_image(&mut command);
    command.status().is_ok_and(|status| status.success())
}

#[cfg(windows)]
fn show(title: &str, body: &str) -> bool {
    windows::show(title, body, false)
}

/// 알림 영역 아이콘으로 알림을 띄운다. Windows 10부터는 이 알림이 다른 앱의 알림과 같은 모양으로 나온다.
/// Windows가 받아들였으면 `true`이며, 화면에 보였다는 뜻은 아니다. 방해 금지 중이거나 알림을 꺼 두었는지 알 수 없는 채로
/// 보이지 않은 것을 실패로 보면, 확인할 때마다 같은 버전을 다시 알리게 된다.
#[cfg(windows)]
mod windows {
    use std::os::windows::ffi::OsStrExt;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::{Duration, Instant};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::UI::Shell::{
        ExtractIconExW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_STATE, NIF_TIP, NIIF_NOSOUND, NIIF_RESPECT_QUIET_TIME, NIIF_USER, NIM_ADD, NIM_DELETE,
        NIN_BALLOONHIDE, NIN_BALLOONTIMEOUT, NIN_BALLOONUSERCLICK, NIS_HIDDEN, NOTIFYICONDATAW, Shell_NotifyIconW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyWindow, DispatchMessageW, HWND_MESSAGE, MSG, PM_REMOVE, PeekMessageW, RegisterClassW,
        WM_APP, WNDCLASSW,
    };

    const ICON_EVENT: u32 = WM_APP + 1;
    /// 알림이 화면에 있는 동안 아이콘을 남겨 두는 시간. 아이콘을 지우면 알림도 함께 없어진다.
    const SHOWN: Duration = Duration::from_secs(30);
    static LAST: AtomicU32 = AtomicU32::new(0);

    unsafe extern "system" fn on_message(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if message == ICON_EVENT {
            LAST.store(lparam as u32 & 0xffff, Ordering::Relaxed);
            return 0;
        }
        unsafe { DefWindowProcW(window, message, wparam, lparam) }
    }

    /// 길이가 정해진 칸에 넘치지 않게 넣는다. 마지막 칸은 끝을 나타내는 0이다.
    fn fill(into: &mut [u16], text: &str) {
        let room = into.len() - 1;
        let mut used = 0;
        for c in text.chars().take_while(|c| {
            used += c.len_utf16();
            used <= room
        }) {
            let at = into.iter().position(|unit| *unit == 0).unwrap_or(room);
            c.encode_utf16(&mut into[at..]);
        }
    }

    /// `hidden`이면 아이콘과 알림을 화면에 나타내지 않고 등록할 수 있는지만 확인한다.
    pub fn show(title: &str, body: &str, hidden: bool) -> bool {
        let Ok(exe) = std::env::current_exe() else { return false };
        let path: Vec<u16> = exe.as_os_str().encode_wide().chain([0]).collect();
        let class: Vec<u16> = "PatchCrabNotice\0".encode_utf16().collect();
        unsafe {
            let registered = WNDCLASSW { lpfnWndProc: Some(on_message), lpszClassName: class.as_ptr(), ..std::mem::zeroed() };
            RegisterClassW(&registered);
            let window =
                CreateWindowExW(0, class.as_ptr(), class.as_ptr(), 0, 0, 0, 0, 0, HWND_MESSAGE, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null());
            if window.is_null() {
                return false;
            }
            let mut icon = std::ptr::null_mut();
            ExtractIconExW(path.as_ptr(), 0, std::ptr::null_mut(), &mut icon, 1);
            let mut data = NOTIFYICONDATAW {
                cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: window,
                uID: 1,
                uFlags: NIF_MESSAGE | NIF_TIP | if hidden { NIF_STATE } else { NIF_ICON | NIF_INFO },
                uCallbackMessage: ICON_EVENT,
                hIcon: icon,
                dwState: if hidden { NIS_HIDDEN } else { 0 },
                dwStateMask: NIS_HIDDEN,
                // 소리를 내지 않고, 방해 금지 시간에는 Windows가 알림 센터에만 넣는다.
                dwInfoFlags: NIIF_USER | NIIF_NOSOUND | NIIF_RESPECT_QUIET_TIME,
                ..std::mem::zeroed()
            };
            fill(&mut data.szTip, title);
            fill(&mut data.szInfoTitle, title);
            fill(&mut data.szInfo, body);
            let added = Shell_NotifyIconW(NIM_ADD, &data) != 0;
            let started = Instant::now();
            while added && !hidden && started.elapsed() < SHOWN {
                let mut message: MSG = std::mem::zeroed();
                while PeekMessageW(&mut message, window, 0, 0, PM_REMOVE) != 0 {
                    DispatchMessageW(&message);
                }
                match LAST.load(Ordering::Relaxed) {
                    NIN_BALLOONUSERCLICK => {
                        let _ = std::process::Command::new(&exe).spawn();
                        break;
                    }
                    NIN_BALLOONTIMEOUT | NIN_BALLOONHIDE => break,
                    _ => std::thread::sleep(Duration::from_millis(100)),
                }
            }
            if added {
                Shell_NotifyIconW(NIM_DELETE, &data);
            }
            if !icon.is_null() {
                DestroyIcon(icon);
            }
            DestroyWindow(window);
            added
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// 알림 영역이 있는 바탕 화면에서만 성공하므로 직접 실행한다. 숨긴 상태로 등록했다가 지워 화면에는 아무것도 나오지 않는다.
        #[test]
        #[ignore]
        fn the_shell_accepts_the_icon() {
            assert!(show("title", "body", true));
        }

        #[test]
        fn long_text_is_cut_at_a_whole_character() {
            let mut into = [0u16; 5];
            fill(&mut into, "가나다라마바");
            assert_eq!(String::from_utf16_lossy(&into), "가나다라\0");
            let mut into = [0u16; 4];
            fill(&mut into, "ab🦀");
            assert_eq!(String::from_utf16_lossy(&into), "ab\0\0", "반쪽 글자를 남기지 않는다.");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_a_few_apps_and_counts_the_rest() {
        let notice = |count: usize| Notice { names: (1..=count).map(|i| format!("App{i}")).collect() };
        assert_eq!(texts(Lang::En, &notice(2)), ("Updates available: 2".into(), "App1, App2".into()));
        assert_eq!(texts(Lang::En, &notice(5)), ("Updates available: 5".into(), "App1, App2, App3 and 2 more".into()));
    }
}
