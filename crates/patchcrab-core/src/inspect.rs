//! @file inspect.rs
//! @brief 설치하기 전에 GitHub 저장소를 확인함: 관리 상태 · 릴리스 · 이 PC용 배포 파일 · 해시 · 이미 설치되었는지
//!
//! 읽기만 하고 아무것도 받거나 실행하지 않는다. 서명은 파일을 받아야 확인할 수 있어 설치할 때 확인한다.

use crate::detect::zone::{self, GitHubUrlMatch, same_program_name};
use crate::github::{AdvisoryFetch, GitHubClient, RepoFacts, is_tag_name};
use crate::message::Message;
use crate::model::{AppConfig, AppEntry, InstallScope, InventorySnapshot, LookupError, ReleaseAsset, ReleaseInfo, SCHEMA_VERSION};
use crate::state::{AppPaths, CacheStore, InventoryStore};
use crate::update::VerificationInfo;
use crate::update::asset::{self, AssetKind, InstallForm};
use crate::{PatchCrabError, Result, product, split_full_name, version};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// 사용자가 준 저장소. 릴리스 주소이면 태그도 함께 읽는다.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RepoTarget {
    pub owner: String,
    pub repo: String,
    pub tag: Option<String>,
    /// 패키지마다 릴리스가 따로 있는 저장소에서 고른 패키지
    pub package: Option<String>,
}

impl RepoTarget {
    /// `owner/repo`, `github.com/owner/repo`, 저장소 안의 어느 주소나 읽는다.
    pub fn parse(raw: &str) -> Result<Self> {
        let raw = raw.trim();
        let invalid = || PatchCrabError::InvalidInput(msg!(RepoInputInvalid));
        if let Some((owner, repo)) = split_full_name(raw).filter(|(owner, _)| !owner.contains('.')) {
            return Ok(Self { owner: owner.into(), repo: repo.into(), ..Self::default() });
        }
        let raw = raw.strip_prefix("http://").unwrap_or(raw);
        let url = if raw.starts_with("https://") { raw.to_string() } else { format!("https://{raw}") };
        let Some(GitHubUrlMatch::Repo { owner, repo, .. }) = zone::extract_github_url(&url) else { return Err(invalid()) };
        let parsed = url::Url::parse(&url).map_err(|_| invalid())?;
        let parts: Vec<&str> = parsed.path_segments().into_iter().flatten().filter(|s| !s.is_empty()).collect();
        let tag = match parts.as_slice() {
            [_, _, "releases", "tag", tag @ ..] if !tag.is_empty() => Some(tag.join("/")),
            [_, _, "releases", "download", tag, _] => Some(tag.to_string()),
            _ => None,
        };
        let tag = tag.map(|tag| percent_decode(&tag));
        // 주소를 풀면 다른 저장소를 가리키는 태그가 든 링크는 읽지 않는다.
        if tag.as_deref().is_some_and(|tag| !is_tag_name(tag)) {
            return Err(invalid());
        }
        Ok(Self { owner, repo, tag, package: None })
    }

    pub fn full_name(&self) -> String {
        format!("{}/{}", self.owner, self.repo)
    }

    /// 다음에 실행할 명령에 넣을 부분
    pub(crate) fn arguments(&self) -> String {
        let option = |name: &str, value: &Option<String>| value.as_ref().map(|v| format!(" {name} {}", quoted(v))).unwrap_or_default();
        format!("{}{}{}", self.full_name(), option("--tag", &self.tag), option("--package", &self.package))
    }
}

/// 프로그램의 이름. 패키지마다 릴리스가 따로 있는 저장소에서는 저장소가 아니라 패키지의 이름이다.
pub(crate) fn program_name<'a>(full_name: &'a str, package: Option<&'a str>) -> &'a str {
    let name = package.unwrap_or(full_name);
    name.rsplit('/').next().unwrap_or(name)
}

fn percent_decode(text: &str) -> String {
    url::form_urlencoded::parse(format!("v={}", text.replace('+', "%2B").replace('&', "%26")).as_bytes())
        .next()
        .map_or_else(|| text.to_string(), |(_, value)| value.into_owned())
}

/// 셸에서 하나의 값으로 읽히게 한다. 배포 파일 이름과 태그는 외부에서 정한 값이라, 셸이 특별하게 읽는 글자가 있으면 작은따옴표로 묶는다.
/// PowerShell은 작은따옴표를 두 번 써서, 다른 셸은 `'\''`로 나타낸다.
pub(crate) fn quoted(text: &str) -> String {
    let plain = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | '/' | '+' | '=' | ':' | '~');
    if !text.is_empty() && !text.starts_with('-') && text.chars().all(plain) {
        return text.to_string();
    }
    format!("'{}'", text.replace('\'', if cfg!(windows) { "''" } else { r"'\''" }))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Elevation {
    NotNeeded,
    /// 설치 파일이 정하므로 실행하기 전에는 알 수 없음
    Possible,
    Required,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CautionCode {
    Archived,
    Disabled,
    Fork,
    Stale,
    Moved,
    PrereleaseOnly,
    Prerelease,
    NoRelease,
    TagNotFound,
    ChoosePackage,
    RecentRelease,
    NoAsset,
    ChooseAsset,
    Unverified,
    MayElevate,
    Elevates,
    AlreadyInstalled,
    SameName,
    SameRepo,
    OwnRepo,
    RepoMismatch,
    Downgrade,
    KnownVulnerability,
    AdvisoryUnread,
}

/// 설치하기 전에 사용자가 알아야 할 것
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Caution {
    pub code: CautionCode,
    pub message: String,
    pub message_i18n: Message,
}

impl Caution {
    pub fn new(code: CautionCode, message: Message) -> Self {
        Self { code, message: message.to_string(), message_i18n: message }
    }
}

/// 다음에 할 일 하나. 명령이 있으면 그대로 실행할 수 있다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NextStep {
    pub text: String,
    pub text_i18n: Message,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
}

impl NextStep {
    pub fn new(text: Message, command: Option<String>) -> Self {
        Self { text: text.to_string(), text_i18n: text, command }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InspectedAsset {
    pub name: String,
    pub size: u64,
    /// 이 운영체제의 배포 파일이 아니면 없다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<AssetKind>,
    /// 이 PC에서 설치할 수 있음
    pub usable: bool,
    pub recommended: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub elevation: Option<Elevation>,
    /// GitHub가 계산한 SHA-256
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledMatch {
    pub app_id: String,
    pub name: String,
    pub version: Option<String>,
    pub location: Option<String>,
    /// `repo`이면 이 저장소(패키지를 골랐으면 그 패키지)의 프로그램, `same_repo`이면 이 저장소의 프로그램이지만 어느 패키지인지
    /// 모르는 것, `name`이면 이름만 같은 프로그램
    pub matched_by: MatchedBy,
    /// 등록만 남고 프로그램 파일이 없음
    pub files_missing: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MatchedBy {
    Repo,
    SameRepo,
    Name,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoInspection {
    pub schema_version: String,
    pub inspected_at: String,
    pub repo: RepoFacts,
    pub release: Option<ReleaseInfo>,
    /// 사용자가 정한 태그. 이때 `release`는 최신 릴리스가 아닐 수 있다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested_tag: Option<String>,
    /// 찾는 태그가 없을 때 앞의 `v`만 다른 태그
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub similar_tag: Option<String>,
    /// 태그를 정했을 때 함께 확인한 최신 릴리스. 확인하지 못했으면 없다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_release: Option<ReleaseInfo>,
    /// 확인한 패키지. 고르지 않았으면 릴리스 태그에서 읽은 이름이고, 패키지로 나뉘지 않은 저장소이면 없다.
    #[serde(default)]
    pub package: Option<String>,
    pub packages: Vec<String>,
    /// 최소 경과일이 지나지 않은 릴리스
    pub is_recent: bool,
    pub min_release_age_days: u32,
    pub os: String,
    pub arch: String,
    pub assets: Vec<InspectedAsset>,
    pub recommended_asset: Option<String>,
    pub install_form: Option<InstallForm>,
    pub needs_asset_selection: bool,
    /// 추천한 파일을 받은 뒤 대조할 값
    pub verification: Option<VerificationInfo>,
    /// 따로 올린 서명 파일의 이름. 내용은 확인하지 않는다.
    pub signature_files: Vec<String>,
    pub installed: Vec<InstalledMatch>,
    pub cautions: Vec<Caution>,
    /// 지금 설치 계획을 만들 수 있음
    pub installable: bool,
    pub readme_url: String,
    pub next_command: Option<String>,
    pub next_steps: Vec<NextStep>,
    /// 고른 파일. 설치 계획은 다시 고르지 않고 이것을 쓴다. 다시 고르면 `verification`과 다른 파일이 될 수 있다.
    #[serde(skip)]
    pub(crate) choice: Option<asset::NewChoice>,
}

/// 확인할 때 고를 수 있는 것
#[derive(Debug, Clone, Default)]
pub struct InspectOptions {
    pub form: Option<InstallForm>,
    pub asset: Option<String>,
    pub include_prerelease: bool,
    /// 사용자가 고른 저장소의 번호. 지금 GitHub에 있는 저장소와 다르면 설치하지 않는다.
    pub expected_repo_id: Option<u64>,
}

pub(crate) fn elevation_of(kind: AssetKind, name: &str, app_name: &str) -> Elevation {
    match kind {
        AssetKind::Deb => Elevation::Required,
        AssetKind::InstallerExe | AssetKind::InstallerMsi | AssetKind::InstallerZip => {
            match asset::asset_scope(name, app_name) {
                Some(InstallScope::User) => Elevation::NotNeeded,
                Some(InstallScope::Machine) => Elevation::Required,
                _ => Elevation::Possible,
            }
        }
        _ => Elevation::NotNeeded,
    }
}

/// 이 저장소의 프로그램이 목록에 있는지 찾는다. 내려받기만 한 파일은 설치된 것으로 보지 않는다.
/// `package`를 정했으면 같은 저장소의 다른 패키지는 다른 프로그램이다. `packages`는 이 저장소에서 찾은 패키지이다.
pub fn find_installed(apps: &[AppEntry], repo: &str, asked: &str, package: Option<&str>, packages: &[String]) -> Vec<InstalledMatch> {
    let named = |app: &AppEntry, package: &str| same_program_name(&app.name, program_name(repo, Some(package)));
    let same_repo = |app: &AppEntry, linked: Option<&str>| match (package, linked) {
        (Some(wanted), Some(linked)) => (wanted == linked).then_some(MatchedBy::Repo),
        // 어느 패키지인지 적어 두지 않은 프로그램은 이름으로 구분하고, 구분할 수 없으면 사용자가 확인하게 한다.
        (Some(wanted), None) if named(app, wanted) || packages == [wanted] => Some(MatchedBy::Repo),
        (Some(_), None) => (!packages.iter().any(|other| named(app, other))).then_some(MatchedBy::SameRepo),
        (None, _) => Some(if packages.len() > 1 { MatchedBy::SameRepo } else { MatchedBy::Repo }),
    };
    let matched = |app: &AppEntry| match &app.github {
        Some(link) if link.is_repo(repo) || link.is_repo(asked) => same_repo(app, link.package.as_deref()),
        Some(_) => None,
        None => same_program_name(&app.name, program_name(repo, package)).then_some(MatchedBy::Name),
    };
    let mut found: Vec<InstalledMatch> = apps
        .iter()
        .filter(|app| app.received_file.is_none())
        .filter_map(|app| {
            Some(InstalledMatch {
                app_id: app.id.clone(),
                name: app.name.clone(),
                version: app.installed_version_display.clone(),
                location: app
                    .install_location
                    .clone()
                    .or_else(|| app.found_location.as_ref().map(|f| f.path.clone()))
                    .or_else(|| app.executable_path.clone()),
                matched_by: matched(app)?,
                files_missing: app.install_health.as_ref().is_some_and(|h| h.missing_files),
            })
        })
        .collect();
    found.sort_by_key(|m| m.matched_by != MatchedBy::Repo);
    found
}

/// 사용자가 이름으로 고른 파일. 하나만 넘겨도 이 PC에서 쓸 수 있는 형식과 CPU인지는 같은 규칙으로 확인한다.
fn choose_named(name: &str, files: &[ReleaseAsset], wanted: &str, form: Option<InstallForm>) -> Option<asset::NewChoice> {
    let one = [files.iter().find(|a| a.name.eq_ignore_ascii_case(wanted))?.clone()];
    let found = asset::select_new_for_host(name, &one, form).or_else(|| {
        // 이름에 설치 파일이라는 표시가 없는 .exe는 받아 보기 전에는 구분할 수 없으므로, 설치 파일로 다루라고 하면 그대로 따른다.
        let as_program = asset::select_new_for_host(name, &one, Some(InstallForm::Portable))?;
        (cfg!(windows) && form == Some(InstallForm::Installer) && as_program.picked.kind == AssetKind::PortableExe).then(|| {
            let picked = asset::AssetChoice { kind: AssetKind::InstallerExe, ..as_program.picked };
            asset::NewChoice { form: InstallForm::Installer, candidates: vec![picked.clone()], picked, needs_selection: false }
        })
    })?;
    Some(asset::NewChoice { needs_selection: false, ..found })
}

fn years_since(at: Option<&str>, now: DateTime<Utc>) -> Option<i64> {
    let at = DateTime::parse_from_rfc3339(at?).ok()?;
    Some((now - at.with_timezone(&Utc)).num_days() / 365)
}

/// 목록이 없으면 설치된 프로그램을 먼저 찾는다. 이미 설치되었는지 확인하는 데 필요하다.
pub async fn inspect(paths: &AppPaths, target: &RepoTarget, options: &InspectOptions) -> Result<RepoInspection> {
    let config = crate::load_config(paths)?;
    let apps = match InventoryStore::new(paths.inventory_path()).load()? {
        Some(snapshot) => snapshot.apps,
        None => crate::scan_for_first_use(paths, &config).await?.apps,
    };
    let cache_store = CacheStore::new(paths.cache_path());
    let client = GitHubClient::new(cache_store.load().unwrap_or_default(), 3600)?;
    let found = inspect_with(&client, &config, &apps, target, options).await;
    let _ = cache_store.save(&client.export_cache().await);
    found
}

pub async fn inspect_with(
    client: &GitHubClient,
    config: &AppConfig,
    apps: &[AppEntry],
    target: &RepoTarget,
    options: &InspectOptions,
) -> Result<RepoInspection> {
    let now = Utc::now();
    let asked = target.full_name();
    let repo = client.repo_facts(&target.owner, &target.repo).await.map_err(PatchCrabError::GitHub)?;
    let (owner, repo_name) = split_full_name(&repo.full_name).ok_or_else(|| PatchCrabError::InvalidInput(msg!(RepoInputInvalid)))?;
    let include_prerelease = options.include_prerelease || config.include_prerelease;
    let found = client
        .find_release(owner, repo_name, target.tag.as_deref(), target.package.as_deref(), include_prerelease, Some(&repo))
        .await
        .map_err(PatchCrabError::GitHub)?;

    // 파일을 고르기 전에 패키지를 정한다. 이름이 비슷한 파일이 여럿이면 저장소 이름과 패키지 이름으로 고른 것이 다를 수 있다.
    let package = target.package.clone().or_else(|| Some(version::split_package_tag(&found.release.as_ref()?.tag_name)?.0.to_string()));
    let name = program_name(&repo.full_name, package.as_deref());
    let known_risk = match &found.release {
        Some(release) if target.tag.is_some() => version_caution(client, name, owner, repo_name, &release_version(release)).await,
        _ => None,
    };
    // 정한 태그가 최신이 아닐 수 있다. 설치한 뒤 그 버전을 최신으로 보이지 않도록 최신 릴리스도 확인해 둔다.
    let latest_release = match &found.release {
        Some(_) if target.tag.is_some() => client
            .find_release(owner, repo_name, None, package.as_deref(), config.include_prerelease, Some(&repo))
            .await
            .ok()
            .and_then(|latest| latest.release),
        _ => None,
    };

    let mut cautions = Vec::new();
    let mut warn = |code, message| cautions.push(Caution::new(code, message));
    let is_own = product::REPOSITORY.to_ascii_lowercase().ends_with(&format!("/{}", repo.full_name.to_ascii_lowercase()));
    let installed = find_installed(apps, &repo.full_name, &asked, package.as_deref(), &found.packages);
    let is_other_repo = options.expected_repo_id.is_some_and(|expected| repo.id != Some(expected));
    if is_other_repo {
        warn(CautionCode::RepoMismatch, msg!(CautionRepoMismatch));
    }
    if is_own {
        warn(CautionCode::OwnRepo, msg!(CautionOwnRepo));
    }
    if !repo.full_name.eq_ignore_ascii_case(&asked) {
        warn(CautionCode::Moved, msg!(CautionMoved, to = &repo.full_name));
    }
    if repo.archived {
        warn(CautionCode::Archived, msg!(CautionArchived));
    }
    if repo.disabled {
        warn(CautionCode::Disabled, msg!(CautionDisabled));
    }
    if repo.fork {
        warn(CautionCode::Fork, msg!(CautionFork));
    }
    if let Some(years) = years_since(repo.pushed_at.as_deref(), now).filter(|years| *years >= 2) {
        warn(CautionCode::Stale, msg!(CautionStale, years = years));
    }
    let present = installed.iter().find(|m| m.matched_by == MatchedBy::Repo && !m.files_missing);
    match (present, installed.iter().find(|m| m.matched_by != MatchedBy::Repo)) {
        (Some(app), _) => {
            warn(CautionCode::AlreadyInstalled, msg!(CautionAlreadyInstalled, name = &app.name, version = app.version.as_deref().unwrap_or("-")));
        }
        (None, Some(app)) if app.matched_by == MatchedBy::Name => warn(CautionCode::SameName, msg!(CautionSameName, name = &app.name)),
        // 패키지를 고르기 전에는 무엇을 설치할지 정해지지 않았다.
        (None, Some(app)) if package.is_some() => warn(CautionCode::SameRepo, msg!(CautionSameRepo, name = &app.name)),
        _ => {}
    }

    let min_days = config.min_release_age_days;
    let is_recent = found.release.as_ref().and_then(|r| r.age_days).is_some_and(|age| age < i64::from(min_days));
    match &found.release {
        None if found.packages.len() > 1 => {
            warn(CautionCode::ChoosePackage, msg!(CautionChoosePackage, packages = found.packages.join(", ")));
        }
        None => match (&target.tag, &found.similar_tag) {
            (Some(tag), Some(similar)) => warn(CautionCode::TagNotFound, msg!(CautionTagSimilar, tag = tag, similar = similar)),
            (Some(tag), None) => warn(CautionCode::TagNotFound, msg!(CautionTagNotFound, tag = tag)),
            (None, _) => warn(CautionCode::NoRelease, msg!(CautionNoRelease)),
        },
        Some(release) => {
            if found.prerelease_only {
                warn(CautionCode::PrereleaseOnly, msg!(CautionPrereleaseOnly));
            } else if release.prerelease || version::is_prerelease_tag(&release.tag_name) {
                warn(CautionCode::Prerelease, msg!(CautionPrerelease));
            }
            if let Some(risk) = known_risk {
                warn(risk.code, risk.message_i18n);
            }
            if is_recent {
                warn(CautionCode::RecentRelease, msg!(CautionRecentRelease, age = release.age_days.unwrap_or(0)));
            }
        }
    }

    let files = found.release.as_ref().map(|r| r.assets.as_slice()).unwrap_or_default();
    if let Some(wanted) = options.asset.as_ref().filter(|wanted| !files.iter().any(|a| a.name.eq_ignore_ascii_case(wanted))) {
        return Err(PatchCrabError::InvalidInput(msg!(AssetNotFound, file = wanted)));
    }
    let choice = match &options.asset {
        Some(wanted) => choose_named(name, files, wanted, options.form),
        None => asset::select_new_for_host(name, files, options.form),
    };
    let usable: Vec<String> = [None, Some(InstallForm::Installer), Some(InstallForm::Portable), Some(InstallForm::Deb)]
        .into_iter()
        .filter_map(|form| asset::select_new_for_host(name, files, form))
        .flat_map(|c| c.candidates)
        .map(|c| c.name)
        .collect();
    let recommended = choice.as_ref().filter(|c| !c.needs_selection).map(|c| c.picked.name.clone());
    let verification = match &choice {
        Some(choice) if !choice.needs_selection => {
            Some(crate::update::runner::resolve_verification_info(&choice.picked, files, Some(client)).await)
        }
        _ => None,
    };
    if found.release.is_some() {
        match &choice {
            None => warn(CautionCode::NoAsset, msg!(CautionNoAsset)),
            Some(choice) if choice.needs_selection => warn(CautionCode::ChooseAsset, msg!(CautionChooseAsset)),
            Some(choice) => {
                if verification.as_ref().is_some_and(|v| v.expected_sha256.is_none()) {
                    warn(CautionCode::Unverified, msg!(CautionUnverified));
                }
                match elevation_of(choice.picked.kind, &choice.picked.name, name) {
                    Elevation::Required => warn(CautionCode::Elevates, msg!(CautionElevates)),
                    Elevation::Possible => warn(CautionCode::MayElevate, msg!(CautionMayElevate)),
                    Elevation::NotNeeded => {}
                }
            }
        }
    }

    let installable = !is_own && !is_other_repo && present.is_none() && !repo.disabled && recommended.is_some();
    let next_steps = if is_other_repo {
        Vec::new()
    } else if let Some(similar) = &found.similar_tag {
        vec![similar_tag_step(target, similar)]
    } else {
        next_steps(target, options, present, installable, choice.as_ref().is_some_and(|c| c.needs_selection))
    };
    let signature = |name: &str| {
        let lower = name.to_ascii_lowercase();
        [".sig", ".asc", ".minisig", ".sigstore", ".sigstore.json", ".intoto.jsonl"].iter().any(|ext| lower.ends_with(ext))
    };
    Ok(RepoInspection {
        schema_version: SCHEMA_VERSION.to_string(),
        inspected_at: now.to_rfc3339(),
        is_recent,
        min_release_age_days: min_days,
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        assets: files
            .iter()
            .map(|a| {
                let kind = match &choice {
                    Some(c) if c.picked.name == a.name => Some(c.picked.kind),
                    _ => asset::kind_for_host(&a.name),
                };
                InspectedAsset {
                    name: a.name.clone(),
                    size: a.size,
                    kind,
                    usable: usable.contains(&a.name),
                    recommended: recommended.as_ref() == Some(&a.name),
                    elevation: kind.filter(|_| usable.contains(&a.name)).map(|kind| elevation_of(kind, &a.name, name)),
                    sha256: asset::parse_sha256_digest(a.digest.as_deref()),
                }
            })
            .collect(),
        recommended_asset: recommended,
        install_form: choice.as_ref().map(|c| c.form),
        needs_asset_selection: choice.as_ref().is_some_and(|c| c.needs_selection),
        verification,
        signature_files: files.iter().filter(|a| signature(&a.name)).map(|a| a.name.clone()).collect(),
        installed,
        cautions,
        installable,
        readme_url: format!("{}#readme", repo.html_url),
        next_command: next_steps.iter().find_map(|step| step.command.clone()),
        next_steps,
        package,
        packages: found.packages,
        requested_tag: target.tag.clone(),
        similar_tag: found.similar_tag,
        latest_release,
        release: found.release,
        repo,
        choice,
    })
}

/// 사용자가 고른 버전에 저장소가 공지한 취약점이 있는지 확인한다. 최신이 아닌 버전을 고르면 이미 고쳐진 취약점이 되돌아올 수 있다.
pub(crate) async fn version_caution(client: &GitHubClient, name: &str, owner: &str, repo: &str, version: &str) -> Option<Caution> {
    let advisories = match client.fetch_security_advisories(owner, repo, None).await {
        Ok(AdvisoryFetch::Data { advisories, .. }) => advisories,
        Ok(AdvisoryFetch::NotModified) | Err(LookupError::NotFound) => return None,
        Err(_) => return Some(Caution::new(CautionCode::AdvisoryUnread, msg!(CautionAdvisoryUnread))),
    };
    let ids = crate::security::known_in_version(name, owner, repo, version, advisories, Utc::now());
    (!ids.is_empty()).then(|| Caution::new(CautionCode::KnownVulnerability, msg!(CautionKnownVulnerability, version = version, ids = ids.join(", "))))
}

/// 앞의 `v`만 다른 태그를 다시 확인하는 명령. 저절로 바꾸지 않고 사용자가 정하게 한다.
pub(crate) fn similar_tag_step(target: &RepoTarget, similar: &str) -> NextStep {
    let similar = RepoTarget { tag: Some(similar.to_string()), ..target.clone() };
    let command = format!("{} inspect {}", product::COMMAND, similar.arguments());
    NextStep::new(msg!(StepUseSimilarTag, tag = similar.tag.as_deref().unwrap_or_default()), Some(command))
}

fn next_steps(
    target: &RepoTarget,
    options: &InspectOptions,
    present: Option<&InstalledMatch>,
    installable: bool,
    choose_asset: bool,
) -> Vec<NextStep> {
    let asset = options.asset.as_ref().map(|name| format!(" --asset {}", quoted(name))).unwrap_or_default();
    let form = options.form.map(|form| format!(" --as {}", form.option())).unwrap_or_default();
    let repo_id = options.expected_repo_id.map(|id| format!(" --repo-id {id}")).unwrap_or_default();
    let prerelease = format!("{}{repo_id}", if options.include_prerelease { " --prerelease" } else { "" });
    let command = format!("{} install {}{asset}{form}{prerelease}", product::COMMAND, target.arguments());
    if let Some(app) = present {
        return vec![NextStep::new(msg!(StepUpdateInstead), Some(format!("{} update {}", product::COMMAND, app.app_id)))];
    }
    if installable {
        return vec![NextStep::new(msg!(StepReviewFindings), None), NextStep::new(msg!(StepMakePlan), Some(command))];
    }
    if choose_asset {
        let command = format!("{} inspect {}{form}{prerelease} --asset <file>", product::COMMAND, target.arguments());
        return vec![NextStep::new(msg!(StepChooseAsset), Some(command))];
    }
    Vec::new()
}

/// 확인한 릴리스의 버전. 비교와 표시에 쓴다.
pub fn release_version(release: &ReleaseInfo) -> String {
    version::display_version(release.version_raw())
}

/// 처음 쓰는 PC에서 만든 목록을 저장하고 돌려준다.
pub(crate) fn save_first(paths: &AppPaths, snapshot: InventorySnapshot) -> Result<InventorySnapshot> {
    InventoryStore::new(paths.inventory_path()).save(&snapshot)?;
    Ok(snapshot)
}

#[cfg(test)]
mod tests;
