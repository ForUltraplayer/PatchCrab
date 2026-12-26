//! @file linux.rs
//! @brief `/proc`에서 읽는 프로세스 목록과 신호 보내기

use super::ProcessImage;
use std::collections::HashSet;
use std::fs;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::path::{Path, PathBuf};

/// AppImage가 자기 안의 파일을 연결하거나 풀어 놓는 폴더 이름의 앞부분. `/tmp`나 `TMPDIR`이 가리키는 곳에 만든다.
const APPIMAGE_MOUNTS: [&str; 2] = [".mount_", "appimage_extracted_"];
/// 스크립트의 경로를 찾을 때 보는 인자의 수. 실행 환경에 넘기는 옵션이 스크립트보다 앞에 온다.
const SCRIPT_ARGUMENTS: usize = 24;
/// 설치 폴더 밖의 실행 파일로 도구의 스크립트를 실행하는 프로그램
const INTERPRETERS: [&str; 4] = ["node", "bun", "deno", "python"];

pub fn is_process_elevated() -> bool {
    unsafe { libc::geteuid() == 0 }
}

/// `sudo`나 `pkexec`로 실행했으면 다른 사용자의 폴더를 본다.
pub fn is_other_account() -> bool {
    let own = unsafe { libc::geteuid() };
    ["SUDO_UID", "PKEXEC_UID"].iter().filter_map(|name| std::env::var(name).ok()?.parse::<u32>().ok()).any(|uid| uid != own)
}

/// 명령이 터미널로 질문하고 기다리지 못하게 한다. 터미널에서 앱을 실행했으면 그 터미널을 물려받기 때문이다.
pub fn without_terminal(command: &mut std::process::Command) {
    use std::os::unix::process::CommandExt;
    command.env_remove("TERM");
    // SAFETY: fork와 exec 사이에는 비동기 신호에 안전한 `setsid`만 호출한다.
    unsafe {
        command.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
}

/// AppImage로 실행하면 앱에 든 라이브러리와 자료의 위치가 환경 변수로 들어온다.
/// 배포판의 명령이나 브라우저가 그것을 읽으면 버전이 맞지 않아 실패할 수 있어 빼고 실행한다.
pub fn outside_app_image(command: &mut std::process::Command) {
    let Some(dir) = std::env::var("APPDIR").ok().filter(|dir| dir.starts_with('/')) else { return };
    for (name, value) in without_app_image(&dir, std::env::vars()) {
        match value {
            Some(value) => command.env(name, value),
            None => command.env_remove(name),
        };
    }
}

/// 앱 안을 가리키는 경로를 뺀 값. 남는 것이 없으면 그 변수를 없앤다.
/// 경로가 아니어도 AppImage의 시작 스크립트가 앱의 화면에만 맞게 정한 `GTK_THEME`은 함께 없앤다. 그 전의 값은 알 수 없다.
fn without_app_image(dir: &str, vars: impl Iterator<Item = (String, String)>) -> Vec<(String, Option<String>)> {
    vars.filter_map(|(name, value)| {
        if ["APPDIR", "APPIMAGE", "ARGV0", "OWD", "GTK_THEME"].contains(&name.as_str()) {
            return Some((name, None));
        }
        let kept: Vec<&str> = value.split(':').filter(|part| !Path::new(part).starts_with(dir)).collect();
        let changed = kept.len() != value.split(':').count();
        let kept = Some(kept.join(":")).filter(|kept| !kept.is_empty());
        changed.then_some((name, kept))
    })
    .collect()
}

/// 지금 권한으로 바꿀 수 없는 프로그램인지 확인한다.
/// 위치가 아니라 실제로 쓸 수 있는지를 본다. `/opt`에 있어도 사용자가 소유한 폴더일 수 있다.
/// 파일을 바꾸는 일은 그 파일이 든 폴더에 쓰는 일이므로 폴더도 확인한다.
pub fn needs_root(app: &crate::model::AppEntry) -> bool {
    let exe = app.executable_path.as_deref().and_then(|exe| fs::canonicalize(exe).ok());
    let folder = app.install_location.as_deref().map(PathBuf::from);
    [folder, exe.as_deref().and_then(Path::parent).map(PathBuf::from)]
        .into_iter()
        .flatten()
        .filter(|dir| dir.is_dir())
        .any(|dir| !is_writable(&dir))
}

pub fn is_writable(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    std::ffi::CString::new(path.as_os_str().as_bytes()).is_ok_and(|path| unsafe { libc::access(path.as_ptr(), libc::W_OK) == 0 })
}

/// 프로세스 상태의 이름 뒤 항목들. 이름에는 빈칸과 괄호가 들어갈 수 있어 마지막 `)` 뒤부터 읽는다.
fn stat_fields(stat: &str) -> Option<Vec<&str>> {
    Some(stat.rsplit_once(')')?.1.split_whitespace().collect())
}

fn read_stat(pid: u32) -> Option<String> {
    fs::read_to_string(format!("/proc/{pid}/stat")).ok()
}

/// (프로세스 ID, 부모 프로세스 ID) 목록. 끝났지만 부모가 아직 거두지 않은 프로세스는 뺀다.
pub fn process_ids() -> Vec<(u32, u32)> {
    fs::read_dir("/proc")
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let pid = entry.file_name().to_str()?.parse().ok()?;
            let stat = read_stat(pid)?;
            let fields = stat_fields(&stat)?;
            (!matches!(*fields.first()?, "Z" | "X")).then_some((pid, fields.get(1)?.parse().ok()?))
        })
        .collect()
}

/// 부팅한 뒤 프로세스를 시작한 시각(클록 틱 단위)
pub fn process_started_at(pid: u32) -> Option<u64> {
    stat_fields(&read_stat(pid)?)?.get(19)?.parse().ok()
}

/// 제어하는 터미널이 있는지. 터미널에서 실행한 프로그램은 창으로 다시 열 수 없다.
fn has_terminal(pid: u32) -> bool {
    read_stat(pid).is_some_and(|stat| stat_fields(&stat).and_then(|f| Some(*f.get(4)? != "0")).unwrap_or(true))
}

fn environment(pid: u32) -> Vec<String> {
    let raw = fs::read(format!("/proc/{pid}/environ")).unwrap_or_default();
    raw.split(|b| *b == 0).map(|v| String::from_utf8_lossy(v).into_owned()).collect()
}

pub fn has_window_environment(pid: u32) -> bool {
    !has_terminal(pid)
        && environment(pid).iter().any(|v| ["DISPLAY=", "WAYLAND_DISPLAY="].iter().any(|n| v.strip_prefix(n).is_some_and(|v| !v.is_empty())))
}

/// 실행 파일의 전체 경로. 권한이 없으면 `None`이다. AppImage 안의 프로그램이면 AppImage 파일의 경로를 돌려준다.
pub fn process_image_path(pid: u32) -> Option<String> {
    let link = fs::read_link(format!("/proc/{pid}/exe")).ok()?.to_string_lossy().into_owned();
    // 실행 중에 파일을 바꾸면 이름 뒤에 표시가 붙는다.
    let path = link.strip_suffix(" (deleted)").unwrap_or(&link).to_string();
    if is_in_app_image(&path) {
        return environment(pid).iter().find_map(|v| v.strip_prefix("APPIMAGE=").map(str::to_string)).or(Some(path));
    }
    Some(path)
}

fn is_in_app_image(path: &str) -> bool {
    path.split('/').any(|part| APPIMAGE_MOUNTS.iter().any(|mount| part.starts_with(mount)))
}

/// 경로가 같아도 컨테이너 안의 파일은 이 PC에 설치된 파일이 아니다. 장치와 파일 번호로 구분한다.
/// snap과 bubblewrap은 따로 만든 마운트 공간에서 같은 파일을 실행하므로, 마운트 공간이 다르다는 것만으로는 빼지 않는다.
/// 실행 파일의 정보를 읽지 못하면 `None`이다.
pub fn is_installed_file(pid: u32) -> Option<bool> {
    use std::os::unix::fs::MetadataExt;
    let exe = format!("/proc/{pid}/exe");
    let (link, running) = (fs::read_link(&exe).ok()?, fs::metadata(&exe).ok()?);
    Some(is_same_file(&link.to_string_lossy(), (running.dev(), running.ino())))
}

/// 커널이 알려 준 경로에 있는 파일이 실행 중인 파일(`장치, 파일 번호`)과 같은지 확인한다.
fn is_same_file(link: &str, running: (u64, u64)) -> bool {
    use std::os::unix::fs::MetadataExt;
    if is_in_app_image(link) {
        return true;
    }
    match link.strip_suffix(" (deleted)") {
        // 바뀌기 전의 파일은 번호를 비교할 것이 없어, 설치된 폴더와 같은 장치에 있었는지만 본다.
        Some(old) => Path::new(old).ancestors().skip(1).find_map(|dir| fs::metadata(dir).ok()).is_some_and(|dir| dir.dev() == running.0),
        None => fs::metadata(link).is_ok_and(|file| (file.dev(), file.ino()) == running),
    }
}

fn arguments(pid: u32) -> Option<Vec<String>> {
    let raw = fs::read(format!("/proc/{pid}/cmdline")).ok()?;
    Some(raw.split(|b| *b == 0).filter(|a| !a.is_empty()).map(|a| String::from_utf8_lossy(a).into_owned()).collect())
}

pub fn process_command_line(pid: u32) -> Option<String> {
    arguments(pid).map(|args| args.join(" "))
}

/// 도구를 실행한 스크립트가 설치 폴더에 있는지 확인한다.
/// `bin` 폴더의 링크로 실행하면 명령줄에는 링크의 경로만 있으므로 실제 위치로 바꿔 비교한다.
pub fn runs_script_in(image: &ProcessImage, dir: &str) -> bool {
    let name = super::file_name_of(&image.image_path);
    if !INTERPRETERS.iter().any(|i| name.starts_with(i)) {
        return false;
    }
    let cwd = fs::read_link(format!("/proc/{}/cwd", image.pid)).unwrap_or_default();
    let real = |path: &Path| fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let dir = real(Path::new(dir));
    // uv 도구는 도구 폴더의 `bin/python` 링크로 실행된다. 링크 자체의 위치도 확인해야 한다.
    arguments(image.pid).unwrap_or_default().iter().take(SCRIPT_ARGUMENTS).filter(|a| a.contains('/')).any(|arg| {
        let path: PathBuf = cwd.join(arg);
        path.starts_with(&dir) || real(&path).starts_with(&dir)
    })
}

/// systemd 서비스가 실행한 프로세스. 데스크톱이 실행한 프로그램도 `app-이름.service`가 될 때가 있어 뺀다.
fn is_service_cgroup(cgroup: &str) -> bool {
    cgroup.lines().filter_map(|line| line.splitn(3, ':').nth(2)).any(|path| {
        path.split('/').rfind(|part| part.ends_with(".service") || part.ends_with(".scope")).is_some_and(|unit| {
            unit.ends_with(".service") && !unit.starts_with("app-") && !unit.starts_with("user@")
        })
    })
}

/// 창 관리자나 원격 터미널이 서비스이면 거기에서 연 프로그램도 모두 그 서비스에 묶인다.
/// PatchCrab과 같은 묶음에 있는 프로세스는 사용자가 같은 곳에서 연 프로그램이므로 서비스로 보지 않는다.
pub fn service_process_ids() -> Option<HashSet<u32>> {
    let cgroup = |pid: u32| fs::read_to_string(format!("/proc/{pid}/cgroup")).ok();
    let own = cgroup(std::process::id());
    let is_service = |pid: &u32| cgroup(*pid).is_some_and(|c| is_service_cgroup(&c) && own.as_ref() != Some(&c));
    Some(process_ids().into_iter().map(|(pid, _)| pid).filter(is_service).collect())
}

/// 이 사용자의 프로세스이고 신호를 보낼 권한이 있는지 확인한다. 신호 0은 아무것도 보내지 않는다.
/// root로 실행하면 다른 사용자의 프로세스에도 보낼 수 있어 소유자를 따로 확인한다.
pub fn can_terminate(pid: u32) -> bool {
    is_own_process(pid) && SignalTarget::open(pid).is_some_and(|target| target.send(0))
}

pub fn is_own_process(pid: u32) -> bool {
    process_owner(pid) == Some(unsafe { libc::geteuid() })
}

fn process_owner(pid: u32) -> Option<u32> {
    let status = fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    status.lines().find_map(|line| line.strip_prefix("Uid:"))?.split_whitespace().next()?.parse().ok()
}

/// 신호를 받을 프로세스. 커널이 지원하면 ID 대신 그 프로세스를 가리키는 파일로 보내, ID가 다시 쓰여도 섞이지 않는다.
pub struct SignalTarget {
    pid: i32,
    handle: Option<OwnedFd>,
}

impl SignalTarget {
    /// 0이나 음수는 프로세스 묶음 전체를 뜻하므로 받지 않는다.
    /// 프로세스가 끝났거나 권한이 없거나 열 수 있는 파일 수를 넘겼으면 ID로 보내지 않고 `None`을 돌려준다.
    pub fn open(pid: u32) -> Option<Self> {
        let pid = i32::try_from(pid).ok().filter(|pid| *pid > 1)?;
        let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) };
        // 돌려받은 파일 번호는 여기서만 쓴다.
        let handle = i32::try_from(fd).ok().filter(|fd| *fd >= 0).map(|fd| unsafe { OwnedFd::from_raw_fd(fd) });
        let unsupported = handle.is_none() && std::io::Error::last_os_error().raw_os_error() == Some(libc::ENOSYS);
        (handle.is_some() || unsupported).then_some(Self { pid, handle })
    }

    pub fn send(&self, signal: i32) -> bool {
        match &self.handle {
            Some(fd) => {
                let no_info = std::ptr::null::<libc::siginfo_t>();
                unsafe { libc::syscall(libc::SYS_pidfd_send_signal, fd.as_raw_fd(), signal, no_info, 0) == 0 }
            }
            // pidfd가 없는 오래된 커널
            None => unsafe { libc::kill(self.pid, signal) == 0 },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_do_not_inherit_paths_inside_the_app_image() {
        let vars = [
            ("APPDIR", "/tmp/.mount_AppKeeX"), ("LD_LIBRARY_PATH", "/tmp/.mount_AppKeeX/usr/lib:"), ("GTK_PATH", "/tmp/.mount_AppKeeX/usr/lib/gtk-3.0"),
            ("XDG_DATA_DIRS", "/tmp/.mount_AppKeeX/usr/share:/usr/share"), ("PATH", "/usr/bin:/bin"), ("LANG", "ko_KR.UTF-8"), ("GTK_THEME", "Adwaita:light"),
        ];
        let changed = without_app_image("/tmp/.mount_AppKeeX", vars.map(|(n, v)| (n.to_string(), v.to_string())).into_iter());
        let expected = [("APPDIR", None), ("LD_LIBRARY_PATH", None), ("GTK_PATH", None), ("XDG_DATA_DIRS", Some("/usr/share")), ("GTK_THEME", None)];
        assert_eq!(changed, expected.map(|(n, v)| (n.to_string(), v.map(str::to_string))));
    }

    #[test]
    fn reads_fields_after_a_name_with_spaces_and_parentheses() {
        let stat = "42 (my (odd) app) S 7 42 42 0 -1 4194304 1 0 0 0 0 0 0 0 20 0 1 0 98765 0 0";
        let fields = stat_fields(stat).unwrap();
        assert_eq!((fields[0], fields[1], fields[4], fields[19]), ("S", "7", "0", "98765"));
        assert!(process_ids().iter().any(|(pid, _)| *pid == std::process::id()));
        assert!(process_started_at(std::process::id()).is_some());
    }

    #[test]
    fn tells_services_from_programs_the_desktop_started() {
        assert!(is_service_cgroup("0::/system.slice/nginx.service\n"));
        assert!(is_service_cgroup("0::/user.slice/user-1000.slice/user@1000.service/app.slice/syncthing.service"));
        for app in [
            "0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-gnome-obsidian-4242.scope",
            "0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-obsidian@0f1e.service",
            "0::/user.slice/user-1000.slice/session-3.scope",
            "0::/init.scope",
            "0::/",
        ] {
            assert!(!is_service_cgroup(app), "{app}");
        }
    }

    #[test]
    fn never_signals_a_group_of_processes() {
        assert!([0, 1, u32::MAX].iter().all(|pid| SignalTarget::open(*pid).is_none()));
        assert!(can_terminate(std::process::id()));
        // 이 사용자의 것이 아닌 프로세스는 신호를 보낼 수 있어도 닫지 않는다.
        assert_eq!(process_owner(1), Some(0));
    }

    #[test]
    fn finds_app_images_wherever_they_are_mounted() {
        assert!(is_in_app_image("/tmp/.mount_SampleAbC/usr/bin/sample"));
        assert!(is_in_app_image("/home/user/scratch/appimage_extracted_0f1e/usr/bin/sample"));
        assert!(!is_in_app_image("/opt/sample/bin/sample"));
    }

    #[test]
    fn a_file_with_the_same_path_elsewhere_is_not_the_installed_one() {
        use std::os::unix::fs::MetadataExt;
        assert_eq!(is_installed_file(std::process::id()), Some(true));
        assert_eq!(is_installed_file(u32::MAX), None);

        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("sample").to_string_lossy().into_owned();
        fs::write(&path, "").unwrap();
        let file = fs::metadata(&path).unwrap();
        let (dev, ino) = (file.dev(), file.ino());
        assert!(is_same_file(&path, (dev, ino)));
        assert!(!is_same_file(&path, (dev, ino + 1)));
        assert!(!is_same_file(&path, (dev + 1, ino)));
        // 바뀌기 전의 파일은 파일 번호가 달라도 같은 장치에 있었으면 이 프로그램이다.
        let replaced = format!("{path} (deleted)");
        assert!(is_same_file(&replaced, (dev, ino + 1)));
        assert!(!is_same_file(&replaced, (dev + 1, ino)));
    }

    #[test]
    fn signals_only_processes_that_can_be_held() {
        let mut child = std::process::Command::new("true").spawn().unwrap();
        let pid = child.id();
        child.wait().unwrap();
        assert!(SignalTarget::open(pid).is_none(), "끝난 프로세스");
        assert!(SignalTarget::open(0).is_none());
        assert!(SignalTarget::open(std::process::id()).is_some_and(|own| own.send(0)));
    }
}
