//! @file switch.rs
//! @brief 사용자가 고른 릴리스로 바꾸는 업데이트: 최신이 아닌 버전도 고를 수 있고, 이전 버전은 무설치 프로그램에서만 허용함
//!
//! 받을 릴리스를 계획에 함께 저장한다. 목록의 최신 릴리스는 바꾸지 않으므로 이전 버전으로 바꾼 뒤에도 새 버전이 있는 것으로 보인다.

use crate::github::{GitHubClient, RepoCheckOutcome};
use crate::inspect::{self, Caution, CautionCode, program_name};
use crate::model::{AppConfig, AppEntry, AppStatus, ReleaseInfo, SourceKind, VersionPin};
use crate::update::runner::{BlockCode, UpdateMethod, choose_update_method};
use crate::version::{self, VersionCompare};
use crate::{PatchCrabError, Result, split_full_name, status};
use crate::message::Message;
use chrono::Utc;
use serde::{Deserialize, Serialize};

/// 사용자가 고른 버전
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionRequest {
    pub tag: String,
    /// 바꾼 뒤 그 버전에 고정함
    #[serde(default)]
    pub pin: bool,
}

/// 계획에 저장하는, 고른 버전으로 바꾸는 데 필요한 것
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionSwitch {
    pub release: ReleaseInfo,
    /// 지금보다 이전 버전이거나, 앞뒤를 비교할 수 없음
    pub downgrade: bool,
    #[serde(default)]
    pub pin: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cautions: Vec<Caution>,
}

impl VersionSwitch {
    /// 다시 계획을 만들 때 명령에 붙일 옵션
    pub(crate) fn arguments(&self) -> String {
        format!(" --to {}{}", inspect::quoted(&self.release.tag_name), if self.pin { " --pin" } else { "" })
    }

    /// 이전 버전으로 바로 바꿀 수 없는 방법이면 그 이유. 설치 파일과 apt는 이미 있는 새 버전 위에 이전 버전을 설치하지 못하거나 섞어 놓는다.
    pub(crate) fn block(&self, method: UpdateMethod) -> Option<(BlockCode, Message)> {
        (self.downgrade && method != UpdateMethod::GithubPortable).then(|| (BlockCode::DowngradeUnsupported, msg!(DowngradeUnsupported)))
    }
}

/// 고른 버전을 GitHub에서 받을 때의 방법. winget에 새 버전이 있어도 winget으로는 버전을 고르지 않는다.
pub(crate) fn method(app: &AppEntry) -> Result<UpdateMethod> {
    let unsupported = || PatchCrabError::InvalidInput(msg!(VersionChoiceUnsupported, name = &app.name));
    if app.github.is_none() || app.package.is_some() || app.system_package.as_ref().is_some_and(|p| !p.local) {
        return Err(unsupported());
    }
    match choose_update_method(app)? {
        UpdateMethod::GithubDeb => Ok(UpdateMethod::GithubDeb),
        UpdateMethod::GithubInstaller | UpdateMethod::GithubPortable | UpdateMethod::Winget => {
            Ok(if app.sources == [SourceKind::Portable] { UpdateMethod::GithubPortable } else { UpdateMethod::GithubInstaller })
        }
        _ => Err(unsupported()),
    }
}

/// 고른 릴리스를 새 버전으로 둔 프로그램과, 계획에 저장할 내용을 만든다. 태그는 적은 그대로만 찾는다.
pub(crate) async fn choose(app: &AppEntry, request: &VersionRequest, client: &GitHubClient, config: &AppConfig) -> Result<(AppEntry, VersionSwitch)> {
    let link = app.github.as_ref().ok_or_else(|| PatchCrabError::InvalidInput(msg!(VersionChoiceUnsupported, name = &app.name)))?;
    let found = client
        .find_release(&link.owner, &link.repo, Some(&request.tag), link.package.as_deref(), true, None)
        .await
        .map_err(PatchCrabError::GitHub)?;
    let release = found.release.ok_or_else(|| {
        PatchCrabError::NotFound(match &found.similar_tag {
            Some(similar) => msg!(CautionTagSimilar, tag = &request.tag, similar = similar),
            None => msg!(CautionTagNotFound, tag = &request.tag),
        })
    })?;
    let now = Utc::now();
    let mut chosen = app.clone();
    chosen.release = Some(release);
    // winget의 새 버전과 섞이지 않게 GitHub 릴리스만으로 버전을 정한다.
    let winget = chosen.winget.take();
    status::evaluate_app(&mut chosen, config.min_release_age_days, now);
    chosen.winget = winget;
    let release = chosen.release.clone().unwrap_or_else(|| unreachable!("the release was just set"));
    let version = release.version_raw().to_string();
    let installed = app.current_version();
    let compared = installed.map(|installed| version::compare_versions(installed, &version));
    if compared == Some(VersionCompare::Equal) {
        return Err(PatchCrabError::InvalidInput(msg!(VersionAlreadyInstalled, name = &app.name, version = version::display_version(&version))));
    }
    let downgrade = compared != Some(VersionCompare::Older);
    chosen.latest_version_display = Some(version::display_version(&version));
    chosen.latest_version_raw = Some(version);
    let recent = release.age_days.is_some_and(|age| age < i64::from(config.min_release_age_days));
    chosen.status = if recent { AppStatus::Recent } else { AppStatus::Outdated };

    let mut cautions = Vec::new();
    if downgrade {
        let installed = app.installed_version_display.as_deref().or(installed).unwrap_or("-");
        cautions.push(Caution::new(CautionCode::Downgrade, msg!(CautionDowngrade, installed = installed)));
    }
    if release.prerelease || version::is_prerelease_tag(&release.tag_name) {
        cautions.push(Caution::new(CautionCode::Prerelease, msg!(CautionPrerelease)));
    }
    let name = program_name(&link.full_name, link.package.as_deref());
    cautions.extend(inspect::version_caution(client, name, &link.owner, &link.repo, &inspect::release_version(&release)).await);
    Ok((chosen, VersionSwitch { release, downgrade, pin: request.pin, cautions }))
}

/// 계획을 만들기 직전에 저장소의 이름과 소유자, 번호를 다시 확인해 연결에 적는다. 확인하지 못했으면 그 이유를 돌려준다.
pub(crate) async fn recheck_owner(app: &mut AppEntry, client: &GitHubClient) -> Option<Message> {
    let link = app.github.clone()?;
    let (owner, repo) = split_full_name(&link.full_name)?;
    match client.repo_facts(owner, repo).await {
        Ok(facts) => {
            let checked = RepoCheckOutcome { resolved_full_name: Some(facts.full_name), repo_id: facts.id, ..RepoCheckOutcome::default() };
            app.github = Some(crate::follow_repo(link, &checked));
            None
        }
        Err(detail) => Some(msg!(RepoOwnerUnchecked, detail = detail)),
    }
}

/// 바꾼 뒤의 고정. 고정하라고 했거나 이미 고정되어 있었으면 새 버전으로 옮긴다.
pub(crate) fn moved_pin(switch: &VersionSwitch, before: Option<&VersionPin>, version: &str) -> Option<VersionPin> {
    (switch.pin || before.is_some()).then(|| VersionPin {
        tag: Some(switch.release.tag_name.clone()),
        version: version.to_string(),
        pinned_at: Utc::now().to_rfc3339(),
        reason: before.and_then(|p| p.reason.clone()),
    })
}
