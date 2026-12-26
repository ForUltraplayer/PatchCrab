//! @file download.rs
//! @brief 배포 파일 다운로드 · 제한 시간 · 재시도 · 이어받기 · 남은 임시 폴더 정리
//!
//! 전체 시간은 제한하지 않는다. 느린 회선에서도 계속 받고 있으면 기다리고, 받지 못한 채 지난 시간으로만 멈춘다.

use crate::message::Message;
use crate::state::AppPaths;
use crate::update::run_lock::RunLock;
use crate::update::verify::compute_file_sha256;
use chrono::{DateTime, Utc};
use reqwest::header::{CONTENT_RANGE, ETAG, HeaderMap, IF_RANGE, LOCATION, RANGE, RETRY_AFTER, USER_AGENT};
use reqwest::{Client, Response, StatusCode};
use std::fs::{self, File};
use std::future::Future;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use url::Url;

const MAX_REDIRECTS: usize = 5;
const APP_USER_AGENT: &str = "AppKeep/0.2 (user-initiated updater)";
/// 멈춘 전송을 기다리는 동안에도 취소가 바로 듣도록 확인하는 간격
const CANCEL_POLL: Duration = Duration::from_millis(100);
/// 받은 크기를 알리는 간격. 조각마다 알리면 큰 파일에서는 화면과 CLI 출력이 수만 번 바뀐다.
const PROGRESS_INTERVAL: Duration = Duration::from_millis(200);

/// 시험에서는 짧은 값으로 바꿔 끼운다.
#[derive(Debug, Clone)]
pub struct DownloadPolicy {
    /// 서버와 연결하는 시간. TLS까지 끝나는 데 보통 1초가 걸리지 않으므로, 끊긴 네트워크를 빨리 알 수 있는 값으로 둔다.
    pub connect: Duration,
    /// 응답이나 데이터를 받지 못한 채 기다리는 시간. 무선 연결이 바뀌거나 서버가 잠시 늦는 것은 견딘다.
    pub stall: Duration,
    /// 처음 시도를 뺀 재시도 횟수. 1 · 2 · 4 · 8 · 16초 간격이면 모두 31초 동안의 끊김을 견딘다.
    pub retries: u32,
    pub first_delay: Duration,
    /// 서버가 `Retry-After`로 이보다 오래 기다리라고 하면 기다리지 않고 실패로 알린다.
    pub max_wait: Duration,
}

impl Default for DownloadPolicy {
    fn default() -> Self {
        Self {
            connect: Duration::from_secs(15),
            stall: Duration::from_secs(30),
            retries: 5,
            first_delay: Duration::from_secs(1),
            max_wait: Duration::from_secs(2 * 60),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadResult {
    pub file_path: PathBuf,
    pub bytes: u64,
    pub sha256: String,
    pub final_url: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureKind {
    Cancelled,
    /// 연결하지 못했거나 도중에 끊김
    Network,
    Http(u16),
    /// 주소나 응답이 올바르지 않음
    Invalid,
    Disk,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadFailure {
    pub kind: FailureKind,
    pub message: Message,
}

impl DownloadFailure {
    fn new(kind: FailureKind, message: Message) -> Self {
        Self { kind, message }
    }

    fn disk(e: &std::io::Error) -> Self {
        Self::new(FailureKind::Disk, msg!(DownloadWriteFailed, detail = e))
    }
}

/// 다운로드하는 동안 화면과 로그에 알릴 일.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DownloadEvent {
    Progress { bytes: u64, total: Option<u64> },
    /// `wait` 뒤에 다시 시도한다. `resumable`이면 받은 부분부터 이어받는다.
    Retry { attempt: u32, max: u32, wait: Duration, resumable: bool, failure: DownloadFailure },
    /// 서버가 이어받기를 받아들임
    Resumed { from: u64 },
}

type OnEvent<'a> = Option<&'a (dyn Fn(DownloadEvent) + Send + Sync)>;

fn validate_download_url(raw: &str, allow_insecure_localhost: bool) -> Result<Url, DownloadFailure> {
    let invalid = |message| DownloadFailure::new(FailureKind::Invalid, message);
    let parsed = Url::parse(raw).map_err(|e| invalid(msg!(DownloadUrlInvalid, detail = e)))?;
    let local = allow_insecure_localhost
        && parsed.scheme() == "http"
        && matches!(parsed.host_str(), Some("127.0.0.1" | "localhost"));
    if parsed.scheme() == "https" || local { Ok(parsed) } else { Err(invalid(msg!(DownloadHttpsOnly))) }
}

/// 한 번의 시도가 끝나지 못한 이유.
enum Interrupted {
    Stop(DownloadFailure),
    /// 다시 시도하면 될 수 있음. 서버가 기다릴 시간을 정했으면 함께 넘긴다.
    Retry(DownloadFailure, Option<Duration>),
}

/// 받는 중인 `.part` 파일.
struct Partial {
    path: PathBuf,
    file: File,
    bytes: u64,
    /// 같은 파일인지 확인할 수 있는 값과 처음 응답이 알린 전체 크기. 하나라도 없으면 이어받지 않는다.
    source: Option<(String, u64)>,
}

impl Partial {
    fn restart(&mut self, source: Option<(String, u64)>) -> std::io::Result<()> {
        self.file = File::create(&self.path)?;
        (self.bytes, self.source) = (0, source);
        Ok(())
    }
}

/// `W/`로 시작하는 값은 내용이 조금 달라도 같을 수 있어 이어받기에 쓰지 않는다.
fn strong_etag(headers: &HeaderMap) -> Option<String> {
    let value = headers.get(ETAG)?.to_str().ok()?.trim();
    (value.len() > 2 && value.starts_with('"') && value.ends_with('"')).then(|| value.to_string())
}

/// `bytes 100-999/1000`의 시작 위치와 전체 크기.
fn content_range(headers: &HeaderMap) -> Option<(u64, u64)> {
    let (range, total) = headers.get(CONTENT_RANGE)?.to_str().ok()?.trim().strip_prefix("bytes ")?.split_once('/')?;
    Some((range.split_once('-')?.0.trim().parse().ok()?, total.trim().parse().ok()?))
}

/// 초 단위 숫자와 HTTP 날짜를 모두 읽는다. 지난 시각이면 0초이다.
fn retry_after(headers: &HeaderMap, now: DateTime<Utc>) -> Option<Duration> {
    let value = headers.get(RETRY_AFTER)?.to_str().ok()?.trim();
    value.parse().ok().map(Duration::from_secs).or_else(|| {
        let at = DateTime::parse_from_rfc2822(value).ok()?;
        Some((at.with_timezone(&Utc) - now).to_std().unwrap_or_default())
    })
}

/// `.part` 파일로 받은 뒤 디스크에 쓴 내용 전체로 SHA-256을 계산한다. 이어받은 파일도 같은 방법으로 확인한다.
/// 연결이 끊기거나 서버가 잠시 응답하지 못하면 정해진 횟수까지 다시 시도하고, 끝내 실패하거나 취소하면 `.part`를 지운다.
pub async fn download_file_with_sha256(
    url: &str,
    dest_path: &Path,
    allow_insecure_localhost: bool,
    cancel: Arc<AtomicBool>,
    policy: &DownloadPolicy,
    on_event: OnEvent<'_>,
) -> Result<DownloadResult, DownloadFailure> {
    let first = validate_download_url(url, allow_insecure_localhost)?;
    // 압축을 풀어 받으면 이어받을 위치가 파일의 위치와 달라진다.
    let client = Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_gzip()
        .connect_timeout(policy.connect)
        .build()
        .map_err(|e| DownloadFailure::new(FailureKind::Invalid, msg!(DownloadClientFailed, detail = e)))?;
    if let Some(parent) = dest_path.parent() {
        fs::create_dir_all(parent).map_err(|e| DownloadFailure::disk(&e))?;
    }
    let name = dest_path.file_name().and_then(|n| n.to_str()).unwrap_or("download");
    let path = dest_path.with_file_name(format!("{name}.part"));
    let file = File::create(&path).map_err(|e| DownloadFailure::disk(&e))?;
    let mut partial = Partial { path, file, bytes: 0, source: None };

    let request = Request { client, first, allow_insecure_localhost, cancel: &cancel, policy, on_event };
    let result = request.run(&mut partial).await;
    let Partial { path, file, bytes, .. } = partial;
    drop(file);
    let finished = match result {
        Ok(final_url) => finish(&path, dest_path)
            .await
            .map(|sha256| DownloadResult { file_path: dest_path.to_path_buf(), bytes, sha256, final_url }),
        Err(failure) => Err(failure),
    };
    if finished.is_err() {
        let _ = fs::remove_file(&path);
    }
    finished
}

async fn finish(part: &Path, dest: &Path) -> Result<String, DownloadFailure> {
    let target = part.to_path_buf();
    let sha256 = tokio::task::spawn_blocking(move || compute_file_sha256(&target))
        .await
        .map_err(|e| DownloadFailure::new(FailureKind::Disk, msg!(DownloadWriteFailed, detail = e)))?
        .map_err(|e| DownloadFailure::new(FailureKind::Disk, msg!(DownloadWriteFailed, detail = e)))?;
    if dest.exists() {
        let _ = fs::remove_file(dest);
    }
    fs::rename(part, dest).map_err(|e| DownloadFailure::disk(&e))?;
    Ok(sha256)
}

struct Request<'a> {
    client: Client,
    first: Url,
    allow_insecure_localhost: bool,
    cancel: &'a AtomicBool,
    policy: &'a DownloadPolicy,
    on_event: OnEvent<'a>,
}

impl Request<'_> {
    fn emit(&self, event: DownloadEvent) {
        if let Some(on_event) = self.on_event {
            on_event(event);
        }
    }

    async fn run(&self, partial: &mut Partial) -> Result<String, DownloadFailure> {
        let mut attempt = 0;
        loop {
            let (failure, asked) = match self.attempt(partial).await {
                Ok(final_url) => return Ok(final_url),
                Err(Interrupted::Stop(failure)) => return Err(failure),
                Err(Interrupted::Retry(failure, asked)) => (failure, asked),
            };
            if attempt == self.policy.retries {
                let message = msg!(DownloadRetriesFailed, count = self.policy.retries as usize, reason = failure.message);
                return Err(DownloadFailure { message, ..failure });
            }
            if let (Some(wait), FailureKind::Http(status)) = (asked, failure.kind)
                && wait > self.policy.max_wait
            {
                let message = msg!(DownloadServerBusy, seconds = wait.as_secs() as usize, status = status);
                return Err(DownloadFailure { message, ..failure });
            }
            let wait = asked.unwrap_or(self.policy.first_delay * 2u32.pow(attempt));
            attempt += 1;
            let resumable = partial.bytes > 0 && partial.source.is_some();
            self.emit(DownloadEvent::Retry { attempt, max: self.policy.retries, wait, resumable, failure });
            self.unless_cancelled(tokio::time::sleep(wait)).await?;
        }
    }

    /// 리다이렉트된 주소는 서명이 곧 만료되므로 시도할 때마다 원래 주소부터 다시 따라간다.
    async fn attempt(&self, partial: &mut Partial) -> Result<String, Interrupted> {
        let invalid = |message| Interrupted::Stop(DownloadFailure::new(FailureKind::Invalid, message));
        let resume = partial.source.clone().filter(|_| partial.bytes > 0);
        let mut current = self.first.clone();
        for _ in 0..=MAX_REDIRECTS {
            let mut request = self.client.get(current.as_str()).header(USER_AGENT, APP_USER_AGENT);
            if let Some((etag, _)) = &resume {
                request = request.header(RANGE, format!("bytes={}-", partial.bytes)).header(IF_RANGE, etag);
            }
            let response = self
                .within_stall(request.send())
                .await?
                .map_err(|e| network(msg!(DownloadConnectFailed, detail = without_url(e))))?;
            let status = response.status();
            if status.is_redirection() {
                let Some(next) = response.headers().get(LOCATION).and_then(|v| v.to_str().ok()) else {
                    return Err(invalid(msg!(RedirectLocationMissing)));
                };
                let next = current.join(next).map_err(|e| invalid(msg!(DownloadRedirectInvalid, detail = e)))?;
                current = validate_download_url(next.as_str(), self.allow_insecure_localhost).map_err(Interrupted::Stop)?;
                continue;
            }
            self.receive(response, partial, resume.as_ref()).await?;
            return Ok(current.to_string());
        }
        Err(invalid(msg!(DownloadRedirectLimit)))
    }

    async fn receive(
        &self,
        mut response: Response,
        partial: &mut Partial,
        resume: Option<&(String, u64)>,
    ) -> Result<(), Interrupted> {
        let disk = |e: std::io::Error| Interrupted::Stop(DownloadFailure::disk(&e));
        let status = response.status();
        let http = DownloadFailure::new(
            FailureKind::Http(status.as_u16()),
            msg!(DownloadHttpError, status = status.as_u16()),
        );
        let total = match status {
            StatusCode::PARTIAL_CONTENT | StatusCode::RANGE_NOT_SATISFIABLE => {
                let headers = response.headers();
                let source = strong_etag(headers).zip(content_range(headers).map(|(_, total)| total));
                match content_range(headers) {
                    Some((start, total))
                        if status == StatusCode::PARTIAL_CONTENT
                            && resume.is_some()
                            && source.as_ref() == resume
                            && start == partial.bytes =>
                    {
                        self.emit(DownloadEvent::Resumed { from: start });
                        Some(total)
                    }
                    // 위치나 전체 크기가 다르거나 같은 파일이라고 확인되지 않으면 섞지 않고 처음부터 다시 받는다.
                    _ => {
                        partial.restart(None).map_err(disk)?;
                        return Err(Interrupted::Retry(http, None));
                    }
                }
            }
            StatusCode::OK => {
                // 이어받기를 요청했어도 200이면 파일이 바뀌었거나 이어받기를 지원하지 않는 것이다.
                let total = response.content_length();
                partial.restart(strong_etag(response.headers()).zip(total)).map_err(disk)?;
                total
            }
            StatusCode::REQUEST_TIMEOUT
            | StatusCode::TOO_MANY_REQUESTS
            | StatusCode::INTERNAL_SERVER_ERROR
            | StatusCode::BAD_GATEWAY
            | StatusCode::SERVICE_UNAVAILABLE
            | StatusCode::GATEWAY_TIMEOUT => {
                return Err(Interrupted::Retry(http, retry_after(response.headers(), Utc::now())));
            }
            _ => return Err(Interrupted::Stop(http)),
        };
        let mut told: Option<Instant> = None;
        loop {
            let chunk = self
                .within_stall(response.chunk())
                .await?
                .map_err(|e| network(msg!(DownloadInterrupted, detail = without_url(e))))?;
            let Some(chunk) = chunk else { break };
            partial.file.write_all(&chunk).map_err(disk)?;
            partial.bytes += chunk.len() as u64;
            if told.is_none_or(|at| at.elapsed() >= PROGRESS_INTERVAL) || total == Some(partial.bytes) {
                self.emit(DownloadEvent::Progress { bytes: partial.bytes, total });
                told = Some(Instant::now());
            }
        }
        match total {
            Some(total) if total != partial.bytes => {
                Err(network(msg!(DownloadInterrupted, detail = format!("{} / {total} bytes", partial.bytes))))
            }
            _ if partial.bytes == 0 => {
                Err(Interrupted::Stop(DownloadFailure::new(FailureKind::Invalid, msg!(DownloadEmpty))))
            }
            _ => Ok(()),
        }
    }

    async fn within_stall<T>(&self, work: impl Future<Output = T>) -> Result<T, Interrupted> {
        let stalled = |_| network(msg!(DownloadStalled, seconds = self.policy.stall.as_secs() as usize));
        self.unless_cancelled(tokio::time::timeout(self.policy.stall, work))
            .await
            .map_err(Interrupted::Stop)?
            .map_err(stalled)
    }

    async fn unless_cancelled<T>(&self, work: impl Future<Output = T>) -> Result<T, DownloadFailure> {
        let cancelled = async {
            while !self.cancel.load(Ordering::Relaxed) {
                tokio::time::sleep(CANCEL_POLL).await;
            }
        };
        tokio::select! {
            biased;
            () = cancelled => Err(DownloadFailure::new(FailureKind::Cancelled, msg!(DownloadCancelled))),
            done = work => Ok(done),
        }
    }
}

fn network(message: Message) -> Interrupted {
    Interrupted::Retry(DownloadFailure::new(FailureKind::Network, message), None)
}

/// 서명이 든 다운로드 주소가 화면과 기록에 남지 않게 하고, 실제 원인은 가장 안쪽 오류에서 읽는다.
fn without_url(e: reqwest::Error) -> String {
    let e = e.without_url();
    let mut cause: &dyn std::error::Error = &e;
    while let Some(inner) = cause.source() {
        cause = inner;
    }
    cause.to_string()
}

/// 비정상 종료로 남은 임시 폴더를 지운다. AppKeep이 만드는 `<프로그램 ID>-<17자리 시각>` 이름만 대상이다.
/// 잠금을 쥔 동안에는 받는 중인 폴더가 없다. 이전 버전이 받고 있을 수 있어 하루가 지난 것만 지운다.
pub fn clean_leftovers(_lock: &RunLock, paths: &AppPaths) {
    const KEEP: Duration = Duration::from_secs(24 * 60 * 60);
    let ours = |name: &str| {
        name.rsplit_once('-').is_some_and(|(id, time)| {
            !id.is_empty() && time.len() == 17 && time.bytes().all(|b| b.is_ascii_digit())
        })
    };
    let Ok(entries) = fs::read_dir(paths.downloads_staging_dir()) else { return };
    entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()) && e.file_name().to_str().is_some_and(ours))
        .filter(|e| e.metadata().and_then(|m| m.modified()).is_ok_and(|at| at.elapsed().is_ok_and(|age| age > KEEP)))
        .for_each(|e| drop(fs::remove_dir_all(e.path())));
}

#[cfg(test)]
mod tests;
