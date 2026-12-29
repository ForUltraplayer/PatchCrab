//! @file catalog.rs
//! @brief 찾기 화면의 프로그램 목록: 앱에 들어 있는 목록과 공개 저장소의 새 목록 · 신선도 · 설치된 프로그램과 대조 · 거르기
//!
//! 목록은 무엇이 있는지 알려 줄 뿐이다. 여기에 적힌 주소나 값으로 파일을 받거나 실행하지 않으며, 설치할 때는
//! 저장소의 번호만 넘겨 GitHub에서 처음부터 다시 확인한다. GitHub API는 쓰지 않는다.

use crate::message::Message;
use crate::model::{AppEntry, SCHEMA_VERSION, sentence};
use crate::security::clean_text;
use crate::state::{AppPaths, InventoryStore, write_json_atomic};
use crate::{Result, split_full_name};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

const CATALOG_URL: &str = "https://raw.githubusercontent.com/ForUltraplayer/patchcrab-catalog/main/catalog/v1/catalog.json";
/// 목록을 받을 다른 주소. 시험하거나 목록을 직접 만들어 쓸 때 지정한다.
const URL_VARIABLE: &str = "PATCHCRAB_CATALOG_URL";
const CATALOG_VERSION: &str = "1";
const SNAPSHOT: &str = include_str!("../assets/catalog-snapshot.json");
/// 받은 목록을 다시 확인하지 않는 시간
const CACHE_HOURS: i64 = 24;
/// 받지 못한 뒤 저절로 다시 시도하지 않는 시간
const RETRY_HOURS: i64 = 1;
const MAX_BYTES: usize = 4 * 1024 * 1024;
const MAX_ENTRIES: usize = 2000;
const NEW_REPO_DAYS: i64 = 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    Productivity,
    Developer,
    Media,
    Utilities,
    System,
    Network,
    Security,
    /// 이 버전이 모르는 분류도 여기에 넣는다.
    #[default]
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Platform {
    #[serde(rename = "windows-x64")]
    WindowsX64,
    #[serde(rename = "windows-arm64")]
    WindowsArm64,
    #[serde(rename = "linux-x64")]
    LinuxX64,
    #[serde(rename = "linux-arm64")]
    LinuxArm64,
    #[serde(other, rename = "unknown")]
    Unknown,
}

impl Platform {
    pub fn is_windows(self) -> bool {
        matches!(self, Self::WindowsX64 | Self::WindowsArm64)
    }

    pub fn is_linux(self) -> bool {
        matches!(self, Self::LinuxX64 | Self::LinuxArm64)
    }

    /// 이 PC에서 쓸 수 있는 파일인지. Windows on Arm은 x64 프로그램도 실행한다.
    fn runs_here(self) -> bool {
        let arm = std::env::consts::ARCH == "aarch64";
        match self {
            Self::WindowsX64 => cfg!(windows),
            Self::WindowsArm64 => cfg!(windows) && arm,
            Self::LinuxX64 => cfg!(target_os = "linux") && !arm,
            Self::LinuxArm64 => cfg!(target_os = "linux") && arm,
            Self::Unknown => false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PackageForm {
    Installer,
    Portable,
    #[serde(rename = "appimage")]
    AppImage,
    Deb,
    #[serde(other)]
    Unknown,
}

/// 언어 코드별 문장이나 주소
pub type ByLanguage = BTreeMap<String, String>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogEntry {
    pub repo_id: u64,
    /// `owner/repo`
    pub repo: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub blurbs: ByLanguage,
    #[serde(default)]
    pub category: Category,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub stars: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stars_delta_7d: Option<i64>,
    #[serde(default)]
    pub created_at: Option<String>,
    #[serde(default)]
    pub latest_tag: Option<String>,
    #[serde(default)]
    pub latest_published_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
    #[serde(default)]
    pub platforms: Vec<Platform>,
    #[serde(default)]
    pub forms: Vec<PackageForm>,
    #[serde(default)]
    pub has_digest: bool,
    /// 언어 코드별 README의 주소
    #[serde(default)]
    pub localized_readmes: ByLanguage,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub homepage: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Feeds {
    #[serde(default)]
    pub trending: Vec<u64>,
    #[serde(default)]
    pub new_releases: Vec<u64>,
    #[serde(default)]
    pub popular: Vec<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemovedEntry {
    pub repo_id: u64,
    pub repo: String,
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub removed_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Catalog {
    pub schema_version: String,
    pub generated_at: String,
    pub expires_at: String,
    #[serde(default)]
    pub feeds: Feeds,
    #[serde(default)]
    pub removed: Vec<RemovedEntry>,
    pub entries: Vec<CatalogEntry>,
}

/// 받은 목록과 받은 시각
#[derive(Debug, Default, Serialize, Deserialize)]
struct CacheFile {
    #[serde(default)]
    attempted_at: Option<String>,
    #[serde(default)]
    fetched_at: Option<String>,
    #[serde(default)]
    catalog: Option<Catalog>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CatalogSource {
    /// 공개 저장소에서 받은 목록
    Downloaded,
    /// 앱에 들어 있는 목록
    Bundled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledItem {
    pub app_id: String,
    pub name: String,
    pub version: Option<String>,
}

/// 목록의 프로그램 하나와 이 PC에서 알아낸 것
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogItem {
    #[serde(flatten)]
    pub entry: CatalogEntry,
    pub url: String,
    /// 만든 지 30일이 안 된 저장소
    pub is_new_repo: bool,
    /// 이 PC에서 쓸 수 있는 배포 파일이 있음
    pub fits_this_pc: bool,
    pub installed: Option<InstalledItem>,
}

/// 목록에서 빠진 프로그램이 이 PC에 설치되어 있음
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemovedInstalled {
    pub app_id: String,
    pub app_name: String,
    #[serde(flatten)]
    pub removed: RemovedEntry,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogView {
    pub schema_version: String,
    pub source: CatalogSource,
    pub generated_at: String,
    pub expires_at: String,
    /// 유효 기간이 지남. 목록은 계속 볼 수 있다.
    pub is_expired: bool,
    /// 이번에 새 목록을 받지 못한 이유
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_error_i18n: Option<Message>,
    pub feeds: Feeds,
    pub removed_installed: Vec<RemovedInstalled>,
    pub entries: Vec<CatalogItem>,
}

fn parse_time(text: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(text).ok().map(|at| at.with_timezone(&Utc))
}

fn hours_since(at: Option<&str>, now: DateTime<Utc>) -> Option<i64> {
    at.and_then(parse_time).map(|at| (now - at).num_hours())
}

/// 이 저장소 안을 가리키는 https 주소만 남긴다.
fn is_repo_url(url: &str, repo: &str) -> bool {
    url::Url::parse(url).is_ok_and(|url| {
        let mut path = url.path_segments().into_iter().flatten();
        let own = format!("{}/{}", path.next().unwrap_or_default(), path.next().unwrap_or_default());
        url.scheme() == "https" && url.host_str() == Some("github.com") && url.username().is_empty() && own.eq_ignore_ascii_case(repo)
    })
}

/// 언어별 README의 주소. 목록에는 저장소 안의 경로(`README.ko.md` · `docs/README_ja.md`)로 적혀 있다.
/// GitHub는 `HEAD`를 저장소의 기본 브랜치로 연다.
fn readme_url(value: &str, repo: &str) -> Option<String> {
    if is_repo_url(value, repo) {
        return Some(value.to_string());
    }
    let file = value.strip_prefix("docs/").unwrap_or(value);
    let is_plain = !file.is_empty() && file != "." && !file.contains("..") && file.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c));
    is_plain.then(|| format!("https://github.com/{repo}/blob/HEAD/{value}"))
}

fn is_web_url(url: &str) -> bool {
    url::Url::parse(url).is_ok_and(|url| url.scheme() == "https" && url.username().is_empty() && url.host_str().is_some())
}

/// `owner/repo`만으로 된 이름
fn is_repo_name(name: &str) -> bool {
    split_full_name(name).is_some_and(|(owner, repo)| name == format!("{owner}/{repo}"))
}

/// 처음 나온 것만 순서대로 남긴다. 화면은 이 값을 목록의 키로 쓴다.
fn keep_first<T: Copy + Eq + std::hash::Hash>(list: &mut Vec<T>) {
    let mut seen = HashSet::new();
    list.retain(|item| seen.insert(*item));
}

impl Catalog {
    /// 형식을 확인하고, 화면과 명령에 그대로 쓸 수 없는 값을 버린다.
    fn read(text: &str) -> std::result::Result<Self, Message> {
        #[derive(Deserialize)]
        struct Version {
            schema_version: String,
        }
        let unreadable = |e: serde_json::Error| msg!(CatalogUnreadable, detail = e);
        let version: Version = serde_json::from_str(text).map_err(unreadable)?;
        if version.schema_version != CATALOG_VERSION {
            return Err(msg!(CatalogUnsupported));
        }
        let mut catalog: Self = serde_json::from_str(text).map_err(unreadable)?;
        if parse_time(&catalog.generated_at).is_none() || parse_time(&catalog.expires_at).is_none() {
            return Err(msg!(CatalogUnreadable, detail = "generated_at · expires_at"));
        }
        let mut seen = HashSet::new();
        catalog.entries.retain(|e| is_repo_name(&e.repo) && seen.insert(e.repo_id));
        catalog.entries.truncate(MAX_ENTRIES);
        for entry in &mut catalog.entries {
            entry.name = clean_text(&entry.name);
            entry.description = clean_text(&entry.description);
            entry.kind = clean_text(&entry.kind);
            entry.license = entry.license.take().map(|text| clean_text(&text)).filter(|text| !text.is_empty());
            entry.blurbs.values_mut().for_each(|text| *text = clean_text(text));
            entry.platforms.retain(|p| *p != Platform::Unknown);
            entry.forms.retain(|f| *f != PackageForm::Unknown);
            keep_first(&mut entry.platforms);
            keep_first(&mut entry.forms);
            entry.localized_readmes = std::mem::take(&mut entry.localized_readmes)
                .into_iter()
                .filter_map(|(lang, value)| Some((lang, readme_url(&value, &entry.repo)?)))
                .collect();
            entry.homepage = entry.homepage.take().filter(|url| is_web_url(url));
            if entry.name.is_empty() {
                entry.name = entry.repo.rsplit('/').next().unwrap_or(&entry.repo).to_string();
            }
        }
        [&mut catalog.feeds.trending, &mut catalog.feeds.new_releases, &mut catalog.feeds.popular].into_iter().for_each(keep_first);
        let mut seen = HashSet::new();
        catalog.removed.iter_mut().for_each(|r| (r.repo, r.reason) = (clean_text(&r.repo), clean_text(&r.reason)));
        catalog.removed.retain(|r| is_repo_name(&r.repo) && seen.insert(r.repo_id));
        if catalog.entries.is_empty() {
            return Err(msg!(CatalogUnreadable, detail = "entries"));
        }
        Ok(catalog)
    }

    fn generated(&self) -> DateTime<Utc> {
        parse_time(&self.generated_at).unwrap_or_default()
    }

    fn bundled() -> Self {
        Self::read(SNAPSHOT).expect("the bundled catalog is checked by a test")
    }
}

fn source_url() -> std::result::Result<String, Message> {
    let Some(url) = std::env::var(URL_VARIABLE).ok().filter(|url| !url.trim().is_empty()) else { return Ok(CATALOG_URL.into()) };
    let is_local = url::Url::parse(&url).is_ok_and(|url| url.scheme() == "http" && matches!(url.host_str(), Some("127.0.0.1" | "localhost")));
    if is_local || is_web_url(&url) { Ok(url) } else { Err(msg!(UrlHttpsOnly)) }
}

/// 새 목록을 받는다. 누구나 볼 수 있는 파일이라 GitHub 로그인 정보를 보내지 않는다.
async fn download(url: &str) -> std::result::Result<Catalog, Message> {
    let external = |e: reqwest::Error| Message::external(e.without_url());
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(15))
        .build()
        .map_err(external)?;
    let mut response = client.get(url).header(reqwest::header::USER_AGENT, crate::product::USER_AGENT).send().await.map_err(external)?;
    if !response.status().is_success() {
        return Err(msg!(HttpStatus, status = response.status().as_u16()));
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(external)? {
        if body.len() + chunk.len() > MAX_BYTES {
            return Err(msg!(CatalogUnreadable, detail = "size"));
        }
        body.extend_from_slice(&chunk);
    }
    Catalog::read(&String::from_utf8_lossy(&body))
}

/// 찾기 화면을 열거나 새로 고칠 때 부른다. 받은 지 하루가 지났거나 `force`일 때만 새 목록을 받는다.
/// 받지 못하면 가지고 있는 목록을 그대로 보여 주고 이유를 함께 돌려준다.
pub async fn open(paths: &AppPaths, force: bool) -> Result<CatalogView> {
    open_with(paths, force, source_url(), Utc::now()).await
}

async fn open_with(paths: &AppPaths, force: bool, url: std::result::Result<String, Message>, now: DateTime<Utc>) -> Result<CatalogView> {
    let path = paths.catalog_path();
    let mut cache: CacheFile = std::fs::read_to_string(&path).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default();
    // 앱을 업데이트하면 앱에 들어 있는 목록이 받아 둔 것보다 새로울 수 있다.
    let bundled = Catalog::bundled();
    cache.catalog = cache.catalog.filter(|c| c.generated() > bundled.generated());
    let has_waited = |at: &Option<String>, hours: i64| hours_since(at.as_deref(), now).is_none_or(|passed| !(0..hours).contains(&passed));
    let mut problem = None;
    if force || has_waited(&cache.fetched_at, CACHE_HOURS) && has_waited(&cache.attempted_at, RETRY_HOURS) {
        cache.attempted_at = Some(now.to_rfc3339());
        let newest = cache.catalog.as_ref().unwrap_or(&bundled).generated();
        let found = match url {
            Ok(url) => download(&url).await,
            Err(e) => Err(e),
        };
        match found {
            // 이전 목록으로 되돌리면 그사이 빠진 프로그램이 다시 나온다. 앞선 시각의 목록은 뒤에 나오는 목록을 막는다.
            Ok(new) if new.generated() < newest || new.generated() > now + Duration::days(1) => problem = Some(msg!(CatalogOlder)),
            Ok(new) => {
                cache.fetched_at = Some(now.to_rfc3339());
                cache.catalog = Some(new).filter(|c| c.generated() > bundled.generated());
            }
            Err(e) => problem = Some(e),
        }
        // 저장하지 못하면 다음에 열 때 다시 받을 뿐이다.
        let _ = write_json_atomic(&path, &cache);
    }
    let apps = InventoryStore::new(paths.inventory_path()).load()?.map(|s| s.apps).unwrap_or_default();
    let (source, catalog) = match cache.catalog {
        Some(catalog) => (CatalogSource::Downloaded, catalog),
        None => (CatalogSource::Bundled, bundled),
    };
    let mut shown = view(catalog, source, &apps, now);
    (shown.refresh_error, shown.refresh_error_i18n) = sentence(problem.map(|detail| msg!(CatalogRefreshFailed, detail = detail)));
    Ok(shown)
}

fn installed_from<'a>(apps: &'a [AppEntry], repo_id: u64, repo: &str) -> Option<&'a AppEntry> {
    apps.iter().filter(|a| a.received_file.is_none()).find(|a| {
        // 이름이 바뀐 저장소는 번호로 찾는다. 번호가 다르면 이름이 같아도 다른 저장소이다.
        a.github.as_ref().is_some_and(|g| g.repo_id.map_or_else(|| g.is_repo(repo), |id| id == repo_id))
    })
}

fn view(catalog: Catalog, source: CatalogSource, apps: &[AppEntry], now: DateTime<Utc>) -> CatalogView {
    let removed_installed = catalog
        .removed
        .into_iter()
        .filter_map(|removed| {
            let app = installed_from(apps, removed.repo_id, &removed.repo)?;
            Some(RemovedInstalled { app_id: app.id.clone(), app_name: app.name.clone(), removed })
        })
        .collect();
    let item = |entry: CatalogEntry| CatalogItem {
        url: format!("https://github.com/{}", entry.repo),
        is_new_repo: entry.created_at.as_deref().and_then(parse_time).is_some_and(|at| now - at < Duration::days(NEW_REPO_DAYS)),
        fits_this_pc: entry.platforms.iter().any(|p| p.runs_here()),
        installed: installed_from(apps, entry.repo_id, &entry.repo).map(|app| InstalledItem {
            app_id: app.id.clone(),
            name: app.name.clone(),
            version: app.installed_version_display.clone(),
        }),
        entry,
    };
    CatalogView {
        schema_version: SCHEMA_VERSION.to_string(),
        source,
        is_expired: parse_time(&catalog.expires_at).is_none_or(|at| at < now),
        generated_at: catalog.generated_at,
        expires_at: catalog.expires_at,
        refresh_error: None,
        refresh_error_i18n: None,
        feeds: catalog.feeds,
        removed_installed,
        entries: catalog.entries.into_iter().map(item).collect(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Feed {
    Trending,
    New,
    Popular,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlatformFamily {
    Windows,
    Linux,
}

#[derive(Debug, Clone, Default)]
pub struct CatalogQuery {
    /// 없으면 전체를 스타가 많은 순서로 놓는다.
    pub feed: Option<Feed>,
    pub category: Option<Category>,
    pub platform: Option<PlatformFamily>,
    pub text: Option<String>,
}

impl CatalogView {
    /// 조건에 맞는 것만 남긴다. 묶음을 고르면 그 묶음의 순서를 따른다.
    pub fn filtered(mut self, query: &CatalogQuery) -> Self {
        let order = query.feed.map(|feed| match feed {
            Feed::Trending => self.feeds.trending.clone(),
            Feed::New => self.feeds.new_releases.clone(),
            Feed::Popular => self.feeds.popular.clone(),
        });
        let words: Vec<String> = query.text.as_deref().unwrap_or_default().split_whitespace().map(str::to_lowercase).collect();
        self.entries.retain(|item| {
            let e = &item.entry;
            let hay = [&e.name, &e.repo, &e.description].into_iter().chain(e.blurbs.values()).map(|t| t.to_lowercase()).collect::<Vec<_>>().join(" ");
            order.as_ref().is_none_or(|ids| ids.contains(&e.repo_id))
                && query.category.is_none_or(|c| e.category == c)
                && query.platform.is_none_or(|family| {
                    e.platforms.iter().any(|p| match family {
                        PlatformFamily::Windows => p.is_windows(),
                        PlatformFamily::Linux => p.is_linux(),
                    })
                })
                && words.iter().all(|word| hay.contains(word))
        });
        match order {
            Some(ids) => self.entries.sort_by_key(|item| ids.iter().position(|id| *id == item.entry.repo_id)),
            None => self.entries.sort_by_key(|item| std::cmp::Reverse(item.entry.stars)),
        }
        self
    }
}

/// 언어에 맞는 소개. 없으면 영어, 그것도 없으면 저장소의 소개를 쓴다.
pub fn blurb<'a>(entry: &'a CatalogEntry, language: &str) -> &'a str {
    entry.blurbs.get(language).or_else(|| entry.blurbs.get("en")).filter(|text| !text.is_empty()).unwrap_or(&entry.description)
}

#[cfg(test)]
mod tests;
