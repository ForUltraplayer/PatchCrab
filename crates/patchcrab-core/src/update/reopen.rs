//! @file reopen.rs
//! @brief 업데이트하려고 닫은 프로그램을 다시 여는 방법. 자동으로 열지 않고 사용자가 단추를 눌렀을 때만 엶

use crate::detect::pe_version::is_helper_exe;
use crate::detect::program;
#[cfg(windows)]
use crate::state::normalize_exe_path_key;
use crate::state::{AppPaths, InventoryStore};
use crate::update::running::{RunningProcess, RunningScope};
use crate::update::sys;
use crate::{PatchCrabError, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReopenTarget {
    /// 실행 파일이나 시작 프로그램 폴더의 바로 가기
    pub path: String,
    /// 자동 시작에 등록된 인자
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub args: String,
}

impl ReopenTarget {
    /// 터미널에 붙여 넣을 명령
    pub fn command(&self) -> String {
        format!("\"{}\" {}", self.path, self.args).trim_end().to_string()
    }
}

/// 닫기 전에 실행 중이던 `processes`로 다시 열 대상을 정한다. 확실하지 않으면 `None`이다.
pub(crate) fn find(
    scope: &RunningScope<'_>,
    processes: &[RunningProcess],
    windowed: &dyn Fn(&RunningProcess) -> bool,
) -> Option<ReopenTarget> {
    let shown = processes.iter().find(|p| windowed(p));
    #[cfg(windows)]
    {
        let commands = scope.program_dir().map(|dir| crate::uninstall::start_commands(&dir)).unwrap_or_default();
        choose(&commands, shown, scope.app.executable_path.as_deref(), processes)
    }
    #[cfg(not(windows))]
    {
        let _ = scope;
        shown.map(|p| ReopenTarget { path: p.path.clone(), args: String::new() })
    }
}

/// 자동 시작에 등록된 명령, 창이 있던 실행 파일, 등록된 실행 파일, 창을 쓰는 실행 파일 차례로 고른다.
/// 트레이에만 있던 프로그램은 창이 없어 뒤의 두 가지로 정해진다.
#[cfg(windows)]
fn choose(
    commands: &[crate::uninstall::StartCommand],
    shown: Option<&RunningProcess>,
    registered_exe: Option<&str>,
    processes: &[RunningProcess],
) -> Option<ReopenTarget> {
    let key = normalize_exe_path_key;
    let is_closed = |path: &Path| processes.iter().any(|p| key(&p.path) == key(&path.to_string_lossy()));
    if let Some(command) = commands.iter().find(|c| is_closed(&c.path)).or(commands.first()) {
        return Some(ReopenTarget { path: command.path.to_string_lossy().into_owned(), args: command.args.clone() });
    }
    let main = registered_exe.filter(|p| !is_helper_exe(Path::new(p))).map(key);
    let drawing = || processes.iter().filter(|p| draws_windows(&p.path));
    let process = shown.or_else(|| drawing().find(|p| Some(key(&p.path)) == main)).or_else(|| drawing().next())?;
    Some(ReopenTarget { path: process.path.clone(), args: String::new() })
}

/// 콘솔 프로그램은 다른 프로그램이나 터미널이 실행한 것이라 그것만 다시 열어도 소용이 없다.
#[cfg(windows)]
fn draws_windows(path: &str) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    const WINDOWS_GUI: u16 = 2;
    let read = || -> std::io::Result<u16> {
        let mut file = std::fs::File::open(path)?;
        let (mut offset, mut subsystem) = ([0u8; 4], [0u8; 2]);
        file.seek(SeekFrom::Start(0x3c))?;
        file.read_exact(&mut offset)?;
        // PE 서명 4바이트, 파일 헤더 20바이트 다음의 선택 헤더에서 68바이트 뒤이다. 32비트와 64비트가 같다.
        file.seek(SeekFrom::Start(u64::from(u32::from_le_bytes(offset)) + 4 + 20 + 68))?;
        file.read_exact(&mut subsystem)?;
        Ok(u16::from_le_bytes(subsystem))
    };
    read().is_ok_and(|subsystem| subsystem == WINDOWS_GUI)
}

/// 닫았던 프로그램을 연다. 업데이트로 실행 파일의 위치가 바뀌었으면 다시 읽은 목록의 위치를 쓴다.
/// Windows에서는 PatchCrab이 관리자 권한이어도 프로그램은 일반 권한으로 실행한다.
/// Linux에는 그런 방법이 없어, PatchCrab을 관리자 권한으로 실행했으면 열지 않는다.
pub fn open(paths: &AppPaths, app_id: &str, saved: &ReopenTarget) -> Result<()> {
    let app = InventoryStore::new(paths.inventory_path())
        .load()
        .ok()
        .flatten()
        .and_then(|s| s.apps.into_iter().find(|a| a.id == app_id));
    #[cfg(windows)]
    if let Some(folder) = app.as_ref().and_then(|a| a.install_location.as_deref())
        && let Some(id) = store_app_id(Path::new(folder), Path::new(&saved.path))
    {
        return explore(&format!(r"shell:AppsFolder\{id}"));
    }
    let path = PathBuf::from(&saved.path);
    let is_link = cfg!(windows) && path.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk")) && path.is_file();
    let runnable = |path: &Path| program::is_program_file(path) && (cfg!(windows) || !sys::is_process_elevated());
    let moved = || {
        let path = PathBuf::from(app?.executable_path?);
        (!is_helper_exe(&path)).then_some(path)
    };
    let (program, args) = if is_link || runnable(&path) {
        (path, saved.args.as_str())
    } else {
        let moved = moved().filter(|p| runnable(p)).ok_or_else(|| PatchCrabError::InvalidInput(msg!(ReopenFailed)))?;
        // 실행 파일의 이름이 바뀌었으면 이전 명령의 인자가 맞지 않을 수 있다.
        let same_name = moved.file_name().map(|n| n.to_ascii_lowercase()) == path.file_name().map(|n| n.to_ascii_lowercase());
        (moved, if same_name { saved.args.as_str() } else { "" })
    };
    #[cfg(windows)]
    {
        // `explorer.exe`로 열면 일반 권한으로 실행되지만 인자를 넘길 수 없다.
        if !args.is_empty() {
            // `Update.exe --processStart 앱.exe`처럼 인자가 없으면 아무 일도 하지 않는 명령이 있어, 인자를 빼고 열지 않는다.
            return if sys::spawn_without_admin(&program, args) {
                Ok(())
            } else {
                Err(PatchCrabError::InvalidInput(msg!(ReopenNotStarted, command = saved.command())))
            };
        }
        explore(&program.to_string_lossy())
    }
    #[cfg(not(windows))]
    {
        use std::process::Stdio;
        let _ = args;
        let mut command = std::process::Command::new(&program);
        command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        sys::outside_app_image(&mut command);
        // PatchCrab을 닫아도 함께 끝나지 않게 한다.
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        let mut child = command.spawn()?;
        std::thread::spawn(move || child.wait());
        Ok(())
    }
}

#[cfg(windows)]
fn explore(target: &str) -> Result<()> {
    let explorer = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_default().join("explorer.exe");
    let mut command = std::process::Command::new(explorer);
    // 경로에 쉼표가 있으면 나누어 읽으므로 항상 따옴표로 묶는다.
    std::os::windows::process::CommandExt::raw_arg(&mut command, format!("\"{target}\""));
    command.spawn()?;
    Ok(())
}

/// MSIX로 설치한 프로그램의 실행 ID(`패키지 계열 이름!앱 ID`). 폴더 이름에 버전이 들어 있어 업데이트하면 위치가 바뀐다.
/// `closed`와 파일 이름이 같은 앱을 고르고, 앱이 하나뿐이면 그것을 쓴다.
#[cfg(windows)]
fn store_app_id(folder: &Path, closed: &Path) -> Option<String> {
    let name = folder.file_name()?.to_str()?;
    let parent = folder.parent()?.file_name()?.to_str()?;
    let family = format!("{}_{}", name.split('_').next()?, name.rsplit('_').next()?);
    if !parent.eq_ignore_ascii_case("WindowsApps") || !name.contains("__") {
        return None;
    }
    let manifest = std::fs::read_to_string(folder.join("AppxManifest.xml")).ok()?;
    let attribute = |tag: &str, key: &str| {
        let (_, rest) = tag.split_once(&format!(" {key}=\""))?;
        Some(rest.split_once('"')?.0.to_string())
    };
    let apps: Vec<(String, String)> = manifest
        .split("<Application")
        .skip(1)
        // `<Applications>`와 구분한다.
        .filter(|part| part.starts_with(char::is_whitespace))
        .filter_map(|part| {
            let tag = format!(" {}", part.split_once('>')?.0.replace(['\r', '\n', '\t'], " "));
            Some((attribute(&tag, "Id")?, attribute(&tag, "Executable").unwrap_or_default()))
        })
        .collect();
    let file = |path: &Path| path.file_name().map(|n| n.to_string_lossy().to_lowercase());
    let found = apps.iter().find(|(_, exe)| file(Path::new(exe)) == file(closed)).or(match apps.as_slice() {
        [only] => Some(only),
        _ => None,
    })?;
    Some(format!("{family}!{}", found.0))
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn finds_the_app_id_in_the_folder_of_the_new_version() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("WindowsApps").join("Sample.App_2.0.0.0_x64__abcdefgh12345");
        std::fs::create_dir_all(&folder).unwrap();
        let write = |apps: &str| std::fs::write(folder.join("AppxManifest.xml"), format!("<Package><Applications>{apps}</Applications></Package>")).unwrap();
        let find = |exe: &str| store_app_id(&folder, Path::new(exe));
        let old = r"C:\Program Files\WindowsApps\Sample.App_1.0.0.0_x64__abcdefgh12345\app\Sample.exe";
        write("<Application\n Id=\"Main\" Executable=\"app\\Sample.exe\" EntryPoint=\"x\">");
        assert_eq!(find(old).as_deref(), Some("Sample.App_abcdefgh12345!Main"));
        write("<Application Id=\"Main\"\r\n  Executable=\"app\\Sample.exe\">\n<Application Id=\"Tool\" Executable=\"app\\tool.exe\">");
        assert_eq!(find(old).as_deref(), Some("Sample.App_abcdefgh12345!Main"));
        assert_eq!(find(r"C:\x\tool.exe").as_deref(), Some("Sample.App_abcdefgh12345!Tool"));
        assert_eq!(find(r"C:\x\other.exe"), None);
        write("<Application Id=\"Only\" Executable=\"app\\renamed.exe\">");
        assert_eq!(find(old).as_deref(), Some("Sample.App_abcdefgh12345!Only"));
        assert_eq!(store_app_id(dir.path(), Path::new(old)), None);
    }

    /// `Update.exe --processStart 앱.exe`를 인자 없이 실행하면 아무 일도 하지 않는데 열었다고 알렸다.
    #[test]
    fn a_command_that_cannot_be_started_is_reported_with_its_arguments() {
        let dir = tempfile::tempdir().unwrap();
        let broken = dir.path().join("Update.exe");
        std::fs::write(&broken, "x").unwrap();
        let saved = ReopenTarget { path: broken.to_string_lossy().into(), args: "--processStart app.exe".into() };
        let error = open(&AppPaths::from_root(dir.path().join("data")), "sample", &saved).unwrap_err();
        assert_eq!(error.message(), PatchCrabError::InvalidInput(msg!(ReopenNotStarted, command = saved.command())).message());
    }

    #[test]
    fn prefers_the_registered_command_with_its_arguments() {
        let process = |path: &str| RunningProcess {
            pid: 1,
            started_at: None,
            name: String::new(),
            path: path.into(),
            started_by: None,
            close_block: None,
        };
        let (explorer, ping) = (r"C:\Windows\explorer.exe", r"C:\Windows\System32\ping.exe");
        let running = [process(ping), process(explorer)];
        let command = |path: &str, args: &str| crate::uninstall::StartCommand { path: path.into(), args: args.into() };
        let chosen = |commands: &[_], shown, main| choose(commands, shown, main, &running).map(|t| t.command());
        let commands = [command(r"C:\Sample\updater.exe", "--start"), command(&explorer.to_uppercase(), "--tray")];
        assert_eq!(chosen(&commands, Some(&running[0]), None), Some(format!("\"{}\" --tray", explorer.to_uppercase())));
        // 실행 중이던 파일은 아니어도 이 프로그램을 시작하는 명령이다.
        assert_eq!(chosen(&commands[..1], None, None).as_deref(), Some(r#""C:\Sample\updater.exe" --start"#));
        assert_eq!(chosen(&[], Some(&running[0]), None), Some(format!("\"{ping}\"")));
        // 트레이에만 있던 프로그램. 콘솔 프로그램은 고르지 않는다.
        assert_eq!(chosen(&[], None, Some(ping)), Some(format!("\"{explorer}\"")));
        assert_eq!(choose(&[], None, Some(ping), &running[..1]), None);
    }

    #[test]
    fn tells_a_window_program_from_a_console_program() {
        assert!(draws_windows(r"C:\Windows\explorer.exe"));
        assert!(!draws_windows(r"C:\Windows\System32\ping.exe") && !draws_windows(r"C:\none.exe"));
        let target = ReopenTarget { path: r"C:\Sample App\sample.exe".into(), args: "--tray".into() };
        assert_eq!(target.command(), r#""C:\Sample App\sample.exe" --tray"#);
    }
}
