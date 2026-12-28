//! @file winget_watch.rs
//! @brief winget이 실행되는 동안 로그와 출력으로 단계 · 받은 크기 · 느린 다운로드를 알아냄
//!
//! 최근 winget은 출력이 콘솔이 아니면 진행 막대를 그리지 않는다(winget-cli `ExecutionReporter.cpp`). 그래서 단계는 winget이 바로 적는
//! 로그로 정하고, 받은 크기는 받는 방법에 따라 다른 곳에서 읽는다. 진행 막대를 그리는 버전이면 출력의 값을 먼저 쓴다.
//!
//! - 배달 최적화: `Get-DeliveryOptimizationStatus`. 받는 파일은 처음부터 전체 크기로 만들어질 수 있어 크기를 믿지 않는다.
//! - WinINet: 받는 파일의 크기. 전체 크기는 배달 최적화에서 이미 알았거나 서버에 물어 안다.
//!
//! 어느 것도 읽지 못하면 크기를 모르는 채로 둔다. 업데이트의 결과에는 영향을 주지 않는다.

use crate::diagnostics::winget_log::Before;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

/// 이 시간 동안 [`GROWTH`]만큼도 받지 못하면 느린 것으로 알린다. winget은 60초 동안 하나도 받지 못해야 다른 방법으로 바꾼다.
const SLOW_AFTER: Duration = Duration::from_secs(30);
/// 조금씩 새어 들어오는 데이터를 진행으로 보지 않는 크기. 30초에 이만큼이면 초당 약 9KB이다.
const GROWTH: u64 = 256 * 1024;
const LOG_SEARCH: Duration = Duration::from_millis(500);

static BYTES_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(\d+(?:\.\d+)?) ?(B|KB|MB|GB|TB) / +(\d+(?:\.\d+)?) ?(B|KB|MB|GB|TB)").unwrap()
});

/// winget이 설치 파일을 받는 방법
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Downloader {
    DeliveryOptimization,
    Wininet,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transfer {
    pub url: String,
    pub file: PathBuf,
    pub downloader: Downloader,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Received {
    pub bytes: u64,
    pub total: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// 패키지를 찾는 중
    Preparing,
    /// 진행 막대로만 알았으면 주소와 방법을 모른다.
    Downloading(Option<Transfer>),
    /// 해시 확인부터 설치가 끝날 때까지. 여기부터는 멈추지 않는다.
    Installing,
}

/// winget 로그를 한 줄씩 읽어 단계를 정한다.
#[derive(Debug)]
struct LogSteps {
    /// 설치 파일을 받을 자리. 목록과 패키지 정보를 받는 줄에는 이것이 먼저 나오지 않는다.
    target: Option<PathBuf>,
    step: Step,
}

impl LogSteps {
    fn read(&mut self, line: &str) {
        let after = |mark: &str| line.split_once(mark).map(|(_, rest)| rest.trim());
        if let Some(path) = after("Generated temp download path: ") {
            self.target = Some(PathBuf::from(path));
            return;
        }
        let started = after("DeliveryOptimization downloading from url: ")
            .map(|url| (url, Downloader::DeliveryOptimization))
            .or_else(|| after("WinINet downloading from url: ").map(|url| (url, Downloader::Wininet)));
        if let (Some((url, downloader)), Some(file)) = (started, &self.target) {
            self.step = Step::Downloading(Some(Transfer { url: url.to_string(), file: file.clone(), downloader }));
            return;
        }
        let received = self.target.is_some() && line.contains("Download completed.");
        // 스토어 형식(MSIX)은 받으면서 설치하므로 받는 단계로 보지 않는다.
        let installing = ["Installer hash verified", "Will use existing installer", "Installer args:", "] Starting: '", "] Starting StagePackage", "] Starting AddPackage", "] Starting RequestAddPackage"];
        if received || installing.iter().any(|mark| line.contains(mark)) {
            self.target = None;
            self.step = Step::Installing;
        }
    }
}

/// 이 명령의 로그를 찾아 새로 적힌 줄만 읽는다.
struct LogTail<'a> {
    before: &'a Before,
    package_id: &'a str,
    path: Option<PathBuf>,
    searched: Option<Instant>,
    read_to: u64,
    /// 쓰는 중인 마지막 줄
    rest: Vec<u8>,
    steps: LogSteps,
}

impl LogTail<'_> {
    /// 로그를 찾지 못했으면 `None`이다.
    fn step(&mut self) -> Option<&Step> {
        if self.path.is_none() && self.searched.is_none_or(|at| at.elapsed() >= LOG_SEARCH) {
            self.searched = Some(Instant::now());
            self.path = self.before.find("upgrade", self.package_id);
        }
        let mut new = Vec::new();
        let mut file = File::open(self.path.as_ref()?).ok()?;
        file.seek(SeekFrom::Start(self.read_to)).ok()?;
        self.read_to += file.read_to_end(&mut new).ok()? as u64;
        self.rest.extend(new);
        if let Some(end) = self.rest.iter().rposition(|b| *b == b'\n') {
            let lines: Vec<u8> = self.rest.drain(..=end).collect();
            String::from_utf8_lossy(&lines).lines().for_each(|line| self.steps.read(line));
        }
        Some(&self.steps.step)
    }
}

/// 출력의 마지막 진행 막대. `  ██████▒▒▒▒  1.00 MB / 5.00 MB`
fn printed_bytes(output: &str) -> Option<Received> {
    let last = BYTES_RE.captures_iter(output).last()?;
    let bytes = |number: usize, unit: usize| {
        let power = ["B", "KB", "MB", "GB", "TB"].iter().position(|u| *u == &last[unit])? as i32;
        Some((last[number].parse::<f64>().ok()? * 1024f64.powi(power)) as u64)
    };
    Some(Received { bytes: bytes(1, 2)?, total: bytes(3, 4) })
}

/// 로그를 찾지 못했을 때 출력만으로 정한 단계. 근거가 없으면 `None`이다.
fn printed_step(output: &str) -> Option<Step> {
    let installing = ["Successfully verified installer hash", "Starting package install"];
    if installing.iter().any(|mark| output.contains(mark)) {
        return Some(Step::Installing);
    }
    printed_bytes(output).map(|_| Step::Downloading(None))
}

/// 받은 크기가 늘지 않는 시간을 잰다.
#[derive(Debug, Default)]
struct Stall {
    /// 마지막으로 충분히 늘어난 때와 그때의 크기
    grew: Option<(Instant, u64)>,
}

impl Stall {
    fn since_growth(&mut self, bytes: u64, now: Instant) -> Duration {
        match self.grew {
            Some((at, before)) if (before..before + GROWTH).contains(&bytes) => now.duration_since(at),
            _ => {
                self.grew = Some((now, bytes));
                Duration::ZERO
            }
        }
    }
}

/// 받는 중인 파일의 크기를 읽는 방법. 시험에서는 정한 값을 돌려준다.
pub type ReadTransfer = Arc<dyn Fn(&Transfer) -> Option<Received> + Send + Sync>;

/// 화면에 알릴 지금 상태
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reading {
    /// 로그도 출력도 읽지 못했으면 `None`이다.
    pub step: Option<Step>,
    pub received: Option<Received>,
    /// 거의 받지 못한 채 지난 시간. 느리다고 볼 만큼 길어졌을 때만 있다.
    pub stalled: Option<Duration>,
}

impl Reading {
    /// 지금 winget을 끝내도 설치된 것이 바뀌지 않는지. 받는 중인 것을 확인했을 때만 참이다.
    pub fn can_cancel(&self) -> bool {
        matches!(self.step, Some(Step::Downloading(_)))
    }

    pub fn downloader(&self) -> Option<Downloader> {
        match &self.step {
            Some(Step::Downloading(Some(transfer))) => Some(transfer.downloader),
            _ => None,
        }
    }
}

/// 실행 중인 winget 하나를 지켜본다.
pub struct WingetWatch<'a> {
    log: LogTail<'a>,
    read: Option<ReadTransfer>,
    slow_after: Duration,
    system: SystemSizes,
    transfer: Option<Transfer>,
    stall: Stall,
}

impl<'a> WingetWatch<'a> {
    /// `read`와 `slow_after`는 시험에서만 정한다.
    pub fn new(before: &'a Before, package_id: &'a str, read: Option<ReadTransfer>, slow_after: Option<Duration>) -> Self {
        let steps = LogSteps { target: None, step: Step::Preparing };
        Self {
            log: LogTail { before, package_id, path: None, searched: None, read_to: 0, rest: Vec::new(), steps },
            read,
            slow_after: slow_after.unwrap_or(SLOW_AFTER),
            system: SystemSizes::default(),
            transfer: None,
            stall: Stall::default(),
        }
    }

    /// `output`은 지금까지의 출력 전체이다.
    pub fn read(&mut self, output: &str) -> Reading {
        let step = self.log.step().cloned().or_else(|| printed_step(output));
        let Some(Step::Downloading(transfer)) = &step else {
            self.system.stop();
            return Reading { step, received: None, stalled: None };
        };
        if *transfer != self.transfer {
            self.transfer = transfer.clone();
            self.stall = Stall::default();
        }
        let received = printed_bytes(output).or_else(|| {
            let transfer = transfer.as_ref()?;
            match &self.read {
                Some(read) => read(transfer),
                None => self.system.read(transfer),
            }
        });
        let stalled = received
            .map(|r| self.stall.since_growth(r.bytes, Instant::now()))
            .filter(|elapsed| *elapsed >= self.slow_after);
        Reading { step, received, stalled }
    }
}

/// 이 PC에서 실제로 받은 크기를 읽는다.
#[derive(Default)]
struct SystemSizes {
    optimization: Option<optimization::Status>,
    /// 파일마다 한 번만 묻는다.
    total: Option<(String, Arc<Mutex<Option<u64>>>)>,
}

impl SystemSizes {
    fn read(&mut self, transfer: &Transfer) -> Option<Received> {
        match transfer.downloader {
            Downloader::DeliveryOptimization => {
                let status = self.optimization.get_or_insert_with(|| optimization::Status::watch(&transfer.url));
                let received = status.latest();
                if let Some(total) = received.and_then(|r| r.total) {
                    self.total = Some((transfer.url.clone(), Arc::new(Mutex::new(Some(total)))));
                }
                received
            }
            Downloader::Wininet => {
                self.optimization = None;
                Some(Received { bytes: open_length(&transfer.file)?, total: self.total_of(&transfer.url) })
            }
        }
    }

    fn total_of(&mut self, url: &str) -> Option<u64> {
        if self.total.as_ref().is_none_or(|(known, _)| known != url) {
            let found = Arc::new(Mutex::new(None));
            tokio::spawn(ask_length(url.to_string(), found.clone()));
            self.total = Some((url.to_string(), found));
        }
        self.total.as_ref().and_then(|(_, total)| *total.lock().unwrap_or_else(|e| e.into_inner()))
    }

    fn stop(&mut self) {
        self.optimization = None;
    }
}

/// 쓰는 중인 파일의 크기는 폴더 정보에 늦게 반영되므로 파일을 열어서 읽는다.
fn open_length(path: &Path) -> Option<u64> {
    File::open(path).ok()?.metadata().ok().map(|m| m.len())
}

/// winget이 받는 주소에 크기만 묻는다. 답하지 않는 서버가 있으며, 그때는 전체 크기 없이 받은 크기만 보여 준다.
async fn ask_length(url: String, found: Arc<Mutex<Option<u64>>>) {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::limited(5))
        .https_only(true)
        .build();
    let Ok(client) = client else { return };
    let request = client.head(&url).header(reqwest::header::USER_AGENT, crate::product::USER_AGENT);
    let Ok(response) = request.send().await else { return };
    let length = response.headers().get(reqwest::header::CONTENT_LENGTH).and_then(|v| v.to_str().ok()?.parse().ok());
    *found.lock().unwrap_or_else(|e| e.into_inner()) = length.filter(|n| *n > 0 && response.status().is_success());
}

#[cfg_attr(not(windows), allow(dead_code))]
mod optimization {
    //! 배달 최적화의 상태. 실행하는 데 1초쯤 걸리는 PowerShell을 매번 띄우지 않고, 하나가 되풀이해 읽어 한 줄씩 적게 한다.

    use super::Received;
    use serde::Deserialize;
    use std::sync::{Arc, Mutex};

    #[derive(Deserialize)]
    pub(super) struct Entry {
        url: String,
        size: u64,
        received: u64,
    }

    /// 주소가 같은 항목을 쓰고, 다른 주소로 넘어가 받는 중이면 파일 이름이 같은 항목이 하나뿐일 때만 쓴다.
    pub(super) fn pick(entries: &[Entry], url: &str) -> Option<Received> {
        let file = |url: &str| url.split(['?', '#']).next()?.rsplit('/').next().map(str::to_ascii_lowercase).filter(|f| !f.is_empty());
        let received = |e: &Entry| Received { bytes: e.received, total: Some(e.size).filter(|n| *n > 0) };
        if let Some(same) = entries.iter().find(|e| e.url.eq_ignore_ascii_case(url)) {
            return Some(received(same));
        }
        let wanted = file(url)?;
        match entries.iter().filter(|e| file(&e.url).as_ref() == Some(&wanted)).collect::<Vec<_>>().as_slice() {
            [only] => Some(received(only)),
            _ => None,
        }
    }

    /// 값이 사라지면 PowerShell도 끝낸다.
    pub(super) struct Status {
        latest: Arc<Mutex<Option<Received>>>,
        #[cfg(windows)]
        _process: Option<tokio::process::Child>,
    }

    impl Status {
        pub(super) fn latest(&self) -> Option<Received> {
            *self.latest.lock().unwrap_or_else(|e| e.into_inner())
        }

        #[cfg(not(windows))]
        pub(super) fn watch(_url: &str) -> Self {
            Self { latest: Arc::default() }
        }

        #[cfg(windows)]
        pub(super) fn watch(url: &str) -> Self {
            use std::process::Stdio;
            use tokio::io::{AsyncBufReadExt, BufReader};
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            // PatchCrab이 도중에 꺼져도 남지 않도록, 부모가 없어지거나 출력을 받을 곳이 없어지면 스스로 끝난다.
            const SCRIPT: &str = "$ErrorActionPreference='Stop'; [Console]::OutputEncoding=[Text.UTF8Encoding]::new($false); \
                while (Get-Process -Id $env:PATCHCRAB_PARENT -ErrorAction SilentlyContinue) { \
                $all=@(Get-DeliveryOptimizationStatus | ForEach-Object { @{url=[string]$_.SourceURL;size=[uint64]$_.FileSize;received=[uint64]$_.TotalBytesDownloaded} }); \
                [Console]::Out.WriteLine((ConvertTo-Json -Compress -InputObject $all)); Start-Sleep -Seconds 1 }";
            let latest: Arc<Mutex<Option<Received>>> = Arc::default();
            let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
            let started = tokio::process::Command::new(format!(r"{root}\System32\WindowsPowerShell\v1.0\powershell.exe"))
                .args(["-NoProfile", "-NonInteractive", "-Command", SCRIPT])
                .env("PATCHCRAB_PARENT", std::process::id().to_string())
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .creation_flags(CREATE_NO_WINDOW)
                .kill_on_drop(true)
                .spawn();
            let mut process = started.ok();
            if let Some(stdout) = process.as_mut().and_then(|p| p.stdout.take()) {
                let (latest, url) = (latest.clone(), url.to_string());
                tokio::spawn(async move {
                    let mut lines = BufReader::new(stdout).lines();
                    while let Ok(Some(line)) = lines.next_line().await {
                        let found = serde_json::from_str::<Vec<Entry>>(&line).ok().and_then(|all| pick(&all, &url));
                        *latest.lock().unwrap_or_else(|e| e.into_inner()) = found;
                    }
                });
            }
            Self { latest, _process: process }
        }
    }

    #[cfg(test)]
    pub(super) fn entry(url: &str, size: u64, received: u64) -> Entry {
        Entry { url: url.into(), size, received }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 실제 로그(2026-12-26, winget 1.30.320)에서 사용자 이름만 바꿨다. 배달 최적화가 60초 동안 받지 못해 WinINet으로 넘어갔다.
    const FELL_BACK: &str = r"2026-12-26 05:02:04.400 <I> [CORE] WinINet downloading from url: https://cdn.winget.microsoft.com/cache/source2.msix
2026-12-26 05:02:04.450 <I> [CORE] Download completed.
2026-12-26 05:02:04.936 <I> [CLI ] Manifest fields: Name [Go Programming Language], Version [1.27.5]
2026-12-26 05:02:04.945 <I> [CLI ] Generated temp download path: C:\Users\X\AppData\Local\Temp\WinGet\GoLang.Go.1.27.5\aa4c
2026-12-26 05:02:04.945 <I> [CORE] Downloading to path: C:\Users\X\AppData\Local\Temp\WinGet\GoLang.Go.1.27.5\aa4c
2026-12-26 05:02:04.946 <I> [CORE] DeliveryOptimization downloading from url: https://go.dev/dl/go1.27.5.windows-amd64.msi
2026-12-26 05:03:04.962 <E> [FAIL] DODownloader.cpp(339)\WindowsPackageManager.dll: Exception(1) tid(a660) 80D02002
2026-12-26 05:03:04.975 <I> [CORE] WinINet downloading from url: https://go.dev/dl/go1.27.5.windows-amd64.msi
2026-12-26 05:03:07.730 <I> [CORE] Download completed.
2026-12-26 05:03:07.814 <I> [CLI ] Installer hash verified
2026-12-26 05:03:07.937 <I> [CLI ] Starting: 'C:\Users\X\AppData\Local\Temp\WinGet\GoLang.Go.1.27.5\go1.27.5.windows-amd64.msi' with arguments '/passive'";

    fn steps(log: &str) -> Vec<String> {
        let mut steps = LogSteps { target: None, step: Step::Preparing };
        let mut seen = Vec::new();
        for line in log.lines() {
            steps.read(line);
            let name = match &steps.step {
                Step::Preparing => "preparing".to_string(),
                Step::Downloading(transfer) => format!("{:?}", transfer.as_ref().unwrap().downloader),
                Step::Installing => "installing".to_string(),
            };
            if seen.last() != Some(&name) {
                seen.push(name);
            }
        }
        seen
    }

    #[test]
    fn reads_the_steps_from_a_real_log() {
        // 목록(source2.msix)을 받는 줄은 설치 파일을 받는 것으로 보지 않는다.
        assert_eq!(steps(FELL_BACK), ["preparing", "DeliveryOptimization", "Wininet", "installing"]);
        // 스토어 형식은 받으면서 설치해 도중에 멈출 수 없다.
        let msix = "1 <I> [CLI ] Installer hash verified\n2 <I> [CORE] Starting StagePackageAsync operation #0: https://a.test/x.msix";
        assert_eq!(steps(msix), ["installing"]);
        let kept = "1 <I> [CLI ] Existing installer file hash matches. Will use existing installer.";
        assert_eq!(steps(kept), ["installing"]);
    }

    #[test]
    fn reads_the_last_progress_bar_in_winget_units() {
        let bar = "\r  ██████▒▒▒▒  1.00 MB / 5.00 MB\r  ███████▒▒▒   114 MB /  514 MB";
        assert_eq!(printed_bytes(bar), Some(Received { bytes: 114 * 1024 * 1024, total: Some(514 * 1024 * 1024) }));
        assert_eq!(printed_bytes("\r  █▒  1024 B / 1.50 KB"), Some(Received { bytes: 1024, total: Some(1536) }));
        assert_eq!(printed_bytes("Version 5.0 / 6.0"), None);
        assert_eq!(printed_step("Found Sample [Acme.Sample] Version 2.0\r\n"), None);
        assert_eq!(printed_step(bar), Some(Step::Downloading(None)));
        assert_eq!(printed_step(&format!("{bar}\nSuccessfully verified installer hash")), Some(Step::Installing));
    }

    #[test]
    fn a_trickle_counts_as_stalled_and_real_growth_does_not() {
        let (mut stall, start) = (Stall::default(), Instant::now());
        let mut at = |secs: u64, bytes: u64| stall.since_growth(bytes, start + Duration::from_secs(secs)).as_secs();
        assert_eq!(at(0, 114_200_000), 0);
        // 114.2MB에서 멈춘 채 몇 바이트씩만 늘어난다.
        assert_eq!(at(20, 114_200_010), 20);
        assert_eq!(at(45, 114_200_900), 45);
        assert_eq!(at(46, 115_000_000), 0);
        // 다른 방법으로 처음부터 다시 받는다.
        assert_eq!(at(60, 1_000), 0);
        assert_eq!(at(61, 1_000), 1);
    }

    #[test]
    fn picks_the_right_delivery_optimization_entry() {
        use optimization::{entry, pick};
        let all = [
            entry("https://b.c2r.ts.cdn.office.net/stream.dat", 300, 7),
            entry("https://edge.test/files/alldup.exe?sig=1", 1000, 400),
            entry("https://a.test/setup.exe", 50, 5),
            entry("https://b.test/setup.exe", 60, 6),
            entry("https://c.test/new.msi", 0, 0),
        ];
        let read = |url: &str| pick(&all, url).map(|r| (r.bytes, r.total));
        assert_eq!(read("https://A.test/setup.exe"), Some((5, Some(50))));
        assert_eq!(read("https://origin.test/dl/AllDup.exe"), Some((400, Some(1000))));
        // 파일 이름이 같은 항목이 둘이면 어느 것인지 정하지 않는다.
        assert_eq!(read("https://origin.test/setup.exe"), None);
        assert_eq!(read("https://c.test/new.msi"), Some((0, None)));
    }

    #[test]
    fn follows_the_log_and_reports_a_stall_only_while_downloading() {
        let dir = tempfile::tempdir().unwrap();
        let before = Before::read(Some(dir.path().to_path_buf()));
        let sizes = Arc::new(Mutex::new(Received { bytes: 100, total: Some(1000) }));
        let shown = sizes.clone();
        let read: ReadTransfer = Arc::new(move |_| Some(*shown.lock().unwrap()));
        let mut watch = WingetWatch::new(&before, "GoLang.Go", Some(read), Some(Duration::from_millis(50)));
        // 로그도 출력도 없으면 단계를 모르므로 끝내지 않는다.
        let first = watch.read("");
        assert_eq!((first.can_cancel(), first.step), (false, None));

        let log = dir.path().join("WinGet-1.log");
        let invoked = "1 <I> [CLI ] WinGet invoked with arguments: 'upgrade' '--id' 'GoLang.Go' '--exact'\n";
        let upto = |mark: &str| format!("{invoked}{}", &FELL_BACK[..FELL_BACK.find(mark).unwrap()]);
        std::fs::write(&log, upto("2026-12-26 05:03:04.962")).unwrap();
        std::thread::sleep(LOG_SEARCH);
        let downloading = watch.read("");
        assert_eq!(downloading.downloader(), Some(Downloader::DeliveryOptimization));
        assert_eq!((downloading.received.map(|r| r.bytes), downloading.stalled, downloading.can_cancel()), (Some(100), None, true));
        std::thread::sleep(Duration::from_millis(60));
        assert!(watch.read("").stalled.is_some());
        // 받은 크기를 읽지 못하면 느린 것인지 알 수 없으므로 느리다고 하지 않는다.
        let mut unread = WingetWatch::new(&before, "GoLang.Go", Some(Arc::new(|_| None)), Some(Duration::from_millis(50)));
        unread.read("");
        std::thread::sleep(Duration::from_millis(60));
        let unknown = unread.read("");
        assert_eq!((unknown.can_cancel(), unknown.received, unknown.stalled), (true, None, None));
        // 받는 방법이 바뀌면 처음부터 다시 잰다.
        std::fs::write(&log, upto("2026-12-26 05:03:07.730")).unwrap();
        let switched = watch.read("");
        assert_eq!((switched.downloader(), switched.stalled), (Some(Downloader::Wininet), None));

        std::fs::write(&log, format!("{invoked}{FELL_BACK}\n")).unwrap();
        let installing = watch.read("");
        assert_eq!((installing.can_cancel(), installing.received, installing.step), (false, None, Some(Step::Installing)));
    }
}
