//! @file self_update.rs
//! @brief 이 프로그램 자신의 업데이트 계획: 설치 형태 확인 · 최신 릴리스 · 배포 파일과 SHA-256 대조
//!
//! 다른 프로그램의 업데이트와 달리 실행 중인 자신을 바꾼다. 설치 형태를 확실히 알 때만 진행하고,
//! 개발용으로 빌드한 파일이나 모르는 위치의 파일은 바꾸지 않는다.

use crate::detect::system::apt;
use crate::detect::{self, registry};
use crate::github::GitHubClient;
use crate::inspect::{NextStep, release_version};
use crate::install::{ConsentKind, RequiredConsent};
use crate::message::Message;
use crate::model::{ReleaseInfo, SCHEMA_VERSION};
use crate::state::{AppPaths, CacheStore, write_json_atomic};
use crate::update::{UpdateRuntime, asset};
use crate::{PatchCrabError, Result, product, split_full_name, version};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::fs;
use std::path::{Path, PathBuf};

mod apply;
mod swap;

pub use apply::{
    SelfUpdateOutcome, SelfUpdateProgress, SelfUpdateResult, SettledSelfUpdate, execute_self_update, execute_self_update_with, needs_recovery,
    settle, start_installer,
};
pub(crate) use apply::ready_folder;

pub(crate) const CHECKSUM_FILE: &str = "SHA256SUMS.txt";

/// 이 프로그램을 설치한 형태. 형태마다 받을 배포 파일과 바꾸는 방법이 다르다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OwnForm {
    WindowsInstaller,
    WindowsPortable,
    Deb,
    AppImage,
}

impl OwnForm {
    /// `scripts/package.mjs`가 만드는 배포 파일의 이름
    fn asset_name(self, version: &str, arch: &str) -> String {
        let name = product::NAME;
        match self {
            Self::WindowsInstaller => format!("{name}_{version}_windows_{arch}-setup.exe"),
            Self::WindowsPortable => format!("{name}_{version}_windows_{arch}_portable.zip"),
            Self::Deb => format!("{name}_{version}_linux_{arch}.deb"),
            Self::AppImage => format!("{name}_{version}_linux_{arch}.AppImage"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnInstall {
    pub form: OwnForm,
    /// Windows는 설치 폴더, AppImage는 그 파일, `deb`는 실행 파일
    pub location: PathBuf,
}

/// 실행할 수 없거나 멈춘 이유
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SelfUpdateBlock {
    /// 설치 형태를 알 수 없음
    UnknownInstall,
    DevelopmentBuild,
    UpToDate,
    NoRelease,
    AssetMissing,
    /// `SHA256SUMS.txt`가 없거나 받을 파일이 적혀 있지 않음
    ChecksumMissing,
    /// `SHA256SUMS.txt`와 GitHub가 계산한 값이 다름
    ChecksumConflict,
    ConfirmationRequired,
    AssetChanged,
    /// 받은 파일이 이 프로그램의 새 버전이 아님
    WrongFile,
    SignatureInvalid,
    /// 앱이나 다른 창의 명령이 실행 중임
    AppRunning,
    FolderNotWritable,
    /// 지난번에 바꾸던 파일이 남아 있어, 되돌리기 전에는 새로 바꾸지 않음
    RecoveryNeeded,
    /// 설치된 `.deb`의 버전을 Debian이 새 버전보다 높게 봄
    PackageOrder,
    SystemConflict,
    ElevationMissing,
    UserCancelled,
}

impl SelfUpdateBlock {
    /// 사용자가 확인하거나 닫으면 풀리는 이유
    pub fn requires_user(self) -> bool {
        matches!(self, Self::ConfirmationRequired | Self::AppRunning | Self::ElevationMissing | Self::UserCancelled)
    }
}

/// 자신이 어떻게 설치되었는지 판단하는 데 쓰는 이 PC의 정보. 시험에서는 임시 폴더의 값으로 바꾼다.
#[derive(Debug, Clone)]
pub struct OwnHost {
    pub exe: Option<PathBuf>,
    /// 제거 목록에 이 프로그램의 이름으로 등록된 설치 폴더
    pub registered: Vec<PathBuf>,
    pub version: String,
    /// 배포 파일 이름에 쓰는 CPU 표시. 실행 중인 파일과 같은 것을 받는다.
    pub arch: &'static str,
    /// 받은 파일이 이 프로그램이면 그 버전. 버전이 적혀 있지 않으면 빈 문자열이다.
    pub read_version: fn(&Path) -> Option<String>,
    /// 시험에서 정한 설치 형태. 실제로 실행할 때는 없고 `exe`에서 확인한다.
    pub fixed: Option<OwnInstall>,
}

fn read_version(file: &Path) -> Option<String> {
    if cfg!(windows) {
        let found = detect::pe_version::read_pe_metadata(file)?;
        return (found.product_name.as_deref() == Some(product::NAME)).then_some(found.product_version.or(found.file_version))?;
    }
    app_image_version(file).filter(|_| detect::program::arch(file) == Some(std::env::consts::ARCH))
}

/// 이 프로그램의 AppImage이면 그 버전
#[cfg(not(windows))]
fn app_image_version(file: &Path) -> Option<String> {
    detect::appimage::read(file).filter(|info| info.name.as_deref() == Some(product::NAME)).map(|info| info.version.unwrap_or_default())
}

#[cfg(windows)]
fn app_image_version(_: &Path) -> Option<String> {
    None
}

impl OwnHost {
    /// 등록 정보를 읽지 않은 값. 앱을 시작할 때마다 부르는 [`settle`]에는 실행 파일의 위치와 버전만 있으면 된다.
    pub fn here() -> Self {
        let arch = if cfg!(target_arch = "aarch64") { "arm64" } else { "x64" };
        Self { exe: product::OWN_EXE.clone(), registered: Vec::new(), version: env!("CARGO_PKG_VERSION").into(), arch, read_version, fixed: None }
    }

    pub fn current() -> Self {
        let registered = registry::scan_registry()
            .into_iter()
            .filter(|entry| entry.display_name.eq_ignore_ascii_case(product::NAME))
            .filter_map(|entry| entry.install_location)
            .map(|raw| PathBuf::from(registry::clean_dir_path(&raw)))
            .collect();
        Self { registered, ..Self::here() }
    }

    /// 실행 중인 파일의 위치로 정한 설치 폴더나 파일. [`Self::install`]의 `location`과 같은 값이며, 설치 형태는 확인하지 않는다.
    pub(crate) fn location(&self) -> Option<PathBuf> {
        match (&self.fixed, self.exe.as_deref()) {
            (Some(fixed), _) => Some(fixed.location.clone()),
            (None, Some(exe)) if cfg!(windows) => windows_root(exe).map(Path::to_path_buf),
            (None, exe) => exe.map(Path::to_path_buf),
        }
    }

    pub(crate) async fn install(&self, runtime: &UpdateRuntime) -> std::result::Result<OwnInstall, SelfUpdateBlock> {
        if let Some(fixed) = &self.fixed {
            return Ok(fixed.clone());
        }
        let exe = self.exe.as_deref().ok_or(SelfUpdateBlock::UnknownInstall)?;
        if is_build_output(exe) {
            return Err(SelfUpdateBlock::DevelopmentBuild);
        }
        let found = if cfg!(windows) { windows_install(exe, &self.registered) } else { linux_install(exe, runtime).await };
        found.ok_or(SelfUpdateBlock::UnknownInstall)
    }
}

/// cargo가 만든 폴더에는 실행 파일 옆에 `deps`와 `.fingerprint`가 있다.
fn is_build_output(exe: &Path) -> bool {
    exe.parent().is_some_and(|dir| dir.join("deps").is_dir() && (dir.join(".fingerprint").is_dir() || dir.join("build").is_dir()))
}

/// 앱이 든 폴더. CLI는 그 안의 `bin`에 있다.
fn windows_root(exe: &Path) -> Option<&Path> {
    let folder = exe.parent()?;
    if folder.file_name().is_some_and(|name| name.eq_ignore_ascii_case("bin")) { folder.parent() } else { Some(folder) }
}

/// 설치 파일과 무설치 ZIP은 같은 파일로 되어 있고, 설치한 폴더에만 제거 프로그램과 등록 정보가 있다.
/// 둘 가운데 하나만 있으면 설치가 끝나지 않았거나 폴더를 옮긴 것이라 형태를 정하지 않는다.
fn windows_install(exe: &Path, registered: &[PathBuf]) -> Option<OwnInstall> {
    let root = windows_root(exe)?;
    let own = [root.join(product::app_file()), root.join("bin").join(product::cli_file())];
    let key = |path: &Path| crate::paths::folder_key(&path.to_string_lossy());
    if !own.iter().all(|file| file.is_file()) || !own.iter().any(|file| key(file) == key(exe)) {
        return None;
    }
    let form = match (registered.iter().any(|dir| key(dir) == key(root)), root.join("uninstall.exe").is_file()) {
        (true, true) => OwnForm::WindowsInstaller,
        (false, false) => OwnForm::WindowsPortable,
        _ => return None,
    };
    Some(OwnInstall { form, location: root.to_path_buf() })
}

async fn linux_install(exe: &Path, runtime: &UpdateRuntime) -> Option<OwnInstall> {
    let own = |form| Some(OwnInstall { form, location: exe.to_path_buf() });
    if app_image_version(exe).is_some() {
        return own(OwnForm::AppImage);
    }
    let tools = runtime.system().tools;
    let owner = tools.read("dpkg-query", &["--search".as_ref(), exe.as_os_str()]).await.ok()?;
    is_own_package(&owner).then(|| own(OwnForm::Deb)).flatten()
}

/// 설치된 이 프로그램의 패키지 버전
async fn own_deb_version(tools: &detect::system::Tools) -> Option<String> {
    let shown = tools.read("dpkg-query", &["--show", "--showformat=${Version}", product::DEB_PACKAGE]).await.ok()?;
    Some(shown.trim().to_string()).filter(|version| !version.is_empty())
}

/// `dpkg-query --search`의 출력에서 파일의 주인이 이 프로그램의 패키지인지 읽는다.
/// `patch-crab: /usr/bin/pcrab`, CPU가 다르면 `patch-crab:arm64: /usr/bin/pcrab`
fn is_own_package(owner: &str) -> bool {
    owner.lines().any(|line| line.split(':').next() == Some(product::DEB_PACKAGE))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelfUpdateAsset {
    pub name: String,
    pub size: u64,
    pub download_url: String,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelfUpdatePlan {
    pub schema_version: String,
    pub plan_id: String,
    pub created_at: String,
    pub form: Option<OwnForm>,
    pub location: Option<String>,
    pub current_version: String,
    pub latest_version: Option<String>,
    /// 새 버전이 있음. 지금 업데이트할 수 있는지는 `block_code`로 구분한다.
    pub update_available: bool,
    pub release: Option<ReleaseInfo>,
    pub asset: Option<SelfUpdateAsset>,
    pub is_recent: bool,
    pub required_options: Vec<RequiredConsent>,
    pub block_code: Option<SelfUpdateBlock>,
    pub blocked_reason: Option<String>,
    pub blocked_reason_i18n: Option<Message>,
    pub next_action: Option<String>,
    pub next_action_i18n: Option<Message>,
    pub next_command: Option<String>,
    pub next_steps: Vec<NextStep>,
}

fn plan_path(paths: &AppPaths, plan_id: &str) -> Option<PathBuf> {
    let safe = plan_id.starts_with("self-") && plan_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    safe.then(|| paths.plans_dir().join(format!("{plan_id}.json")))
}

fn load_plan(paths: &AppPaths, plan_id: &str) -> Result<SelfUpdatePlan> {
    let missing = || PatchCrabError::NotFound(msg!(PlanNotFound, plan_id = plan_id));
    let path = plan_path(paths, plan_id).filter(|p| p.is_file()).ok_or_else(missing)?;
    Ok(serde_json::from_str(&fs::read_to_string(path)?)?)
}

/// 새 버전을 확인하고 계획을 만들어 저장한다. 배포 파일은 받지 않는다.
pub async fn prepare_self_update(paths: &AppPaths) -> Result<SelfUpdatePlan> {
    let cache = CacheStore::new(paths.cache_path());
    // 직접 확인하는 것이므로 이전 확인 결과를 그대로 쓰지 않는다.
    let client = GitHubClient::new(cache.load().unwrap_or_default(), 0)?;
    let plan = prepare_self_update_with(paths, &client, &OwnHost::current(), &UpdateRuntime::default()).await;
    let _ = cache.save(&client.export_cache().await);
    plan
}

pub async fn prepare_self_update_with(
    paths: &AppPaths,
    client: &GitHubClient,
    host: &OwnHost,
    runtime: &UpdateRuntime,
) -> Result<SelfUpdatePlan> {
    let now = Utc::now();
    let own = host.install(runtime).await;
    let repo = product::REPOSITORY.trim_start_matches("https://github.com/");
    let (owner, name) = split_full_name(repo).ok_or_else(|| PatchCrabError::InvalidInput(msg!(RepoInputInvalid)))?;
    let release = client.find_stable_release(owner, name).await.map_err(PatchCrabError::GitHub)?;
    let latest = release.as_ref().map(release_version);
    let update_available =
        latest.as_deref().is_some_and(|latest| version::compare_versions(&host.version, latest) == version::VersionCompare::Older);

    // Debian은 `0.2.0-rc.1`을 `0.2.0`보다 높게 본다. apt는 낮은 버전으로 바꾸는 일을 스스로 하지 않으므로 직접 하는 방법을 알린다.
    let installed_deb = match &own {
        Ok(OwnInstall { form: OwnForm::Deb, .. }) => own_deb_version(&runtime.system().tools).await,
        _ => None,
    };
    let outranks = |latest: &str| installed_deb.as_deref().is_some_and(|installed| apt::compare_versions(installed, latest) == Ordering::Greater);
    let picked = match (&own, &release, &latest) {
        (_, None, _) | (_, _, None) => Err(SelfUpdateBlock::NoRelease),
        _ if !update_available => Err(SelfUpdateBlock::UpToDate),
        (Err(block), ..) => Err(*block),
        (_, _, Some(latest)) if outranks(latest) => Err(SelfUpdateBlock::PackageOrder),
        (Ok(own), Some(release), Some(latest)) => pick(client, release, &own.form.asset_name(latest, host.arch)).await?,
    };
    let min_days = crate::load_config(paths)?.min_release_age_days;
    let age = release.as_ref().and_then(|r| r.age_days);
    let is_recent = update_available && age.is_some_and(|age| age < i64::from(min_days));
    let (asset, block_code) = match picked {
        Ok(asset) => (Some(asset), None),
        Err(block) => (None, Some(block)),
    };
    let blocked = block_code.map(|block| match block {
        SelfUpdateBlock::UpToDate => msg!(SelfUpToDate),
        SelfUpdateBlock::NoRelease => msg!(CautionNoRelease),
        SelfUpdateBlock::DevelopmentBuild => msg!(SelfDevelopmentBuild),
        SelfUpdateBlock::AssetMissing => msg!(SelfAssetMissing),
        SelfUpdateBlock::ChecksumMissing => msg!(SelfChecksumMissing),
        SelfUpdateBlock::ChecksumConflict => msg!(SelfChecksumConflict),
        SelfUpdateBlock::PackageOrder => {
            msg!(SelfPackageOrder, installed = installed_deb.as_deref().unwrap_or_default(), latest = latest.as_deref().unwrap_or_default())
        }
        _ => msg!(SelfUnknownInstall),
    });
    let next = block_code.filter(|_| update_available).map(|block| match block {
        SelfUpdateBlock::PackageOrder => {
            let file = OwnForm::Deb.asset_name(latest.as_deref().unwrap_or_default(), host.arch);
            let command = format!("sudo apt-get install --allow-downgrades ./{file}");
            msg!(NextSelfDowngradeDeb, file = file, command = command)
        }
        _ => msg!(NextOpenReleasePage),
    });
    let plan_id = format!("self-{}-{}", now.format("%Y%m%d%H%M%S%3f"), std::process::id());
    let run = format!("{} self-update --plan {plan_id} --yes", product::COMMAND);
    let next_steps = match block_code {
        None => vec![NextStep::new(msg!(StepShowPlan), None), NextStep::new(msg!(StepRunPlan), Some(run))],
        Some(_) => Vec::new(),
    };
    let plan = SelfUpdatePlan {
        schema_version: SCHEMA_VERSION.to_string(),
        plan_id,
        created_at: now.to_rfc3339(),
        form: own.as_ref().ok().map(|own| own.form),
        location: own.ok().map(|own| own.location.to_string_lossy().into_owned()),
        current_version: host.version.clone(),
        latest_version: latest,
        update_available,
        required_options: (is_recent && asset.is_some())
            .then(|| RequiredConsent::new(ConsentKind::Recent, msg!(ConfirmRecent, age = age.unwrap_or(0))))
            .into_iter()
            .collect(),
        is_recent,
        asset,
        release,
        block_code,
        blocked_reason: blocked.as_ref().map(Message::to_string),
        blocked_reason_i18n: blocked,
        next_action: next.as_ref().map(Message::to_string),
        next_action_i18n: next,
        next_command: next_steps.iter().find_map(|step| step.command.clone()),
        next_steps,
    };
    if plan.block_code.is_none() {
        let path = plan_path(paths, &plan.plan_id).ok_or_else(|| PatchCrabError::InvalidInput(msg!(SelfUnknownInstall)))?;
        write_json_atomic(&path, &plan)?;
    }
    Ok(plan)
}

/// 이름이 정확히 같은 배포 파일만 쓴다. 해시는 함께 올린 `SHA256SUMS.txt`에 있어야 하고, GitHub가 계산한 값과도 같아야 한다.
async fn pick(client: &GitHubClient, release: &ReleaseInfo, name: &str) -> Result<std::result::Result<SelfUpdateAsset, SelfUpdateBlock>> {
    let named = |wanted: &str| release.assets.iter().find(|a| a.name == wanted);
    let Some(file) = named(name) else { return Ok(Err(SelfUpdateBlock::AssetMissing)) };
    let Some(sums) = named(CHECKSUM_FILE) else { return Ok(Err(SelfUpdateBlock::ChecksumMissing)) };
    let text = client.fetch_text_https(&sums.download_url, 64 * 1024).await.map_err(PatchCrabError::GitHub)?;
    // 해시만 하나 적힌 파일은 어느 배포 파일의 것인지 알 수 없으므로 쓰지 않는다.
    let Some(sha256) = asset::parse_checksum_for_asset(&text, name).filter(|_| text.contains(name)) else {
        return Ok(Err(SelfUpdateBlock::ChecksumMissing));
    };
    if asset::parse_sha256_digest(file.digest.as_deref()).is_some_and(|digest| digest != sha256) {
        return Ok(Err(SelfUpdateBlock::ChecksumConflict));
    }
    Ok(Ok(SelfUpdateAsset { name: name.into(), size: file.size, download_url: file.download_url.clone(), sha256 }))
}

#[cfg(test)]
mod tests;
