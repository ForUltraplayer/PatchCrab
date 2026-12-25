//! @file fetch.rs
//! @brief npm · PyPI · GitHub 보안 공지 · CISA KEV · NVD 조회(24시간 캐시, 호출 상한, 실패 시 이전 자료 유지)
//!
//! 외부로 보내는 값
//! - npm 저장소 · PyPI: 그곳에서 설치한 도구의 이름과 버전. 요청 하나에 패키지 하나만 넣는다.
//! - GitHub: 이미 연결된 저장소의 `owner/repo`
//! - NVD: CVE 번호
//! - CISA: 없음(전체 목록 파일을 받음)

use super::cache::{
    Cached, KevEntry, NpmAdvisory, NvdConfiguration, NvdRecord, PackageLatest, PypiVulnerability,
    SECURITY_TTL_SECS, SecurityCache, package_key,
};
use super::{clean_text, extract_ghsa_ids, kev_cves_for, kev_map, normalize_cve, packages_key};
use crate::github::{AdvisoryFetch, GitHubClient};
use crate::model::{AppEntry, LookupError, PackageManager, Severity};
use chrono::{DateTime, Utc};
use reqwest::header::{ACCEPT, ETAG, IF_NONE_MATCH, USER_AGENT};
use reqwest::{Client, StatusCode};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

const APP_USER_AGENT: &str = "AppKeep/0.1 (read-only release checker)";
const PACKAGE_CONCURRENCY: usize = 4;
const GITHUB_ADVISORY_CONCURRENCY: usize = 4;
/// 보안 공지 조회가 남겨 두는 GitHub 호출 수. 이후의 릴리스 확인과 저장소 검색에 쓴다.
pub const GITHUB_QUOTA_RESERVE: u32 = 10;
/// 키 없는 NVD의 공식 제한은 30초에 5회이다. 한 번의 확인에서 이보다 많이 부르지 않는다.
pub const NVD_MAX_PER_CHECK: usize = 5;
const NVD_WINDOW_SECS: i64 = 30;

const SMALL_BODY: usize = 8 * 1024 * 1024;
const KEV_BODY: usize = 32 * 1024 * 1024;
/// npm 패키지 전체 문서는 릴리스가 많으면 압축을 푼 크기가 수십 MB이다.
const NPM_DOCUMENT_BODY: usize = 160 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct Endpoints {
    pub npm: String,
    pub pypi: String,
    pub kev: String,
    pub nvd: String,
}

impl Default for Endpoints {
    fn default() -> Self {
        Self {
            npm: "https://registry.npmjs.org".into(),
            pypi: "https://pypi.org".into(),
            kev: "https://www.cisa.gov/sites/default/files/feeds/known_exploited_vulnerabilities.json"
                .into(),
            nvd: "https://services.nvd.nist.gov/rest/json/cves/2.0".into(),
        }
    }
}

struct Response {
    status: StatusCode,
    etag: Option<String>,
    body: Vec<u8>,
}

#[derive(Clone)]
struct Http {
    client: Client,
    endpoints: Arc<Endpoints>,
}

impl Http {
    fn get(&self, url: &str) -> reqwest::RequestBuilder {
        self.client.get(url).header(USER_AGENT, APP_USER_AGENT)
    }

    async fn send(&self, req: reqwest::RequestBuilder, max_body: usize) -> Result<Response, LookupError> {
        let transport = |e: reqwest::Error| {
            if e.is_timeout() { LookupError::Timeout } else { LookupError::Network }
        };
        let mut resp = req.send().await.map_err(transport)?;
        let status = resp.status();
        // NVD는 호출 제한을 403 · 503으로 알린다.
        let nvd_throttled = matches!(status, StatusCode::FORBIDDEN | StatusCode::SERVICE_UNAVAILABLE)
            && resp.url().as_str().starts_with(&self.endpoints.nvd);
        if status == StatusCode::TOO_MANY_REQUESTS || nvd_throttled {
            return Err(LookupError::RateLimited);
        }
        if status == StatusCode::NOT_FOUND {
            return Err(LookupError::NotFound);
        }
        if !status.is_success() && status != StatusCode::NOT_MODIFIED {
            return Err(LookupError::HttpError);
        }
        let etag = resp
            .headers()
            .get(ETAG)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        let mut body = Vec::new();
        while let Some(chunk) = resp.chunk().await.map_err(transport)? {
            if body.len() + chunk.len() > max_body {
                return Err(LookupError::TooLarge);
            }
            body.extend_from_slice(&chunk);
        }
        Ok(Response { status, etag, body })
    }

    async fn json<T: DeserializeOwned>(
        &self,
        req: reqwest::RequestBuilder,
        max_body: usize,
    ) -> Result<T, LookupError> {
        let resp = self.send(req, max_body).await?;
        serde_json::from_slice(&resp.body).map_err(|_| LookupError::InvalidResponse)
    }
}

pub fn parse_severity(raw: &str) -> Severity {
    match raw.trim().to_ascii_lowercase().as_str() {
        "critical" => Severity::Critical,
        "high" => Severity::High,
        "moderate" | "medium" => Severity::Medium,
        "low" => Severity::Low,
        _ => Severity::Unknown,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PackageQuery {
    manager: PackageManager,
    name: String,
    installed: String,
}

/// npm 이름은 `@범위/이름`의 `/`만 경로에서 이스케이프하면 된다.
fn npm_path(name: &str) -> String {
    name.replace('/', "%2f")
}

pub struct RefreshOptions<'a> {
    pub only_ids: Option<&'a HashSet<String>>,
    /// 최신 버전 조회의 캐시를 무시한다. 보안 자료의 24시간 캐시에는 적용하지 않는다.
    pub force_latest: bool,
    pub latest_ttl_secs: i64,
    pub now: DateTime<Utc>,
}

/// 앱 목록에 필요한 자료만 조회해 캐시에 반영한다. 실패는 자료별로 기록하고 오류로 올리지 않는다.
pub async fn refresh(
    cache: &mut SecurityCache,
    apps: &[AppEntry],
    github: &Arc<GitHubClient>,
    endpoints: Endpoints,
    options: RefreshOptions<'_>,
) -> crate::Result<()> {
    let now = options.now;
    let client = Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| crate::AppKeepError::Command(msg!(HttpClientFailed, detail = e)))?;
    let http = Http {
        client,
        endpoints: Arc::new(endpoints),
    };

    let targets: Vec<&AppEntry> = apps
        .iter()
        .filter(|a| options.only_ids.map_or(!a.ignored && a.received_file.is_none(), |ids| ids.contains(&a.id)))
        .collect();
    let packages: Vec<PackageQuery> = targets
        .iter()
        .filter_map(|a| {
            let pkg = a.package.as_ref()?;
            let was_checked = pkg.origin == crate::model::PackageOrigin::VersionNotFound;
            (pkg.origin.is_public() || was_checked).then(|| PackageQuery {
                manager: pkg.manager,
                name: pkg.name.clone(),
                installed: a.installed_version_raw.clone().unwrap_or_default(),
            })
        })
        .filter(|q| !q.installed.is_empty())
        .collect();
    let repos: BTreeSet<String> = targets
        .iter()
        .filter_map(|a| a.github.as_ref().map(|g| g.full_name.to_ascii_lowercase()))
        .collect();

    let latest = refresh_latest(&http, &cache.packages, &packages, &options);
    let npm = refresh_npm(&http, &cache.npm, &packages, now);
    let pypi = refresh_pypi(&http, &cache.pypi, &packages, now);
    let advisories = refresh_github(github, &cache.github, repos, now);
    let kev = refresh_kev(&http, &cache.kev, now);
    let (latest, npm, pypi, advisories, kev) = tokio::join!(latest, npm, pypi, advisories, kev);
    cache.packages.extend(latest);
    cache.npm.extend(npm);
    cache.pypi.extend(pypi);
    cache.github.extend(advisories);
    if let Some(kev) = kev {
        cache.kev = kev;
    }
    refresh_nvd(&http, cache, &targets, now).await;

    if options.only_ids.is_none() {
        prune(cache, apps);
    }
    Ok(())
}

/// 더 이상 설치돼 있지 않은 항목의 자료를 지운다.
fn prune(cache: &mut SecurityCache, apps: &[AppEntry]) {
    let installed: Vec<(PackageManager, String, String)> = apps
        .iter()
        .filter_map(|a| {
            let pkg = a.package.as_ref()?;
            let version = a.installed_version_raw.clone()?;
            Some((pkg.manager, pkg.name.clone(), version))
        })
        .collect();
    let advisory_keys: BTreeSet<String> =
        installed.iter().map(|(_, n, v)| package_key(n, v)).collect();
    let latest_keys: BTreeSet<String> =
        installed.iter().map(|(m, n, v)| packages_key(*m, n, v)).collect();
    let repos: BTreeSet<String> = apps
        .iter()
        .filter_map(|a| a.github.as_ref().map(|g| g.full_name.to_ascii_lowercase()))
        .collect();
    cache.npm.retain(|k, _| advisory_keys.contains(k));
    cache.pypi.retain(|k, _| advisory_keys.contains(k));
    cache.packages.retain(|k, _| latest_keys.contains(k));
    cache.github.retain(|k, _| repos.contains(k));
    let wanted: HashSet<String> = wanted_cves(cache, &apps.iter().collect::<Vec<_>>())
        .into_iter()
        .collect();
    cache.nvd.retain(|k, _| wanted.contains(k));
}

async fn run_limited<T: Send + 'static>(
    jobs: Vec<impl Future<Output = T> + Send + 'static>,
    limit: usize,
) -> Vec<T> {
    let sem = Arc::new(Semaphore::new(limit));
    let mut set = JoinSet::new();
    for job in jobs {
        let sem = Arc::clone(&sem);
        set.spawn(async move {
            let _permit = sem.acquire_owned().await.expect("semaphore closed");
            job.await
        });
    }
    set.join_all().await
}

#[derive(Deserialize)]
struct NpmManifest {
    version: String,
}

#[derive(Deserialize)]
struct NpmTimes {
    #[serde(default)]
    time: HashMap<String, serde_json::Value>,
}

async fn refresh_latest(
    http: &Http,
    current: &BTreeMap<String, Cached<PackageLatest>>,
    packages: &[PackageQuery],
    options: &RefreshOptions<'_>,
) -> Vec<(String, Cached<PackageLatest>)> {
    let now = options.now;
    let jobs = packages
        .iter()
        .filter_map(|q| {
            let key = packages_key(q.manager, &q.name, &q.installed);
            let previous = current.get(&key).cloned().unwrap_or_default();
            if !options.force_latest
                && previous.error.is_none()
                && previous.is_fresh(now, options.latest_ttl_secs)
            {
                return None;
            }
            let (http, q) = (http.clone(), q.clone());
            Some(async move {
                let mut entry = previous;
                let result = match q.manager {
                    PackageManager::Npm => npm_latest(&http, &q, entry.data.as_ref()).await,
                    PackageManager::Uv => pypi_latest(&http, &q).await,
                };
                entry.record(result.map(|d| (d, None)), now);
                (key, entry)
            })
        })
        .collect();
    run_limited(jobs, PACKAGE_CONCURRENCY).await
}

async fn npm_latest(
    http: &Http,
    q: &PackageQuery,
    previous: Option<&PackageLatest>,
) -> Result<PackageLatest, LookupError> {
    let base = format!("{}/{}", http.endpoints.npm, npm_path(&q.name));
    let missing = PackageLatest {
        latest_version: String::new(),
        published_at: None,
        installed_found: false,
        latest_vulnerability_ids: Vec::new(),
    };
    let latest: NpmManifest = match http.json(http.get(&format!("{base}/latest")), SMALL_BODY).await {
        Ok(m) => m,
        Err(LookupError::NotFound) => return Ok(missing),
        Err(e) => return Err(e),
    };
    let known_installed =
        latest.version == q.installed || previous.is_some_and(|p| p.installed_found);
    if !known_installed {
        let url = format!("{base}/{}", q.installed);
        match http.json::<NpmManifest>(http.get(&url), SMALL_BODY).await {
            Ok(_) => {}
            Err(LookupError::NotFound) => {
                return Ok(PackageLatest {
                    latest_version: latest.version,
                    ..missing
                });
            }
            Err(e) => return Err(e),
        }
    }
    // 배포 시각은 패키지 전체 문서에만 있다. 새 버전이 나왔을 때만 한 번 받는다.
    let published_at = match previous.filter(|p| p.latest_version == latest.version) {
        Some(p) if p.published_at.is_some() => p.published_at.clone(),
        _ if latest.version == q.installed => None,
        _ => {
            let times: NpmTimes = http.json(http.get(&base), NPM_DOCUMENT_BODY).await?;
            times
                .time
                .get(&latest.version)
                .and_then(|v| v.as_str())
                .map(str::to_string)
        }
    };
    Ok(PackageLatest {
        latest_version: latest.version,
        published_at,
        installed_found: true,
        latest_vulnerability_ids: Vec::new(),
    })
}

#[derive(Deserialize)]
struct PypiProject {
    info: PypiInfo,
    #[serde(default)]
    urls: Vec<PypiFile>,
    #[serde(default)]
    releases: HashMap<String, serde_json::Value>,
    #[serde(default)]
    vulnerabilities: Vec<PypiVuln>,
}

#[derive(Deserialize)]
struct PypiInfo {
    version: String,
}

#[derive(Deserialize)]
struct PypiFile {
    #[serde(default)]
    upload_time_iso_8601: Option<String>,
}

#[derive(Deserialize)]
struct PypiVuln {
    id: String,
    #[serde(default)]
    aliases: Vec<String>,
    #[serde(default)]
    fixed_in: Vec<String>,
    #[serde(default)]
    summary: Option<String>,
    #[serde(default)]
    details: Option<String>,
    #[serde(default)]
    link: Option<String>,
    #[serde(default)]
    withdrawn: Option<String>,
}

async fn pypi_latest(http: &Http, q: &PackageQuery) -> Result<PackageLatest, LookupError> {
    let url = format!("{}/pypi/{}/json", http.endpoints.pypi, q.name);
    let project: PypiProject = match http.json(http.get(&url), NPM_DOCUMENT_BODY).await {
        Ok(p) => p,
        Err(LookupError::NotFound) => {
            return Ok(PackageLatest {
                latest_version: String::new(),
                published_at: None,
                installed_found: false,
                latest_vulnerability_ids: Vec::new(),
            });
        }
        Err(e) => return Err(e),
    };
    let same = |v: &String| {
        super::range::compare(v, &q.installed, super::range::VersionScheme::Pep440)
            == Some(std::cmp::Ordering::Equal)
    };
    Ok(PackageLatest {
        installed_found: same(&project.info.version) || project.releases.keys().any(same),
        published_at: project.urls.iter().filter_map(|f| f.upload_time_iso_8601.clone()).min(),
        latest_vulnerability_ids: project
            .vulnerabilities
            .into_iter()
            .filter(|v| v.withdrawn.is_none())
            .flat_map(|v| std::iter::once(v.id).chain(v.aliases))
            .collect(),
        latest_version: project.info.version,
    })
}

#[derive(Deserialize)]
struct NpmBulkItem {
    id: u64,
    url: String,
    title: String,
    severity: String,
    vulnerable_versions: String,
}

async fn refresh_npm(
    http: &Http,
    current: &BTreeMap<String, Cached<Vec<NpmAdvisory>>>,
    packages: &[PackageQuery],
    now: DateTime<Utc>,
) -> Vec<(String, Cached<Vec<NpmAdvisory>>)> {
    let jobs = stale_packages(current, packages, PackageManager::Npm, now)
        .into_iter()
        .map(|(key, mut entry, q)| {
            let http = http.clone();
            async move {
                let url = format!("{}/-/npm/v1/security/advisories/bulk", http.endpoints.npm);
                let body = HashMap::from([(q.name.clone(), vec![q.installed.clone()])]);
                let req = http.client.post(&url).header(USER_AGENT, APP_USER_AGENT).json(&body);
                let result: Result<HashMap<String, Vec<NpmBulkItem>>, _> =
                    http.json(req, SMALL_BODY).await;
                entry.record(
                    result.map(|mut map| {
                        let items = map.remove(&q.name).unwrap_or_default();
                        let list = items
                            .into_iter()
                            .map(|i| NpmAdvisory {
                                ghsa_id: extract_ghsa_ids(&i.url).pop(),
                                advisory_id: format!("npm-{}", i.id),
                                title: clean_text(&i.title),
                                severity: parse_severity(&i.severity),
                                vulnerable_versions: i.vulnerable_versions,
                                url: i.url,
                            })
                            .collect();
                        (list, None)
                    }),
                    now,
                );
                (key, entry)
            }
        })
        .collect();
    run_limited(jobs, PACKAGE_CONCURRENCY).await
}

async fn refresh_pypi(
    http: &Http,
    current: &BTreeMap<String, Cached<Vec<PypiVulnerability>>>,
    packages: &[PackageQuery],
    now: DateTime<Utc>,
) -> Vec<(String, Cached<Vec<PypiVulnerability>>)> {
    #[derive(Deserialize)]
    struct VersionDocument {
        #[serde(default)]
        vulnerabilities: Vec<PypiVuln>,
    }
    let jobs = stale_packages(current, packages, PackageManager::Uv, now)
        .into_iter()
        .map(|(key, mut entry, q)| {
            let http = http.clone();
            async move {
                let url = format!("{}/pypi/{}/{}/json", http.endpoints.pypi, q.name, q.installed);
                let result: Result<VersionDocument, _> = http.json(http.get(&url), SMALL_BODY).await;
                entry.record(
                    result.map(|doc| {
                        let list = doc
                            .vulnerabilities
                            .into_iter()
                            .filter(|v| v.withdrawn.is_none())
                            .map(|v| PypiVulnerability {
                                id: v.id,
                                aliases: v.aliases,
                                fixed_in: v.fixed_in,
                                summary: v.summary.or(v.details).map(|s| clean_text(&s)),
                                url: v.link,
                            })
                            .collect();
                        (list, None)
                    }),
                    now,
                );
                (key, entry)
            }
        })
        .collect();
    run_limited(jobs, PACKAGE_CONCURRENCY).await
}

/// 24시간이 지났거나 지난번에 실패한 항목만 고른다.
fn stale_packages<T: Clone>(
    current: &BTreeMap<String, Cached<T>>,
    packages: &[PackageQuery],
    manager: PackageManager,
    now: DateTime<Utc>,
) -> Vec<(String, Cached<T>, PackageQuery)> {
    packages
        .iter()
        .filter(|q| q.manager == manager)
        .map(|q| {
            let key = package_key(&q.name, &q.installed);
            let entry = current.get(&key).cloned().unwrap_or_default();
            (key, entry, q.clone())
        })
        .filter(|(_, entry, _)| entry.error.is_some() || !entry.is_fresh(now, SECURITY_TTL_SECS))
        .collect()
}

/// 릴리스 확인이 끝난 뒤에만 부른다. 남은 호출 수가 예비분 이하이면 요청하지 않고 다음 확인으로 넘긴다.
async fn refresh_github(
    client: &Arc<GitHubClient>,
    current: &BTreeMap<String, Cached<Vec<super::cache::GithubAdvisory>>>,
    repos: BTreeSet<String>,
    now: DateTime<Utc>,
) -> Vec<(String, Cached<Vec<super::cache::GithubAdvisory>>)> {
    let mut pending: Vec<(String, Cached<Vec<_>>)> = repos
        .into_iter()
        .map(|r| {
            let entry = current.get(&r).cloned().unwrap_or_default();
            (r, entry)
        })
        .filter(|(_, e)| e.error.is_some() || !e.is_fresh(now, SECURITY_TTL_SECS))
        .collect();
    // 한도가 부족하면 뒤쪽이 밀리므로 한 번도 조회하지 않은 저장소와 오래된 자료를 앞에 둔다.
    pending.sort_by(|a, b| a.1.fetched_at.cmp(&b.1.fetched_at));

    let fetch_one = |(full_name, mut entry): (String, Cached<Vec<super::cache::GithubAdvisory>>)| {
        let client = Arc::clone(client);
        async move {
            if client.core_remaining().is_some_and(|left| left <= GITHUB_QUOTA_RESERVE) {
                return None;
            }
            let (owner, repo) = crate::split_full_name(&full_name)?;
            let etag = entry.data.is_some().then(|| entry.etag.clone()).flatten();
            match client.fetch_security_advisories(owner, repo, etag.as_deref()).await {
                Ok(AdvisoryFetch::Data { advisories, etag }) => {
                    entry.record(Ok((advisories, etag)), now);
                }
                Ok(AdvisoryFetch::NotModified) => {
                    entry.fetched_at = Some(now.to_rfc3339());
                    entry.error = None;
                }
                Err(e) => entry.record(Err(e), now),
            }
            Some((full_name, entry))
        }
    };

    let mut out = Vec::new();
    let mut rest = pending.into_iter();
    // 남은 호출 수를 모르면 한 건을 먼저 보내 확인한 뒤 나머지를 진행한다.
    if client.core_remaining().is_none()
        && let Some(first) = rest.next()
    {
        out.extend(fetch_one(first).await);
    }
    out.extend(
        run_limited(rest.map(fetch_one).collect(), GITHUB_ADVISORY_CONCURRENCY)
            .await
            .into_iter()
            .flatten(),
    );
    out
}

#[derive(Deserialize)]
struct KevDocument {
    vulnerabilities: Vec<KevItem>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct KevItem {
    #[serde(rename = "cveID")]
    cve_id: String,
    vendor_project: String,
    product: String,
    date_added: String,
    #[serde(default)]
    notes: String,
}

async fn refresh_kev(
    http: &Http,
    current: &Cached<Vec<KevEntry>>,
    now: DateTime<Utc>,
) -> Option<Cached<Vec<KevEntry>>> {
    if current.error.is_none() && current.is_fresh(now, SECURITY_TTL_SECS) {
        return None;
    }
    let mut entry = current.clone();
    let mut req = http.get(&http.endpoints.kev).header(ACCEPT, "application/json");
    if entry.data.is_some()
        && let Some(tag) = &entry.etag
    {
        req = req.header(IF_NONE_MATCH, tag);
    }
    match http.send(req, KEV_BODY).await {
        Ok(resp) if resp.status == StatusCode::NOT_MODIFIED => {
            entry.fetched_at = Some(now.to_rfc3339());
            entry.error = None;
        }
        Ok(resp) => {
            let parsed = serde_json::from_slice::<KevDocument>(&resp.body)
                .ok()
                .filter(|d| !d.vulnerabilities.is_empty())
                .ok_or(LookupError::InvalidResponse);
            entry.record(
                parsed.map(|mut doc| {
                    // 최근에 등록된 번호부터 NVD를 조회하도록 순서를 고정해 저장한다.
                    doc.vulnerabilities.sort_by(|a, b| {
                        b.date_added.cmp(&a.date_added).then_with(|| b.cve_id.cmp(&a.cve_id))
                    });
                    let list = doc
                        .vulnerabilities
                        .into_iter()
                        .filter_map(|i| {
                            Some(KevEntry {
                                cve_id: normalize_cve(&i.cve_id)?,
                                vendor: i.vendor_project.trim().to_string(),
                                product: i.product.trim().to_string(),
                                ghsa_ids: extract_ghsa_ids(&i.notes),
                            })
                        })
                        .collect();
                    (list, resp.etag)
                }),
                now,
            );
        }
        Err(e) => entry.record(Err(e), now),
    }
    Some(entry)
}

/// NVD에서 조회할 CVE 번호를 중요한 순서로 모은다.
/// winget 표의 제품은 버전 범위가, PyPI 취약점은 심각도가 필요하다.
fn wanted_cves(cache: &SecurityCache, apps: &[&AppEntry]) -> Vec<String> {
    let from_pypi = apps.iter().flat_map(|a| {
        let key = a.package.as_ref().zip(a.installed_version_raw.as_ref()).map(|(p, v)| package_key(&p.name, v));
        key.and_then(|k| cache.pypi.get(&k))
            .and_then(|e| e.data.as_ref())
            .into_iter()
            .flatten()
            .flat_map(|v| {
                std::iter::once(&v.id)
                    .chain(&v.aliases)
                    .filter_map(|id| normalize_cve(id))
            })
            .collect::<Vec<_>>()
    });
    let kev = cache.kev.data.as_deref().unwrap_or_default();
    let mapped: Vec<Vec<&str>> = apps
        .iter()
        .filter_map(|a| a.winget.as_ref())
        .filter_map(|w| kev_map::product_for_winget_id(&w.package_id))
        .map(|p| kev_cves_for(kev, p))
        .collect();
    // 한 제품의 오래된 번호가 다른 제품의 최신 번호를 밀어내지 않도록 번갈아 고른다.
    let longest = mapped.iter().map(Vec::len).max().unwrap_or(0);
    let interleaved = (0..longest)
        .flat_map(|i| mapped.iter().filter_map(move |list| list.get(i)))
        .map(|c| (*c).to_string());
    let mut seen = HashSet::new();
    from_pypi
        .chain(interleaved)
        .filter(|c| seen.insert(c.clone()))
        .collect()
}

#[derive(Deserialize)]
struct NvdDocument {
    #[serde(default)]
    vulnerabilities: Vec<NvdItem>,
}

#[derive(Deserialize)]
struct NvdItem {
    cve: NvdCve,
}

#[derive(Deserialize)]
struct NvdCve {
    id: String,
    #[serde(default)]
    descriptions: Vec<NvdDescription>,
    #[serde(default)]
    metrics: HashMap<String, Vec<NvdMetric>>,
    #[serde(default)]
    configurations: Vec<NvdConfiguration>,
}

#[derive(Deserialize)]
struct NvdDescription {
    lang: String,
    value: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct NvdMetric {
    #[serde(default, rename = "type")]
    kind: String,
    #[serde(default)]
    cvss_data: NvdCvss,
    #[serde(default)]
    base_severity: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct NvdCvss {
    #[serde(default)]
    base_severity: Option<String>,
}

/// 새 CVSS 3.x의 NVD 평가를 먼저 쓰고, 없으면 다른 판의 값을 쓴다.
fn nvd_severity(metrics: &HashMap<String, Vec<NvdMetric>>) -> Severity {
    ["cvssMetricV31", "cvssMetricV30", "cvssMetricV40", "cvssMetricV2"]
        .into_iter()
        .filter_map(|k| metrics.get(k))
        .filter_map(|list| list.iter().find(|m| m.kind == "Primary").or_else(|| list.first()))
        .filter_map(|m| m.cvss_data.base_severity.as_deref().or(m.base_severity.as_deref()))
        .map(parse_severity)
        .find(|s| *s != Severity::Unknown)
        .unwrap_or_default()
}

async fn refresh_nvd(http: &Http, cache: &mut SecurityCache, apps: &[&AppEntry], now: DateTime<Utc>) {
    let mut wanted: Vec<String> = wanted_cves(cache, apps)
        .into_iter()
        .filter(|c| {
            cache
                .nvd
                .get(c)
                .is_none_or(|e| e.error.is_some() || !e.is_fresh(now, SECURITY_TTL_SECS))
        })
        .collect();
    // 한 번도 조회하지 않은 번호 → 실패한 번호 → 오래된 자료 순서이다(안정 정렬로 앞 단계의 순서를 유지한다).
    wanted.sort_by_key(|c| {
        let entry = cache.nvd.get(c);
        (
            entry.is_some_and(|e| e.data.is_some()),
            entry.is_some(),
            entry.and_then(|e| e.fetched_at.clone()),
        )
    });

    cache.nvd_requests.retain(|t| {
        DateTime::parse_from_rfc3339(t)
            .is_ok_and(|dt| (Utc::now() - dt.with_timezone(&Utc)).num_seconds() < NVD_WINDOW_SECS)
    });
    wanted.truncate(NVD_MAX_PER_CHECK.saturating_sub(cache.nvd_requests.len()));

    let jobs = wanted
        .into_iter()
        .map(|cve| {
            let http = http.clone();
            async move {
                let url = format!("{}?cveId={cve}", http.endpoints.nvd);
                let result: Result<NvdDocument, _> = http.json(http.get(&url), SMALL_BODY).await;
                let record = result.and_then(|doc| {
                    // 번호만 예약된 항목은 빈 목록이 온다. 버전 근거가 없는 자료로 저장해 매번 다시 묻지 않는다.
                    if doc.vulnerabilities.is_empty() {
                        return Ok(NvdRecord {
                            severity: Severity::Unknown,
                            description: String::new(),
                            configurations: Vec::new(),
                        });
                    }
                    doc.vulnerabilities
                        .into_iter()
                        .map(|v| v.cve)
                        .find(|c| c.id == cve)
                        .map(|c| NvdRecord {
                            severity: nvd_severity(&c.metrics),
                            description: c
                                .descriptions
                                .iter()
                                .find(|d| d.lang == "en")
                                .map(|d| clean_text(&d.value))
                                .unwrap_or_default(),
                            configurations: c.configurations,
                        })
                        .ok_or(LookupError::InvalidResponse)
                });
                (cve, record)
            }
        })
        .collect::<Vec<_>>();
    cache
        .nvd_requests
        .extend(std::iter::repeat_n(Utc::now().to_rfc3339(), jobs.len()));
    for (cve, result) in run_limited(jobs, NVD_MAX_PER_CHECK).await {
        cache
            .nvd
            .entry(cve)
            .or_default()
            .record(result.map(|r| (r, None)), now);
    }
}
