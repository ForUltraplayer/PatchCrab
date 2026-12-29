//! @file tests.rs
//! @brief 느린 전송 · 끊김 · 이어받기 · 재시도 시험(이 PC 안의 가짜 서버만 사용)

use super::*;
use std::sync::Mutex;
use std::time::Instant;
use tokio::io::AsyncWriteExt;
use tokio::net::TcpListener;

/// 서버가 차례로 하는 일. 끝나면 연결을 닫는다.
enum Step {
    Send(Vec<u8>),
    Wait(u64),
}

struct Server {
    url: String,
    /// 받은 요청의 원문
    requests: Arc<Mutex<Vec<String>>>,
}

impl Server {
    /// `answer`는 요청 원문과 몇 번째 요청인지(0부터)를 받아 응답을 정한다.
    async fn start(answer: impl Fn(&str, usize) -> Vec<Step> + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://127.0.0.1:{}/file.exe", listener.local_addr().unwrap().port());
        let requests: Arc<Mutex<Vec<String>>> = Arc::default();
        let (seen, answer) = (requests.clone(), Arc::new(answer));
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let (seen, answer) = (seen.clone(), answer.clone());
                tokio::spawn(async move {
                    let Some(request) = crate::testing::read_request(&mut socket).await else { return };
                    let request = request.to_ascii_lowercase();
                    let steps = {
                        let mut seen = seen.lock().unwrap();
                        seen.push(request.clone());
                        answer(&request, seen.len() - 1)
                    };
                    for step in steps {
                        match step {
                            Step::Send(bytes) => {
                                if socket.write_all(&bytes).await.is_err() {
                                    return;
                                }
                                let _ = socket.flush().await;
                            }
                            Step::Wait(ms) => tokio::time::sleep(Duration::from_millis(ms)).await,
                        }
                    }
                    crate::testing::reply(socket, b"").await;
                });
            }
        });
        Self { url, requests }
    }

    fn requests(&self) -> Vec<String> {
        self.requests.lock().unwrap().clone()
    }
}

fn head(status: &str, headers: &[(&str, String)]) -> Step {
    let lines: String = headers.iter().map(|(k, v)| format!("{k}: {v}\r\n")).collect();
    Step::Send(format!("HTTP/1.1 {status}\r\n{lines}Connection: close\r\n\r\n").into_bytes())
}

fn whole(body: &[u8], etag: &str) -> Vec<Step> {
    let headers = [("Content-Length", body.len().to_string()), ("ETag", etag.to_string())];
    vec![head("200 OK", &headers), Step::Send(body.to_vec())]
}

/// 앞부분만 보내고 끊는다.
fn cut(body: &[u8], sent: usize, etag: &str) -> Vec<Step> {
    let headers = [("Content-Length", body.len().to_string()), ("ETag", etag.to_string())];
    vec![head("200 OK", &headers), Step::Send(body[..sent].to_vec())]
}

fn rest(body: &[u8], from: usize, etag: &str) -> Vec<Step> {
    let headers = [
        ("Content-Length", (body.len() - from).to_string()),
        ("Content-Range", format!("bytes {from}-{}/{}", body.len() - 1, body.len())),
        ("ETag", etag.to_string()),
    ];
    vec![head("206 Partial Content", &headers), Step::Send(body[from..].to_vec())]
}

fn quick() -> DownloadPolicy {
    DownloadPolicy {
        connect: Duration::from_secs(2),
        stall: Duration::from_millis(400),
        retries: 3,
        first_delay: Duration::from_millis(10),
        max_wait: Duration::from_secs(2),
    }
}

fn body() -> Vec<u8> {
    (0..5000u32).flat_map(|n| n.to_le_bytes()).collect()
}

fn sha(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(bytes))
}

struct Ran {
    result: Result<DownloadResult, DownloadFailure>,
    events: Vec<DownloadEvent>,
    dir: tempfile::TempDir,
    took: Duration,
}

impl Ran {
    fn left_behind(&self) -> usize {
        fs::read_dir(self.dir.path()).unwrap().count()
    }

    fn retries(&self) -> usize {
        self.events.iter().filter(|e| matches!(e, DownloadEvent::Retry { .. })).count()
    }

    fn resumed_from(&self) -> Option<u64> {
        self.events.iter().find_map(|e| match e {
            DownloadEvent::Resumed { from, .. } => Some(*from),
            _ => None,
        })
    }
}

async fn get(server: &Server, policy: DownloadPolicy, cancel: Arc<AtomicBool>) -> Ran {
    let dir = tempfile::tempdir().unwrap();
    let events = Mutex::new(Vec::new());
    let started = Instant::now();
    let on_event = |event| events.lock().unwrap().push(event);
    let dest = dir.path().join("file.exe");
    let result = download_file_with_sha256(&server.url, &dest, true, cancel, &policy, Some(&on_event)).await;
    let took = started.elapsed();
    Ran { result, events: events.into_inner().unwrap(), dir, took }
}

/// 예전에는 파일 하나를 받는 전체 시간이 300초를 넘으면, 정상으로 받는 중에도 실패했다.
#[tokio::test]
async fn slow_but_steady_download_outlives_every_time_limit() {
    let server = Server::start(|_, _| {
        let body = body();
        let mut steps = vec![head("200 OK", &[("Content-Length", body.len().to_string())])];
        steps.extend(body.chunks(2000).flat_map(|c| [Step::Send(c.to_vec()), Step::Wait(150)]));
        steps
    })
    .await;
    let policy = quick();
    let limit = policy.stall.max(policy.connect.min(policy.stall));
    let ran = get(&server, policy, Arc::default()).await;
    assert!(ran.took > limit * 3, "제한 시간보다 오래 걸려야 하는 시험인데 {:?}에 끝남", ran.took);
    assert_eq!(ran.result.unwrap().sha256, sha(&body()));
    assert_eq!(server.requests().len(), 1);
}

#[tokio::test]
async fn resumes_the_same_file_from_the_original_address() {
    let server = Server::start(|request, hit| match hit {
        0 => cut(&body(), 8000, "\"v1\""),
        _ if request.contains("range: bytes=8000-") && request.contains("if-range: \"v1\"") => rest(&body(), 8000, "\"v1\""),
        _ => vec![head("400 Bad Request", &[])],
    })
    .await;
    let ran = get(&server, quick(), Arc::default()).await;
    assert_eq!((ran.retries(), ran.resumed_from()), (1, Some(8000)));
    let done = ran.result.as_ref().unwrap();
    // 이어받은 뒤에도 파일 전체의 해시이다.
    assert_eq!((done.bytes, done.sha256.as_str()), (20000, sha(&body()).as_str()));
    assert_eq!(fs::read(&done.file_path).unwrap(), body());
    assert!(!server.requests()[0].contains("accept-encoding: gzip"));
}

#[tokio::test]
async fn starts_over_when_the_file_changed_or_cannot_be_resumed() {
    let new = || body().into_iter().rev().collect::<Vec<u8>>();
    // 파일이 바뀌면 서버는 `If-Range` 때문에 200과 새 내용을 보낸다.
    let changed = Server::start(move |_, hit| if hit == 0 { cut(&body(), 8000, "\"v1\"") } else { whole(&new(), "\"v2\"") }).await;
    let ran = get(&changed, quick(), Arc::default()).await;
    assert_eq!((ran.result.as_ref().unwrap().sha256.clone(), ran.resumed_from()), (sha(&new()), None));

    // `If-Range`를 무시하고 바뀐 파일의 뒷부분을 보내도 섞지 않는다.
    let careless = Server::start(move |request, hit| match hit {
        0 => cut(&body(), 8000, "\"v1\""),
        _ if request.contains("range: bytes=") => rest(&new(), 8000, "\"v2\""),
        _ => whole(&new(), "\"v2\""),
    })
    .await;
    let ran = get(&careless, quick(), Arc::default()).await;
    assert_eq!((ran.result.as_ref().unwrap().sha256.clone(), ran.resumed_from()), (sha(&new()), None));

    // 같은 파일인지 확인할 값이 없거나 약하면 이어받기를 요청하지 않는다.
    for etag in ["", "W/\"v1\""] {
        let weak = Server::start(move |_, hit| if hit == 0 { cut(&body(), 8000, etag) } else { whole(&body(), etag) }).await;
        let ran = get(&weak, quick(), Arc::default()).await;
        assert_eq!(ran.result.as_ref().unwrap().sha256, sha(&body()), "{etag}");
        assert!(weak.requests().iter().all(|r| !r.contains("range:")), "{etag}");
    }
}

/// 같은 파일이라고 확인되지 않은 나머지 부분은 이어 붙이지 않는다.
#[tokio::test]
async fn joins_the_rest_only_when_the_server_proves_it_is_the_same_file() {
    let new = || body().into_iter().rev().collect::<Vec<u8>>();
    let longer = || [new(), vec![7; 100]].concat();
    for (etag, body_sent) in [("", new()), ("W/\"v1\"", new()), ("\"v1\"", longer())] {
        let (partial, full) = (body_sent.clone(), body_sent.clone());
        let server = Server::start(move |request, hit| match hit {
            0 => cut(&body(), 8000, "\"v1\""),
            _ if request.contains("range: bytes=") => rest(&partial, 8000, etag),
            _ => whole(&full, "\"v2\""),
        })
        .await;
        let ran = get(&server, quick(), Arc::default()).await;
        assert_eq!(ran.result.as_ref().unwrap().sha256, sha(&body_sent), "{etag}");
        assert_eq!(ran.resumed_from(), None, "{etag}");
    }
}

#[tokio::test]
async fn an_empty_or_unexpected_success_is_a_failure() {
    let empty = [("Content-Length", "0".to_string())];
    for (status, headers) in [("204 No Content", &[][..]), ("200 OK", &empty[..]), ("200 OK", &[][..]), ("202 Accepted", &empty[..])] {
        let headers = headers.to_vec();
        let server = Server::start(move |_, _| vec![head(status, &headers)]).await;
        let ran = get(&server, quick(), Arc::default()).await;
        assert!(ran.result.is_err(), "{status}");
        assert_eq!(ran.left_behind(), 0, "{status}");
    }
}

#[tokio::test]
async fn retries_only_passing_errors_and_waits_as_the_server_asks() {
    let busy = Server::start(|_, hit| match hit {
        0 => vec![head("503 Service Unavailable", &[("Retry-After", "1".into())])],
        1 => vec![head("429 Too Many Requests", &[])],
        _ => whole(&body(), "\"v1\""),
    })
    .await;
    let ran = get(&busy, quick(), Arc::default()).await;
    assert!(ran.result.is_ok() && ran.took >= Duration::from_secs(1), "{:?}", ran.took);
    assert_eq!(ran.retries(), 2);

    for status in ["404 Not Found", "403 Forbidden", "410 Gone"] {
        let gone = Server::start(move |_, _| vec![head(status, &[])]).await;
        let ran = get(&gone, quick(), Arc::default()).await;
        assert!(matches!(ran.result, Err(DownloadFailure { kind: FailureKind::Http(_), .. })), "{status}");
        assert_eq!((gone.requests().len(), ran.left_behind()), (1, 0), "{status}");
    }

    // 상한보다 오래 기다리라고 하면 일찍 다시 요청하지 않고 실패로 알린다.
    let long = Server::start(|_, _| vec![head("503 Service Unavailable", &[("Retry-After", "3600".into())])]).await;
    let ran = get(&long, quick(), Arc::default()).await;
    let failure = ran.result.as_ref().unwrap_err();
    assert!(failure.message.to_string().contains("3600초"), "{}", failure.message);
    assert_eq!(long.requests().len(), 1);
}

#[tokio::test]
async fn gives_up_after_the_set_number_of_retries_and_leaves_no_file() {
    // 연결은 되지만 데이터가 오지 않는다.
    let silent = Server::start(|_, _| vec![head("200 OK", &[("Content-Length", "10".into())]), Step::Wait(5000)]).await;
    let ran = get(&silent, quick(), Arc::default()).await;
    let failure = ran.result.as_ref().unwrap_err();
    assert_eq!(failure.kind, FailureKind::Network);
    assert!(failure.message.to_string().starts_with("3회 다시 시도"), "{}", failure.message);
    assert_eq!((silent.requests().len(), ran.left_behind()), (4, 0));
    // 주소에는 만료되는 서명이 들어 있을 수 있으므로 문장에 넣지 않는다.
    assert!(!failure.message.to_string().contains("127.0.0.1"), "{}", failure.message);
}

#[tokio::test]
async fn cancel_works_while_the_transfer_is_stuck_or_waiting_to_retry() {
    let stuck = Server::start(|_, _| vec![head("200 OK", &[("Content-Length", "10".into())]), Step::Wait(20_000)]).await;
    let waiting = Server::start(|_, _| vec![head("503 Service Unavailable", &[("Retry-After", "2".into())])]).await;
    for server in [stuck, waiting] {
        let cancel: Arc<AtomicBool> = Arc::default();
        let flag = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(300)).await;
            flag.store(true, Ordering::Relaxed);
        });
        let policy = DownloadPolicy { stall: Duration::from_secs(15), ..quick() };
        let ran = get(&server, policy, cancel).await;
        assert_eq!(ran.result.as_ref().unwrap_err().kind, FailureKind::Cancelled);
        assert!(ran.took < Duration::from_secs(1), "{:?}", ran.took);
        assert_eq!(ran.left_behind(), 0);
    }
}

#[test]
fn reads_both_forms_of_retry_after() {
    let now = DateTime::parse_from_rfc3339("2026-12-26T00:00:00Z").unwrap().with_timezone(&Utc);
    let read = |value: &str| {
        let mut headers = HeaderMap::new();
        headers.insert(RETRY_AFTER, value.parse().unwrap());
        retry_after(&headers, now)
    };
    assert_eq!(read("120"), Some(Duration::from_secs(120)));
    assert_eq!(read("Sat, 26 Dec 2026 00:00:30 GMT"), Some(Duration::from_secs(30)));
    assert_eq!(read("Fri, 25 Dec 2026 00:00:00 GMT"), Some(Duration::ZERO));
    assert_eq!(read("soon"), None);
}

/// 앱을 껐다 켠 것처럼 앞의 실행과 새 실행이 보관 폴더만 함께 쓴다.
struct Restarted {
    dir: tempfile::TempDir,
    store: ResumeStore,
}

impl Restarted {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let store = ResumeStore::new(&crate::state::AppPaths::from_root(dir.path().join("data")));
        Self { dir, store }
    }

    async fn get(&self, server: &Server, expected: Option<&str>) -> (Result<DownloadResult, DownloadFailure>, Vec<DownloadEvent>) {
        let events = Mutex::new(Vec::new());
        let on_event = |event| events.lock().unwrap().push(event);
        let dest = self.dir.path().join("run").join("file.exe");
        let policy = DownloadPolicy { retries: 0, ..quick() };
        let result =
            download_resumable(&server.url, &dest, true, Arc::default(), &policy, Some(&on_event), Some(&self.store), expected).await;
        (result, events.into_inner().unwrap())
    }
}

fn earlier(events: &[DownloadEvent]) -> Option<u64> {
    events.iter().find_map(|e| match e {
        DownloadEvent::Resumed { from, earlier_run: true } => Some(*from),
        _ => None,
    })
}

#[tokio::test]
async fn continues_after_the_app_was_closed_and_checks_the_whole_file() {
    fn dated(total: usize, extra: &[(&'static str, String)]) -> Vec<(&'static str, String)> {
        [
            &[
                ("Content-Length", total.to_string()),
                ("Last-Modified", "Fri, 25 Dec 2026 00:00:00 GMT".to_string()),
                ("Date", "Sat, 26 Dec 2026 00:00:00 GMT".to_string()),
            ][..],
            extra,
        ]
        .concat()
    }
    let with_etag = Server::start(|request, _| {
        if request.contains("range: bytes=8000-") && request.contains("if-range: \"v1\"") {
            rest(&body(), 8000, "\"v1\"")
        } else {
            cut(&body(), 8000, "\"v1\"")
        }
    })
    .await;
    let with_date = Server::start(move |request, _| {
        if request.contains("if-range: fri, 25 dec 2026 00:00:00 gmt") {
            let range = [("Content-Range", "bytes 8000-19999/20000".to_string())];
            vec![head("206 Partial Content", &dated(12000, &range)), Step::Send(body()[8000..].to_vec())]
        } else {
            vec![head("200 OK", &dated(20000, &[])), Step::Send(body()[..8000].to_vec())]
        }
    })
    .await;
    for server in [with_etag, with_date] {
        let pc = Restarted::new();
        assert_eq!(pc.get(&server, Some(&sha(&body()))).await.0.unwrap_err().kind, FailureKind::Network);
        let kept = pc.store.find(&server.url, None).unwrap();
        assert_eq!((kept.downloaded_bytes, kept.total_bytes, kept.file_name.as_str()), (8000, 20000, "file.exe"));

        let (result, events) = pc.get(&server, Some(&sha(&body()))).await;
        assert_eq!(result.unwrap().sha256, sha(&body()));
        assert_eq!(earlier(&events), Some(8000));
        assert!(pc.store.find(&server.url, None).is_none(), "다 받으면 남기지 않는다.");
    }
}

#[tokio::test]
async fn starts_over_when_the_kept_part_no_longer_fits() {
    let new = || body().into_iter().rev().collect::<Vec<u8>>();
    // 서버의 파일이 바뀌어 200으로 답함
    let changed = Server::start(move |_, hit| if hit == 0 { cut(&body(), 8000, "\"v1\"") } else { whole(&new(), "\"v2\"") }).await;
    let pc = Restarted::new();
    assert!(pc.get(&changed, None).await.0.is_err());
    let (result, events) = pc.get(&changed, None).await;
    assert_eq!((result.unwrap().sha256, earlier(&events)), (sha(&new()), None));

    // 서버가 같은 파일이라고 했지만 전체 해시가 다르면 처음부터 한 번 더 받는다.
    let lying = Server::start(move |request, hit| match hit {
        0 => cut(&body(), 8000, "\"v1\""),
        _ if request.contains("range: bytes=") => rest(&new(), 8000, "\"v1\""),
        _ => whole(&new(), "\"v1\""),
    })
    .await;
    let pc = Restarted::new();
    assert!(pc.get(&lying, Some(&sha(&new()))).await.0.is_err());
    let (result, _) = pc.get(&lying, Some(&sha(&new()))).await;
    assert_eq!((result.unwrap().sha256, lying.requests().len()), (sha(&new()), 3));

    // 같은 파일인지 확인할 값이 없으면 남기지 않는다.
    let plain = Server::start(|_, _| cut(&body(), 8000, "")).await;
    let pc = Restarted::new();
    assert!(pc.get(&plain, None).await.0.is_err());
    assert!(pc.store.find(&plain.url, None).is_none());
    assert!(!pc.dir.path().join("data/downloads/partial").exists());
}

#[tokio::test]
async fn a_finished_file_that_was_not_run_is_not_downloaded_again() {
    let server = Server::start(|_, _| whole(&body(), "\"v1\"")).await;
    let pc = Restarted::new();
    let expected = sha(&body());
    let done = pc.get(&server, Some(&expected)).await.0.unwrap();
    pc.store.keep_finished(&server.url, &done.file_path, &done.sha256);
    let (result, events) = pc.get(&server, Some(&expected)).await;
    assert_eq!((result.unwrap().sha256, earlier(&events)), (expected, Some(20000)));
    assert_eq!(server.requests().len(), 1);
}

/// 다 받은 뒤 옮기지 못하면 받은 내용을 남겨, 문제를 고친 뒤 새로 받지 않는다.
#[tokio::test]
async fn a_finished_file_that_could_not_be_moved_is_kept() {
    let server = Server::start(|_, _| whole(&body(), "")).await;
    let pc = Restarted::new();
    let expected = sha(&body());
    let dest = pc.dir.path().join("run").join("file.exe");
    std::fs::create_dir_all(dest.join("blocked")).unwrap();
    assert_eq!(pc.get(&server, Some(&expected)).await.0.unwrap_err().kind, FailureKind::Disk);
    std::fs::remove_dir_all(&dest).unwrap();
    let (result, events) = pc.get(&server, Some(&expected)).await;
    assert_eq!((result.unwrap().sha256, earlier(&events)), (expected, Some(20000)));
    assert_eq!(std::fs::read(&dest).unwrap(), body());
}

#[test]
fn a_copy_to_another_drive_is_checked_before_the_original_is_removed() {
    let dir = tempfile::tempdir().unwrap();
    let (from, to) = (dir.path().join("file.part"), dir.path().join("file.exe"));
    std::fs::write(&from, body()).unwrap();
    assert_eq!(copy_verified(&from, &to, &"0".repeat(64)).unwrap_err().kind(), std::io::ErrorKind::InvalidData);
    assert!(from.is_file() && !to.exists() && !dir.path().join("file.exe.copy").exists());
    copy_verified(&from, &to, &sha(&body())).unwrap();
    assert_eq!((from.exists(), std::fs::read(&to).unwrap()), (false, body()));
}

/// 시험용 임시 폴더와 다른 드라이브가 있는 PC에서는 실제로 옮긴다. Linux의 `/dev/shm`은 언제나 다른 파일 시스템이다.
#[test]
fn moves_between_real_drives() {
    let other = if cfg!(windows) { std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")) } else { "/dev/shm".into() };
    let (Ok(here), Ok(there)) = (tempfile::tempdir(), tempfile::tempdir_in(other)) else { return };
    let (from, to) = (here.path().join("file.part"), there.path().join("file.exe"));
    std::fs::write(&from, body()).unwrap();
    println!("다른 드라이브: {}", std::fs::hard_link(&from, &to).is_err_and(|e| e.kind() == std::io::ErrorKind::CrossesDevices));
    move_verified(&from, &to, &sha(&body())).unwrap();
    assert_eq!((from.exists(), std::fs::read(&to).unwrap()), (false, body()));
    assert_eq!(std::fs::read_dir(there.path()).unwrap().count(), 1);
}
