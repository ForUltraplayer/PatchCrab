//! @file install.rs
//! @brief GitHub 릴리스에서 새 프로그램을 설치하는 계획: 받을 파일 · 설치할 곳 · 실행하기 전에 확인받을 것
//!
//! 업데이트와 같은 순서를 따른다. 계획을 만들어 보여 주고, 확인받은 계획만 실행한다. 계획에는 받을 파일의 주소와
//! 크기, 해시를 고정해, 그사이 릴리스가 바뀌어도 보여 준 것과 다른 파일을 설치하지 않는다.

use crate::inspect::{self, Caution, CautionCode, Elevation, InspectOptions, InstalledMatch, MatchedBy, NextStep, RepoInspection, RepoTarget, quoted};
use crate::message::Message;
use crate::model::{AppConfig, ReleaseInfo, SCHEMA_VERSION};
use crate::state::{AppPaths, InventoryStore, write_json_atomic};
use crate::update::VerificationInfo;
use crate::update::asset::{AssetChoice, InstallForm};
use crate::{PatchCrabError, Result, product, uninstall};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Component, Path, PathBuf};

mod run;

pub use run::{InstallResult, execute_install_plan, execute_install_plan_with_runtime};

/// 실행할 수 없거나 멈춘 이유
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstallBlock {
    AlreadyInstalled,
    OwnApp,
    NoRelease,
    NoAsset,
    AssetSelectionRequired,
    PackageSelectionRequired,
    FolderNotEmpty,
    FolderNotAllowed,
    /// `required_options`의 확인을 받지 않음
    ConfirmationRequired,
    AssetIsInstaller,
    SignatureInvalid,
    AssetChanged,
    NoProgram,
    DiskSpaceLow,
    SystemConflict,
    UserCancelled,
    ElevationMissing,
    AntivirusBlocked,
    /// 사용자가 고른 저장소와 지금 GitHub에 있는 저장소의 번호가 다름
    RepoMismatch,
}

impl InstallBlock {
    /// 사용자가 확인하거나 고르면 풀리는 이유
    pub fn requires_user(self) -> bool {
        !matches!(self, Self::DiskSpaceLow | Self::SignatureInvalid | Self::AssetChanged | Self::NoProgram | Self::AntivirusBlocked | Self::RepoMismatch)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConsentKind {
    Recent,
    Unverified,
    Unsigned,
    Elevated,
    SystemChanges,
}

impl ConsentKind {
    /// CLI에서 이 확인을 받았다고 알리는 옵션. `update`와 같은 것은 이름도 같다.
    pub fn option(self) -> &'static str {
        match self {
            Self::Recent => "--allow-recent",
            Self::Unverified => "--allow-unverified",
            Self::Unsigned => "--allow-unsigned",
            Self::Elevated => "--allow-elevated",
            Self::SystemChanges => "--allow-system-changes",
        }
    }
}

/// 실행하기 전에 사용자가 따로 확인해야 하는 것
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequiredConsent {
    pub kind: ConsentKind,
    pub option: String,
    pub message: String,
    pub message_i18n: Message,
}

impl RequiredConsent {
    pub fn new(kind: ConsentKind, message: Message) -> Self {
        Self { kind, option: kind.option().into(), message: message.to_string(), message_i18n: message }
    }
}

/// 사용자가 확인한 것
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstallConsent {
    #[serde(default)]
    pub allow_recent: bool,
    #[serde(default)]
    pub allow_unverified: bool,
    #[serde(default)]
    pub allow_unsigned: bool,
    #[serde(default)]
    pub allow_elevated: bool,
    #[serde(default)]
    pub allow_system_changes: bool,
}

impl InstallConsent {
    pub fn has(&self, kind: ConsentKind) -> bool {
        match kind {
            ConsentKind::Recent => self.allow_recent,
            ConsentKind::Unverified => self.allow_unverified,
            ConsentKind::Unsigned => self.allow_unsigned,
            ConsentKind::Elevated => self.allow_elevated,
            ConsentKind::SystemChanges => self.allow_system_changes,
        }
    }

    /// 다시 실행할 때 이미 받은 확인을 다시 적는다.
    fn options(&self) -> String {
        use ConsentKind::{Elevated, Recent, SystemChanges, Unsigned, Unverified};
        [Recent, Unverified, Unsigned, Elevated, SystemChanges]
            .into_iter()
            .filter(|kind| self.has(*kind))
            .map(|kind| format!(" {}", kind.option()))
            .collect()
    }
}

#[derive(Debug, Clone, Default)]
pub struct InstallOptions {
    pub form: Option<InstallForm>,
    pub asset: Option<String>,
    /// 무설치 프로그램을 둘 폴더
    pub dir: Option<PathBuf>,
    pub include_prerelease: bool,
    /// 설치하는 이유. 설치한 뒤 프로그램에 함께 기록한다.
    pub reason: Option<String>,
    /// 사용자가 고른 저장소의 번호
    pub expected_repo_id: Option<u64>,
    /// 설치한 뒤 그 버전에 고정함
    pub pin: bool,
}

impl InstallOptions {
    /// 같은 조건으로 계획을 다시 만들 때 명령에 붙일 옵션
    fn arguments(&self) -> String {
        let form = self.form.map(|form| format!(" --as {}", form.option())).unwrap_or_default();
        let dir = self.dir.as_ref().map(|dir| format!(" --dir {}", quoted(&dir.to_string_lossy()))).unwrap_or_default();
        let flag = |on: bool, name: &'static str| if on { name } else { "" };
        let repo_id = self.expected_repo_id.map(|id| format!(" --repo-id {id}")).unwrap_or_default();
        format!("{form}{dir}{repo_id}{}{}", flag(self.include_prerelease, " --prerelease"), flag(self.pin, " --pin"))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstallPlan {
    pub schema_version: String,
    pub plan_id: String,
    pub created_at: String,
    /// `owner/repo`
    pub repo: String,
    pub repo_url: String,
    pub package: Option<String>,
    pub name: String,
    pub version: Option<String>,
    pub release: Option<ReleaseInfo>,
    /// 사용자가 정한 태그
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested_tag: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub include_prerelease: bool,
    /// 설치한 뒤 그 버전에 고정함
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pin: bool,
    /// 태그를 정했을 때 함께 확인한 최신 릴리스
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_release: Option<ReleaseInfo>,
    /// GitHub가 저장소와 릴리스, 배포 파일에 붙인 번호
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo_id: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_id: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset_id: Option<u64>,
    pub form: Option<InstallForm>,
    pub asset: Option<AssetChoice>,
    pub asset_candidates: Vec<AssetChoice>,
    pub needs_asset_selection: bool,
    pub verification: Option<VerificationInfo>,
    pub elevation: Option<Elevation>,
    /// 무설치 프로그램을 둘 폴더. 설치 파일은 스스로 위치를 정하므로 없다.
    pub target_dir: Option<String>,
    pub reason: Option<String>,
    pub cautions: Vec<Caution>,
    /// 실행할 때 붙여야 하는 옵션
    pub required_options: Vec<RequiredConsent>,
    /// 파일을 받은 뒤에 확인되어 추가로 필요할 수 있는 옵션
    pub possible_options: Vec<String>,
    pub installed: Vec<InstalledMatch>,
    pub block_code: Option<InstallBlock>,
    pub blocked_reason: Option<String>,
    pub blocked_reason_i18n: Option<Message>,
    pub next_action: Option<String>,
    pub next_action_i18n: Option<Message>,
    pub readme_url: String,
    pub next_command: Option<String>,
    pub next_steps: Vec<NextStep>,
}

/// 저장한 설치 계획
pub struct InstallPlanStore(PathBuf);

impl InstallPlanStore {
    pub fn new(paths: &AppPaths) -> Self {
        Self(paths.plans_dir())
    }

    fn path(&self, plan_id: &str) -> Option<PathBuf> {
        let safe = plan_id.starts_with("install-") && plan_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
        safe.then(|| self.0.join(format!("{plan_id}.json")))
    }

    pub fn save(&self, plan: &InstallPlan) -> Result<()> {
        write_json_atomic(&self.0.join(format!("{}.json", plan.plan_id)), plan)
    }

    pub fn load(&self, plan_id: &str) -> Result<InstallPlan> {
        let missing = || PatchCrabError::NotFound(msg!(PlanNotFound, plan_id = plan_id));
        let path = self.path(plan_id).filter(|p| p.is_file()).ok_or_else(missing)?;
        Ok(serde_json::from_str(&fs::read_to_string(path)?)?)
    }
}

/// 저장소를 확인하고 설치 계획을 만들어 저장한다. 파일은 받지 않는다.
pub async fn prepare_install_plan(paths: &AppPaths, target: &RepoTarget, options: &InstallOptions) -> Result<InstallPlan> {
    let looked = InspectOptions {
        form: options.form,
        asset: options.asset.clone(),
        include_prerelease: options.include_prerelease,
        expected_repo_id: options.expected_repo_id,
    };
    let found = inspect::inspect(paths, target, &looked).await?;
    let config = crate::load_config(paths)?;
    let plan = plan_from(found, target, options, &config);
    InstallPlanStore::new(paths).save(&plan)?;
    Ok(plan)
}

/// 폴더와 파일 이름에 쓸 프로그램 이름. GitHub의 저장소 이름은 글자와 숫자, `-`, `_`, `.`으로만 되어 있다.
fn folder_name(name: &str) -> String {
    let name = name.trim_matches('.');
    // Windows가 장치 이름으로 쓰는 낱말은 폴더 이름으로 쓸 수 없다.
    let stem = name.split('.').next().unwrap_or(name).to_ascii_lowercase();
    let device = ["con", "prn", "aux", "nul"].contains(&stem.as_str())
        || (stem.len() == 4 && (stem.starts_with("com") || stem.starts_with("lpt")) && stem.ends_with(|c: char| c.is_ascii_digit()));
    if name.is_empty() || device { format!("{name}-app") } else { name.to_string() }
}

/// 다음 검색에서 저절로 찾는 폴더
fn default_root() -> Option<PathBuf> {
    let from = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from).filter(|p| p.is_absolute());
    if cfg!(windows) { Some(from("LOCALAPPDATA")?.join("Programs")) } else { Some(from("HOME")?.join("Applications")) }
}

/// 새 프로그램만 들어갈 폴더인지 확인한다. 없거나 비어 있어야 한다.
fn check_folder(dir: &Path, config: &AppConfig) -> Option<(InstallBlock, Message, Option<Message>)> {
    let shown = dir.display();
    let own = crate::paths::key(&dir.to_string_lossy());
    let shared = |p: &PathBuf| {
        let other = crate::paths::key(&p.to_string_lossy());
        other == own || crate::paths::folder_key(&other).starts_with(&crate::paths::folder_key(&own))
    };
    let system = std::env::var("SystemRoot").is_ok_and(|root| crate::paths::folder_key(&own).starts_with(&crate::paths::folder_key(&root)));
    if !dir.is_absolute()
        || dir.components().any(|c| c == Component::ParentDir)
        || crate::detect::portable::is_drive_root(dir)
        || system
    {
        return Some((InstallBlock::FolderNotAllowed, msg!(InstallFolderNotAllowed, path = shown), None));
    }
    let empty = match fs::read_dir(dir) {
        Ok(mut entries) => entries.next().is_none(),
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    };
    // `C:\Program Files`처럼 여러 프로그램이 함께 쓰는 폴더는 비어 있어도 프로그램 하나에 쓰지 않는다.
    (!empty || uninstall::protected_folders(config).iter().any(shared))
        .then(|| (InstallBlock::FolderNotEmpty, msg!(InstallFolderInUse, path = shown), None))
}

pub fn plan_from(found: RepoInspection, target: &RepoTarget, options: &InstallOptions, config: &AppConfig) -> InstallPlan {
    let now = Utc::now();
    let full_name = found.repo.full_name.clone();
    let package = found.package;
    let name = inspect::program_name(&full_name, package.as_deref()).to_string();
    // 확인할 때 고른 파일을 그대로 쓴다. `verification`은 그 파일의 해시이다.
    let choice = found.choice;
    let asset = choice.as_ref().filter(|c| !c.needs_selection).map(|c| c.picked.clone());
    let form = choice.as_ref().map(|c| c.form);
    let folder = folder_name(&name);
    let target_dir = (form == Some(InstallForm::Portable))
        .then(|| options.dir.clone().or_else(|| Some(default_root()?.join(&folder))))
        .flatten();

    let present = found.installed.iter().find(|m| m.matched_by == MatchedBy::Repo && !m.files_missing);
    let code = |wanted| found.cautions.iter().any(|c| c.code == wanted);
    let block = if code(CautionCode::RepoMismatch) {
        Some((InstallBlock::RepoMismatch, msg!(CautionRepoMismatch), None))
    } else if code(CautionCode::OwnRepo) {
        Some((InstallBlock::OwnApp, msg!(InstallOwnApp), Some(msg!(NextInstallOwnRelease))))
    } else if let Some(app) = present {
        Some((InstallBlock::AlreadyInstalled, msg!(InstallAlreadyInstalled, name = &app.name), None))
    } else if found.packages.len() > 1 && found.release.is_none() {
        Some((InstallBlock::PackageSelectionRequired, msg!(InstallChoosePackage, packages = found.packages.join(", ")), None))
    } else if found.release.is_none() || found.repo.disabled {
        // 태그를 찾지 못한 것과 릴리스가 하나도 없는 것을 구분한다.
        let missing_tag = found.cautions.iter().find(|c| c.code == CautionCode::TagNotFound).map(|c| c.message_i18n.clone());
        Some((InstallBlock::NoRelease, missing_tag.unwrap_or_else(|| msg!(CautionNoRelease)), Some(msg!(NextInspectAgain))))
    } else if choice.is_none() {
        Some((InstallBlock::NoAsset, msg!(InstallNoFile), Some(msg!(NextOpenReleasePage))))
    } else if asset.is_none() {
        Some((InstallBlock::AssetSelectionRequired, msg!(InstallChooseFile), None))
    } else {
        target_dir.as_deref().and_then(|dir| {
            let (code, reason, _) = check_folder(dir, config)?;
            let better = if options.dir.is_some() { dir.join(&folder) } else { dir.with_file_name(format!("{folder}-2")) };
            Some((code, reason, Some(msg!(NextChooseEmptyFolder, path = better.display()))))
        })
    };

    let elevation = asset.as_ref().map(|a| inspect::elevation_of(a.kind, &a.name, &name));
    let age = found.release.as_ref().and_then(|r| r.age_days).unwrap_or(0);
    let required: Vec<RequiredConsent> = asset
        .iter()
        .flat_map(|_| {
            [
                found.is_recent.then(|| RequiredConsent::new(ConsentKind::Recent, msg!(ConfirmRecent, age = age))),
                found
                    .verification
                    .as_ref()
                    .is_none_or(|v| v.expected_sha256.is_none())
                    .then(|| RequiredConsent::new(ConsentKind::Unverified, msg!(ConfirmUnverified))),
                (elevation == Some(Elevation::Required)).then(|| RequiredConsent::new(ConsentKind::Elevated, msg!(ConfirmElevated))),
            ]
        })
        .flatten()
        .collect();
    let possible = [
        (cfg!(windows), ConsentKind::Unsigned),
        (elevation == Some(Elevation::Possible), ConsentKind::Elevated),
        (form == Some(InstallForm::Deb), ConsentKind::SystemChanges),
    ];
    let possible_options = possible
        .into_iter()
        .filter(|(may, _)| *may && asset.is_some() && block.is_none())
        .map(|(_, kind)| kind.option().to_string())
        .collect();

    let plan_id = format!("install-{}-{}", now.format("%Y%m%d%H%M%S%3f"), std::process::id());
    let run = format!("{} install {} --plan {plan_id} --yes", product::COMMAND, full_name);
    let next_steps = match &block {
        None => vec![NextStep::new(msg!(StepShowPlan), None), NextStep::new(msg!(StepRunPlan), Some(run))],
        Some((InstallBlock::AlreadyInstalled, ..)) => {
            let command = present.map(|app| format!("{} update {}", product::COMMAND, app.app_id));
            vec![NextStep::new(msg!(StepUpdateInstead), command)]
        }
        Some((InstallBlock::OwnApp, ..)) => vec![NextStep::new(msg!(NextInstallOwnRelease), Some(format!("{} self-update", product::COMMAND)))],
        Some((InstallBlock::AssetSelectionRequired, ..)) => {
            let command = format!("{} install {}{} --asset <file>", product::COMMAND, target.arguments(), options.arguments());
            vec![NextStep::new(msg!(StepChooseAsset), Some(command))]
        }
        Some((InstallBlock::NoRelease, ..)) => found.similar_tag.iter().map(|similar| inspect::similar_tag_step(target, similar)).collect(),
        Some(_) => Vec::new(),
    };
    let asset_id = asset.as_ref().and_then(|a| found.release.as_ref()?.assets.iter().find(|file| file.name == a.name)?.id);
    let (block_code, blocked, next) = block.map_or((None, None, None), |(code, reason, next)| (Some(code), Some(reason), next));
    InstallPlan {
        schema_version: SCHEMA_VERSION.to_string(),
        plan_id,
        created_at: now.to_rfc3339(),
        repo_url: found.repo.html_url.clone(),
        repo: full_name,
        package,
        version: found.release.as_ref().map(inspect::release_version),
        name,
        form,
        asset_candidates: choice.as_ref().map(|c| c.candidates.clone()).unwrap_or_default(),
        needs_asset_selection: choice.as_ref().is_some_and(|c| c.needs_selection),
        verification: found.verification.filter(|_| asset.is_some()),
        asset,
        elevation,
        target_dir: target_dir.map(|dir| dir.to_string_lossy().into_owned()),
        reason: options.reason.as_deref().map(crate::setup::clean_text).filter(|r| !r.is_empty()),
        cautions: found.cautions,
        required_options: required,
        possible_options,
        installed: found.installed,
        block_code,
        blocked_reason: blocked.as_ref().map(Message::to_string),
        blocked_reason_i18n: blocked,
        next_action: next.as_ref().map(Message::to_string),
        next_action_i18n: next,
        readme_url: found.readme_url,
        next_command: next_steps.iter().find_map(|step| step.command.clone()),
        next_steps,
        requested_tag: found.requested_tag,
        include_prerelease: options.include_prerelease,
        pin: options.pin,
        latest_release: found.latest_release,
        repo_id: found.repo.id,
        release_id: found.release.as_ref().and_then(|r| r.id),
        asset_id,
        release: found.release,
    }
}

/// 설치한 뒤에 할 일. 설정은 저장소마다 달라 README를 읽고 사용자에게 제안하게 한다.
fn setup_steps(readme_url: &str, app_id: &str) -> Vec<NextStep> {
    let record = format!("{} setup-log {app_id} {}", product::COMMAND, quoted("<what you changed>"));
    vec![
        NextStep::new(msg!(StepReadSetup, url = readme_url), None),
        NextStep::new(msg!(StepProposeSetup), None),
        NextStep::new(msg!(StepRecordSetup), Some(record)),
    ]
}

/// 계획을 실행할 때와 만들 때 사이에 같은 저장소의 프로그램(패키지를 골랐으면 그 패키지)이 설치되었는지 다시 확인한다.
fn installed_since(paths: &AppPaths, plan: &InstallPlan) -> Result<Option<InstalledMatch>> {
    let Some(snapshot) = InventoryStore::new(paths.inventory_path()).load()? else { return Ok(None) };
    let found = inspect::find_installed(&snapshot.apps, &plan.repo, &plan.repo, plan.package.as_deref(), &[]);
    Ok(found.into_iter().find(|m| m.matched_by == MatchedBy::Repo && !m.files_missing))
}

#[cfg(test)]
mod tests;
