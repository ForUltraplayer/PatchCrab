//! @file download.rs
//! @brief 배포 파일 다운로드 · 제한 시간 · 재시도 · 이어받기 · 남은 임시 폴더 정리
//!
//! 전체 시간은 제한하지 않는다. 느린 회선에서도 계속 받고 있으면 기다리고, 받지 못한 채 지난 시간으로만 멈춘다.

use crate::message::Message;
use crate::update::resume::{PartialRecord, ResumeStore};
use crate::update::verify::compute_file_sha256;
use chrono::{DateTime, Utc};
use reqwest::header::{
    CONTENT_RANGE, DATE, ETAG, HeaderMap, HeaderName, IF_RANGE, LAST_MODIFIED, LOCATION, RANGE, RETRY_AFTER, USER_AGENT,
};
use reqwest::{Client, Response, StatusCode};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::future::Future;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use url::Url;

const MAX_REDIRECTS: usize = 5;
/// 멈춘 전송을 기다리는 동안에도 취소가 바로 듣도록 확인하는 간격
const CANCEL_POLL: Duration = Duration::from_millis(100);
/// 받은 크기를 알리는 간격. 조각마다 알리면 큰 파일에서는 화면과 CLI 출력이 수만 번 바뀐다.
const PROGRESS_INTERVAL: Duration = Duration::from_millis(200);
/// 앱이 갑자기 꺼져도 이 간격 안에 받은 것만 다시 받는다.
const SAVE_INTERVAL: Duration = Duration::from_secs(2);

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
    /// 서버가 이어받기를 받아들임. `earlier_run`이면 앱을 다시 켠 뒤 이전 실행에서 받던 것을 이어받는다.
    Resumed { from: u64, earlier_run: bool },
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

/// 같은 파일인지 확인할 수 있는 값과 처음 응답이 알린 전체 크기. 하나라도 없으면 이어받지 않는다.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Source {
    validator: Validator,
    total: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Validator {
    Etag(String),
    LastModified(String),
}

impl Validator {
    fn of(headers: &HeaderMap) -> Option<Self> {
        strong_etag(headers).map(Self::Etag).or_else(|| settled_last_modified(headers).map(Self::LastModified))
    }

    /// 앞서 받은 응답과 같은 파일인지. `Last-Modified`로 이어받은 응답은 `Date`가 없어도 값이 같으면 된다.
    fn matches(&self, headers: &HeaderMap) -> bool {
        match self {
            Self::Etag(value) => strong_etag(headers).as_ref() == Some(value),
            Self::LastModified(value) => header(headers, LAST_MODIFIED) == Some(value),
        }
    }

    fn value(&self) -> &str {
        match self {
            Self::Etag(value) | Self::LastModified(value) => value,
        }
    }
}

/// 받는 중인 `.part` 파일.
struct Partial<'a> {
    path: PathBuf,
    file: File,
    bytes: u64,
    hasher: Sha256,
    source: Option<Source>,
    /// 앱을 껐다 켜도 이어받도록 정보를 남길 곳
    keep: Option<Keep<'a>>,
    /// 이전 실행에서 받던 내용을 아직 쓰고 있음
    earlier_run: bool,
}

struct Keep<'a> {
    store: &'a ResumeStore,
    url: &'a str,
    file_name: &'a str,
    expected_sha256: Option<&'a str>,
}

impl Partial<'_> {
    fn restart(&mut self, source: Option<Source>) -> std::io::Result<()> {
        self.file = File::create(&self.path)?;
        (self.bytes, self.source, self.hasher, self.earlier_run) = (0, source, Sha256::new(), false);
        Ok(())
    }

    /// 받은 내용을 디스크에 쓴 뒤 그 크기를 기록한다. 기록하지 못해도 다운로드는 계속한다.
    fn save(&mut self) {
        let (Some(keep), Some(source)) = (&self.keep, &self.source) else { return };
        if self.bytes == 0 || self.file.sync_data().is_err() {
            return;
        }
        let (etag, last_modified) = match &source.validator {
            Validator::Etag(value) => (Some(value.clone()), None),
            Validator::LastModified(value) => (None, Some(value.clone())),
        };
        let _ = keep.store.save(&PartialRecord {
            format: 1,
            url: keep.url.to_string(),
            file_name: keep.file_name.to_string(),
            expected_sha256: keep.expected_sha256.map(str::to_ascii_lowercase),
            etag,
            last_modified,
            total_bytes: source.total,
            downloaded_bytes: self.bytes,
            prefix_sha256: hex::encode(self.hasher.clone().finalize()),
            updated_at: Utc::now().to_rfc3339(),
        });
    }
}

fn header(headers: &HeaderMap, name: HeaderName) -> Option<&str> {
    headers.get(name)?.to_str().ok().map(str::trim)
}

/// 수정 시각은 초 단위라서, 응답보다 1분 넘게 앞서야 그 뒤에 바뀌지 않았다고 볼 수 있다(RFC 9110 8.8.2.2).
fn settled_last_modified(headers: &HeaderMap) -> Option<String> {
    let value = header(headers, LAST_MODIFIED)?;
    let modified = DateTime::parse_from_rfc2822(value).ok()?;
    let sent = DateTime::parse_from_rfc2822(header(headers, DATE)?).ok()?;
    (sent - modified >= chrono::Duration::seconds(60)).then(|| value.to_string())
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
    download_resumable(url, dest_path, allow_insecure_localhost, cancel, policy, on_event, None, None).await
}

/// `store`가 있으면 취소하거나 연결이 끊긴 뒤에도 받던 내용을 남기고, 다음에 같은 주소를 받을 때 이어받는다.
#[allow(clippy::too_many_arguments)]
pub async fn download_resumable(
    url: &str,
    dest_path: &Path,
    allow_insecure_localhost: bool,
    cancel: Arc<AtomicBool>,
    policy: &DownloadPolicy,
    on_event: OnEvent<'_>,
    store: Option<&ResumeStore>,
    expected_sha256: Option<&str>,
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
    let file_name = dest_path.file_name().and_then(|n| n.to_str()).unwrap_or("download");
    let store = store.filter(|_| ResumeStore::accepts(&first));
    let request = Request { client, first, allow_insecure_localhost, cancel: &cancel, policy, on_event };
    let keep = |store| Keep { store, url, file_name, expected_sha256 };

    let earlier = store.and_then(|store| store.reopen(url, expected_sha256));
    let mut partial = match (earlier, store) {
        (Some(earlier), Some(store)) => {
            let record = earlier.record;
            let validator = record.etag.map(Validator::Etag).or(record.last_modified.map(Validator::LastModified));
            Partial {
                path: store.part_path(url).map_err(|e| DownloadFailure::disk(&e))?,
                file: earlier.file,
                bytes: record.downloaded_bytes,
                hasher: earlier.hasher,
                source: validator.map(|validator| Source { validator, total: record.total_bytes }),
                keep: Some(keep(store)),
                earlier_run: true,
            }
        }
        _ => {
            let path = match store {
                Some(store) => {
                    store.remove(url);
                    store.part_path(url).map_err(|e| DownloadFailure::disk(&e))?
                }
                None => dest_path.with_file_name(format!("{file_name}.part")),
            };
            let file = File::create(&path).map_err(|e| DownloadFailure::disk(&e))?;
            let (hasher, keep) = (Sha256::new(), store.map(keep));
            Partial { path, file, bytes: 0, hasher, source: None, keep, earlier_run: false }
        }
    };

    loop {
        let result = request.run(&mut partial).await;
        // 이전 실행에서 받던 내용과 새로 받은 내용이 맞지 않으면 배포 파일이 아니라 보관한 내용의 문제일 수 있다.
        // 한 번만 처음부터 다시 받아 확인한다.
        if result.is_ok()
            && partial.earlier_run
            && let Some(expected) = expected_sha256
            && !hex::encode(partial.hasher.clone().finalize()).eq_ignore_ascii_case(expected)
        {
            partial.restart(None).map_err(|e| DownloadFailure::disk(&e))?;
            continue;
        }
        if let Err(failure) = &result
            && matches!(failure.kind, FailureKind::Cancelled | FailureKind::Network | FailureKind::Http(408 | 429 | 500..))
        {
            partial.save();
        }
        let Partial { path, file, bytes, source, keep, .. } = partial;
        drop(file);
        let received = result.is_ok();
        let finished = match result {
            Ok(final_url) => finish(&path, dest_path)
                .await
                .map(|sha256| DownloadResult { file_path: dest_path.to_path_buf(), bytes, sha256, final_url }),
            Err(failure) => Err(failure),
        };
        // 다 받은 파일을 옮기지 못했을 뿐이면, 공간을 비우거나 권한을 고친 뒤 다시 받지 않도록 남긴다.
        if let (Some(store), Some(expected), true) = (store, expected_sha256, received && finished.is_err()) {
            store.keep_finished(url, &path, expected);
            return finished;
        }
        let resumable = keep.is_some()
            && source.is_some()
            && bytes > 0
            && finished.as_ref().is_err_and(|f| {
                matches!(f.kind, FailureKind::Cancelled | FailureKind::Network | FailureKind::Http(408 | 429 | 500..))
            });
        match store {
            Some(store) if !resumable => store.remove(url),
            None if finished.is_err() => drop(fs::remove_file(&path)),
            _ => {}
        }
        return finished;
    }
}

async fn finish(part: &Path, dest: &Path) -> Result<String, DownloadFailure> {
    let (part, dest) = (part.to_path_buf(), dest.to_path_buf());
    tokio::task::spawn_blocking(move || {
        let sha256 = compute_file_sha256(&part).map_err(|e| DownloadFailure::new(FailureKind::Disk, msg!(DownloadWriteFailed, detail = e)))?;
        move_verified(&part, &dest, &sha256).map_err(|e| DownloadFailure::disk(&e))?;
        Ok(sha256)
    })
    .await
    .map_err(|e| DownloadFailure::new(FailureKind::Disk, msg!(DownloadWriteFailed, detail = e)))?
}

/// 이름만 바꾸어 옮긴다. 이어받던 파일은 자료 폴더에 있어 받을 위치와 드라이브가 다를 수 있으므로, 그때는 복사한다.
pub(crate) fn move_verified(from: &Path, to: &Path, sha256: &str) -> std::io::Result<()> {
    if to.exists() {
        let _ = fs::remove_file(to);
    }
    match fs::rename(from, to) {
        Err(e) if e.kind() == std::io::ErrorKind::CrossesDevices => copy_verified(from, to, sha256),
        done => done,
    }
}

/// 받을 위치 옆에 복사해 SHA-256을 다시 확인한 뒤 놓는다. 원본은 다 옮긴 뒤에만 지우고, 실패하면 만들던 사본을 지운다.
fn copy_verified(from: &Path, to: &Path, sha256: &str) -> std::io::Result<()> {
    let copy = to.with_added_extension("copy");
    fs::copy(from, &copy)
        .and_then(|_| File::options().append(true).open(&copy)?.sync_all())
        .and_then(|()| compute_file_sha256(&copy).map_err(std::io::Error::other))
        .and_then(|now| if now.eq_ignore_ascii_case(sha256) { fs::rename(&copy, to) } else { Err(std::io::ErrorKind::InvalidData.into()) })
        .inspect_err(|_| drop(fs::remove_file(&copy)))?;
    let _ = fs::remove_file(from);
    Ok(())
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

    async fn run(&self, partial: &mut Partial<'_>) -> Result<String, DownloadFailure> {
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
    async fn attempt(&self, partial: &mut Partial<'_>) -> Result<String, Interrupted> {
        let invalid = |message| Interrupted::Stop(DownloadFailure::new(FailureKind::Invalid, message));
        let resume = partial.source.clone().filter(|_| partial.bytes > 0);
        if partial.earlier_run && resume.as_ref().is_some_and(|source| source.total == partial.bytes) {
            // 이미 다 받았다. 해시가 정해져 있으면 부른 쪽이 파일 전체를 확인하고, 없으면 처음부터 다시 받는다.
            if partial.keep.as_ref().is_some_and(|keep| keep.expected_sha256.is_some()) {
                self.emit(DownloadEvent::Resumed { from: partial.bytes, earlier_run: true });
                self.emit(DownloadEvent::Progress { bytes: partial.bytes, total: Some(partial.bytes) });
                return Ok(self.first.to_string());
            }
            partial.restart(None).map_err(|e| Interrupted::Stop(DownloadFailure::disk(&e)))?;
            return Box::pin(self.attempt(partial)).await;
        }
        let mut current = self.first.clone();
        for _ in 0..=MAX_REDIRECTS {
            let mut request = self.client.get(current.as_str()).header(USER_AGENT, crate::product::USER_AGENT);
            if let Some(source) = &resume {
                request = request
                    .header(RANGE, format!("bytes={}-", partial.bytes))
                    .header(IF_RANGE, source.validator.value());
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
        partial: &mut Partial<'_>,
        resume: Option<&Source>,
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
                match content_range(headers) {
                    Some((start, total))
                        if status == StatusCode::PARTIAL_CONTENT
                            && resume.is_some_and(|source| source.total == total && source.validator.matches(headers))
                            && start == partial.bytes =>
                    {
                        self.emit(DownloadEvent::Resumed { from: start, earlier_run: partial.earlier_run });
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
                let source = Validator::of(response.headers()).zip(total).map(|(validator, total)| Source { validator, total });
                partial.restart(source).map_err(disk)?;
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
        let mut saved = Instant::now();
        loop {
            let chunk = self
                .within_stall(response.chunk())
                .await?
                .map_err(|e| network(msg!(DownloadInterrupted, detail = without_url(e))))?;
            let Some(chunk) = chunk else { break };
            partial.file.write_all(&chunk).map_err(disk)?;
            partial.hasher.update(&chunk);
            partial.bytes += chunk.len() as u64;
            if saved.elapsed() >= SAVE_INTERVAL {
                partial.save();
                saved = Instant::now();
            }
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

#[cfg(test)]
mod tests;
