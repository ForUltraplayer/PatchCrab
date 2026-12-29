//! @file github.rs
//! @brief GitHub HTTPS API 클라이언트 · 메모리 전용 토큰 · ETag 조건부 요청 · 1시간 캐시 · 한도 초과 복원

use crate::detect::tool_command;
use crate::message::{Message, MessageCode};
use crate::model::{LookupError, ReleaseAsset, ReleaseInfo, RepoCandidate, UntrustedText};
use crate::security::cache::{GithubAdvisory, GithubAdvisoryPackage};
use crate::state::ApiCache;
use crate::version;
use crate::PatchCrabError;
use chrono::{DateTime, Utc};
use reqwest::header::{AUTHORIZATION, ETAG, IF_NONE_MATCH, LOCATION, RETRY_AFTER, USER_AGENT};
use reqwest::{Client, StatusCode};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use tokio::sync::Mutex;
use url::Url;

const DEFAULT_API_BASE: &str = "https://api.github.com";
const MAX_REDIRECTS: usize = 5;
/// 고른 패키지의 릴리스를 찾을 때 읽는 릴리스 목록 상한(한 쪽에 100개).
const PACKAGE_RELEASE_PAGES: u32 = 3;
const RELEASE_PAGE_SIZE: u32 = 100;
/// 같은 해시의 릴리스를 찾지 못한 결과를 다시 확인하지 않는 시간.
const DIGEST_MISS_TTL_SECS: i64 = 24 * 3600;

/// 저장소의 이름과 소유자를 다시 확인하지 않는 시간. 계획을 만들 때는 이 시간과 관계없이 다시 확인한다.
const REPO_FACTS_TTL_SECS: i64 = 24 * 3600;
/// 버전 목록 한 쪽에 담는 릴리스 수의 상한
pub const RELEASE_LIST_MAX: u32 = 30;

/// 캐시 항목 형식 버전(v2부터 릴리스 `assets` 목록이 포함됨을 보장함).
pub const REPO_CACHE_FORMAT_VERSION: u32 = 2;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// 토큰 문자열이 Debug/Display/오류 출력으로 새지 않도록 감싼다.
#[derive(Clone)]
pub struct SecretToken(String);

impl SecretToken {
    pub fn new(raw: String) -> Option<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(Self(trimmed.to_string()))
        }
    }

    fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for SecretToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

impl fmt::Display for SecretToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CachedRepoEntry {
    #[serde(default)]
    pub format_version: u32,
    pub full_name: String,
    pub html_url: String,
    pub etag_repo: Option<String>,
    pub etag_release: Option<String>,
    pub release: Option<ReleaseInfo>,
    pub release_fetched_at: Option<String>,
    pub repo_fetched_at: Option<String>,
    pub include_prerelease: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archived: Option<bool>,
    /// 진단 파일에 이름을 적어도 되는지 정할 때만 쓴다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub private: Option<bool>,
    /// 최근 릴리스 태그(`<패키지 이름>@<버전>`)에 나온 패키지 이름
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tag_packages: Vec<String>,
    /// GitHub가 저장소에 붙인 번호. 이름이 바뀌어도 그대로이고, 같은 이름으로 새로 만든 저장소는 번호가 다르다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo_id: Option<u64>,
}

/// 저장소와 파일 해시로 릴리스를 찾은 결과. 찾지 못했으면 `found`가 없다.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CachedReleaseDigest {
    pub found: Option<ReleaseFileMatch>,
    pub fetched_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseFileMatch {
    pub tag: String,
    pub file_name: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CachedOwnerProbe {
    pub resolved_full_name: Option<String>,
    pub html_url: Option<String>,
    pub fetched_at: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SearchItemCache {
    pub full_name: String,
    pub owner: String,
    pub html_url: String,
    pub description: Option<String>,
    pub stars: u64,
    pub updated_at: Option<String>,
    pub archived: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CachedSearchEntry {
    pub items: Vec<SearchItemCache>,
    pub fetched_at: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CachedReleaseHistory {
    pub tags: Vec<String>,
    pub latest_tag: Option<String>,
    pub latest_date: Option<String>,
    pub has_release: bool,
    pub fetched_at: String,
}

#[derive(Debug, Clone)]
pub struct SearchOutcome {
    pub candidates: Vec<RepoCandidate>,
    pub rate_limit_remaining: Option<u32>,
    pub rate_limit_reset_at: Option<String>,
    pub from_cache: bool,
}

#[derive(Debug, Clone)]
pub enum SearchError {
    RateLimited { reset_at: Option<String> },
    Other(Message),
}

impl SearchError {
    pub fn message(&self) -> Message {
        match self {
            SearchError::RateLimited { reset_at: Some(r) } => {
                msg!(SearchRateLimitedReset, reset_at = r)
            }
            SearchError::RateLimited { reset_at: None } => msg!(SearchRateLimited),
            SearchError::Other(m) => m.clone(),
        }
    }
}

impl fmt::Display for SearchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.message().fmt(f)
    }
}

#[derive(Debug, Clone, Default)]
pub struct RepoCheckOutcome {
    pub resolved_full_name: Option<String>,
    pub release: Option<ReleaseInfo>,
    pub repo_description: Option<String>,
    pub archived: Option<bool>,
    pub tag_packages: Vec<String>,
    pub checked_at: Option<String>,
    pub from_cache: bool,
    pub stale_due_to_rate_limit: bool,
    pub rate_limit_reset_at: Option<String>,
    pub error: Option<Message>,
    pub repo_id: Option<u64>,
}

#[derive(Debug, Clone)]
pub struct ResolvedOwnerRepo {
    pub owner: String,
    pub repo: String,
    pub full_name: String,
    pub html_url: String,
}

#[derive(Clone)]
pub struct GitHubClient {
    http: Client,
    api_base: String,
    allow_insecure_for_tests: bool,
    token: Option<SecretToken>,
    cache_ttl_secs: i64,
    cache: Arc<Mutex<ApiCache>>,
    /// 마지막 응답이 알려 준 일반 API 남은 호출 수. 아직 모르면 음수이다.
    core_remaining: Arc<AtomicI64>,
}

pub enum AdvisoryFetch {
    Data {
        advisories: Vec<GithubAdvisory>,
        etag: Option<String>,
    },
    NotModified,
}

#[derive(Debug, Deserialize)]
struct ApiAdvisory {
    ghsa_id: String,
    #[serde(default)]
    cve_id: Option<String>,
    #[serde(default)]
    severity: Option<String>,
    #[serde(default)]
    summary: Option<String>,
    html_url: String,
    state: String,
    #[serde(default)]
    withdrawn_at: Option<String>,
    #[serde(default)]
    vulnerabilities: Option<Vec<ApiAdvisoryVulnerability>>,
}

#[derive(Debug, Deserialize)]
struct ApiAdvisoryVulnerability {
    #[serde(default)]
    package: Option<ApiAdvisoryPackage>,
    #[serde(default)]
    vulnerable_version_range: Option<String>,
    #[serde(default)]
    patched_versions: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ApiAdvisoryPackage {
    #[serde(default)]
    ecosystem: Option<String>,
    #[serde(default)]
    name: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ApiRepoResponse {
    #[serde(default)]
    id: Option<u64>,
    full_name: String,
    html_url: String,
    #[serde(default)]
    owner: Option<ApiSearchOwner>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    stargazers_count: u64,
    #[serde(default)]
    updated_at: Option<String>,
    #[serde(default)]
    archived: bool,
    #[serde(default)]
    private: Option<bool>,
    #[serde(default)]
    disabled: bool,
    #[serde(default)]
    fork: bool,
    #[serde(default)]
    created_at: Option<String>,
    #[serde(default)]
    pushed_at: Option<String>,
    #[serde(default)]
    license: Option<ApiLicense>,
    #[serde(default)]
    default_branch: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ApiLicense {
    #[serde(default)]
    spdx_id: Option<String>,
    #[serde(default)]
    name: Option<String>,
}

/// 설치하기 전에 확인하는 저장소의 정보
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoFacts {
    pub full_name: String,
    pub html_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<UntrustedText>,
    pub stars: u64,
    /// SPDX 식별자. 없거나 GitHub가 알아보지 못했으면 `None`이다.
    pub license: Option<String>,
    pub archived: bool,
    pub disabled: bool,
    pub fork: bool,
    pub private: bool,
    pub created_at: Option<String>,
    /// 마지막으로 코드가 올라온 시각
    pub pushed_at: Option<String>,
    pub default_branch: Option<String>,
    /// GitHub가 저장소에 붙인 번호
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<u64>,
    #[serde(skip)]
    pub(crate) etag: Option<String>,
}

/// 태그나 정식 릴리스를 찾은 결과
#[derive(Debug, Clone, Default)]
pub struct FoundRelease {
    pub release: Option<ReleaseInfo>,
    /// 정식 릴리스가 없어 시험판을 골랐음
    pub prerelease_only: bool,
    /// 패키지마다 릴리스가 따로 있는 저장소의 패키지 이름. 둘 이상이면 골라야 한다.
    pub packages: Vec<String>,
    /// 찾는 태그는 없지만 앞에 `v`가 있거나 없는 같은 버전의 태그는 있음
    pub similar_tag: Option<String>,
}

/// 저장소의 릴리스 목록 한 쪽
#[derive(Debug, Clone, Default)]
pub struct ReleasePage {
    pub releases: Vec<ReleaseInfo>,
    /// 다음 쪽이 있을 수 있음
    pub has_more: bool,
}

#[derive(Debug, Deserialize)]
struct ApiReleaseAsset {
    #[serde(default)]
    id: Option<u64>,
    name: String,
    size: u64,
    browser_download_url: String,
    #[serde(default)]
    digest: Option<String>,
    #[serde(default)]
    content_type: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ApiReleaseResponse {
    #[serde(default)]
    id: Option<u64>,
    tag_name: String,
    name: Option<String>,
    published_at: Option<String>,
    prerelease: bool,
    draft: bool,
    html_url: String,
    body: Option<String>,
    #[serde(default)]
    assets: Vec<ApiReleaseAsset>,
}

#[derive(Debug, Deserialize)]
struct ApiSearchResponse {
    items: Vec<ApiSearchRepoItem>,
}

#[derive(Debug, Deserialize)]
struct ApiSearchOwner {
    login: String,
}

#[derive(Debug, Deserialize)]
struct ApiSearchRepoItem {
    full_name: String,
    owner: Option<ApiSearchOwner>,
    html_url: String,
    description: Option<String>,
    stargazers_count: u64,
    updated_at: Option<String>,
    #[serde(default)]
    archived: bool,
}

const STRONG_CANDIDATE_MIN_STARS: u64 = 100;
const VERSION_MATCH_MIN_STARS: u64 = 20;

impl GitHubClient {
    pub fn new(cache: ApiCache, cache_ttl_secs: i64) -> crate::Result<Self> {
        let token = load_gh_token_sync();
        Self::build(DEFAULT_API_BASE.to_string(), false, token, cache, cache_ttl_secs)
    }

    #[cfg(test)]
    pub fn with_base_url(
        base_url: String,
        token: Option<SecretToken>,
        cache: ApiCache,
        cache_ttl_secs: i64,
    ) -> crate::Result<Self> {
        let allow_insecure = base_url.starts_with("http://127.0.0.1")
            || base_url.starts_with("http://localhost");
        Self::build(base_url, allow_insecure, token, cache, cache_ttl_secs)
    }

    fn build(
        api_base: String,
        allow_insecure_for_tests: bool,
        token: Option<SecretToken>,
        cache: ApiCache,
        cache_ttl_secs: i64,
    ) -> crate::Result<Self> {
        if !allow_insecure_for_tests && !api_base.starts_with("https://") {
            return Err(PatchCrabError::InvalidInput(
                msg!(GithubApiHttpsOnly),
            ));
        }
        let http = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(std::time::Duration::from_secs(15))
            .build()
            .map_err(|e| PatchCrabError::GitHub(msg!(HttpClientFailed, detail = e)))?;
        Ok(Self {
            http,
            api_base: api_base.trim_end_matches('/').to_string(),
            allow_insecure_for_tests,
            token,
            cache_ttl_secs,
            cache: Arc::new(Mutex::new(cache)),
            core_remaining: Arc::new(AtomicI64::new(-1)),
        })
    }

    pub fn has_token(&self) -> bool {
        self.token.is_some()
    }

    pub async fn export_cache(&self) -> ApiCache {
        let mut exported = self.cache.lock().await.clone();
        exported.schema_version = crate::model::SCHEMA_VERSION.to_string();
        exported.format_version = REPO_CACHE_FORMAT_VERSION;
        exported
    }

    fn validate_url(&self, raw: &str) -> Result<Url, Message> {
        let parsed = Url::parse(raw)
            .map_err(|e| msg!(UrlInvalid, detail = self.sanitize_error(&e.to_string())))?;
        if parsed.scheme() == "https" {
            return Ok(parsed);
        }
        if self.allow_insecure_for_tests
            && parsed.scheme() == "http"
            && matches!(parsed.host_str(), Some("127.0.0.1" | "localhost"))
        {
            return Ok(parsed);
        }
        Err(msg!(UrlHttpsOnly))
    }

    fn sanitize_error(&self, msg: &str) -> String {
        sanitize_error_text(msg, self.token.as_ref())
    }

    /// 네트워크 오류 원문. 토큰은 지운다.
    fn external_error(&self, e: &reqwest::Error) -> Message {
        Message::external(self.sanitize_error(&e.to_string()))
    }

    async fn get_json_with_redirects(
        &self,
        start_url: &str,
        etag: Option<&str>,
    ) -> Result<HttpFetchResult, HttpFetchError> {
        let mut current = self
            .validate_url(start_url)
            .map_err(HttpFetchError::Other)?;
        let origin_host = current.host_str().map(|h| h.to_ascii_lowercase());

        for _ in 0..=MAX_REDIRECTS {
            let mut req = self
                .http
                .get(current.as_str())
                .header(USER_AGENT, crate::product::USER_AGENT)
                .header("Accept", "application/vnd.github+json")
                .header("X-GitHub-Api-Version", "2022-11-28");

            // 다른 호스트로 리다이렉트된 경우 인증 토큰 헤더를 절대 전달하지 않는다.
            if let Some(tok) = &self.token
                && current.host_str().map(|h| h.to_ascii_lowercase()) == origin_host
            {
                req = req.header(AUTHORIZATION, format!("Bearer {}", tok.expose()));
            }
            if let Some(tag) = etag {
                req = req.header(IF_NONE_MATCH, tag);
            }

            let resp = req
                .send()
                .await
                .map_err(|e| HttpFetchError::Other(self.external_error(&e)))?;
            let status = resp.status();
            let header = |name: &str| resp.headers().get(name).and_then(|v| v.to_str().ok());
            if header("x-ratelimit-resource").is_none_or(|r| r == "core")
                && let Some(left) =
                    header("x-ratelimit-remaining").and_then(|v| v.trim().parse::<i64>().ok())
            {
                self.core_remaining.store(left, Ordering::Relaxed);
            }

            if status == StatusCode::NOT_MODIFIED {
                let new_etag = resp
                    .headers()
                    .get(ETAG)
                    .and_then(|v| v.to_str().ok())
                    .map(|s| s.to_string());
                return Ok(HttpFetchResult::NotModified { etag: new_etag });
            }

            if status.is_redirection() {
                let Some(loc) = resp.headers().get(LOCATION).and_then(|v| v.to_str().ok()) else {
                    return Err(HttpFetchError::Other(msg!(RedirectLocationMissingStatus, status = status)));
                };
                let next = current
                    .join(loc)
                    .map_err(|e| HttpFetchError::Other(msg!(RedirectUrlInvalid, detail = e)))?;
                current = self
                    .validate_url(next.as_str())
                    .map_err(HttpFetchError::Other)?;
                continue;
            }

            if status == StatusCode::TOO_MANY_REQUESTS
                || (status == StatusCode::FORBIDDEN && is_rate_limited(&resp))
            {
                let reset_at = parse_rate_limit_reset(&resp);
                return Err(HttpFetchError::RateLimited { reset_at });
            }

            if status == StatusCode::NOT_FOUND {
                return Err(HttpFetchError::NotFound);
            }

            if !status.is_success() {
                return Err(HttpFetchError::Other(msg!(HttpStatus, status = status.as_u16())));
            }

            let new_etag = resp
                .headers()
                .get(ETAG)
                .and_then(|v| v.to_str().ok())
                .map(|s| s.to_string());
            let rate_limit_remaining = resp
                .headers()
                .get("x-ratelimit-remaining")
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.trim().parse::<u32>().ok());
            let rate_limit_reset_at = parse_rate_limit_reset(&resp);
            let body = resp
                .text()
                .await
                .map_err(|e| HttpFetchError::Other(self.external_error(&e)))?;
            return Ok(HttpFetchResult::Ok {
                body,
                etag: new_etag,
                rate_limit_remaining,
                rate_limit_reset_at,
            });
        }

        Err(HttpFetchError::Other(msg!(RedirectLimit)))
    }

    /// 일반 API의 남은 호출 수. 이번 실행에서 응답을 받은 적이 없으면 `None`이다.
    pub fn core_remaining(&self) -> Option<u32> {
        u32::try_from(self.core_remaining.load(Ordering::Relaxed)).ok()
    }

    /// 저장소가 공개한 보안 공지를 최근 100건까지 읽는다.
    pub async fn fetch_security_advisories(
        &self,
        owner: &str,
        repo: &str,
        etag: Option<&str>,
    ) -> Result<AdvisoryFetch, LookupError> {
        let url = format!(
            "{}/repos/{owner}/{repo}/security-advisories?state=published&per_page=100",
            self.api_base
        );
        match self.get_json_with_redirects(&url, etag).await {
            Ok(HttpFetchResult::NotModified { .. }) => Ok(AdvisoryFetch::NotModified),
            Ok(HttpFetchResult::Ok { body, etag, .. }) => {
                let items: Vec<ApiAdvisory> =
                    serde_json::from_str(&body).map_err(|_| LookupError::InvalidResponse)?;
                let text = |v: Option<String>| v.unwrap_or_default();
                let advisories = items
                    .into_iter()
                    // 토큰을 쓰면 비공개 초안이 섞일 수 있으므로 공개된 공지만 남긴다.
                    .filter(|a| a.state == "published" && a.withdrawn_at.is_none())
                    .map(|a| GithubAdvisory {
                        cve_id: a.cve_id.as_deref().and_then(crate::security::normalize_cve),
                        ghsa_id: crate::security::extract_ghsa_ids(&a.ghsa_id)
                            .pop()
                            .unwrap_or(a.ghsa_id),
                        severity: crate::security::fetch::parse_severity(&text(a.severity)),
                        summary: crate::security::clean_text(&text(a.summary)),
                        url: a.html_url,
                        packages: a
                            .vulnerabilities
                            .unwrap_or_default()
                            .into_iter()
                            .map(|v| {
                                let (ecosystem, name) = v
                                    .package
                                    .map(|p| (text(p.ecosystem), text(p.name)))
                                    .unwrap_or_default();
                                GithubAdvisoryPackage {
                                    ecosystem,
                                    name,
                                    range: text(v.vulnerable_version_range),
                                    patched: text(v.patched_versions),
                                }
                            })
                            .collect(),
                    })
                    .collect();
                Ok(AdvisoryFetch::Data { advisories, etag })
            }
            Err(HttpFetchError::NotFound) => Err(LookupError::NotFound),
            Err(HttpFetchError::RateLimited { .. }) => Err(LookupError::RateLimited),
            Err(HttpFetchError::Other(m)) if m.code == MessageCode::HttpStatus => {
                Err(LookupError::HttpError)
            }
            Err(HttpFetchError::Other(_)) => Err(LookupError::Network),
        }
    }

    /// 소유자 URL만 있을 때 같은 소유자 아래의 후보 슬러그가 실제 저장소인지 확인한다.
    pub async fn resolve_owner_repo(
        &self,
        owner: &str,
        slugs: &[String],
    ) -> Result<Option<ResolvedOwnerRepo>, Message> {
        let now = Utc::now();
        for slug in slugs {
            let cache_key = format!("{owner}/{slug}").to_ascii_lowercase();
            {
                let guard = self.cache.lock().await;
                if let Some(cached) = guard.owner_probes.get(&cache_key)
                    && is_fresh(&cached.fetched_at, now, self.cache_ttl_secs)
                {
                    if let Some(full) = &cached.resolved_full_name
                        && let Some((o, r)) = crate::split_full_name(full)
                    {
                        return Ok(Some(ResolvedOwnerRepo {
                            owner: o.to_string(),
                            repo: r.to_string(),
                            full_name: full.clone(),
                            html_url: cached
                                .html_url
                                .clone()
                                .unwrap_or_else(|| format!("https://github.com/{full}")),
                        }));
                    }
                    continue;
                }
            }

            let url = format!("{}/repos/{owner}/{slug}", self.api_base);
            match self.get_json_with_redirects(&url, None).await {
                Ok(HttpFetchResult::Ok { body, .. }) => {
                    let repo: ApiRepoResponse = serde_json::from_str(&body)
                        .map_err(|e| msg!(RepoResponseUnreadable, detail = e))?;
                    let safe_url = sanitize_html_url(&repo.html_url, &repo.full_name);
                    {
                        let mut guard = self.cache.lock().await;
                        guard.owner_probes.insert(
                            cache_key,
                            CachedOwnerProbe {
                                resolved_full_name: Some(repo.full_name.clone()),
                                html_url: Some(safe_url.clone()),
                                fetched_at: now.to_rfc3339(),
                            },
                        );
                    }
                    if let Some((o, r)) = crate::split_full_name(&repo.full_name) {
                        return Ok(Some(ResolvedOwnerRepo {
                            owner: o.to_string(),
                            repo: r.to_string(),
                            full_name: repo.full_name,
                            html_url: safe_url,
                        }));
                    }
                }
                Err(HttpFetchError::NotFound) => {
                    let mut guard = self.cache.lock().await;
                    guard.owner_probes.insert(
                        cache_key,
                        CachedOwnerProbe {
                            resolved_full_name: None,
                            html_url: None,
                            fetched_at: now.to_rfc3339(),
                        },
                    );
                }
                Err(HttpFetchError::RateLimited { reset_at }) => {
                    let msg = match reset_at {
                        Some(r) => msg!(GithubRateLimitedReset, reset_at = r),
                        None => msg!(GithubRateLimited),
                    };
                    return Err(msg);
                }
                Err(HttpFetchError::Other(e)) => return Err(e),
                Ok(HttpFetchResult::NotModified { .. }) => {}
            }
        }
        Ok(None)
    }

    /// 저장소 이름 변경/소유자 변경 및 최신 릴리스를 캐시·ETag 기반으로 확인한다.
    ///
    /// 릴리스 태그가 `<패키지 이름>@<버전>`이고 패키지가 여럿이면 `package`로 고른 패키지의 릴리스만 돌려준다.
    /// 고르지 않았으면 릴리스를 비우고 `tag_packages`에 고를 이름을 담는다.
    ///
    /// 저장소의 이름과 소유자는 하루에 한 번만 확인한다. `force`는 릴리스를 다시 확인하게 할 뿐이다.
    pub async fn fetch_repo_and_release(
        &self,
        owner: &str,
        repo: &str,
        package: Option<&str>,
        include_prerelease: bool,
        force: bool,
    ) -> RepoCheckOutcome {
        match self.check_release(owner, repo, package, include_prerelease, force, RepoLookup::Daily).await {
            Some(outcome) => outcome,
            // 저장소가 없어졌거나 공개를 멈췄을 수 있어, 미뤄 둔 저장소 확인까지 다시 한다.
            None => self.check_release(owner, repo, package, include_prerelease, force, RepoLookup::Live).await.unwrap_or_default(),
        }
    }

    /// 저장소 확인을 건너뛰었는데 릴리스 목록까지 찾을 수 없으면 `None`이다.
    async fn check_release(
        &self,
        owner: &str,
        repo: &str,
        package: Option<&str>,
        include_prerelease: bool,
        force: bool,
        lookup: RepoLookup<'_>,
    ) -> Option<RepoCheckOutcome> {
        let now = Utc::now();
        let cache_key = match package {
            Some(package) => format!("{owner}/{repo}#{package}"),
            None => format!("{owner}/{repo}"),
        }
        .to_ascii_lowercase();
        let cached = self.cache.lock().await.repos.get(&cache_key).cloned();
        // 패키지 이름을 모으기 전에 저장한 패키지 태그 릴리스는 어느 패키지인지 알 수 없어 다시 조회한다.
        let has_current_format = cached.as_ref().is_some_and(|c| {
            c.format_version >= REPO_CACHE_FORMAT_VERSION
                && !(c.tag_packages.is_empty()
                    && c.release
                        .as_ref()
                        .is_some_and(|r| version::split_package_tag(&r.tag_name).is_some()))
        });

        // 현재 형식의 1시간 캐시가 유효하고 강제 갱신이 아니면 API를 호출하지 않는다.
        // 자산 정보가 없는 구형 캐시는 TTL과 ETag를 모두 무시하고 다시 조회한다.
        if !force
            && has_current_format
            && let Some(ref c) = cached
            && c.include_prerelease == include_prerelease
            && c.release_fetched_at
                .as_deref()
                .is_some_and(|ts| is_fresh(ts, now, self.cache_ttl_secs))
        {
            return Some(RepoCheckOutcome { error: None, ..cached_outcome(c) });
        }

        // 1단계: 저장소 메타데이터 확인(이름/소유자 변경 추적 + 소개/보관 여부 저장, 추가 호출 없음)
        let repo_url = format!("{}/repos/{owner}/{repo}", self.api_base);
        let (
            mut resolved_full_name,
            mut resolved_html_url,
            mut etag_repo,
            mut repo_description,
            mut archived,
            mut private,
            mut repo_id,
            mut repo_fetched_at,
        ) = match cached.as_ref() {
            Some(c) => (
                c.full_name.clone(),
                c.html_url.clone(),
                c.etag_repo.clone(),
                c.description.clone(),
                c.archived,
                c.private,
                c.repo_id,
                c.repo_fetched_at.clone(),
            ),
            None => (
                format!("{owner}/{repo}"),
                format!("https://github.com/{owner}/{repo}"),
                None,
                None,
                None,
                None,
                None,
                None,
            ),
        };
        // 번호와 공개 여부를 저장하지 않던 때의 값은 날짜와 관계없이 한 번 다시 받는다.
        let is_complete = private.is_some() && repo_id.is_some();
        let skips_repo = matches!(lookup, RepoLookup::Daily)
            && is_complete
            && repo_fetched_at.as_deref().is_some_and(|at| is_fresh(at, now, REPO_FACTS_TTL_SECS));

        if let RepoLookup::Known(facts) = lookup {
            resolved_html_url = facts.html_url.clone();
            resolved_full_name = facts.full_name.clone();
            etag_repo = facts.etag.clone();
            repo_description = facts.description.as_ref().map(|d| d.content.clone());
            archived = Some(facts.archived);
            private = Some(facts.private);
            repo_id = facts.id;
            repo_fetched_at = Some(now.to_rfc3339());
        } else if !skips_repo {
            // 바뀐 것이 없다는 응답에는 내용이 없으므로, 빠진 값이 있으면 전체를 다시 받는다.
            match self.get_json_with_redirects(&repo_url, etag_repo.as_deref().filter(|_| is_complete)).await {
                Ok(HttpFetchResult::Ok { body, etag, .. }) => {
                    if let Ok(parsed) = serde_json::from_str::<ApiRepoResponse>(&body) {
                        resolved_html_url = sanitize_html_url(&parsed.html_url, &parsed.full_name);
                        resolved_full_name = parsed.full_name;
                        etag_repo = etag;
                        repo_description = parsed.description.filter(|d| !d.trim().is_empty());
                        archived = Some(parsed.archived);
                        private = parsed.private.or(Some(false));
                        repo_id = parsed.id;
                    }
                }
                Ok(HttpFetchResult::NotModified { etag }) => {
                    if etag.is_some() {
                        etag_repo = etag;
                    }
                }
                Err(HttpFetchError::RateLimited { reset_at }) => {
                    return Some(rate_limited_outcome(cached.as_ref(), reset_at));
                }
                Err(HttpFetchError::NotFound) => {
                    return Some(RepoCheckOutcome {
                        error: Some(msg!(RepoNotFound)),
                        checked_at: Some(now.to_rfc3339()),
                        ..RepoCheckOutcome::default()
                    });
                }
                Err(HttpFetchError::Other(e)) => {
                    return Some(error_with_optional_cache(cached.as_ref(), e, now));
                }
            }
            repo_fetched_at = Some(now.to_rfc3339());
        }

        // 2단계: 최신 릴리스 확인(리다이렉트된 현재 full_name 사용)
        let (rel_owner, rel_repo) = crate::split_full_name(&resolved_full_name).unwrap_or((owner, repo));
        let etag_release_in = cached
            .as_ref()
            .filter(|c| has_current_format && c.include_prerelease == include_prerelease)
            .and_then(|c| c.etag_release.as_deref());

        let mut tag_packages = Vec::new();
        let mut is_gone = false;
        let (release, etag_release_out, from_cache) = if let Some(package) = package {
            match self
                .fetch_package_release(rel_owner, rel_repo, package, include_prerelease, now)
                .await
            {
                Ok((rel, packages)) => {
                    tag_packages = packages;
                    (rel, None, false)
                }
                Err(HttpFetchError::RateLimited { reset_at }) => {
                    return Some(rate_limited_outcome(cached.as_ref(), reset_at));
                }
                Err(HttpFetchError::NotFound) => {
                    is_gone = true;
                    (None, None, false)
                }
                Err(HttpFetchError::Other(e)) => {
                    return Some(error_with_optional_cache(cached.as_ref(), e, now));
                }
            }
        } else if !include_prerelease {
            let latest_url = format!("{}/repos/{rel_owner}/{rel_repo}/releases/latest", self.api_base);
            match self.get_json_with_redirects(&latest_url, etag_release_in).await {
                Ok(HttpFetchResult::Ok { body, etag, .. }) => match serde_json::from_str::<ApiReleaseResponse>(&body) {
                    Ok(item) => (
                        Some(to_release_info(item, now, self.allow_insecure_for_tests)),
                        etag,
                        false,
                    ),
                    Err(e) => {
                        return Some(error_with_optional_cache(
                            cached.as_ref(),
                            msg!(ReleaseResponseUnreadable, detail = e),
                            now,
                        ));
                    }
                },
                Ok(HttpFetchResult::NotModified { etag }) => (
                    cached.as_ref().and_then(|c| c.release.clone()),
                    etag.or_else(|| etag_release_in.map(str::to_string)),
                    true,
                ),
                Err(HttpFetchError::NotFound) => {
                    // /releases/latest가 404면 목록에서 정식 릴리스를 탐색(없으면 None).
                    match self.fetch_from_releases_list(rel_owner, rel_repo, false, now).await {
                        Ok(rel) => (rel, None, false),
                        Err(HttpFetchError::RateLimited { reset_at }) => {
                            return Some(rate_limited_outcome(cached.as_ref(), reset_at));
                        }
                        Err(HttpFetchError::NotFound) => {
                    is_gone = true;
                    (None, None, false)
                }
                        Err(HttpFetchError::Other(e)) => {
                            return Some(error_with_optional_cache(cached.as_ref(), e, now));
                        }
                    }
                }
                Err(HttpFetchError::RateLimited { reset_at }) => {
                    return Some(rate_limited_outcome(cached.as_ref(), reset_at));
                }
                Err(HttpFetchError::Other(e)) => {
                    return Some(error_with_optional_cache(cached.as_ref(), e, now));
                }
            }
        } else {
            match self.fetch_from_releases_list(rel_owner, rel_repo, true, now).await {
                Ok(rel) => (rel, None, false),
                Err(HttpFetchError::RateLimited { reset_at }) => {
                    return Some(rate_limited_outcome(cached.as_ref(), reset_at));
                }
                Err(HttpFetchError::NotFound) => {
                    is_gone = true;
                    (None, None, false)
                }
                Err(HttpFetchError::Other(e)) => {
                    return Some(error_with_optional_cache(cached.as_ref(), e, now));
                }
            }
        };

        let release = if package.is_some() {
            release
        } else if from_cache {
            // 304이면 최신 릴리스가 그대로이므로 패키지 목록도 그대로 쓴다.
            tag_packages = cached.as_ref().map(|c| c.tag_packages.clone()).unwrap_or_default();
            release
        } else if release
            .as_ref()
            .is_some_and(|r| version::split_package_tag(&r.tag_name).is_some())
        {
            match self.fetch_release_page(rel_owner, rel_repo, 1).await {
                Ok(items) => tag_packages = collect_tag_packages(&items),
                Err(HttpFetchError::RateLimited { reset_at }) => {
                    return Some(rate_limited_outcome(cached.as_ref(), reset_at));
                }
                Err(HttpFetchError::NotFound) => {}
                Err(HttpFetchError::Other(e)) => {
                    return Some(error_with_optional_cache(cached.as_ref(), e, now));
                }
            }
            release.filter(|_| tag_packages.len() <= 1)
        } else {
            release
        };

        if skips_repo && is_gone {
            return None;
        }
        let fetched_at = now.to_rfc3339();
        let entry = CachedRepoEntry {
            format_version: REPO_CACHE_FORMAT_VERSION,
            full_name: resolved_full_name.clone(),
            html_url: resolved_html_url,
            etag_repo,
            etag_release: etag_release_out,
            release: release.clone(),
            release_fetched_at: Some(fetched_at.clone()),
            repo_fetched_at,
            include_prerelease,
            description: repo_description.clone(),
            archived,
            private,
            tag_packages: tag_packages.clone(),
            repo_id,
        };
        self.cache.lock().await.repos.insert(cache_key, entry);

        Some(RepoCheckOutcome {
            resolved_full_name: Some(resolved_full_name),
            release,
            repo_description,
            archived,
            tag_packages,
            checked_at: Some(fetched_at),
            from_cache,
            stale_due_to_rate_limit: false,
            rate_limit_reset_at: None,
            error: None,
            repo_id,
        })
    }

    async fn fetch_release_page(
        &self,
        owner: &str,
        repo: &str,
        page: u32,
    ) -> Result<Vec<ApiReleaseResponse>, HttpFetchError> {
        let url = format!(
            "{}/repos/{owner}/{repo}/releases?per_page={RELEASE_PAGE_SIZE}&page={page}",
            self.api_base
        );
        match self.get_json_with_redirects(&url, None).await? {
            HttpFetchResult::Ok { body, .. } => serde_json::from_str(&body)
                .map_err(|e| HttpFetchError::Other(msg!(ReleaseListUnreadable, detail = e))),
            HttpFetchResult::NotModified { .. } => Ok(Vec::new()),
        }
    }

    /// 최신순 릴리스 목록 한 쪽. 초안은 빼고 시험판은 그대로 둔다. `package`를 정하면 그 패키지의 릴리스만 남긴다.
    pub async fn list_releases(&self, owner: &str, repo: &str, package: Option<&str>, page: u32, per_page: u32) -> Result<ReleasePage, Message> {
        let per_page = per_page.clamp(1, RELEASE_LIST_MAX);
        let url = format!("{}/repos/{owner}/{repo}/releases?per_page={per_page}&page={}", self.api_base, page.max(1));
        let items: Vec<ApiReleaseResponse> = match self.get_json_with_redirects(&url, None).await.map_err(fetch_message)? {
            HttpFetchResult::Ok { body, .. } => serde_json::from_str(&body).map_err(|e| msg!(ReleaseListUnreadable, detail = e))?,
            HttpFetchResult::NotModified { .. } => Vec::new(),
        };
        let now = Utc::now();
        let wanted = |r: &ApiReleaseResponse| {
            !r.draft && package.is_none_or(|package| version::split_package_tag(&r.tag_name).is_some_and(|(name, _)| name == package))
        };
        Ok(ReleasePage {
            has_more: items.len() == per_page as usize,
            releases: items.into_iter().filter(wanted).map(|r| to_release_info(r, now, self.allow_insecure_for_tests)).collect(),
        })
    }

    /// 고른 패키지의 가장 높은 버전 릴리스와, 그 과정에서 확인한 패키지 이름을 돌려준다.
    async fn fetch_package_release(
        &self,
        owner: &str,
        repo: &str,
        package: &str,
        include_prerelease: bool,
        now: DateTime<Utc>,
    ) -> Result<(Option<ReleaseInfo>, Vec<String>), HttpFetchError> {
        let mut packages = Vec::new();
        for page in 1..=PACKAGE_RELEASE_PAGES {
            let items = self.fetch_release_page(owner, repo, page).await?;
            let last_page = items.len() < RELEASE_PAGE_SIZE as usize;
            packages.extend(collect_tag_packages(&items));
            packages.sort_unstable();
            packages.dedup();
            let newest = items
                .into_iter()
                .filter(|r| {
                    !r.draft
                        && version::split_package_tag(&r.tag_name).is_some_and(|(name, _)| name == package)
                        && (include_prerelease || !(r.prerelease || version::is_prerelease_tag(&r.tag_name)))
                })
                // 목록은 최신순이므로 같은 버전이면 앞의 릴리스를 남긴다.
                .reduce(|best, r| {
                    match version::compare_versions(
                        version::tag_version(&best.tag_name),
                        version::tag_version(&r.tag_name),
                    ) {
                        version::VersionCompare::Older => r,
                        _ => best,
                    }
                });
            if newest.is_some() || last_page {
                return Ok((
                    newest.map(|item| to_release_info(item, now, self.allow_insecure_for_tests)),
                    packages,
                ));
            }
        }
        Ok((None, packages))
    }

    /// 저장된 해시 조회 결과. 찾지 못한 결과는 하루가 지나면 없는 것으로 본다.
    pub async fn cached_release_by_digest(&self, full_name: &str, sha256: &str) -> Option<CachedReleaseDigest> {
        self.cache
            .lock()
            .await
            .release_digests
            .get(&release_digest_key(full_name, sha256))
            .filter(|c| c.found.is_some() || is_fresh(&c.fetched_at, Utc::now(), DIGEST_MISS_TTL_SECS))
            .cloned()
    }

    /// 파일 해시가 같은 릴리스를 최신 릴리스, 최근 100개 릴리스 순서로 찾는다.
    /// GitHub가 `digest`를 제공하지 않는 릴리스는 판정에 쓰지 않는다.
    pub async fn find_release_by_digest(
        &self,
        owner: &str,
        repo: &str,
        latest: Option<&ReleaseInfo>,
        sha256: &str,
    ) -> Result<Option<ReleaseFileMatch>, Message> {
        let in_latest = latest.and_then(|rel| {
            match_digest(&rel.tag_name, rel.assets.iter().map(|a| (a.name.as_str(), a.digest.as_deref())), sha256)
        });
        let found = match in_latest {
            Some(found) => Some(found),
            None => match self.fetch_release_page(owner, repo, 1).await {
                Ok(items) => items.iter().filter(|r| !r.draft).find_map(|r| {
                    match_digest(
                        &r.tag_name,
                        r.assets.iter().map(|a| (a.name.as_str(), a.digest.as_deref())),
                        sha256,
                    )
                }),
                Err(HttpFetchError::NotFound) => None,
                Err(HttpFetchError::RateLimited { reset_at: Some(r) }) => {
                    return Err(msg!(GithubRateLimitedReset, reset_at = r));
                }
                Err(HttpFetchError::RateLimited { reset_at: None }) => return Err(msg!(GithubRateLimited)),
                Err(HttpFetchError::Other(e)) => return Err(e),
            },
        };
        self.cache.lock().await.release_digests.insert(
            release_digest_key(&format!("{owner}/{repo}"), sha256),
            CachedReleaseDigest {
                found: found.clone(),
                fetched_at: Utc::now().to_rfc3339(),
            },
        );
        Ok(found)
    }

    async fn fetch_from_releases_list(
        &self,
        owner: &str,
        repo: &str,
        include_prerelease: bool,
        now: DateTime<Utc>,
    ) -> Result<Option<ReleaseInfo>, HttpFetchError> {
        let list_url = format!("{}/repos/{owner}/{repo}/releases?per_page=10", self.api_base);
        match self.get_json_with_redirects(&list_url, None).await? {
            HttpFetchResult::Ok { body, .. } => {
                let items: Vec<ApiReleaseResponse> = serde_json::from_str(&body)
                    .map_err(|e| HttpFetchError::Other(msg!(ReleaseListUnreadable, detail = e)))?;
                let chosen = items.into_iter().find(|r| {
                    if r.draft {
                        return false;
                    }
                    if include_prerelease {
                        true
                    } else {
                        !r.prerelease && !version::is_prerelease_tag(&r.tag_name)
                    }
                });
                Ok(chosen.map(|item| to_release_info(item, now, self.allow_insecure_for_tests)))
            }
            HttpFetchResult::NotModified { .. } => Ok(None),
        }
    }

    /// 릴리스 태그 이력을 캐시 기반으로 조회한다(설치 버전 일치 여부 판정용).
    async fn fetch_release_history(
        &self,
        owner: &str,
        repo: &str,
    ) -> Result<CachedReleaseHistory, HttpFetchError> {
        let now = Utc::now();
        let cache_key = format!("{owner}/{repo}").to_ascii_lowercase();
        if let Some(cached) = self.cache.lock().await.release_histories.get(&cache_key)
            && is_fresh(&cached.fetched_at, now, self.cache_ttl_secs)
        {
            return Ok(cached.clone());
        }

        let list_url = format!("{}/repos/{owner}/{repo}/releases?per_page=30", self.api_base);
        let history = match self.get_json_with_redirects(&list_url, None).await {
            Ok(HttpFetchResult::Ok { body, .. }) => {
                let items: Vec<ApiReleaseResponse> = serde_json::from_str(&body)
                    .map_err(|e| HttpFetchError::Other(msg!(ReleaseListUnreadable, detail = e)))?;
                let non_draft: Vec<&ApiReleaseResponse> =
                    items.iter().filter(|r| !r.draft).collect();
                let latest = non_draft
                    .iter()
                    .find(|r| !r.prerelease && !version::is_prerelease_tag(&r.tag_name))
                    .or_else(|| non_draft.first());
                CachedReleaseHistory {
                    tags: non_draft.iter().map(|r| r.tag_name.clone()).collect(),
                    latest_tag: latest.map(|r| r.tag_name.clone()),
                    latest_date: latest.and_then(|r| r.published_at.clone()),
                    has_release: !non_draft.is_empty(),
                    fetched_at: now.to_rfc3339(),
                }
            }
            Ok(HttpFetchResult::NotModified { .. }) => CachedReleaseHistory {
                fetched_at: now.to_rfc3339(),
                ..CachedReleaseHistory::default()
            },
            Err(HttpFetchError::NotFound) => CachedReleaseHistory {
                fetched_at: now.to_rfc3339(),
                ..CachedReleaseHistory::default()
            },
            Err(err) => return Err(err),
        };

        self.cache
            .lock()
            .await
            .release_histories
            .insert(cache_key, history.clone());
        Ok(history)
    }

    /// 게시자가 단일 GitHub 소유자 형식일 때 검색 상위권 밖의 본인 저장소를 직접 확인한다.
    async fn probe_publisher_repo(
        &self,
        publisher: &str,
        cleaned_name: &str,
    ) -> Result<Option<SearchItemCache>, HttpFetchError> {
        let Some(owner) = valid_github_owner_candidate(publisher) else {
            return Ok(None);
        };
        let mut slugs = Vec::new();
        for raw_slug in [
            cleaned_name.replace(' ', ""),
            cleaned_name.replace(' ', "-"),
        ] {
            let trimmed = raw_slug.trim_matches('-');
            if !trimmed.is_empty()
                && trimmed
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
                && !slugs.iter().any(|s: &String| s.eq_ignore_ascii_case(trimmed))
            {
                slugs.push(trimmed.to_string());
            }
        }
        let now = Utc::now();
        for slug in slugs {
            let cache_key = format!("probe:{owner}/{slug}").to_ascii_lowercase();
            {
                let guard = self.cache.lock().await;
                if let Some(cached) = guard.owner_probes.get(&cache_key)
                    && is_fresh(&cached.fetched_at, now, self.cache_ttl_secs)
                    && cached.resolved_full_name.is_none()
                {
                    continue;
                }
            }
            let url = format!("{}/repos/{owner}/{slug}", self.api_base);
            match self.get_json_with_redirects(&url, None).await {
                Ok(HttpFetchResult::Ok { body, .. }) => {
                    let repo: ApiRepoResponse = serde_json::from_str(&body)
                        .map_err(|e| HttpFetchError::Other(msg!(RepoResponseUnreadable, detail = e)))?;
                    let safe_url = sanitize_html_url(&repo.html_url, &repo.full_name);
                    let (split_owner, _) = crate::split_full_name(&repo.full_name).unwrap_or((owner, ""));
                    let owner_login = repo
                        .owner
                        .map(|o| o.login)
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| split_owner.to_string());
                    self.cache.lock().await.owner_probes.insert(
                        cache_key,
                        CachedOwnerProbe {
                            resolved_full_name: Some(repo.full_name.clone()),
                            html_url: Some(safe_url.clone()),
                            fetched_at: now.to_rfc3339(),
                        },
                    );
                    return Ok(Some(SearchItemCache {
                        full_name: repo.full_name,
                        owner: owner_login,
                        html_url: safe_url,
                        description: repo.description,
                        stars: repo.stargazers_count,
                        updated_at: repo.updated_at,
                        archived: repo.archived,
                    }));
                }
                Err(HttpFetchError::NotFound) => {
                    self.cache.lock().await.owner_probes.insert(
                        cache_key,
                        CachedOwnerProbe {
                            resolved_full_name: None,
                            html_url: None,
                            fetched_at: now.to_rfc3339(),
                        },
                    );
                }
                Err(err) => return Err(err),
                Ok(HttpFetchResult::NotModified { .. }) => {}
            }
        }
        Ok(None)
    }

    /// 연결되지 않은 프로그램 이름으로 GitHub 저장소 후보를 검색하고 한도 정보를 함께 반환한다.
    pub async fn search_candidates_detailed(
        &self,
        app_name: &str,
        publisher: Option<&str>,
        installed_version: Option<&str>,
        probe_limit: usize,
    ) -> Result<SearchOutcome, SearchError> {
        let cleaned = clean_search_query(app_name);
        if cleaned.is_empty() {
            return Ok(SearchOutcome {
                candidates: Vec::new(),
                rate_limit_remaining: None,
                rate_limit_reset_at: None,
                from_cache: true,
            });
        }

        let now = Utc::now();
        let search_key = cleaned.to_ascii_lowercase();
        let mut from_cache = false;
        let mut rate_limit_remaining = None;
        let mut rate_limit_reset_at = None;

        let cached_items = {
            let guard = self.cache.lock().await;
            guard
                .search_queries
                .get(&search_key)
                .filter(|c| is_fresh(&c.fetched_at, now, self.cache_ttl_secs))
                .map(|c| c.items.clone())
        };

        let mut raw_items = if let Some(items) = cached_items {
            from_cache = true;
            items
        } else {
            let mut url = Url::parse(&format!("{}/search/repositories", self.api_base))
                .map_err(|e| SearchError::Other(Message::external(e)))?;
            url.query_pairs_mut()
                .append_pair("q", &format!("{cleaned} in:name"))
                .append_pair("sort", "stars")
                .append_pair("per_page", "5");

            match self.get_json_with_redirects(url.as_str(), None).await {
                Ok(HttpFetchResult::Ok {
                    body,
                    rate_limit_remaining: rem,
                    rate_limit_reset_at: rst,
                    ..
                }) => {
                    rate_limit_remaining = rem;
                    rate_limit_reset_at = rst;
                    let parsed: ApiSearchResponse = serde_json::from_str(&body)
                        .map_err(|e| SearchError::Other(msg!(SearchResponseUnreadable, detail = e)))?;
                    let items: Vec<SearchItemCache> = parsed
                        .items
                        .into_iter()
                        .map(|item| {
                            let (split_owner, _) =
                                crate::split_full_name(&item.full_name).unwrap_or(("", ""));
                            let owner_login = item
                                .owner
                                .map(|o| o.login)
                                .filter(|s| !s.is_empty())
                                .unwrap_or_else(|| split_owner.to_string());
                            SearchItemCache {
                                html_url: sanitize_html_url(&item.html_url, &item.full_name),
                                full_name: item.full_name,
                                owner: owner_login,
                                description: item.description,
                                stars: item.stargazers_count,
                                updated_at: item.updated_at,
                                archived: item.archived,
                            }
                        })
                        .collect();
                    self.cache.lock().await.search_queries.insert(
                        search_key,
                        CachedSearchEntry {
                            items: items.clone(),
                            fetched_at: now.to_rfc3339(),
                        },
                    );
                    items
                }
                Err(HttpFetchError::RateLimited { reset_at }) => {
                    return Err(SearchError::RateLimited { reset_at });
                }
                Err(HttpFetchError::NotFound) => Vec::new(),
                Err(HttpFetchError::Other(e)) => {
                    return Err(SearchError::Other(e));
                }
                Ok(HttpFetchResult::NotModified { .. }) => Vec::new(),
            }
        };

        // 검색 결과에 게시자 소유 저장소가 없을 때 직접 1회 조회한다.
        if let Some(pub_name) = publisher
            && !raw_items.iter().any(|i| i.owner.eq_ignore_ascii_case(pub_name.trim()))
        {
            match self.probe_publisher_repo(pub_name, &cleaned).await {
                Ok(Some(found)) => {
                    if !raw_items
                        .iter()
                        .any(|i| i.full_name.eq_ignore_ascii_case(&found.full_name))
                    {
                        raw_items.push(found);
                    }
                }
                Err(HttpFetchError::RateLimited { reset_at }) => {
                    return Err(SearchError::RateLimited { reset_at });
                }
                Ok(None) | Err(_) => {}
            }
        }

        let norm_app = normalize_ident(&cleaned);
        let pub_clean = clean_publisher_ident(publisher);
        let mut seen_full = HashSet::new();
        let mut candidates = Vec::new();

        for (idx, item) in raw_items.into_iter().enumerate() {
            if !seen_full.insert(item.full_name.to_ascii_lowercase()) {
                continue;
            }
            let history = if idx < probe_limit || item.owner.eq_ignore_ascii_case(publisher.unwrap_or("").trim()) {
                match crate::split_full_name(&item.full_name) {
                    Some((o, r)) => match self.fetch_release_history(o, r).await {
                        Ok(h) => Some(h),
                        Err(HttpFetchError::RateLimited { reset_at }) => {
                            return Err(SearchError::RateLimited { reset_at });
                        }
                        Err(_) => None,
                    },
                    None => None,
                }
            } else {
                None
            };

            let cand = evaluate_candidate_match(
                item,
                &norm_app,
                &pub_clean,
                installed_version,
                history.as_ref(),
            );
            candidates.push(cand);
        }

        candidates.sort_by(|a, b| {
            b.strong_match
                .cmp(&a.strong_match)
                .then_with(|| b.confidence.total_cmp(&a.confidence))
                .then_with(|| b.stars.cmp(&a.stars))
        });

        Ok(SearchOutcome {
            candidates,
            rate_limit_remaining,
            rate_limit_reset_at,
            from_cache,
        })
    }

    /// 특정 태그(설치 버전 대조용)의 릴리스 메타데이터와 자산 목록을 조회한다.
    /// 저장소가 패키지 태그를 쓰면 `package`를 주어 `<패키지 이름>@<버전>` 태그를 찾는다.
    pub async fn fetch_release_by_tag(
        &self,
        owner: &str,
        repo: &str,
        package: Option<&str>,
        tag: &str,
    ) -> Result<Option<ReleaseInfo>, Message> {
        let trimmed = tag.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }
        let mut candidates = vec![trimmed.to_string()];
        if !trimmed.starts_with('v') && !trimmed.starts_with('V') {
            candidates.push(format!("v{trimmed}"));
        }
        if let Some(package) = package {
            candidates = candidates.iter().map(|v| format!("{package}@{v}")).collect();
        }
        for t in candidates {
            if let Some(found) = self.release_at(owner, repo, &t).await? {
                return Ok(Some(found));
            }
        }
        Ok(None)
    }

    /// `tag`와 정확히 같은 태그의 릴리스. 답으로 온 릴리스의 태그가 다르면 없는 것으로 본다.
    async fn release_at(&self, owner: &str, repo: &str, tag: &str) -> Result<Option<ReleaseInfo>, Message> {
        if !is_tag_name(tag) {
            return Ok(None);
        }
        let url = format!("{}/repos/{owner}/{repo}/releases/tags/{}", self.api_base, encode_tag(tag));
        match self.get_json_with_redirects(&url, None).await {
            Ok(HttpFetchResult::Ok { body, .. }) => {
                let parsed: ApiReleaseResponse = serde_json::from_str(&body).map_err(|e| msg!(TagReleaseUnreadable, detail = e))?;
                Ok((parsed.tag_name == tag).then(|| to_release_info(parsed, Utc::now(), self.allow_insecure_for_tests)))
            }
            Ok(HttpFetchResult::NotModified { .. }) | Err(HttpFetchError::NotFound) => Ok(None),
            Err(e) => Err(fetch_message(e)),
        }
    }

    /// 배포 파일의 번호로 지금 GitHub에 있는 파일을 찾는다. 지워졌으면 `None`이다.
    pub async fn asset_by_id(&self, full_name: &str, asset_id: u64) -> Result<Option<ReleaseAsset>, Message> {
        let url = format!("{}/repos/{full_name}/releases/assets/{asset_id}", self.api_base);
        match self.get_json_with_redirects(&url, None).await {
            Ok(HttpFetchResult::Ok { body, .. }) => {
                let parsed: ApiReleaseAsset = serde_json::from_str(&body).map_err(|e| msg!(TagReleaseUnreadable, detail = e))?;
                Ok(Some(to_release_asset(parsed)))
            }
            Ok(HttpFetchResult::NotModified { .. }) | Err(HttpFetchError::NotFound) => Ok(None),
            Err(e) => Err(fetch_message(e)),
        }
    }

    /// 저장소의 정보. 이름이 바뀐 저장소는 지금 이름으로 돌려준다.
    pub async fn repo_facts(&self, owner: &str, repo: &str) -> Result<RepoFacts, Message> {
        let url = format!("{}/repos/{owner}/{repo}", self.api_base);
        let (body, etag) = match self.get_json_with_redirects(&url, None).await {
            Ok(HttpFetchResult::Ok { body, etag, .. }) => (body, etag),
            Ok(HttpFetchResult::NotModified { .. }) | Err(HttpFetchError::NotFound) => return Err(msg!(RepoNotFound)),
            Err(e) => return Err(fetch_message(e)),
        };
        let parsed: ApiRepoResponse = serde_json::from_str(&body).map_err(|e| msg!(ErrorJson, detail = e))?;
        let license = parsed.license.and_then(|l| l.spdx_id.filter(|id| id != "NOASSERTION").or(l.name));
        Ok(RepoFacts {
            html_url: sanitize_html_url(&parsed.html_url, &parsed.full_name),
            full_name: parsed.full_name,
            description: parsed.description.filter(|d| !d.trim().is_empty()).map(UntrustedText::github_repo_description),
            stars: parsed.stargazers_count,
            license,
            archived: parsed.archived,
            disabled: parsed.disabled,
            fork: parsed.fork,
            private: parsed.private.unwrap_or(false),
            created_at: parsed.created_at,
            pushed_at: parsed.pushed_at,
            default_branch: parsed.default_branch,
            id: parsed.id,
            etag,
        })
    }

    /// 새로 설치할 릴리스를 찾는다. `tag`가 있으면 그 릴리스만 찾고, 없으면 최신 정식 릴리스, 최신 시험판 순으로 찾는다.
    /// 태그는 적은 그대로 찾는다. 앞에 `v`가 있거나 없는 태그만 있으면 `similar_tag`로 알리고 대신 고르지 않는다.
    /// `facts`는 방금 확인한 저장소의 정보이고, 있으면 저장소를 다시 확인하지 않는다.
    pub async fn find_release(
        &self,
        owner: &str,
        repo: &str,
        tag: Option<&str>,
        package: Option<&str>,
        include_prerelease: bool,
        facts: Option<&RepoFacts>,
    ) -> Result<FoundRelease, Message> {
        if let Some(tag) = tag {
            // 앞에 `v`를 붙여 다시 찾지도 않는다.
            if !is_tag_name(tag) {
                return Ok(FoundRelease::default());
            }
            if let Some(release) = self.release_at(owner, repo, tag).await? {
                return Ok(FoundRelease { release: Some(release), ..FoundRelease::default() });
            }
            for similar in similar_tags(tag, package) {
                if self.release_at(owner, repo, &similar).await?.is_some() {
                    return Ok(FoundRelease { similar_tag: Some(similar), ..FoundRelease::default() });
                }
            }
            return Ok(FoundRelease::default());
        }
        let lookup = facts.map_or(RepoLookup::Live, RepoLookup::Known);
        let checked = self.check_release(owner, repo, package, include_prerelease, true, lookup).await.unwrap_or_default();
        if checked.stale_due_to_rate_limit || (checked.error.is_none() && checked.rate_limit_reset_at.is_some()) {
            return Err(match checked.rate_limit_reset_at {
                Some(reset) => msg!(GithubRateLimitedReset, reset_at = reset),
                None => msg!(GithubRateLimited),
            });
        }
        if let Some(error) = checked.error {
            return Err(error);
        }
        if checked.release.is_some() || checked.tag_packages.len() > 1 || package.is_some() {
            return Ok(FoundRelease { release: checked.release, packages: checked.tag_packages, ..FoundRelease::default() });
        }
        let release = match self.fetch_from_releases_list(owner, repo, true, Utc::now()).await {
            Ok(release) => release,
            Err(HttpFetchError::NotFound) => None,
            Err(e) => return Err(fetch_message(e)),
        };
        Ok(FoundRelease { prerelease_only: release.is_some(), release, ..FoundRelease::default() })
    }

    /// 가장 높은 정식 릴리스. 시험판만 있으면 없는 것으로 본다.
    /// GitHub의 `latest`는 올린 사람이 표시한 값을 따르므로, 시험판 표시를 빠뜨린 `-rc.1` 태그도 여기서 거른다.
    pub async fn find_stable_release(&self, owner: &str, repo: &str) -> Result<Option<ReleaseInfo>, Message> {
        let is_stable = |r: &ReleaseInfo| !r.prerelease && version::parse_version(r.version_raw()).is_ok_and(|v| v.prerelease.is_none()) && !version::is_prerelease_tag(&r.tag_name);
        let latest = self.find_release(owner, repo, None, None, false, None).await?.release;
        if latest.as_ref().is_none_or(is_stable) {
            return Ok(latest);
        }
        let listed = self.fetch_release_page(owner, repo, 1).await.map_err(fetch_message)?;
        Ok(listed
            .into_iter()
            .filter(|r| !r.draft)
            .map(|r| to_release_info(r, Utc::now(), self.allow_insecure_for_tests))
            .filter(is_stable)
            .reduce(|best, r| match version::compare_versions(best.version_raw(), r.version_raw()) {
                version::VersionCompare::Older => r,
                _ => best,
            }))
    }

    /// HTTPS 텍스트 파일(체크섬 목록 등)을 최대 바이트 상한 내에서 읽는다.
    pub async fn fetch_text_https(&self, url: &str, max_bytes: usize) -> Result<String, Message> {
        let mut current = self.validate_url(url)?;
        for _ in 0..=MAX_REDIRECTS {
            let resp = self
                .http
                .get(current.as_str())
                .header(USER_AGENT, crate::product::USER_AGENT)
                .send()
                .await
                .map_err(|e| self.external_error(&e))?;
            let status = resp.status();
            if status.is_redirection() {
                let Some(loc) = resp.headers().get(LOCATION).and_then(|v| v.to_str().ok()) else {
                    return Err(msg!(RedirectLocationMissing));
                };
                let next = current
                    .join(loc)
                    .map_err(|e| msg!(RedirectUrlInvalid, detail = e))?;
                current = self.validate_url(next.as_str())?;
                continue;
            }
            if !status.is_success() {
                return Err(msg!(ChecksumHttpError, status = status.as_u16()));
            }
            let mut resp = resp;
            let mut buf = Vec::new();
            while let Some(chunk) = resp
                .chunk()
                .await
                .map_err(|e| self.external_error(&e))?
            {
                if buf.len().saturating_add(chunk.len()) > max_bytes {
                    return Err(msg!(ChecksumTooLarge));
                }
                buf.extend_from_slice(&chunk);
            }
            return String::from_utf8(buf).map_err(|_| msg!(ChecksumEncodingInvalid));
        }
        Err(msg!(ChecksumRedirectLimit))
    }

    /// 연결되지 않은 프로그램 이름으로 GitHub 저장소 후보를 검색한다(자동 연결하지 않음).
    pub async fn search_candidates(
        &self,
        app_name: &str,
        publisher: Option<&str>,
    ) -> Result<Vec<RepoCandidate>, SearchError> {
        self.search_candidates_detailed(app_name, publisher, None, 5)
            .await
            .map(|o| o.candidates)
    }
}

fn evaluate_candidate_match(
    item: SearchItemCache,
    norm_app: &str,
    pub_clean: &str,
    installed_version: Option<&str>,
    history: Option<&CachedReleaseHistory>,
) -> RepoCandidate {
    let (_, repo) = crate::split_full_name(&item.full_name).unwrap_or(("", ""));
    let norm_repo = normalize_ident(repo);
    let owner_norm = normalize_ident(&item.owner);
    let exact_name = !norm_app.is_empty() && norm_repo == norm_app;

    let publisher_matched = !pub_clean.is_empty()
        && !owner_norm.is_empty()
        && (owner_norm == pub_clean
            || (pub_clean != norm_app
                && pub_clean.len() >= 4
                && owner_norm.len() >= 4
                && (owner_norm.contains(pub_clean) || pub_clean.contains(&owner_norm))));
    let distinct_publisher = publisher_matched && pub_clean != norm_app;

    let version_matched = match (installed_version, history) {
        (Some(inst), Some(h)) if !inst.trim().is_empty() => h
            .tags
            .iter()
            .any(|tag| version::compare_versions(inst, tag) == version::VersionCompare::Equal),
        _ => false,
    };

    let has_release = history.is_some_and(|h| h.has_release);
    let strong_match = !item.archived
        && has_release
        && exact_name
        && ((publisher_matched
            && (distinct_publisher || version_matched || item.stars >= STRONG_CANDIDATE_MIN_STARS))
            || (version_matched && item.stars >= VERSION_MATCH_MIN_STARS));

    let (confidence, reason) = if item.archived && exact_name {
        (0.25, msg!(MatchArchived))
    } else if exact_name && !has_release && history.is_some() {
        (0.32, msg!(MatchNameNoRelease))
    } else if strong_match && publisher_matched && version_matched {
        (0.97, msg!(MatchNamePublisherVersion))
    } else if strong_match && publisher_matched {
        (0.92, msg!(MatchNamePublisher))
    } else if strong_match && version_matched {
        (0.86, msg!(MatchNameVersionHistory))
    } else if exact_name {
        (0.45, msg!(MatchNameOnly))
    } else if !norm_app.is_empty() && (norm_repo.contains(norm_app) || norm_app.contains(&norm_repo)) {
        (0.35, msg!(MatchNamePartial))
    } else {
        (0.25, msg!(MatchQuerySimilar))
    };

    RepoCandidate {
        html_url: item.html_url,
        full_name: item.full_name,
        owner: item.owner,
        description: item.description,
        stars: item.stars,
        updated_at: item.updated_at,
        latest_release_date: history.and_then(|h| h.latest_date.clone()),
        latest_release_tag: history.and_then(|h| h.latest_tag.clone()),
        publisher_matched,
        version_matched,
        strong_match,
        match_reason: reason.to_string(),
        match_reason_i18n: Some(reason),
        confidence,
    }
}

enum HttpFetchResult {
    Ok {
        body: String,
        etag: Option<String>,
        rate_limit_remaining: Option<u32>,
        rate_limit_reset_at: Option<String>,
    },
    NotModified { etag: Option<String> },
}

/// 릴리스를 확인할 때 저장소의 이름과 소유자를 어떻게 알아낼지
#[derive(Clone, Copy)]
enum RepoLookup<'a> {
    /// 하루 안에 확인했으면 저장해 둔 값을 쓴다.
    Daily,
    Live,
    Known(&'a RepoFacts),
}

/// Git 태그로 있을 수 있는 이름인지. `\`와 `..`는 주소를 읽을 때 폴더를 옮기는 것으로 바뀌어, 다른 저장소나 다른 릴리스를 가리킬 수 있다.
pub(crate) fn is_tag_name(tag: &str) -> bool {
    !tag.is_empty() && tag != "." && !tag.contains("..") && !tag.contains(|c: char| c == '\\' || c.is_control())
}

/// 태그를 URL 경로 한 칸에 넣는다.
fn encode_tag(tag: &str) -> String {
    tag.bytes()
        .map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { char::from(b).to_string() } else { format!("%{b:02X}") })
        .collect()
}

/// `tag`와 버전이 같을 수 있는 다른 표기. 있는지 찾아 알려 주기만 한다.
fn similar_tags(tag: &str, package: Option<&str>) -> Vec<String> {
    let (prefix, plain) = match version::split_package_tag(tag) {
        Some((name, plain)) => (format!("{name}@"), plain),
        None => (package.map(|name| format!("{name}@")).unwrap_or_default(), tag),
    };
    let toggled = plain.strip_prefix(['v', 'V']).map_or_else(|| format!("v{plain}"), str::to_string);
    [format!("{prefix}{plain}"), format!("{prefix}{toggled}")].into_iter().filter(|other| other != tag).collect()
}

enum HttpFetchError {
    NotFound,
    RateLimited { reset_at: Option<String> },
    Other(Message),
}

fn to_release_info(
    item: ApiReleaseResponse,
    now: DateTime<Utc>,
    allow_insecure_for_tests: bool,
) -> ReleaseInfo {
    let age_days = item
        .published_at
        .as_deref()
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .map(|dt| (now - dt.with_timezone(&Utc)).num_days().max(0));
    let html_url = if item.html_url.starts_with("https://")
        || (allow_insecure_for_tests && item.html_url.starts_with("http://127.0.0.1"))
    {
        item.html_url
    } else {
        String::new()
    };
    let release_notes = item
        .body
        .filter(|b| !b.trim().is_empty())
        .map(UntrustedText::github_release_notes);

    let assets = item
        .assets
        .into_iter()
        .filter(|a| {
            a.browser_download_url.starts_with("https://")
                || (allow_insecure_for_tests
                    && (a.browser_download_url.starts_with("http://127.0.0.1")
                        || a.browser_download_url.starts_with("http://localhost")))
        })
        .map(to_release_asset)
        .collect();

    ReleaseInfo {
        display_version: version::display_version(version::tag_version(&item.tag_name)),
        tag_name: item.tag_name,
        name: item.name,
        published_at: item.published_at,
        age_days,
        prerelease: item.prerelease,
        html_url,
        release_notes,
        assets,
        file_version: None,
        id: item.id,
    }
}

fn to_release_asset(a: ApiReleaseAsset) -> ReleaseAsset {
    ReleaseAsset {
        name: a.name,
        size: a.size,
        download_url: a.browser_download_url,
        digest: a.digest,
        content_type: a.content_type,
        id: a.id,
    }
}

fn collect_tag_packages(items: &[ApiReleaseResponse]) -> Vec<String> {
    let mut packages: Vec<String> = items
        .iter()
        .filter(|r| !r.draft)
        .filter_map(|r| version::split_package_tag(&r.tag_name))
        .map(|(package, _)| package.to_string())
        .collect();
    packages.sort_unstable();
    packages.dedup();
    packages
}

pub(crate) fn release_digest_key(full_name: &str, sha256: &str) -> String {
    format!("{full_name}#{sha256}").to_ascii_lowercase()
}

fn match_digest<'a>(
    tag: &str,
    files: impl Iterator<Item = (&'a str, Option<&'a str>)>,
    sha256: &str,
) -> Option<ReleaseFileMatch> {
    // `latest`처럼 버전을 읽을 수 없는 태그는 설치 버전의 근거가 되지 않는다.
    version::parse_version(version::tag_version(tag)).ok()?;
    files
        .filter_map(|(name, digest)| Some((name, digest?.strip_prefix("sha256:")?)))
        .find(|(_, digest)| digest.eq_ignore_ascii_case(sha256))
        .map(|(name, _)| ReleaseFileMatch {
            tag: tag.to_string(),
            file_name: name.to_string(),
        })
}

fn sanitize_html_url(raw: &str, full_name: &str) -> String {
    if raw.starts_with("https://github.com/") {
        raw.to_string()
    } else {
        format!("https://github.com/{full_name}")
    }
}

/// 저장해 둔 결과를 그대로 돌려줄 때의 값
fn cached_outcome(c: &CachedRepoEntry) -> RepoCheckOutcome {
    RepoCheckOutcome {
        resolved_full_name: Some(c.full_name.clone()),
        release: c.release.clone(),
        repo_description: c.description.clone(),
        archived: c.archived,
        tag_packages: c.tag_packages.clone(),
        checked_at: c.release_fetched_at.clone(),
        from_cache: true,
        repo_id: c.repo_id,
        ..RepoCheckOutcome::default()
    }
}

fn rate_limited_outcome(cached: Option<&CachedRepoEntry>, reset_at: Option<String>) -> RepoCheckOutcome {
    if let Some(c) = cached {
        RepoCheckOutcome {
            stale_due_to_rate_limit: true,
            rate_limit_reset_at: reset_at,
            error: Some(msg!(RateLimitedShowingLast)),
            ..cached_outcome(c)
        }
    } else {
        RepoCheckOutcome {
            checked_at: None,
            from_cache: false,
            stale_due_to_rate_limit: true,
            rate_limit_reset_at: reset_at,
            error: Some(msg!(RateLimitedNoCache)),
            ..RepoCheckOutcome::default()
        }
    }
}

fn error_with_optional_cache(
    cached: Option<&CachedRepoEntry>,
    error: Message,
    now: DateTime<Utc>,
) -> RepoCheckOutcome {
    if let Some(c) = cached {
        RepoCheckOutcome { error: Some(msg!(ErrorShowingCache, detail = error)), ..cached_outcome(c) }
    } else {
        RepoCheckOutcome {
            checked_at: Some(now.to_rfc3339()),
            error: Some(error),
            ..RepoCheckOutcome::default()
        }
    }
}

fn fetch_message(error: HttpFetchError) -> Message {
    match error {
        HttpFetchError::RateLimited { reset_at: Some(reset) } => msg!(GithubRateLimitedReset, reset_at = reset),
        HttpFetchError::RateLimited { reset_at: None } => msg!(GithubRateLimited),
        HttpFetchError::NotFound => msg!(RepoNotFound),
        HttpFetchError::Other(message) => message,
    }
}

fn is_rate_limited(resp: &reqwest::Response) -> bool {
    resp.headers()
        .get("x-ratelimit-remaining")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.trim() == "0")
        || resp.headers().contains_key(RETRY_AFTER)
}

fn parse_rate_limit_reset(resp: &reqwest::Response) -> Option<String> {
    if let Some(epoch_str) = resp
        .headers()
        .get("x-ratelimit-reset")
        .and_then(|v| v.to_str().ok())
        && let Ok(epoch) = epoch_str.trim().parse::<i64>()
        && let Some(dt) = DateTime::<Utc>::from_timestamp(epoch, 0)
    {
        return Some(dt.to_rfc3339());
    }
    if let Some(secs) = resp
        .headers()
        .get(RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        && let Ok(s) = secs.trim().parse::<i64>()
    {
        return Some((Utc::now() + chrono::Duration::seconds(s.max(0))).to_rfc3339());
    }
    None
}

fn is_fresh(rfc3339: &str, now: DateTime<Utc>, ttl_secs: i64) -> bool {
    let Ok(dt) = DateTime::parse_from_rfc3339(rfc3339) else {
        return false;
    };
    // 시계가 앞서 있던 때에 적은 시각은 오래된 것으로 본다.
    (0..ttl_secs).contains(&(now - dt.with_timezone(&Utc)).num_seconds())
}

fn normalize_ident(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn clean_publisher_ident(raw: Option<&str>) -> String {
    let Some(raw) = raw else {
        return String::new();
    };
    let drop_words = [
        "inc",
        "ltd",
        "llc",
        "corp",
        "corporation",
        "co",
        "gmbh",
        "software",
        "limited",
        "project",
        "the",
        "team",
        "studios",
        "contributors",
        "developers",
        "dev",
        "foundation",
    ];
    raw.split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .filter(|t| !drop_words.contains(&t.to_ascii_lowercase().as_str()))
        .map(|t| t.to_ascii_lowercase())
        .collect()
}

fn valid_github_owner_candidate(raw: &str) -> Option<&str> {
    let trimmed = raw.trim();
    if trimmed.len() < 2 || trimmed.len() > 39 || trimmed.contains(char::is_whitespace) {
        return None;
    }
    if trimmed.starts_with('-') || trimmed.ends_with('-') {
        return None;
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-')
    {
        return None;
    }
    let blocked = [
        "microsoft", "google", "apple", "adobe", "nvidia", "amd", "intel", "oracle", "meta",
        "mozilla", "brave", "discord", "valve", "steam", "realtek", "qualcomm", "mediatek",
        "hancom", "naver", "kakao",
    ];
    if blocked.contains(&trimmed.to_ascii_lowercase().as_str()) {
        return None;
    }
    Some(trimmed)
}

fn strip_hyphen_version_suffix(token: &str) -> &str {
    let parts: Vec<(usize, &str)> = token.match_indices('-').collect();
    for (pos, _) in parts {
        let rest = &token[pos + 1..];
        let starts_ver = rest.starts_with(|c: char| c.is_ascii_digit())
            || (rest.starts_with(['v', 'V'])
                && rest[1..].starts_with(|c: char| c.is_ascii_digit()));
        if starts_ver && pos > 0 {
            return &token[..pos];
        }
    }
    token
}

fn clean_search_query(raw: &str) -> String {
    let drop_words = [
        "capture", "and", "analysis", "tool", "version", "x64", "x86", "64-bit", "32-bit",
        "portable", "setup", "installer", "windows", "desktop", "for", "edition", "lite",
    ];
    let mut parts = Vec::new();
    for tok in raw.split(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | '[' | ']')) {
        let t = strip_hyphen_version_suffix(tok.trim());
        if t.is_empty() {
            continue;
        }
        let lower = t.to_ascii_lowercase();
        if drop_words.contains(&lower.as_str()) {
            continue;
        }
        if t.chars().all(|c| c.is_ascii_digit() || c == '.') {
            continue;
        }
        if t.starts_with('v') && t[1..].chars().all(|c| c.is_ascii_digit() || c == '.') {
            continue;
        }
        parts.push(t);
        if parts.len() >= 3 {
            break;
        }
    }
    parts.join(" ")
}

const GH: &str = if cfg!(windows) { "gh.exe" } else { "gh" };

/// 실행 시점에 `gh auth token`을 호출해 메모리에서만 토큰을 획득한다.
fn load_gh_token_sync() -> Option<SecretToken> {
    let mut cmd = std::process::Command::new(tool_command::find_on_path(GH)?);
    cmd.args(["auth", "token"]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    crate::update::sys::outside_app_image(&mut cmd);
    let output = cmd.output().ok()?;
    if !output.status.success() {
        return None;
    }
    let raw = String::from_utf8(output.stdout).ok()?;
    SecretToken::new(raw)
}

pub fn sanitize_error_text(msg: &str, token: Option<&SecretToken>) -> String {
    let mut cleaned = msg.to_string();
    if let Some(tok) = token {
        cleaned = cleaned.replace(tok.expose(), "[REDACTED]");
    }
    cleaned
}

pub fn empty_cache_maps() -> (HashMap<String, CachedRepoEntry>, HashMap<String, CachedOwnerProbe>) {
    (HashMap::new(), HashMap::new())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    fn count(seen: &std::sync::Mutex<Vec<String>>, path: &str) -> usize {
        seen.lock().unwrap().iter().filter(|p| *p == path).count()
    }

    /// 저장소의 이름과 소유자는 하루에 한 번만 확인하고, 릴리스는 강제로 새로 고칠 때마다 확인한다.
    #[tokio::test]
    async fn asks_for_the_repo_once_a_day_unless_it_is_gone() {
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let (log, gone) = (Arc::clone(&seen), Arc::new(std::sync::atomic::AtomicBool::new(false)));
        let is_gone = Arc::clone(&gone);
        let base = spawn_mock_server(move |path, _| {
            log.lock().unwrap().push(path.clone());
            match path.as_str() {
                _ if is_gone.load(Ordering::Relaxed) => (404, vec![], "{}".into()),
                "/repos/acme/tool" => (200, vec![], r#"{"id":5,"full_name":"acme/tool","html_url":"https://github.com/acme/tool"}"#.into()),
                "/repos/acme/tool/releases/latest" => (200, vec![], release_json("v1.0.0", "")),
                _ => (404, vec![], "{}".into()),
            }
        })
        .await;
        let client = GitHubClient::with_base_url(base.clone(), None, ApiCache::default(), 3600).unwrap();
        for _ in 0..3 {
            let checked = client.fetch_repo_and_release("acme", "tool", None, false, true).await;
            assert_eq!((checked.repo_id, checked.release.is_some()), (Some(5), true));
        }
        assert_eq!((count(&seen, "/repos/acme/tool"), count(&seen, "/repos/acme/tool/releases/latest")), (1, 3));

        // 하루가 지났으면 다시 확인한다.
        let mut cache = client.export_cache().await;
        cache.repos.get_mut("acme/tool").unwrap().repo_fetched_at = Some((Utc::now() - chrono::Duration::hours(25)).to_rfc3339());
        let client = GitHubClient::with_base_url(base, None, cache, 3600).unwrap();
        client.fetch_repo_and_release("acme", "tool", None, false, true).await;
        assert_eq!(count(&seen, "/repos/acme/tool"), 2);

        gone.store(true, Ordering::Relaxed);
        let missing = client.fetch_repo_and_release("acme", "tool", None, false, true).await;
        assert_eq!((missing.error.map(|e| e.code), missing.release), (Some(MessageCode::RepoNotFound), None));
        assert_eq!(count(&seen, "/repos/acme/tool"), 3);
    }

    /// 확인해 둔 저장소의 정보를 넘기면 같은 요청을 되풀이하지 않는다.
    #[tokio::test]
    async fn known_repo_facts_are_not_fetched_again() {
        let (base, seen) = package_repo(&["v2.0.0"]).await;
        let client = GitHubClient::with_base_url(base, None, ApiCache::default(), 3600).unwrap();
        let facts = client.repo_facts("acme", "mono").await.unwrap();
        client.find_release("acme", "mono", None, None, false, Some(&facts)).await.unwrap();
        assert_eq!(count(&seen, "/repos/acme/mono"), 1);
    }

    /// 태그로 저장소 주소를 바꿔 다른 저장소나 다른 릴리스를 받게 하지 못한다.
    #[tokio::test]
    async fn a_tag_never_reaches_another_repo_or_release() {
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let log = Arc::clone(&seen);
        let base = spawn_mock_server(move |path, _| {
            log.lock().unwrap().push(path.clone());
            match path.as_str() {
                "/repos/evil/repo/releases/tags/v1.0" | "/repos/trusted/app/releases/tags/v1.0" => (200, vec![], release_json("v1.0", "")),
                "/repos/trusted/app/releases/latest" => (200, vec![], release_json("v9.0", "")),
                // 다른 릴리스로 답하는 서버
                "/repos/trusted/app/releases/tags/v2.0" => (200, vec![], release_json("v2.0.1", "")),
                "/repos/trusted/app/releases/tags/release%2F1.0%2Bb%20%231" => (200, vec![], release_json("release/1.0+b #1", "")),
                _ => (404, vec![], "{}".into()),
            }
        })
        .await;
        let client = GitHubClient::with_base_url(base, None, ApiCache::default(), 3600).unwrap();
        let find = async |tag: &str| client.find_release("trusted", "app", Some(tag), None, false, None).await.unwrap();
        for tag in [r"..\..\..\..\evil\repo\releases\tags\v1.0", r"v1.0\..\..\latest", "..", ".", "a/../../latest", "v1.0\n", "v1.0\u{1b}[2J", "\u{7f}", ""] {
            let found = find(tag).await;
            assert_eq!((found.release, found.similar_tag), (None, None), "{tag:?}");
            assert_eq!(client.release_at("trusted", "app", tag).await.unwrap(), None, "{tag:?}");
            assert_eq!(client.fetch_release_by_tag("trusted", "app", Some(r"..\x"), "1.0").await.unwrap(), None);
        }
        assert_eq!(*seen.lock().unwrap(), Vec::<String>::new(), "쓸 수 없는 태그로는 요청하지 않는다.");
        assert_eq!(find("v2.0").await.release, None);
        for tag in ["v1.0", "release/1.0+b #1"] {
            assert_eq!(find(tag).await.release.map(|r| r.tag_name).as_deref(), Some(tag));
        }
        assert_eq!(encode_tag("%2e%2e@한"), "%252e%252e%40%ED%95%9C");
    }

    /// 시계가 앞서 있던 때에 저장한 값은 시계를 맞춘 뒤 바로 다시 확인한다.
    #[test]
    fn a_time_in_the_future_is_not_fresh() {
        let now = Utc::now();
        let at = |secs: i64| is_fresh(&(now + chrono::Duration::seconds(secs)).to_rfc3339(), now, 60);
        assert_eq!([at(0), at(-59), at(-60), at(5), at(86_400)], [true, true, false, false, false]);
        assert!(!is_fresh("yesterday", now, 60));
    }

    #[tokio::test]
    async fn lists_one_page_of_releases_with_one_request() {
        let (base, seen) = package_repo(&["@acme/web@9.0.0", "@acme/cli@1.2.0", "@acme/cli@1.3.0-rc.1"]).await;
        let client = GitHubClient::with_base_url(base, None, ApiCache::default(), 3600).unwrap();
        let page = client.list_releases("acme", "mono", Some("@acme/cli"), 1, 3).await.unwrap();
        let tags: Vec<_> = page.releases.iter().map(|r| r.tag_name.as_str()).collect();
        assert_eq!((tags, page.has_more), (vec!["@acme/cli@1.2.0", "@acme/cli@1.3.0-rc.1"], true));
        assert_eq!(seen.lock().unwrap().len(), 1);
    }

    #[test]
    fn similar_tags_differ_only_in_the_prefix() {
        assert_eq!(similar_tags("1.2.0", None), ["v1.2.0"]);
        assert_eq!(similar_tags("v1.2.0", None), ["1.2.0"]);
        assert_eq!(similar_tags("tool@1.2.0", None), ["tool@v1.2.0"]);
        assert_eq!(similar_tags("1.2.0", Some("tool")), ["tool@1.2.0", "tool@v1.2.0"]);
    }

    /// PATH에 짝이 없는 큰따옴표가 있어도 그 뒤의 폴더에서 `gh`를 찾는다.
    #[cfg(windows)]
    #[test]
    fn finds_gh_after_an_unbalanced_quote_in_path() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("gh.exe");
        std::fs::write(&exe, b"x").unwrap();
        let path = format!(r#"C:\Windows;C:\Program Files\PowerShell\7";{}"#, dir.path().display());
        assert_eq!(tool_command::find_in(std::ffi::OsStr::new(&path), GH), Some(exe));
    }

    async fn spawn_mock_server(
        handler: impl Fn(String, String) -> (u16, Vec<(String, String)>, String) + Send + Sync + 'static,
    ) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handler = Arc::new(handler);
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let h = Arc::clone(&handler);
                tokio::spawn(async move {
                    let Some(req) = crate::testing::read_request(&mut sock).await else { return };
                    let first_line = req.lines().next().unwrap_or("");
                    let path = first_line.split_whitespace().nth(1).unwrap_or("/").to_string();
                    let (status, headers, body) = h(path, req);
                    let reason = match status {
                        200 => "OK",
                        301 => "Moved Permanently",
                        304 => "Not Modified",
                        403 => "Forbidden",
                        404 => "Not Found",
                        429 => "Too Many Requests",
                        _ => "Status",
                    };
                    let mut resp = format!(
                        "HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\nConnection: close\r\nContent-Type: application/json\r\n",
                        body.len()
                    );
                    for (k, v) in headers {
                        resp.push_str(&format!("{k}: {v}\r\n"));
                    }
                    resp.push_str("\r\n");
                    resp.push_str(&body);
                    crate::testing::reply(sock, resp.as_bytes()).await;
                });
            }
        });
        format!("http://127.0.0.1:{}", addr.port())
    }

    #[tokio::test]
    async fn tracks_repo_owner_change_and_caches_with_etag_304() {
        let hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let hits_clone = Arc::clone(&hits);
        let base = spawn_mock_server(move |path, req| {
            hits_clone.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if path == "/repos/old-owner/demo" {
                return (
                    301,
                    vec![("Location".into(), "/repos/new-owner/demo-renamed".into())],
                    String::new(),
                );
            }
            if path == "/repos/new-owner/demo-renamed" {
                return (
                    200,
                    vec![("ETag".into(), "\"repo-v1\"".into())],
                    r#"{"full_name":"new-owner/demo-renamed","html_url":"https://github.com/new-owner/demo-renamed"}"#.into(),
                );
            }
            if path == "/repos/new-owner/demo-renamed/releases/latest" {
                if req.to_ascii_lowercase().contains("if-none-match: \"rel-v1\"") {
                    return (304, vec![("ETag".into(), "\"rel-v1\"".into())], String::new());
                }
                return (
                    200,
                    vec![("ETag".into(), "\"rel-v1\"".into())],
                    r#"{"tag_name":"v1.5.0","name":"v1.5.0","published_at":"2026-01-01T00:00:00Z","prerelease":false,"draft":false,"html_url":"https://github.com/new-owner/demo-renamed/releases/tag/v1.5.0","body":"Release notes"}"#.into(),
                );
            }
            (404, vec![], "{}".into())
        })
        .await;

        let client = GitHubClient::with_base_url(base, None, ApiCache::default(), 3600).unwrap();
        let first = client.fetch_repo_and_release("old-owner", "demo", None, false, false).await;
        assert_eq!(first.resolved_full_name.as_deref(), Some("new-owner/demo-renamed"));
        assert!(!first.from_cache);
        let rel = first.release.expect("release present");
        assert_eq!(rel.display_version, "1.5.0");
        assert!(rel.release_notes.unwrap().untrusted);
        let hits_after_first = hits.load(std::sync::atomic::Ordering::SeqCst);

        // 1시간 이내에는 캐시 히트(네트워크 호출 없음)
        let second = client.fetch_repo_and_release("old-owner", "demo", None, false, false).await;
        assert!(second.from_cache);
        assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), hits_after_first);

        // 강제 갱신 시 ETag If-None-Match 전송 -> 304 Not Modified
        let third = client.fetch_repo_and_release("old-owner", "demo", None, false, true).await;
        assert!(third.from_cache);
        assert_eq!(third.release.unwrap().display_version, "1.5.0");
        assert!(hits.load(std::sync::atomic::Ordering::SeqCst) > hits_after_first);
    }

    #[tokio::test]
    async fn returns_stale_cache_on_rate_limit_and_redacts_token() {
        let mode = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mode_clone = Arc::clone(&mode);
        let base = spawn_mock_server(move |path, _req| {
            if mode_clone.load(std::sync::atomic::Ordering::SeqCst) {
                return (
                    403,
                    vec![
                        ("X-RateLimit-Remaining".into(), "0".into()),
                        ("X-RateLimit-Reset".into(), "1900000000".into()),
                    ],
                    r#"{"message":"API rate limit exceeded"}"#.into(),
                );
            }
            if path == "/repos/acme/tool" {
                return (
                    200,
                    vec![],
                    r#"{"full_name":"acme/tool","html_url":"https://github.com/acme/tool","description":"Sample repository description","archived":true}"#.into(),
                );
            }
            (
                200,
                vec![],
                r#"{"tag_name":"v2.0.0","published_at":"2026-01-01T00:00:00Z","prerelease":false,"draft":false,"html_url":"https://github.com/acme/tool/releases/tag/v2.0.0","body":null}"#.into(),
            )
        })
        .await;

        let tok = SecretToken::new("gho_secret_value_12345".into()).unwrap();
        assert_eq!(format!("{tok:?}"), "[REDACTED]");
        assert_eq!(format!("{tok}"), "[REDACTED]");
        assert!(!sanitize_error_text("err gho_secret_value_12345", Some(&tok)).contains("secret_value"));

        let client = GitHubClient::with_base_url(base, Some(tok), ApiCache::default(), 3600).unwrap();
        let ok = client.fetch_repo_and_release("acme", "tool", None, false, false).await;
        assert_eq!(ok.release.as_ref().unwrap().display_version, "2.0.0");
        assert_eq!(ok.repo_description.as_deref(), Some("Sample repository description"));
        assert_eq!(ok.archived, Some(true));

        mode.store(true, std::sync::atomic::Ordering::SeqCst);
        let limited = client.fetch_repo_and_release("acme", "tool", None, false, true).await;
        assert!(limited.stale_due_to_rate_limit);
        assert!(limited.from_cache);
        assert!(limited.checked_at.is_some());
        assert_eq!(limited.release.unwrap().display_version, "2.0.0");
        assert_eq!(limited.repo_description.as_deref(), Some("Sample repository description"));
        assert_eq!(limited.archived, Some(true));
    }

    #[tokio::test]
    async fn search_candidates_sets_strong_match_owner_and_latest_release_date() {
        let base = spawn_mock_server(move |path, _req| {
            if path.starts_with("/search/repositories") {
                return (
                    200,
                    vec![],
                    r#"{"items":[
                        {"full_name":"acme/widget","owner":{"login":"acme"},"html_url":"https://github.com/acme/widget","description":"Main","stargazers_count":520,"updated_at":"2026-12-20T00:00:00Z"},
                        {"full_name":"other/widget-fork","owner":{"login":"other"},"html_url":"https://github.com/other/widget-fork","description":"Fork","stargazers_count":300,"updated_at":"2026-12-10T00:00:00Z"},
                        {"full_name":"tiny/widget","owner":{"login":"tiny"},"html_url":"https://github.com/tiny/widget","description":"Low stars","stargazers_count":5,"updated_at":"2026-12-01T00:00:00Z"}
                    ]}"#.into(),
                );
            }
            if path == "/repos/acme/widget/releases?per_page=30" {
                return (
                    200,
                    vec![],
                    r#"[{"tag_name":"v2.1.0","published_at":"2026-12-15T10:00:00Z","prerelease":false,"draft":false,"html_url":"https://github.com/acme/widget/releases/tag/v2.1.0","body":null}]"#.into(),
                );
            }
            (404, vec![], "{}".into())
        })
        .await;

        let client = GitHubClient::with_base_url(base, None, ApiCache::default(), 3600).unwrap();
        let cands = client.search_candidates("Widget", Some("Acme")).await.unwrap();
        assert_eq!(cands.len(), 3);
        assert!(cands[0].strong_match);
        assert!(cands[0].publisher_matched);
        assert_eq!(cands[0].owner, "acme");
        assert_eq!(cands[0].latest_release_tag.as_deref(), Some("v2.1.0"));
        assert_eq!(
            cands[0].latest_release_date.as_deref(),
            Some("2026-12-15T10:00:00Z")
        );
        assert!(!cands[1].strong_match);
        assert!(!cands[2].strong_match);
    }

    #[tokio::test]
    async fn strong_match_supports_low_star_owner_and_version_history_while_rejecting_namesake() {
        let base = spawn_mock_server(move |path, _req| {
            if path.starts_with("/search/repositories") && path.contains("MyDeck") {
                return (
                    200,
                    vec![],
                    r#"{"items":[
                        {"full_name":"popular/MyDeck","owner":{"login":"popular"},"html_url":"https://github.com/popular/MyDeck","description":"Other","stargazers_count":300,"updated_at":"2026-12-20T00:00:00Z"}
                    ]}"#.into(),
                );
            }
            if path == "/repos/SampleAuthor/MyDeck" {
                return (
                    200,
                    vec![],
                    r#"{"full_name":"SampleAuthor/MyDeck","owner":{"login":"SampleAuthor"},"html_url":"https://github.com/SampleAuthor/MyDeck","description":"Mine","stargazers_count":2,"updated_at":"2026-12-20T00:00:00Z","archived":false}"#.into(),
                );
            }
            if path == "/repos/SampleAuthor/MyDeck/releases?per_page=30" {
                return (
                    200,
                    vec![],
                    r#"[{"tag_name":"v0.5.2","published_at":"2026-12-18T00:00:00Z","prerelease":false,"draft":false,"html_url":"https://github.com/SampleAuthor/MyDeck/releases/tag/v0.5.2","body":null}]"#.into(),
                );
            }
            if path == "/repos/popular/MyDeck/releases?per_page=30" {
                return (
                    200,
                    vec![],
                    r#"[{"tag_name":"v4.0.0","published_at":"2026-12-10T00:00:00Z","prerelease":false,"draft":false,"html_url":"https://github.com/popular/MyDeck/releases/tag/v4.0.0","body":null}]"#.into(),
                );
            }
            if path.starts_with("/search/repositories") && path.contains("FrameTool") {
                return (
                    200,
                    vec![],
                    r#"{"items":[
                        {"full_name":"orgname/FrameTool","owner":{"login":"orgname"},"html_url":"https://github.com/orgname/FrameTool","description":"Frame","stargazers_count":900,"updated_at":"2026-12-20T00:00:00Z"},
                        {"full_name":"archived-org/FrameTool","owner":{"login":"archived-org"},"html_url":"https://github.com/archived-org/FrameTool","description":"Old","stargazers_count":950,"updated_at":"2020-01-01T00:00:00Z","archived":true}
                    ]}"#.into(),
                );
            }
            if path == "/repos/orgname/FrameTool/releases?per_page=30" {
                return (
                    200,
                    vec![],
                    r#"[
                        {"tag_name":"v1.9.3","published_at":"2026-12-20T00:00:00Z","prerelease":false,"draft":false,"html_url":"https://github.com/orgname/FrameTool/releases/tag/v1.9.3","body":null},
                        {"tag_name":"v1.7.8","published_at":"2025-05-01T00:00:00Z","prerelease":false,"draft":false,"html_url":"https://github.com/orgname/FrameTool/releases/tag/v1.7.8","body":null}
                    ]"#.into(),
                );
            }
            if path.starts_with("/search/repositories") && path.contains("Lookalike") {
                return (
                    200,
                    vec![],
                    r#"{"items":[
                        {"full_name":"stranger/Lookalike","owner":{"login":"stranger"},"html_url":"https://github.com/stranger/Lookalike","description":"Famous unrelated","stargazers_count":4200,"updated_at":"2026-12-20T00:00:00Z"}
                    ]}"#.into(),
                );
            }
            if path == "/repos/stranger/Lookalike/releases?per_page=30" {
                return (
                    200,
                    vec![],
                    r#"[{"tag_name":"v3.1.0","published_at":"2026-12-10T00:00:00Z","prerelease":false,"draft":false,"html_url":"https://github.com/stranger/Lookalike/releases/tag/v3.1.0","body":null}]"#.into(),
                );
            }
            (404, vec![], "{}".into())
        })
        .await;

        let client = GitHubClient::with_base_url(base, None, ApiCache::default(), 3600).unwrap();

        // 1. 저스타(2개)라도 게시자==소유자면 직접 프로브로 찾아 유력 판정
        let deck = client
            .search_candidates_detailed("MyDeck", Some("SampleAuthor"), Some("0.5.2"), 5)
            .await
            .unwrap()
            .candidates;
        let mine = deck.iter().find(|c| c.full_name == "SampleAuthor/MyDeck").unwrap();
        let other = deck.iter().find(|c| c.full_name == "popular/MyDeck").unwrap();
        assert!(mine.strong_match);
        assert!(mine.publisher_matched);
        assert!(mine.version_matched);
        assert!(!other.strong_match);

        // 2. 게시자명이 달라도 릴리스 이력에 설치 버전이 있으면 유력, archived는 제외
        let ft = client
            .search_candidates_detailed("FrameTool-1.7.8-win-x64", Some("DifferentPub"), Some("1.7.8.0"), 5)
            .await
            .unwrap()
            .candidates;
        let real_ft = ft.iter().find(|c| c.full_name == "orgname/FrameTool").unwrap();
        let arch_ft = ft.iter().find(|c| c.full_name == "archived-org/FrameTool").unwrap();
        assert!(real_ft.strong_match);
        assert!(real_ft.version_matched);
        assert!(!arch_ft.strong_match);

        // 3. 이름만 같은 유명 저장소(게시자·설치 버전 모두 미일치)는 비유력
        let look = client
            .search_candidates_detailed("Lookalike", Some("Lookalike"), Some("0.1.2"), 5)
            .await
            .unwrap()
            .candidates;
        assert_eq!(look.len(), 1);
        assert!(!look[0].strong_match);
        assert!(look[0].match_reason.contains("불일치"));
    }

    #[tokio::test]
    async fn repro_legacy_cache_without_assets_bypasses_ttl_and_etag_while_zero_asset_v2_uses_cache() {
        let now = Utc::now().to_rfc3339();
        let legacy_json = serde_json::json!({
            "schema_version": "1.2",
            "repos": {
                "acme/missing-assets": {
                    "full_name": "acme/missing-assets",
                    "html_url": "https://github.com/acme/missing-assets",
                    "etag_repo": "\"repo-1\"",
                    "etag_release": "\"rel-legacy\"",
                    "release": {
                        "tag_name": "v1.0.0",
                        "display_version": "1.0.0",
                        "name": "v1.0.0",
                        "published_at": "2026-12-01T00:00:00Z",
                        "age_days": 10,
                        "prerelease": false,
                        "html_url": "https://github.com/acme/missing-assets/releases/tag/v1.0.0",
                        "release_notes": null
                    },
                    "release_fetched_at": now,
                    "repo_fetched_at": now,
                    "include_prerelease": false
                },
                "acme/empty-assets-arr": {
                    "full_name": "acme/empty-assets-arr",
                    "html_url": "https://github.com/acme/empty-assets-arr",
                    "etag_repo": "\"repo-2\"",
                    "etag_release": "\"rel-empty\"",
                    "release": {
                        "tag_name": "v2.0.0",
                        "display_version": "2.0.0",
                        "name": "v2.0.0",
                        "published_at": "2026-12-01T00:00:00Z",
                        "age_days": 10,
                        "prerelease": false,
                        "html_url": "https://github.com/acme/empty-assets-arr/releases/tag/v2.0.0",
                        "release_notes": null,
                        "assets": []
                    },
                    "release_fetched_at": now,
                    "repo_fetched_at": now,
                    "include_prerelease": false
                }
            },
            "owner_probes": {}
        });
        let cache: ApiCache = serde_json::from_value(legacy_json).unwrap();
        let zero_hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let zero_hits_ref = Arc::clone(&zero_hits);

        let base = spawn_mock_server(move |path, req| {
            let req_lower = req.to_ascii_lowercase();
            if path == "/repos/acme/missing-assets" {
                if req_lower.contains("if-none-match: \"repo-1\"") {
                    return (304, vec![("ETag".into(), "\"repo-1\"".into())], String::new());
                }
                return (
                    200,
                    vec![("ETag".into(), "\"repo-1\"".into())],
                    r#"{"full_name":"acme/missing-assets","html_url":"https://github.com/acme/missing-assets"}"#.into(),
                );
            }
            if path == "/repos/acme/missing-assets/releases/latest" {
                if req_lower.contains("if-none-match: \"rel-legacy\"") {
                    return (304, vec![("ETag".into(), "\"rel-legacy\"".into())], String::new());
                }
                return (
                    200,
                    vec![("ETag".into(), "\"rel-new-1\"".into())],
                    r#"{"tag_name":"v1.0.0","published_at":"2026-12-01T00:00:00Z","prerelease":false,"draft":false,"html_url":"https://github.com/acme/missing-assets/releases/tag/v1.0.0","body":null,"assets":[{"name":"Tool-1.0.0-setup.exe","size":1024,"browser_download_url":"https://github.com/acme/missing-assets/releases/download/v1.0.0/Tool-1.0.0-setup.exe","digest":null}]}"#.into(),
                );
            }
            if path == "/repos/acme/empty-assets-arr" {
                return (
                    200,
                    vec![("ETag".into(), "\"repo-2\"".into())],
                    r#"{"full_name":"acme/empty-assets-arr","html_url":"https://github.com/acme/empty-assets-arr"}"#.into(),
                );
            }
            if path == "/repos/acme/empty-assets-arr/releases/latest" {
                if req_lower.contains("if-none-match: \"rel-empty\"") {
                    return (304, vec![("ETag".into(), "\"rel-empty\"".into())], String::new());
                }
                return (
                    200,
                    vec![("ETag".into(), "\"rel-new-2\"".into())],
                    r#"{"tag_name":"v2.0.0","published_at":"2026-12-01T00:00:00Z","prerelease":false,"draft":false,"html_url":"https://github.com/acme/empty-assets-arr/releases/tag/v2.0.0","body":null,"assets":[{"name":"App-2.0.0-setup.exe","size":2048,"browser_download_url":"https://github.com/acme/empty-assets-arr/releases/download/v2.0.0/App-2.0.0-setup.exe","digest":null}]}"#.into(),
                );
            }
            if path == "/repos/acme/real-zero-assets" {
                zero_hits_ref.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                return (
                    200,
                    vec![("ETag".into(), "\"repo-z\"".into())],
                    r#"{"full_name":"acme/real-zero-assets","html_url":"https://github.com/acme/real-zero-assets"}"#.into(),
                );
            }
            if path == "/repos/acme/real-zero-assets/releases/latest" {
                zero_hits_ref.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                if req_lower.contains("if-none-match: \"rel-z\"") {
                    return (304, vec![("ETag".into(), "\"rel-z\"".into())], String::new());
                }
                return (
                    200,
                    vec![("ETag".into(), "\"rel-z\"".into())],
                    r#"{"tag_name":"v3.0.0","published_at":"2026-12-01T00:00:00Z","prerelease":false,"draft":false,"html_url":"https://github.com/acme/real-zero-assets/releases/tag/v3.0.0","body":null,"assets":[]}"#.into(),
                );
            }
            (404, vec![], "{}".into())
        })
        .await;

        let client = GitHubClient::with_base_url(base, None, cache, 3600).unwrap();

        let r1 = client
            .fetch_repo_and_release("acme", "missing-assets", None, false, false)
            .await;
        assert!(!r1.from_cache, "legacy cache without assets must refetch");
        assert_eq!(r1.release.unwrap().assets.len(), 1);

        let r2 = client
            .fetch_repo_and_release("acme", "empty-assets-arr", None, false, false)
            .await;
        assert!(
            !r2.from_cache,
            "legacy cache deserialized with empty assets must refetch"
        );
        assert_eq!(r2.release.unwrap().assets.len(), 1);

        // 실제 자산이 0개인 릴리스는 새 형식 캐시로 저장되어 TTL 내 재조회하지 않아야 함
        let z1 = client
            .fetch_repo_and_release("acme", "real-zero-assets", None, false, false)
            .await;
        assert_eq!(z1.release.unwrap().assets.len(), 0);
        let hits_after_z1 = zero_hits.load(std::sync::atomic::Ordering::SeqCst);
        let z2 = client
            .fetch_repo_and_release("acme", "real-zero-assets", None, false, false)
            .await;
        assert!(z2.from_cache);
        assert_eq!(
            zero_hits.load(std::sync::atomic::Ordering::SeqCst),
            hits_after_z1
        );
    }

    fn release_json(tag: &str, assets: &str) -> String {
        format!(
            r#"{{"tag_name":"{tag}","name":"{tag}","published_at":"2026-01-01T00:00:00Z","prerelease":false,"draft":false,"html_url":"https://github.com/acme/mono/releases/tag/x","body":"","assets":[{assets}]}}"#
        )
    }

    async fn package_repo(tags: &'static [&'static str]) -> (String, Arc<std::sync::Mutex<Vec<String>>>) {
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let log = Arc::clone(&seen);
        let base = spawn_mock_server(move |path, _| {
            log.lock().unwrap().push(path.clone());
            match path.as_str() {
                "/repos/acme/mono" => (200, vec![], r#"{"full_name":"acme/mono","html_url":"https://github.com/acme/mono"}"#.into()),
                "/repos/acme/mono/releases/latest" => (200, vec![], release_json(tags[0], "")),
                p if p.starts_with("/repos/acme/mono/releases?per_page=") && p.ends_with("&page=1") => {
                    let items: Vec<String> = tags.iter().map(|t| release_json(t, "")).collect();
                    (200, vec![], format!("[{}]", items.join(",")))
                }
                "/repos/acme/mono/releases/tags/%40acme%2Fcli%401.2.0" => (200, vec![], release_json("@acme/cli@1.2.0", "")),
                _ => (404, vec![], "{}".into()),
            }
        })
        .await;
        (base, seen)
    }

    #[tokio::test]
    async fn compares_only_the_chosen_package_of_a_shared_repo() {
        let (base, _) = package_repo(&["@acme/web@9.0.0", "@acme/cli@1.2.0", "@acme/cli@1.3.0", "@acme/cli@2.0.0-beta.1"]).await;
        let client = GitHubClient::with_base_url(base, None, ApiCache::default(), 3600).unwrap();

        let undecided = client.fetch_repo_and_release("acme", "mono", None, false, false).await;
        assert!(undecided.release.is_none() && undecided.error.is_none());
        assert_eq!(undecided.tag_packages, ["@acme/cli", "@acme/web"]);

        let chosen = client.fetch_repo_and_release("acme", "mono", Some("@acme/cli"), false, false).await;
        assert_eq!(chosen.release.unwrap().tag_name, "@acme/cli@1.3.0");
        let missing = client.fetch_repo_and_release("acme", "mono", Some("@acme/old"), false, false).await;
        assert!(missing.release.is_none() && missing.error.is_none());

        let tagged = client.fetch_release_by_tag("acme", "mono", Some("@acme/cli"), "1.2.0").await.unwrap();
        assert_eq!(tagged.unwrap().display_version, "1.2.0");
    }

    #[tokio::test]
    async fn uses_the_only_package_without_asking_and_skips_the_list_for_plain_tags() {
        let (base, _) = package_repo(&["@acme/cli@1.3.0", "@acme/cli@1.2.0", "v0.9"]).await;
        let client = GitHubClient::with_base_url(base, None, ApiCache::default(), 3600).unwrap();
        let single = client.fetch_repo_and_release("acme", "mono", None, false, false).await;
        assert_eq!(single.release.unwrap().display_version, "1.3.0");
        assert_eq!(single.tag_packages, ["@acme/cli"]);

        let (base, seen) = package_repo(&["v2.0.0", "v1.0.0"]).await;
        let client = GitHubClient::with_base_url(base, None, ApiCache::default(), 3600).unwrap();
        let plain = client.fetch_repo_and_release("acme", "mono", None, false, false).await;
        assert_eq!(plain.release.unwrap().tag_name, "v2.0.0");
        assert!(plain.tag_packages.is_empty());
        assert_eq!(seen.lock().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn finds_the_release_whose_file_digest_matches() {
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = Arc::clone(&calls);
        let base = spawn_mock_server(move |_, _| {
            counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let asset = |digest: &str| {
                format!(r#"{{"name":"Sample_amd64.exe","size":1,"browser_download_url":"https://github.com/acme/mono/x","digest":{digest}}}"#)
            };
            let list = [
                release_json("latest", &asset(r#""sha256:aa11""#)),
                release_json("v2.2.4", &asset(r#""sha256:AA11""#)),
                release_json("v2.2.1", &asset("null")),
            ];
            (200, vec![], format!("[{}]", list.join(",")))
        })
        .await;
        let client = GitHubClient::with_base_url(base, None, ApiCache::default(), 3600).unwrap();
        let calls = || calls.load(std::sync::atomic::Ordering::SeqCst);

        let found = client.find_release_by_digest("acme", "mono", None, "aa11").await.unwrap();
        assert_eq!(found, Some(ReleaseFileMatch { tag: "v2.2.4".into(), file_name: "Sample_amd64.exe".into() }));
        // 같은 해시가 없거나 `digest`를 제공하지 않으면 버전을 정하지 않고, 하루 동안 다시 찾지 않는다.
        assert_eq!(client.find_release_by_digest("acme", "mono", None, "bb22").await.unwrap(), None);
        assert_eq!(calls(), 2);
        let cached = client.cached_release_by_digest("Acme/Mono", "BB22").await.unwrap();
        assert_eq!(cached.found, None);
        assert_eq!(client.cached_release_by_digest("acme/mono", "cc33").await.map(|c| c.found), None);
    }
}
