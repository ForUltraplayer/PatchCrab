//! @file releases.rs
//! @brief 저장소의 릴리스 목록: 사용자가 최신이 아닌 버전을 고를 때 보여 줌

use crate::github::{GitHubClient, RELEASE_LIST_MAX};
use crate::inspect::{RepoTarget, program_name};
use crate::model::{AppEntry, ReleaseInfo, SCHEMA_VERSION};
use crate::state::{ApiCache, AppPaths};
use crate::update::asset;
use crate::version::{self, VersionCompare};
use crate::{PatchCrabError, Result, load_app};
use serde::{Deserialize, Serialize};

/// 목록에서 읽을 부분
#[derive(Debug, Clone, Copy)]
pub struct ReleaseQuery {
    pub include_prerelease: bool,
    pub limit: u32,
    pub page: u32,
}

impl Default for ReleaseQuery {
    fn default() -> Self {
        Self { include_prerelease: false, limit: RELEASE_LIST_MAX, page: 1 }
    }
}

/// 설치된 버전과 비교한 결과
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Relation {
    Older,
    Installed,
    Newer,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseChoice {
    /// 릴리스 태그 그대로. 이 값으로 릴리스를 고른다.
    pub tag: String,
    pub version: String,
    pub published_at: Option<String>,
    pub age_days: Option<i64>,
    pub prerelease: bool,
    /// 이 PC에서 쓸 수 있는 배포 파일이 있음
    pub usable: bool,
    /// 그 파일의 SHA-256을 GitHub가 제공함
    pub has_digest: bool,
    /// 패키지마다 릴리스가 따로 있는 저장소의 패키지 이름
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package: Option<String>,
    /// 설치된 프로그램의 릴리스를 볼 때만 있다. 버전을 비교할 수 없으면 없다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relation: Option<Relation>,
    pub html_url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseListing {
    pub schema_version: String,
    /// `owner/repo`
    pub repo: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installed_version: Option<String>,
    pub page: u32,
    pub has_more: bool,
    /// 이 쪽에서 뺀 시험판의 수
    pub hidden_prereleases: usize,
    pub releases: Vec<ReleaseChoice>,
}

/// `owner/repo`나 GitHub 주소, 또는 설치된 프로그램의 ID로 릴리스를 찾는다.
pub async fn list_releases(paths: &AppPaths, wanted: &str, package: Option<&str>, query: ReleaseQuery) -> Result<ReleaseListing> {
    // 한 번만 읽는 목록이라 저장해 둔 조회 결과를 쓰거나 바꾸지 않는다.
    let client = GitHubClient::new(ApiCache::default(), 0)?;
    if wanted.contains('/') {
        let target = RepoTarget { package: package.map(str::to_string), ..RepoTarget::parse(wanted)? };
        return list_with(&client, &target, None, query).await;
    }
    let app = load_app(paths, wanted)?;
    let link = app.github.as_ref().ok_or_else(|| PatchCrabError::InvalidInput(msg!(RepoNotLinked, name = &app.name)))?;
    let target = RepoTarget {
        owner: link.owner.clone(),
        repo: link.repo.clone(),
        tag: None,
        package: package.map(str::to_string).or_else(|| link.package.clone()),
    };
    list_with(&client, &target, Some(&app), query).await
}

pub async fn list_with(client: &GitHubClient, target: &RepoTarget, app: Option<&AppEntry>, query: ReleaseQuery) -> Result<ReleaseListing> {
    let page = query.page.max(1);
    let found = client
        .list_releases(&target.owner, &target.repo, target.package.as_deref(), page, query.limit)
        .await
        .map_err(PatchCrabError::GitHub)?;
    let is_prerelease = |r: &ReleaseInfo| r.prerelease || version::is_prerelease_tag(&r.tag_name);
    let (shown, hidden): (Vec<_>, Vec<_>) = found.releases.into_iter().partition(|r| query.include_prerelease || !is_prerelease(r));
    let full_name = target.full_name();
    Ok(ReleaseListing {
        schema_version: SCHEMA_VERSION.to_string(),
        app_id: app.map(|a| a.id.clone()),
        installed_version: app.and_then(|a| a.current_version().map(str::to_string)),
        page,
        has_more: found.has_more,
        hidden_prereleases: hidden.len(),
        releases: shown.iter().map(|r| choice(r, is_prerelease(r), &full_name, target.package.as_deref(), app)).collect(),
        repo: full_name,
    })
}

fn choice(release: &ReleaseInfo, prerelease: bool, full_name: &str, package: Option<&str>, app: Option<&AppEntry>) -> ReleaseChoice {
    let package = package.or_else(|| Some(version::split_package_tag(&release.tag_name)?.0));
    let files = match app {
        Some(app) => {
            let (picked, candidates, _) = asset::select_for_host(app, &release.assets);
            picked.map_or(candidates, |one| vec![one])
        }
        None => match asset::select_new_for_host(program_name(full_name, package), &release.assets, None) {
            Some(found) if found.needs_selection => found.candidates,
            Some(found) => vec![found.picked],
            None => Vec::new(),
        },
    };
    let version = version::display_version(release.version_raw());
    let relation = app.and_then(AppEntry::current_version).and_then(|installed| match version::compare_versions(installed, release.version_raw()) {
        VersionCompare::Older => Some(Relation::Newer),
        VersionCompare::Equal => Some(Relation::Installed),
        VersionCompare::Newer => Some(Relation::Older),
        VersionCompare::Incomparable(_) => None,
    });
    ReleaseChoice {
        tag: release.tag_name.clone(),
        version,
        published_at: release.published_at.clone(),
        age_days: release.age_days,
        prerelease,
        usable: !files.is_empty(),
        has_digest: !files.is_empty() && files.iter().all(|f| f.digest.is_some()),
        package: package.map(str::to_string),
        relation,
        html_url: release.html_url.clone(),
    }
}
