//! @file runner.rs
//! @brief 업데이트 계획 수립 · 지문 대조 · 단계별 실행(취소 가능/불가) · 사후 버전 재확인 · 되돌리기

use crate::diagnostics::log::{Event, ItemFinished, RunKind};
use crate::diagnostics::run::Recorder;
use crate::diagnostics::winget_log;
use crate::github::GitHubClient;
use crate::installed_release::release_file_sha256;
use crate::message::{Message, MessageCode, Param};
use crate::detect::install_health::InstallHealth;
use crate::detect::portable_entry::{self, EntryDetails, ModifiedPortable, ReadDetails};
use crate::detect::registry::{self, RegistryRawEntry};
use crate::detect::scope::{self, KnownFolders};
use crate::detect::system::Installed;
use crate::detect::system::apt::Simulated;
use crate::detect::winget;
use crate::detect::winget_manifest::{self, WingetCheckSource};
use crate::detect::zone;
use crate::model::{
    AppConfig, AppEntry, AppStatus, ElevationRequirement, InstallScope, InstallerFacts, InstallerFormat, InstallerKind, InventorySnapshot, ManagementChannel,
    PackageManager, PinState, PinStatus, SCHEMA_VERSION, ScopeSupport, SourceKind, SystemManager, SystemPackage, UpgradeBehavior, WingetMatch, sentence,
};
use crate::security::{self, cache::SecurityCacheStore};
use crate::status::is_windows_upgrade_tool;
use crate::state::{
    AppPaths, AppliedPortableVersion, CacheStore, InventoryStore, PortableVersionStore, write_json_atomic,
};
use crate::update::asset::{self, AssetChoice, AssetKind};
use crate::update::backup::{
    self, BackupRecord, HistoryOutcome, HistoryRecord, HistoryStore, OverlayError,
    PreservedConfigFile,
};
use crate::update::close::{self, ClosePhase, CloseProgress};
use crate::update::closed::{self, ClosedProcess};
use crate::update::download::{self, DownloadEvent, DownloadPolicy, DownloadResult, FailureKind};
use crate::update::failure::{self, InstallFailure};
use crate::update::resume::ResumeStore;
use crate::update::drivers::{self, DriverService, DriverState, ReadDrivers, ReadPendingFiles};
use crate::update::host::{self, KeepAwake};
use crate::update::installer_zip;
use crate::update::install_sign::{InstallSign, Traces};
use crate::update::install_state::{self, InstallState, Probe, StateBasis};
use crate::update::placed_files::PlacedFilesStore;
use crate::update::privilege::{self, InstallerProfile};
use crate::update::reopen::ReopenTarget;
use crate::update::run_lock::RunLock;
use crate::update::running::{CloseBlock, RunningCheck, RunningProcess, RunningScope};
use crate::update::separate_install::{self, EntryVersions, Ran, SeparateInstall};
use crate::update::services::{self, ProgramService, ServiceControl, ServiceOutcome, ServiceRestore, Stopped};
use crate::update::space::{self, DownloadEstimate};
use crate::update::stored_backups;
use crate::update::switch::{self, VersionRequest, VersionSwitch};
use crate::update::staging::{self, MakeProtected, Staging};
use crate::update::sys::{self, ProcessWatch, ShellExecOutcome, WingetExitKind};
use crate::update::system::{self, NoRoot, SystemRevert, SystemRunner};
use crate::update::winget_code;
use crate::update::winget_watch::{Downloader, ReadTransfer, Reading, Received, Step, WingetWatch};
use crate::update::tool;
use crate::update::verify::{self, SignerComparison, ZipLimits};
use crate::{PatchCrabError, DEFAULT_CACHE_TTL_SECS, Result, detect, load_config, paths, product, refresh, version};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::process::Stdio;
use std::time::{Duration, Instant};
use tokio::io::AsyncReadExt;
use tokio::process::Command;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// 업데이트 명령이 실행한 제거 · 설치 프로그램을 확인하는 간격
const WATCH_POLL: Duration = Duration::from_millis(100);
/// 명령이 끝난 뒤 남은 제거 · 설치 프로그램을 기다리는 상한. 넘으면 확인하지 못한 것으로 둔다.
const LEFTOVER_LIMIT: Duration = Duration::from_secs(2 * 60);
/// 설치 파일의 프로세스가 이만큼 생기지 않으면 Windows의 확인 창을 찾아보라고 안내한다.
const PROMPT_LIMIT: Duration = Duration::from_secs(10);
/// winget의 로그도 출력도 이만큼 읽지 못하면 단계를 모르는 것으로 보고, 멈출 수 없는 설치 중으로 알린다.
const WINGET_STEP_LIMIT: Duration = Duration::from_secs(5);
/// 설치가 정상으로 끝난 뒤 등록 정보가 바뀌기를 기다리는 시간
const SETTLE_GRACE: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateMethod {
    Winget,
    GithubInstaller,
    GithubPortable,
    Npm,
    Uv,
    Apt,
    Flatpak,
    Snap,
    /// GitHub 릴리스의 `.deb`를 apt로 설치함
    GithubDeb,
}

impl UpdateMethod {
    fn is_tool(self) -> bool {
        matches!(self, UpdateMethod::Npm | UpdateMethod::Uv)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerificationKind {
    GithubDigest,
    ChecksumFile,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlockCode {
    /// 실행 중인 자신을 바꿀 수 없어 릴리스 페이지에서 직접 받아야 함
    OwnApp,
    PlanDrifted,
    ProtectedApp,
    OwnerChanged,
    RecentRelease,
    AssetSelectionRequired,
    UnverifiedAsset,
    AssetVersionMismatch,
    AssetVersionNotNewer,
    NoExecutableAsset,
    /// GitHub 릴리스를 읽지 못해 받을 파일이 있는지 모름
    ReleaseUnread,
    UnsupportedAssetFormat,
    RunningProcess,
    /// 설치한 뒤 바뀐 무설치 파일을 덮어쓰게 되어 따로 확인해야 함
    PortableModified,
    /// 지금 설치된 언어의 설치 파일이 없어 다른 언어로 바뀌므로 따로 확인해야 함
    LocaleDiffers,
    /// 실행 중인 서비스를 멈춰야 해서 따로 확인해야 함
    ServiceRunning,
    /// 서비스가 멈추지 않거나 스스로 다시 켜져 실행하지 않음
    ServiceNotStopped,
    UserCancelled,
    RebootRequiredBeforeInstall,
    WingetInUse,
    WingetInstallInProgress,
    AdminContextProhibited,
    WingetInstallerTypeMismatch,
    AdminRequired,
    /// 기존 버전을 먼저 지우는 업데이트라 따로 확인해야 함
    UninstallsPrevious,
    /// 드라이버를 바꾸는 업데이트라 따로 확인해야 함
    DriverUpdate,
    /// 패키지 정보에 winget 업데이트를 하지 않도록 지정됨
    WingetUpgradeDenied,
    /// 목록에는 있으나 업데이트 명령과 같은 조회로는 설치본을 찾지 못함
    WingetPackageNotFound,
    /// 받거나 설치할 공간이 모자람
    DiskSpaceLow,
    /// 로그인한 사용자와 다른 계정으로 실행 중임
    OtherAccount,
    /// 새 버전에 지금 설치된 범위의 설치 파일이 없음
    ScopeUnsupported,
    /// 두 범위에 모두 설치되어 있어 어느 쪽이 업데이트될지 정할 수 없음
    ScopeAmbiguous,
    /// 선택한 파일의 설치 범위가 지금 프로그램과 다름
    ScopeDiffers,
    /// 관리자 권한 요청이나 Windows의 실행 확인을 거절함
    ElevationDeclined,
    /// 관리자 권한이 없어 설치 파일이 끝까지 실행되지 못함
    ElevationMissing,
    /// 고르지 않은 패키지가 함께 바뀌거나 지워져 따로 확인해야 함
    SystemChanges,
    /// apt가 이 조합으로는 업데이트할 수 없다고 판단했거나, 배포판에 필요한 패키지가 지워짐
    SystemConflict,
    /// 다른 프로그램이 apt를 쓰고 있음
    SystemLocked,
    /// 백신이 설치 파일을 막음. 같은 파일로 다시 시도해도 막힌다.
    AntivirusBlocked,
    /// 사용자가 지금 버전에 고정함
    Pinned,
    /// 이전 버전으로 바꾸는 것이라 따로 확인해야 함
    Downgrade,
    /// 설치 파일이나 `.deb`로 설치한 프로그램은 이전 버전으로 바로 바꿀 수 없음
    DowngradeUnsupported,
}

impl BlockCode {
    /// 관리자 권한으로 실행해도 풀리지 않는 이유. 관리자 권한이 필요하다는 안내보다 먼저 알린다.
    fn stays_with_admin(self) -> bool {
        matches!(
            self,
            BlockCode::ScopeUnsupported
                | BlockCode::ScopeAmbiguous
                | BlockCode::WingetUpgradeDenied
                | BlockCode::WingetPackageNotFound
        )
    }

    /// CLI 종료 코드 11(사용자 확인 또는 차단 해소 필요)에 해당하는지 판별한다.
    pub fn requires_user_confirmation(self) -> bool {
        matches!(
            self,
            BlockCode::OwnApp
                | BlockCode::PlanDrifted
                | BlockCode::ProtectedApp
                | BlockCode::OwnerChanged
                | BlockCode::RecentRelease
                | BlockCode::AssetSelectionRequired
                | BlockCode::UnverifiedAsset
                | BlockCode::AssetVersionMismatch
                | BlockCode::AssetVersionNotNewer
                | BlockCode::NoExecutableAsset
                | BlockCode::ReleaseUnread
                | BlockCode::UnsupportedAssetFormat
                | BlockCode::RunningProcess
                | BlockCode::ServiceRunning
                | BlockCode::PortableModified
                | BlockCode::LocaleDiffers
                | BlockCode::UserCancelled
                | BlockCode::AdminContextProhibited
                | BlockCode::AdminRequired
                | BlockCode::UninstallsPrevious
                | BlockCode::DriverUpdate
                | BlockCode::WingetUpgradeDenied
                | BlockCode::WingetPackageNotFound
                | BlockCode::OtherAccount
                | BlockCode::ScopeUnsupported
                | BlockCode::ScopeAmbiguous
                | BlockCode::ScopeDiffers
                | BlockCode::ElevationDeclined
                | BlockCode::SystemChanges
                | BlockCode::SystemConflict
                | BlockCode::Pinned
                | BlockCode::Downgrade
                | BlockCode::DowngradeUnsupported
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerificationInfo {
    pub kind: VerificationKind,
    pub expected_sha256: Option<String>,
    pub checksum_asset_name: Option<String>,
    /// 파일 이름이 아니라 출처 설명일 때만 채운다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checksum_asset_name_i18n: Option<Message>,
    pub warning: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning_i18n: Option<Message>,
}

impl VerificationInfo {
    fn new(
        kind: VerificationKind,
        expected_sha256: Option<String>,
        checksum_source: Option<Message>,
        warning: Option<Message>,
    ) -> Self {
        let (checksum_asset_name, checksum_asset_name_i18n) = sentence(checksum_source);
        let (warning, warning_i18n) = sentence(warning);
        Self {
            kind,
            expected_sha256,
            checksum_asset_name,
            checksum_asset_name_i18n,
            warning,
            warning_i18n,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdatePlanItem {
    pub app_id: String,
    pub app_name: String,
    pub from_version: Option<String>,
    pub to_version: Option<String>,
    pub management: ManagementChannel,
    pub method: UpdateMethod,
    pub winget_id: Option<String>,
    pub winget_source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_url: Option<String>,
    /// npm · uv 도구에 실행할 명령
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub install_location: Option<String>,
    pub selected_asset: Option<AssetChoice>,
    pub asset_candidates: Vec<AssetChoice>,
    pub needs_asset_selection: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset_version_detected: Option<String>,
    #[serde(default)]
    pub asset_version_mismatch: bool,
    #[serde(default)]
    pub asset_version_not_newer: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset_version_warning: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset_version_warning_i18n: Option<Message>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installer_format_warning: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installer_format_warning_i18n: Option<Message>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block_code: Option<BlockCode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked_reason_i18n: Option<Message>,
    pub verification: VerificationInfo,
    pub requires_admin: bool,
    /// 설치한 뒤 실행 파일이 바뀐 winget 무설치 프로그램
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modified_portable: Option<ModifiedPortable>,
    /// 새 버전에 지금 설치된 언어의 설치 파일이 없음
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locale_change: Option<LocaleChange>,
    /// 드라이버를 설치하는 프로그램. 실패하면 드라이버가 없어질 수 있어 확인을 거친다.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub driver: bool,
    #[serde(default)]
    pub install_scope: InstallScope,
    /// 다른 범위로도 설치되어 있음. winget에는 업데이트할 범위를 지정한다.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub both_scopes: bool,
    /// winget에 넘길 `--scope` 값
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope_argument: Option<String>,
    /// winget으로 업데이트하는 항목의 설치 권한과 범위
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installer: Option<InstallerFacts>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope_warning: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope_warning_i18n: Option<Message>,
    /// 설치 창의 클릭이나 관리자 권한 확인이 필요할 수 있음. 이런 항목을 먼저 실행한다.
    #[serde(default)]
    pub needs_attention: bool,
    /// winget이 기존 버전을 다루는 방식. winget으로 업데이트하는 항목만 채운다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upgrade_behavior: Option<UpgradeBehavior>,
    pub running_processes: Vec<String>,
    /// 닫기를 요청할 때 대조할 프로세스
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub running: Vec<RunningProcess>,
    /// 등록된 실행 파일이나 제거 프로그램 가운데 없는 것이 있음
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub install_health: Option<InstallHealth>,
    /// 프로그램 폴더를 몰라 실행 중인지 확인하지 못함
    #[serde(default)]
    pub running_unknown: bool,
    /// 업데이트하는 동안 멈췄다가 되돌릴 Windows 서비스. 관리자 권한과 확인이 필요하다.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub services: Vec<ProgramService>,
    /// PatchCrab이 닫지 않는 이유
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub close_block: Option<CloseBlock>,
    pub can_rollback: bool,
    pub owner_changed: bool,
    pub owner_change_detail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_change_detail_i18n: Option<Message>,
    pub is_recent: bool,
    /// 배포판이 일부 PC부터 나누어 배포하고 있고 이 PC의 차례가 아님
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub phased: bool,
    pub release_age_days: Option<i64>,
    pub protected: bool,
    pub modified_warning: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modified_warning_i18n: Option<Message>,
    #[serde(default)]
    pub update_risk: crate::model::UpdateRiskInfo,
    /// 사용자가 최신 버전 대신 고른 릴리스
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub switch: Option<VersionSwitch>,
    /// 저장소의 현재 소유자를 확인하지 못한 이유
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo_warning: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo_warning_i18n: Option<Message>,
    /// GitHub가 저장소와 릴리스, 배포 파일에 붙인 번호
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo_id: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_id: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset_id: Option<u64>,
    pub fingerprint: String,
}

impl UpdatePlanItem {
    fn is_downgrade(&self) -> bool {
        self.switch.as_ref().is_some_and(|s| s.downgrade)
    }
}

/// 설치된 언어와 새 설치 파일의 언어(`ko-KR`, `en-US`)
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocaleChange {
    pub installed: String,
    pub new: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdatePlan {
    pub schema_version: String,
    pub plan_id: String,
    pub created_at: String,
    pub fullscreen_active: bool,
    #[serde(default)]
    pub running_as_admin: bool,
    /// 관리자 권한으로 이어서 실행할 항목만 모은 계획. 권한 판정도 관리자 권한을 기준으로 했다.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub for_admin: bool,
    /// 로그인한 사용자와 다른 계정으로 실행 중임
    #[serde(default)]
    pub other_account: bool,
    #[serde(default)]
    pub download: DownloadEstimate,
    /// 모의 실행에서 고르지 않았는데 함께 바뀌거나 지워지는 것으로 나온 apt 패키지
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub also_changed: Vec<Simulated>,
    /// 관리자 권한이 필요한 항목만 관리자 터미널에서 다시 준비하는 명령(CLI)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub admin_command: Option<String>,
    pub items: Vec<UpdatePlanItem>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UpdateExecuteOptions {
    #[serde(default)]
    pub allow_unverified: bool,
    #[serde(default)]
    pub allow_owner_change: bool,
    #[serde(default)]
    pub allow_protected: bool,
    #[serde(default)]
    pub allow_recent: bool,
    /// 배포판이 나누어 배포하는 버전을 이 PC의 차례가 오기 전에 설치하는 것을 허용함
    #[serde(default)]
    pub allow_phased: bool,
    #[serde(default)]
    pub allow_version_mismatch: bool,
    /// 사용자가 고른 이전 버전으로 바꾸는 것을 허용함
    #[serde(default)]
    pub allow_downgrade: bool,
    /// 설치 범위가 지금 프로그램과 다른 파일을 허용함
    #[serde(default)]
    pub allow_scope_change: bool,
    /// 업데이트하는 동안 프로그램의 서비스를 멈추는 것을 허용함. 계획의 그 항목에 적힌 서비스에만 적용한다.
    #[serde(default)]
    pub allow_stop_services: bool,
    /// 설치한 뒤 바뀐 무설치 파일을 덮어쓰는 것을 허용함
    #[serde(default)]
    pub allow_overwrite_modified: bool,
    /// 지금과 다른 언어로 설치하는 것을 허용함
    #[serde(default)]
    pub allow_locale_change: bool,
    /// 기존 버전을 먼저 지우는 업데이트를 허용함
    #[serde(default)]
    pub allow_uninstall_previous: bool,
    /// 드라이버를 바꾸는 업데이트를 허용함
    #[serde(default)]
    pub allow_driver_update: bool,
    /// 고르지 않은 패키지가 함께 바뀌거나 지워지는 업데이트를 허용함
    #[serde(default)]
    pub allow_system_changes: bool,
    /// 실행 중인 프로그램에 닫기를 요청한 뒤 업데이트함(CLI)
    #[serde(default)]
    pub close_running: bool,
    /// 닫히지 않은 프로그램을 강제로 끝냄(CLI). `close_running`과 함께 쓴다.
    #[serde(default)]
    pub force_close: bool,
}

/// 앱에서 프로그램 ID마다 따로 받은 확인. 없거나 읽을 수 없으면 확인받지 않은 것이다.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(from = "serde_json::Value")]
pub struct AppConsents(pub HashMap<String, UpdateExecuteOptions>);

impl From<serde_json::Value> for AppConsents {
    fn from(value: serde_json::Value) -> Self {
        let serde_json::Value::Object(apps) = value else { return Self::default() };
        // 배열도 구조체로 읽히므로 이름이 붙은 값만 받는다.
        let read = |given: serde_json::Value| given.is_object().then(|| serde_json::from_value(given).ok()).flatten();
        Self(apps.into_iter().filter_map(|(id, given)| Some((id, read(given)?))).collect())
    }
}

/// 실행할 때 받은 확인
#[derive(Debug, Clone)]
pub enum Consent {
    /// 모든 항목에 같은 옵션(CLI)
    Every(UpdateExecuteOptions),
    PerApp(AppConsents),
}

impl Consent {
    fn of(&self, app_id: &str) -> UpdateExecuteOptions {
        match self {
            Self::Every(options) => options.clone(),
            Self::PerApp(AppConsents(apps)) => apps.get(app_id).cloned().unwrap_or_default(),
        }
    }
}

impl From<&UpdateExecuteOptions> for Consent {
    fn from(options: &UpdateExecuteOptions) -> Self {
        Self::Every(options.clone())
    }
}

impl From<AppConsents> for Consent {
    fn from(apps: AppConsents) -> Self {
        Self::PerApp(apps)
    }
}

/// 실행 중에 받는 두 가지 멈춤 신호.
#[derive(Debug, Clone, Default)]
pub struct RunControl {
    /// 진행 중인 다운로드를 바로 취소하고 멈춤
    pub cancel: Arc<AtomicBool>,
    /// 진행 중인 항목은 끝까지 마치고 다음 항목부터 실행하지 않음. 그 전에는 되돌릴 수 있다.
    pub stop_after_current: Arc<AtomicBool>,
}

impl From<Arc<AtomicBool>> for RunControl {
    fn from(cancel: Arc<AtomicBool>) -> Self {
        Self { cancel, ..Self::default() }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotRunReason {
    /// 지금 항목만 끝내고 멈춤
    Stopped,
    /// 다운로드를 취소하고 멈춤
    Cancelled,
    /// 네트워크가 끊겨 나머지도 받을 수 없음
    NetworkLost,
}

/// 멈춘 뒤 실행하지 않은 항목. 시도하지 않았으므로 실패로 세지 않고 기록에도 남기지 않는다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotRunItem {
    pub app_id: String,
    pub app_name: String,
    pub reason: NotRunReason,
}

/// 끝난 항목의 결과별 개수
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutcomeCounts {
    pub succeeded: usize,
    pub reboot_required: usize,
    pub user_cancelled: usize,
    pub needs_verification: usize,
    pub failed: usize,
    /// `failed` 가운데 프로그램이 삭제된 수
    #[serde(default)]
    pub removed: usize,
}

impl OutcomeCounts {
    fn of(results: &[UpdateItemResult]) -> Self {
        let mut counts = Self::default();
        for r in results {
            counts.removed += usize::from(r.install_state == Some(InstallState::Removed));
            *match r.outcome {
                HistoryOutcome::Succeeded => &mut counts.succeeded,
                HistoryOutcome::RebootRequired => &mut counts.reboot_required,
                HistoryOutcome::UserCancelled => &mut counts.user_cancelled,
                HistoryOutcome::NeedsVerification => &mut counts.needs_verification,
                HistoryOutcome::Failed | HistoryOutcome::RolledBack | HistoryOutcome::Uninstalled => &mut counts.failed,
            } += 1;
        }
        counts
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScopeChangeKind {
    /// 기존 등록이 없어지고 다른 범위에 새로 설치됨
    Moved,
    /// 기존 등록은 그대로 있고 다른 범위에 하나 더 설치됨
    Added,
}

/// 업데이트한 뒤 제거 목록에서 확인한 설치 범위의 변화
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScopeChange {
    pub kind: ScopeChangeKind,
    pub from: InstallScope,
    pub to: InstallScope,
    pub message: String,
    pub message_i18n: Message,
}

/// 다른 프로그램이나 사용자의 응답을 기다리는 이유. 권한 확인 창이 실제로 떠 있는지는 알 수 없다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProgressWait {
    /// 설치 창이 닫히기를 기다림. 그 전에 관리자 권한 확인 창이 뜰 수 있음
    InstallerWindow,
    /// 관리자 권한이 필요할 수 있는 winget 설치가 끝나기를 기다림
    AdminApproval,
    /// 업데이트 명령은 끝났으나 제거 · 설치 프로그램이 아직 실행 중임
    LeftoverProcess,
    /// 설치 파일을 실행했으나 프로세스가 생기지 않음. Windows의 확인 창에 답하지 않았을 때 그렇다.
    WindowsPrompt,
}

/// `stage`를 묶은 단계. 새 `stage`가 생겨도 이 값은 다섯 가지뿐이다.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProgressPhase {
    /// 조건을 확인하고 프로그램이나 서비스를 멈추는 중
    #[default]
    Preparing,
    Downloading,
    /// 받은 파일의 해시와 서명을 확인하는 중. winget이 확인하는 것은 `installing`에 들어 있다.
    Verifying,
    /// 설치하거나 파일을 바꾸는 중. 권한 확인과 설치 창의 대답을 기다리는 때도 여기이다.
    Installing,
    /// 설치된 버전을 확인하고 서비스와 목록을 되돌리는 중
    Finishing,
}

impl ProgressPhase {
    pub fn of(stage: &str) -> Self {
        match stage {
            "download" => Self::Downloading,
            "verify" => Self::Verifying,
            "backup" | "apply" | "wait_prompt" | "wait_finish" => Self::Installing,
            "post_verify" | "start_services" | "refresh" => Self::Finishing,
            _ => Self::Preparing,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateProgressEvent {
    pub app_id: String,
    pub app_name: String,
    /// 계획에서 이 항목의 순서(1부터)
    pub item_index: usize,
    pub item_total: usize,
    pub completed: OutcomeCounts,
    pub waiting_for: Option<ProgressWait>,
    pub stage: String,
    #[serde(default)]
    pub phase: ProgressPhase,
    pub cancellable: bool,
    /// 이 항목에서 받은 크기
    pub downloaded_bytes: u64,
    /// 이 항목의 전체 크기. 모르면 `None`이고, 그때 `downloaded_bytes`가 0이면 받은 크기도 모르는 것이다.
    pub total_bytes: Option<u64>,
    /// 앱을 다시 켠 뒤 이전 실행에서 받던 것을 이어받았으면 그때까지 받아 둔 크기. 처음부터 받았으면 없다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resumed_from: Option<u64>,
    /// 이번 실행의 모든 항목에서 받은 크기와 전체 크기. winget이 받는 크기는 그 항목을 받기 시작해야 알 수 있어 그때 더한다.
    #[serde(default)]
    pub run_downloaded_bytes: u64,
    #[serde(default)]
    pub run_total_bytes: u64,
    /// 크기를 아직 모르는 항목이 남아 있어 `run_total_bytes`가 실제보다 작음
    #[serde(default)]
    pub run_total_incomplete: bool,
    /// 이 항목은 관리자 권한이 필요할 수 있고 지금은 그 권한이 없음. 실제로 기다리는 중인지는 `waiting_for`로 구분한다.
    #[serde(default)]
    pub elevation_needed: bool,
    /// winget의 다운로드가 거의 진행되지 않음
    #[serde(default)]
    pub download_slow: bool,
    /// 거의 받지 못한 채 지난 시간(초). `download_slow`일 때만 있다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stalled_secs: Option<u64>,
    /// winget이 지금 받는 방법
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub downloader: Option<Downloader>,
    /// 느릴 때 winget 설정의 `network.downloader`에 넣어 볼 값
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub downloader_hint: Option<Downloader>,
    pub message: String,
    pub message_i18n: Message,
}

impl UpdateProgressEvent {
    /// 항목이 하나뿐인 실행의 진행 상황
    pub(crate) fn for_one(id: &str, name: &str, stage: &str, cancellable: bool, bytes: u64, total: Option<u64>, message: Message) -> Self {
        Self {
            app_id: id.to_string(),
            app_name: name.to_string(),
            item_index: 1,
            item_total: 1,
            completed: OutcomeCounts::default(),
            waiting_for: None,
            stage: stage.to_string(),
            phase: ProgressPhase::of(stage),
            cancellable,
            downloaded_bytes: bytes,
            total_bytes: total,
            resumed_from: None,
            run_downloaded_bytes: bytes,
            run_total_bytes: total.unwrap_or(0),
            run_total_incomplete: total.is_none(),
            elevation_needed: false,
            download_slow: false,
            stalled_secs: None,
            downloader: None,
            downloader_hint: None,
            message: message.to_string(),
            message_i18n: message,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateItemResult {
    pub app_id: String,
    pub app_name: String,
    pub method: UpdateMethod,
    pub from_version: Option<String>,
    pub to_version: Option<String>,
    pub verified_version: Option<String>,
    pub outcome: HistoryOutcome,
    /// 성공하지 못한 항목을 실행한 뒤 다시 읽은 설치 상태. 실행하지 않은 항목은 없다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub install_state: Option<InstallState>,
    /// 설치 상태를 정한 근거
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state_basis: Option<StateBasis>,
    /// 업데이트 명령이 돌려준 종료 코드. 명령을 실행하지 않았거나 끝나지 않았으면 없다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    /// winget이 실행한 설치 파일이나 제거 프로그램의 종료 코드
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installer_exit_code: Option<String>,
    /// 종료 코드와 설치 로그에서 찾은 이유. 찾지 못하면 없다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<InstallFailure>,
    /// 서버에 연결하지 못하거나 연결이 끊겨 실패함
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub network_failed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope_change: Option<ScopeChange>,
    /// 새 버전이 기존 등록을 바꾸지 않고 다른 항목으로 설치됨
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub separate_install: Option<SeparateInstall>,
    /// 실행 중이라 시작하지 못한 항목에서, 막은 프로세스
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blocking_processes: Vec<RunningProcess>,
    /// 실패한 항목을 한꺼번에 다시 시도할 때 넣을지. 다시 해도 같은 이유로 막히는 항목은 거짓이다.
    #[serde(default = "yes")]
    pub retry_recommended: bool,
    /// 보관한 winget 로그 사본의 파일 이름
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub winget_log: Option<String>,
    /// 이전 버전을 등록하는 설치 파일이 실제로 설치했는지 확인한 근거
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub install_sign: Option<InstallSign>,
    /// 삭제된 프로그램을 다시 설치하는 명령
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reinstall_command: Option<String>,
    /// 업데이트하려고 닫은 프로그램을 다시 여는 명령. 실행하지 않고 보여 주기만 한다(CLI).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reopen_command: Option<String>,
    /// 업데이트하는 동안 멈춘 서비스를 되돌린 결과
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub services: Vec<ServiceOutcome>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block_code: Option<BlockCode>,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason_i18n: Option<Message>,
    pub next_action: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_action_i18n: Option<Message>,
    pub artifact_name: Option<String>,
    pub sha256: Option<String>,
    pub signer_comparison: SignerComparison,
    pub backup_id: Option<String>,
    pub can_rollback: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub preserved_config_files: Vec<PreservedConfigFile>,
    /// 이전 업데이트에서 넣었지만 새 버전에는 없는 파일. 지우지 않고 이름만 알린다.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub leftover_files: Vec<String>,
}

fn yes() -> bool {
    true
}

impl UpdateItemResult {
    /// 실행 조건에 막히지 않고 실제로 시도했으면 참이다. 시도한 항목은 결과와 관계없이 설치 상태를 다시 읽는다.
    pub fn was_attempted(&self) -> bool {
        self.state_basis.is_some() || matches!(self.outcome, HistoryOutcome::Succeeded | HistoryOutcome::RebootRequired)
    }

    /// 관리자 권한이 없어 시작하지 않은 항목. 바뀐 것이 없으므로 사용자에게는 실패와 나누어 알린다.
    pub fn not_started_for_admin(&self) -> bool {
        self.block_code == Some(BlockCode::AdminRequired) && !self.was_attempted()
    }

    /// 업데이트하느라 멈춘 서비스가 켜져 있지 않음. 새 버전에서 없어진 서비스는 세지 않는다.
    pub fn service_left_stopped(&self) -> bool {
        self.services.iter().any(|s| match s.restore {
            ServiceRestore::Running => false,
            ServiceRestore::NotStarted => true,
            ServiceRestore::Gone => s.warning_i18n.as_ref().is_some_and(|w| w.code == MessageCode::ServiceMissing),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateRunSummary {
    pub schema_version: String,
    pub plan_id: String,
    /// 로그에서 이 실행의 줄을 찾는 값
    #[serde(default)]
    pub run_id: String,
    pub total: usize,
    pub succeeded: usize,
    pub reboot_required: usize,
    pub user_cancelled: usize,
    pub needs_verification: usize,
    pub failed: usize,
    /// `failed` 가운데 프로그램이 삭제된 수
    #[serde(default)]
    pub removed: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_run: Vec<NotRunItem>,
    /// 관리자 권한이 필요해 실행하지 않은 항목만 관리자 터미널에서 다시 준비하는 명령(CLI)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub admin_command: Option<String>,
    /// 실행을 마친 뒤 프로그램 목록을 다시 읽지 못한 이유
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_error_i18n: Option<Message>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub history_warnings: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub history_warnings_i18n: Vec<Message>,
    pub results: Vec<UpdateItemResult>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RollbackOutcome {
    pub backup: BackupRecord,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history_warning: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history_warning_i18n: Option<Message>,
}

/// 실행 경로 주입 구조체(운영 코드에서는 기본 OS 경로·HTTPS 전용만 사용한다).
#[derive(Clone, Default)]
pub struct UpdateRuntime {
    pub winget_exe: Option<String>,
    pub allow_insecure_localhost: bool,
    pub fail_portable_on_rel: Option<String>,
    pub fail_rollback_on_rel: Option<String>,
    pub mock_running_processes: Option<Vec<String>>,
    /// 실행 중인 프로세스를 이름뿐 아니라 서비스와 부모까지 정한다.
    pub mock_running: Option<Vec<RunningProcess>>,
    pub mock_reprobed_version: Option<String>,
    pub mock_installer_command_override: Option<String>,
    pub mock_free_disk_bytes: Option<u64>,
    pub mock_shell_exec_show_hidden: bool,
    /// Windows의 확인 창에서 취소한 것으로 한다.
    pub mock_prompt_cancelled: bool,
    pub mock_running_as_admin: Option<bool>,
    pub mock_other_account: Option<bool>,
    /// winget이 로그를 쓰는 폴더. 가짜 winget을 쓰면서 지정하지 않으면 로그를 찾지 않는다.
    pub winget_log_dir: Option<PathBuf>,
    /// 설치 파일이 로그를 쓰는 임시 폴더. 가짜 설치 파일을 쓰면서 지정하지 않으면 로그를 찾지 않는다.
    pub installer_log_dir: Option<PathBuf>,
    /// winget이 받는 파일의 크기 대신 읽을 값
    pub read_transfer: Option<ReadTransfer>,
    /// 느린 다운로드로 볼 때까지의 시간
    pub slow_after: Option<Duration>,
    pub zip_limits: Option<ZipLimits>,
    /// 실제 제거 목록 대신 읽을 값
    pub read_registry: Option<ReadRegistry>,
    /// 등록을 마지막으로 쓴 시각 대신 읽을 값
    pub read_written_at: Option<ReadWrittenAt>,
    /// 등록된 드라이버 대신 읽을 값
    pub read_drivers: Option<ReadDrivers>,
    pub read_pending_files: Option<ReadPendingFiles>,
    /// 무설치 파일의 해시와 설치 언어 대신 읽을 값
    pub read_details: Option<ReadDetails>,
    /// 이 PC의 서비스 대신 읽고 바꿀 서비스
    pub services: Option<Arc<dyn ServiceControl>>,
    /// winget 패키지 정보를 찾을 폴더
    pub manifest_dir: Option<PathBuf>,
    pub leftover_limit: Option<Duration>,
    pub settle_grace: Option<Duration>,
    /// Windows의 확인 창을 찾아보라고 안내할 때까지의 시간
    pub prompt_limit: Option<Duration>,
    pub download: DownloadPolicy,
    pub mock_internet_lost: Option<bool>,
    /// 드라이브의 여유 공간 대신 읽을 값
    pub free_disk: Option<ReadFreeDisk>,
    /// 관리자만 쓸 수 있는 임시 폴더를 만드는 방법 대신 쓸 것
    pub make_protected: Option<MakeProtected>,
    /// 새로 설치할 파일의 서명 대신 읽을 값
    pub read_signature: Option<ReadSignature>,
    /// 배포판의 명령 대신 쓸 가짜 명령
    pub system: Option<SystemRunner>,
    /// 실행하기 직전에 GitHub를 다시 확인할 때 쓸 것
    pub github: Option<crate::github::GitHubClient>,
}

pub type ReadSignature = Arc<dyn Fn(&Path) -> crate::model::SignatureInfo + Send + Sync>;
pub type ReadFreeDisk = Arc<dyn Fn(&Path) -> Option<u64> + Send + Sync>;
pub type ReadRegistry = Arc<dyn Fn() -> Vec<RegistryRawEntry> + Send + Sync>;
pub type ReadWrittenAt = Arc<dyn Fn(&str) -> Option<DateTime<Utc>> + Send + Sync>;

impl UpdateRuntime {
    pub(crate) fn winget_exe(&self) -> String {
        self.winget_exe.clone().unwrap_or_else(sys::resolve_winget_exe)
    }

    pub(crate) fn registry(&self) -> Vec<RegistryRawEntry> {
        self.read_registry.as_ref().map_or_else(registry::scan_registry, |read| read())
    }

    pub(crate) fn written_at(&self, arp_id: &str) -> Option<DateTime<Utc>> {
        self.read_written_at.as_ref().map_or_else(|| registry::written_at(arp_id), |read| read(arp_id))
    }

    fn driver_state(&self) -> DriverState {
        let pending_files = self.read_pending_files.as_ref().map_or_else(drivers::pending_files, |read| read());
        DriverState { services: self.drivers(), pending_files }
    }

    fn details(&self, app: &AppEntry) -> EntryDetails {
        let read = |id: &str| self.read_details.as_ref().map_or_else(|| portable_entry::read(id), |read| read(id));
        app.registry_arp_id.as_deref().map(read).unwrap_or_default()
    }

    fn drivers(&self) -> Vec<DriverService> {
        self.read_drivers.as_ref().map_or_else(drivers::list, |read| read())
    }

    pub(crate) fn services(&self) -> Option<&dyn ServiceControl> {
        self.services.as_deref().or_else(|| services::system())
    }

    /// 설치 파일이 로그를 쓰는 폴더. 가짜 설치 파일이면 이 PC의 임시 폴더를 읽지 않는다.
    pub(crate) fn installer_logs(&self) -> Option<PathBuf> {
        self.installer_log_dir.clone().or_else(|| self.mock_installer_command_override.is_none().then(std::env::temp_dir))
    }

    /// 저장해 둔 결과를 쓰지 않는 조회. 만들지 못하면 없는 것으로 본다.
    pub(crate) fn github(&self) -> Option<crate::github::GitHubClient> {
        self.github.clone().or_else(|| crate::github::GitHubClient::new(crate::state::ApiCache::default(), 0).ok())
    }

    pub(crate) fn system(&self) -> SystemRunner {
        self.system.clone().unwrap_or_default()
    }

    pub(crate) fn running_as_admin(&self) -> bool {
        self.mock_running_as_admin.unwrap_or_else(sys::is_process_elevated)
    }

    fn other_account(&self) -> bool {
        self.mock_other_account.unwrap_or_else(sys::is_other_account)
    }

    pub(crate) fn free_disk(&self, path: &Path) -> Option<u64> {
        self.free_disk.as_ref().map_or_else(|| host::free_disk_bytes(path), |read| read(path))
    }

    fn internet_lost(&self) -> bool {
        self.mock_internet_lost.unwrap_or_else(host::internet_lost)
    }
}

/// 받은 MSI를 실행할 때 임시 폴더에 남기는 로그의 이름
const MSI_LOG: &str = "windows-installer.log";

pub struct PlanStore(PathBuf);

impl PlanStore {
    pub fn new(dir: PathBuf) -> Self {
        Self(dir)
    }

    pub fn save(&self, plan: &UpdatePlan) -> Result<()> {
        write_json_atomic(&self.0.join(format!("{}.json", plan.plan_id)), plan)
    }

    pub fn load(&self, plan_id: &str) -> Result<UpdatePlan> {
        let safe_id: String = plan_id
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .collect();
        let path = self.0.join(format!("{safe_id}.json"));
        if !path.exists() {
            return Err(PatchCrabError::NotFound(msg!(PlanNotFound, plan_id = plan_id)));
        }
        let text = fs::read_to_string(path)?;
        Ok(serde_json::from_str(&text)?)
    }
}

pub fn choose_update_method(app: &AppEntry) -> Result<UpdateMethod> {
    if is_windows_upgrade_tool(app) {
        return Err(PatchCrabError::InvalidInput(msg!(WindowsUpgradeTool)));
    }
    if let Some(package) = &app.system_package {
        if package.unfinished {
            return Err(PatchCrabError::InvalidInput(msg!(SystemUnfinishedFor, name = &app.name)));
        }
        if package.local {
            return match &app.github {
                Some(_) => Ok(UpdateMethod::GithubDeb),
                None => Err(PatchCrabError::InvalidInput(msg!(NoUpdateSourceFor, name = &app.name))),
            };
        }
        if package.held {
            return Err(PatchCrabError::InvalidInput(msg!(SystemHeldFor, name = &app.name, manager = package.manager.name())));
        }
        if !package.has_update() {
            return Err(PatchCrabError::InvalidInput(msg!(SystemNoUpdateFor, name = &app.name, manager = package.manager.name())));
        }
        return Ok(match package.manager {
            SystemManager::Apt => UpdateMethod::Apt,
            SystemManager::Flatpak => UpdateMethod::Flatpak,
            SystemManager::Snap => UpdateMethod::Snap,
        });
    }
    // 사용자가 확정한 winget ID는 설치본과 맞을 때만 쓴다. winget에 새 버전이 없으면 연결된 GitHub 릴리스로 업데이트한다.
    let confirmed = app
        .winget
        .as_ref()
        .and_then(|w| w.confirmed_match.map(|m| (m == WingetMatch::Matched, w)));
    match app.management {
        ManagementChannel::Winget if let Some((false, w)) = confirmed => Err(PatchCrabError::InvalidInput(
            msg!(WingetIdNotMatched, package_id = &w.package_id),
        )),
        ManagementChannel::Both | ManagementChannel::Winget
            if app.github.is_none()
                || confirmed.is_none_or(|(matched, w)| matched && w.available_version.is_some()) =>
        {
            Ok(UpdateMethod::Winget)
        }
        ManagementChannel::Both | ManagementChannel::Winget | ManagementChannel::Github => {
            if app.sources == [SourceKind::Portable] {
                Ok(UpdateMethod::GithubPortable)
            } else {
                Ok(UpdateMethod::GithubInstaller)
            }
        }
        ManagementChannel::Npm | ManagementChannel::Uv => match &app.package {
            // 명령은 공개 저장소에서 설치했고 옵션을 그대로 옮길 수 있을 때만 있다.
            Some(pkg) if pkg.update_command.is_some() => Ok(match pkg.manager {
                PackageManager::Npm => UpdateMethod::Npm,
                PackageManager::Uv => UpdateMethod::Uv,
            }),
            _ => Err(PatchCrabError::InvalidInput(msg!(ToolUpdateUnavailable, name = &app.name))),
        },
        ManagementChannel::Unmanaged | ManagementChannel::Apt | ManagementChannel::Flatpak | ManagementChannel::Snap => {
            Err(PatchCrabError::InvalidInput(msg!(NoUpdateSourceFor, name = &app.name)))
        }
    }
}

pub fn compute_item_fingerprint(
    app_id: &str,
    target_version: Option<&str>,
    method: UpdateMethod,
    asset_name: Option<&str>,
    expected_sha256: Option<&str>,
    winget_id: Option<&str>,
    winget_source: Option<&str>,
) -> String {
    let mut h = Sha256::new();
    let payload = format!(
        "{app_id}|{}|{method:?}|{}|{}|{}|{}",
        target_version.unwrap_or(""),
        asset_name.unwrap_or(""),
        expected_sha256.unwrap_or(""),
        winget_id.unwrap_or(""),
        winget_source.unwrap_or(""),
    );
    h.update(payload.as_bytes());
    hex::encode(h.finalize())
}

/// 선택한 프로그램의 업데이트 계획을 수립하고 디스크에 저장한다(실행 없음).
pub async fn prepare_update_plan(
    paths: &AppPaths,
    app_ids: &[String],
    asset_overrides: &HashMap<String, String>,
) -> Result<UpdatePlan> {
    let cache_store = CacheStore::new(paths.cache_path());
    let cache = cache_store.load().unwrap_or_default();
    let client = GitHubClient::new(cache, DEFAULT_CACHE_TTL_SECS)?;
    let plan = prepare_update_plan_with_client(
        paths,
        app_ids,
        asset_overrides,
        Some(&client),
        None,
    )
    .await?;
    let _ = cache_store.save(&client.export_cache().await);
    Ok(plan)
}

pub async fn prepare_update_plan_with_client(
    paths: &AppPaths,
    app_ids: &[String],
    asset_overrides: &HashMap<String, String>,
    github_client: Option<&GitHubClient>,
    runtime: Option<&UpdateRuntime>,
) -> Result<UpdatePlan> {
    prepare_plan(paths, app_ids, asset_overrides, github_client, runtime, false, None).await
}

/// 프로그램 하나를 사용자가 고른 버전으로 바꾸는 계획. 파일은 받지 않는다.
pub async fn prepare_version_plan(
    paths: &AppPaths,
    app_id: &str,
    request: &VersionRequest,
    asset_overrides: &HashMap<String, String>,
) -> Result<UpdatePlan> {
    let cache_store = CacheStore::new(paths.cache_path());
    let client = GitHubClient::new(cache_store.load().unwrap_or_default(), DEFAULT_CACHE_TTL_SECS)?;
    prepare_version_plan_with(paths, app_id, request, asset_overrides, &client, None).await
}

pub(crate) async fn prepare_version_plan_with(
    paths: &AppPaths,
    app_id: &str,
    request: &VersionRequest,
    asset_overrides: &HashMap<String, String>,
    client: &GitHubClient,
    runtime: Option<&UpdateRuntime>,
) -> Result<UpdatePlan> {
    prepare_plan(paths, &[app_id.to_string()], asset_overrides, Some(client), runtime, false, Some(request)).await
}

/// 관리자 권한으로 이어서 실행할 항목의 계획. 지금은 일반 권한이어도 관리자 권한으로 실행할 때의 조건으로 판정한다.
/// 일반 권한으로 실행하면 실행 직전의 확인에서 다시 막힌다.
pub async fn prepare_admin_plan(
    paths: &AppPaths,
    app_ids: &[String],
    asset_overrides: &HashMap<String, String>,
    request: Option<&VersionRequest>,
    runtime: Option<&UpdateRuntime>,
) -> Result<UpdatePlan> {
    if runtime.is_some() {
        return prepare_plan(paths, app_ids, asset_overrides, None, runtime, true, request).await;
    }
    let cache_store = CacheStore::new(paths.cache_path());
    let client = GitHubClient::new(cache_store.load().unwrap_or_default(), DEFAULT_CACHE_TTL_SECS)?;
    let plan = prepare_plan(paths, app_ids, asset_overrides, Some(&client), None, true, request).await?;
    let _ = cache_store.save(&client.export_cache().await);
    Ok(plan)
}

async fn prepare_plan(
    paths: &AppPaths,
    app_ids: &[String],
    asset_overrides: &HashMap<String, String>,
    github_client: Option<&GitHubClient>,
    runtime: Option<&UpdateRuntime>,
    for_admin: bool,
    request: Option<&VersionRequest>,
) -> Result<UpdatePlan> {
    if app_ids.is_empty() {
        return Err(PatchCrabError::InvalidInput(
            msg!(SelectAtLeastOne),
        ));
    }
    let mut snapshot = InventoryStore::new(paths.inventory_path())
        .load()?
        .ok_or_else(|| PatchCrabError::InvalidInput(msg!(ScanRequired)))?;

    let config = load_config(paths).unwrap_or_default();
    crate::prefer_linked_repos(&mut snapshot.apps, &config);
    let mut chosen_version = None;
    if let Some(request) = request {
        let [app_id] = app_ids else { return Err(PatchCrabError::InvalidInput(msg!(OneAppPerVersion))) };
        let app = snapshot.apps.iter_mut().find(|a| &a.id == app_id).ok_or_else(|| PatchCrabError::NotFound(Message::external(app_id)))?;
        switch::method(app)?;
        let client = github_client.ok_or_else(|| PatchCrabError::InvalidInput(msg!(VersionChoiceUnsupported, name = &app.name)))?;
        let (chosen, switch) = switch::choose(app, request, client, &config).await?;
        *app = chosen;
        chosen_version = Some(switch);
    }
    let chosen_method = |app: &AppEntry| if chosen_version.is_some() { switch::method(app) } else { choose_update_method(app) };
    // 목록을 확인할 때는 저장소의 소유자를 하루에 한 번만 보므로, 받을 파일을 정하기 전에 다시 확인한다.
    let mut repo_warnings: HashMap<String, Message> = HashMap::new();
    if let Some(client) = github_client {
        let from_github = |app: &&mut AppEntry| {
            app_ids.contains(&app.id)
                && matches!(chosen_method(app), Ok(UpdateMethod::GithubInstaller | UpdateMethod::GithubPortable | UpdateMethod::GithubDeb))
        };
        for app in snapshot.apps.iter_mut().filter(from_github) {
            if let Some(warning) = switch::recheck_owner(app, client).await {
                repo_warnings.insert(app.id.clone(), warning);
            }
        }
    }
    let closed = closed::load(paths);
    let running_as_admin = for_admin || runtime.map_or_else(sys::is_process_elevated, UpdateRuntime::running_as_admin);
    let other_account = runtime.map_or_else(sys::is_other_account, UpdateRuntime::other_account);
    let service_control = runtime.map_or_else(|| services::system(), UpdateRuntime::services);
    let driver_services = runtime.map_or_else(drivers::list, UpdateRuntime::drivers);
    let mut items = Vec::new();
    let mut seen_ids = HashSet::new();
    let mut targets = Vec::new();
    for app_id in app_ids.iter().filter(|id| seen_ids.insert((*id).clone())) {
        let app = snapshot
            .apps
            .iter()
            .find(|a| &a.id == app_id)
            .ok_or_else(|| PatchCrabError::NotFound(Message::external(app_id)))?;
        targets.push((app, chosen_method(app)?));
    }
    // 목록을 확인할 때 읽지 못한 것만 다시 읽는다. 시험에서는 가짜 winget이 있을 때만 조회한다.
    let winget_checks = winget_manifest::check_updates(
        targets
            .iter()
            .filter(|(_, method)| *method == UpdateMethod::Winget)
            .filter_map(|(app, _)| winget_manifest::target(app))
            .collect(),
        WingetCheckSource {
            client: github_client,
            cache_dir: runtime.and_then(|r| r.manifest_dir.as_deref()),
            winget_exe: match runtime {
                Some(r) => r.winget_exe.clone(),
                None => Some(sys::resolve_winget_exe()),
            },
        },
    )
    .await;
    for (app, method) in targets {
        let winget_check = winget_checks.get(&app.id).cloned().unwrap_or_default();
        let to_version = match method {
            UpdateMethod::Winget => app
                .winget
                .as_ref()
                .and_then(|w| w.available_version.clone())
                .or_else(|| app.latest_version_raw.clone()),
            // 다시 검색한 뒤에는 이전에 확인한 릴리스만 남아 있을 때가 있다. 받을 파일은 그 릴리스의 것이다.
            _ => app.latest_version_raw.clone().or_else(|| app.release.as_ref().map(|r| r.tag_name.clone())),
        };
        let release_url = app
            .release
            .as_ref()
            .map(|r| r.html_url.clone())
            .filter(|s| !s.is_empty())
            .or_else(|| app.github.as_ref().map(|g| g.html_url.clone()));

        let mut asset_version_detected = None;
        let mut asset_version_mismatch = false;
        let mut asset_version_not_newer = false;
        let mut asset_version_warning = None;
        let mut installer_format_warning = None;
        let mut block_code = None;
        let mut blocked_reason = None;

        let is_downgrade = chosen_version.as_ref().is_some_and(|s| s.downgrade);
        let install_scope = scope::judge(app, KnownFolders::system()).scope;
        let facts = winget_check.installer.filter(|_| method == UpdateMethod::Winget);
        let both_scopes = method == UpdateMethod::Winget && has_other_scope(app, &snapshot.apps);
        let must_name = must_name_scope(app, method);
        let scope_argument = if both_scopes || must_name { winget_scope_argument(install_scope, facts) } else { None };
        // winget이 범위를 모르는데 넘길 수도 없으면 다른 범위의 설치 파일을 고를 수 있다.
        let mut scope_warning = install_scope
            .name()
            .filter(|_| must_name && facts.is_some_and(|f| f.scope_support == ScopeSupport::OtherPossible))
            .map(|scope| msg!(WingetScopeUncertain, scope = scope));

        let (selected_asset, asset_candidates, needs_asset_selection, verification) = match method {
            UpdateMethod::Winget => {
                if winget_check.behavior == Some(UpgradeBehavior::Deny) {
                    block_code = Some(BlockCode::WingetUpgradeDenied);
                    blocked_reason = Some(msg!(WingetUpgradeDeniedPlan));
                } else if winget_check.found_by_id == Some(false) {
                    block_code = Some(BlockCode::WingetPackageNotFound);
                    blocked_reason = Some(msg!(WingetPackageNotFoundPlan));
                } else if let Some((name, _)) =
                    install_scope.name().zip(facts.filter(|f| f.scope_support == ScopeSupport::OtherOnly))
                {
                    block_code = Some(BlockCode::ScopeUnsupported);
                    blocked_reason = Some(msg!(ScopeUnsupportedBlocked, scope = name));
                } else if both_scopes && scope_argument.is_none() {
                    block_code = Some(BlockCode::ScopeAmbiguous);
                    blocked_reason = Some(msg!(ScopeAmbiguousBlocked));
                }
                (
                    None,
                    Vec::new(),
                    false,
                    VerificationInfo::new(
                        VerificationKind::ChecksumFile,
                        None,
                        Some(msg!(ChecksumWingetManifest)),
                        None,
                    ),
                )
            }
            UpdateMethod::Npm | UpdateMethod::Uv => {
                if !running_as_admin && sys::requires_admin_for_app(app) {
                    block_code = Some(BlockCode::AdminRequired);
                    blocked_reason = Some(msg!(ToolAdminRequired));
                }
                let manager = app.package.as_ref().map_or("", |p| tool::manager_name(p.manager));
                (
                    None,
                    Vec::new(),
                    false,
                    VerificationInfo::new(
                        VerificationKind::ChecksumFile,
                        None,
                        Some(msg!(ChecksumPackageIndex, manager = manager)),
                        None,
                    ),
                )
            }
            UpdateMethod::Apt | UpdateMethod::Flatpak | UpdateMethod::Snap => {
                let manager = app.system_package.as_ref().map_or("", |p| p.manager.name());
                let source = Some(msg!(ChecksumPackageIndex, manager = manager));
                (None, Vec::new(), false, VerificationInfo::new(VerificationKind::ChecksumFile, None, source, None))
            }
            UpdateMethod::GithubInstaller | UpdateMethod::GithubPortable | UpdateMethod::GithubDeb => {
                let assets = app
                    .release
                    .as_ref()
                    .map(|r| r.assets.as_slice())
                    .unwrap_or(&[]);
                let (mut picked, candidates, mut needs_sel) =
                    asset::select_for_host(app, assets);
                if let Some(override_name) = asset_overrides.get(&app.id) {
                    if let Some(found) = candidates
                        .iter()
                        .find(|c| c.name.eq_ignore_ascii_case(override_name))
                        .cloned()
                    {
                        picked = Some(found);
                        needs_sel = false;
                    } else {
                        return Err(PatchCrabError::InvalidInput(msg!(AssetNotFound, file = override_name)));
                    }
                } else if needs_sel
                    && let Some(installed) = app.setup.as_ref().and_then(|s| s.installed.as_ref())
                    && let Some(tag) = app.release.as_ref().map(|r| r.tag_name.as_str())
                {
                    // 설치할 때 고른 것과 버전만 다른 파일이 하나뿐이면 다시 묻지 않는다.
                    let same: Vec<_> =
                        candidates.iter().filter(|c| crate::setup::matches_pattern(&installed.asset_pattern, &c.name, tag)).collect();
                    if let [one] = same.as_slice() {
                        (picked, needs_sel) = (Some((*one).clone()), false);
                    }
                }

                let ver_info = if let Some(sel) = &picked {
                    let vcheck = asset::check_asset_version(
                        &sel.name,
                        app.installed_version_raw.as_deref(),
                        to_version.as_deref(),
                    );
                    asset_version_detected = vcheck.detected;
                    asset_version_mismatch = vcheck.mismatch;
                    // 사용자가 이전 버전을 골랐으면 새 버전이 아닌 것은 당연하다. 고른 버전과 다른 파일인지는 그대로 확인한다.
                    asset_version_not_newer = vcheck.not_newer && !is_downgrade;
                    asset_version_warning = vcheck.warning.filter(|_| asset_version_mismatch || !is_downgrade);

                    if method == UpdateMethod::GithubInstaller {
                        installer_format_warning =
                            asset::installer_format_mismatch_warning(app, sel);
                        let file_scope = asset::asset_scope(&sel.name, &app.name).filter(|s| *s != install_scope);
                        scope_warning = file_scope.and_then(InstallScope::name).zip(install_scope.name()).map(
                            |(file_scope, scope)| msg!(AssetScopeDiffers, file_scope = file_scope, scope = scope),
                        );
                        if !matches!(
                            sel.kind,
                            AssetKind::InstallerExe
                                | AssetKind::InstallerMsi
                                | AssetKind::PortableExe
                                | AssetKind::InstallerZip
                        ) {
                            block_code = Some(BlockCode::UnsupportedAssetFormat);
                            blocked_reason = Some(
                                msg!(AssetNotRunnableDownload),
                            );
                        }
                    }

                    if block_code.is_none() && asset_version_not_newer {
                        block_code = Some(BlockCode::AssetVersionNotNewer);
                        blocked_reason = asset_version_warning.clone();
                    }

                    // 무설치 파일은 관리자 권한으로 바꾸지 않는다. 쓸 수 없는 위치이면 받기 전에 알린다.
                    if cfg!(not(windows)) && method == UpdateMethod::GithubPortable && sys::requires_admin_for_app(app) {
                        block_code = Some(BlockCode::AdminRequired);
                        blocked_reason = Some(msg!(PortableAdminRequired));
                    }
                    if block_code.is_none() && needs_sel {
                        block_code = Some(BlockCode::AssetSelectionRequired);
                    }

                    resolve_verification_info(sel, assets, github_client).await
                } else {
                    let only_archives =
                        asset::has_only_other_formats(assets, method == UpdateMethod::GithubPortable);
                    let unchecked = || app.check_meta.checked_at.is_none().then(|| msg!(GithubReleaseNotChecked));
                    let unread = match app.release {
                        None => app.check_meta.error_message().or_else(unchecked),
                        Some(_) => None,
                    };
                    block_code = Some(match (&unread, only_archives) {
                        (Some(_), _) => BlockCode::ReleaseUnread,
                        (None, true) => BlockCode::UnsupportedAssetFormat,
                        (None, false) => BlockCode::NoExecutableAsset,
                    });
                    blocked_reason = Some(match (unread, only_archives, cfg!(windows)) {
                        (Some(reason), ..) => msg!(ReleaseUnread, reason = reason),
                        (None, true, true) => msg!(OnlyArchivesDownload),
                        (None, false, true) => msg!(NoWindowsAssetCheck),
                        (None, true, false) => msg!(OtherFormatsOnly),
                        (None, false, false) => msg!(NoLinuxAsset),
                    });
                    VerificationInfo::new(
                        VerificationKind::None,
                        None,
                        None,
                        blocked_reason.clone(),
                    )
                };
                (picked, candidates, needs_sel, ver_info)
            }
        };

        let details = if method == UpdateMethod::Winget {
            runtime.map_or_else(|| UpdateRuntime::default().details(app), |r| r.details(app))
        } else {
            EntryDetails::default()
        };
        let locale_change = portable_entry::other_language(details.language.as_deref(), &winget_check.installer_locales)
            .zip(details.language.clone())
            .map(|(new, installed)| LocaleChange { installed, new });
        let modified_portable = details.modified();
        if block_code.is_none()
            && let Some(reason) = modified_portable.as_ref().and_then(|m| m.already_newest(app, to_version.as_deref()))
        {
            block_code = Some(BlockCode::AssetVersionNotNewer);
            blocked_reason = Some(reason);
        }
        let pending_drivers = drivers::pending_deletion(app, &driver_services);
        let driver = drivers::is_driver(app, &driver_services);
        if block_code.is_none() && driver && !pending_drivers.is_empty() {
            block_code = Some(BlockCode::RebootRequiredBeforeInstall);
            blocked_reason = Some(msg!(DriverDeletePending, drivers = pending_drivers.join(", ")));
        }

        // 계정과 권한 때문에 실행할 수 없으면 다른 이유보다 먼저 알린다.
        if let Some((code, reason, _)) =
            privilege_block(app, method, facts, both_scopes, driver, running_as_admin, other_account)
                .filter(|(code, ..)| *code != BlockCode::AdminRequired || !block_code.is_some_and(BlockCode::stays_with_admin))
        {
            block_code = Some(code);
            blocked_reason = Some(match code {
                BlockCode::AdminContextProhibited if is_user_portable_winget(app) => msg!(UserPortableAdminBlocked),
                _ => reason,
            });
        }

        match &chosen_version {
            Some(switch) => {
                if let Some((code, reason)) = switch.block(method) {
                    (block_code, blocked_reason) = (Some(code), Some(reason));
                }
            }
            None => {
                if let Some(pin) = config.pinned_versions.get(&app.canonical_key) {
                    (block_code, blocked_reason) = (Some(BlockCode::Pinned), Some(msg!(PinHeld, version = &pin.version)));
                }
            }
        }

        // 설치 파일이 실행 중인 앱을 끝내면 결과를 확인하고 기록할 프로세스가 없어진다. 다른 방법으로 풀 수 없으므로 가장 먼저 알린다.
        if product::is_itself(app) {
            block_code = Some(BlockCode::OwnApp);
            blocked_reason = Some(msg!(OwnAppNotUpdated));
        }

        let scope = RunningScope { app, apps: &snapshot.apps, config: &config, services: service_control };
        let own_handling = installer_stops_services(app, method, facts, selected_asset.as_ref(), running_as_admin);
        let running = check_running(&scope, runtime, own_handling, running_as_admin, &closed);
        if block_code.is_none() && !running_as_admin && !running.services.is_empty() {
            block_code = Some(BlockCode::AdminRequired);
            blocked_reason = Some(service_needs_admin(&running.services));
        }
        let requires_admin = match facts.and_then(|f| f.elevation) {
            Some(ElevationRequirement::ElevationRequired | ElevationRequirement::ElevatesSelf) => true,
            Some(ElevationRequirement::ElevationProhibited) => false,
            None if app.system_package.is_some() => system::requires_root(app),
            None => sys::requires_admin_for_app(app) || facts.is_some_and(|f| f.packaged_service),
        };

        let modified_warning = if app.modified_warning.is_some() {
            stored(&app.modified_warning, &app.modified_warning_i18n)
        } else if let Some(client) = github_client {
            detect_local_modification(app, client).await
        } else {
            None
        };

        let winget_id = app.winget.as_ref().map(|w| w.package_id.clone());
        let winget_source = app
            .winget
            .as_ref()
            .and_then(|w| w.source.clone())
            .filter(|s| !s.trim().is_empty());
        let owner_changed = app.github.as_ref().is_some_and(|g| g.owner_changed);
        let owner_change_detail = app
            .github
            .as_ref()
            .filter(|g| g.owner_changed)
            .map(|g| {
                if g.repo_replaced {
                    return msg!(OwnerChangeReplaced, repo = &g.full_name);
                }
                let from: Param = match &g.original_full_name {
                    Some(name) => name.into(),
                    None => msg!(OwnerPrevious).into(),
                };
                msg!(OwnerChange, from = from, to = &g.full_name)
            });

        let fingerprint = compute_item_fingerprint(
            &app.id,
            to_version.as_deref(),
            method,
            selected_asset.as_ref().map(|a| a.name.as_str()),
            verification.expected_sha256.as_deref(),
            winget_id.as_deref(),
            winget_source.as_deref(),
        );

        // 업데이트 방식을 계획을 만들면서 처음 읽었을 수 있어, 읽은 값으로 영향을 다시 판정한다.
        let mut judged = app.clone();
        if let Some(winget) = &mut judged.winget {
            winget.upgrade_behavior = winget_check.behavior.or(winget.upgrade_behavior);
        }
        let update_risk =
            crate::risk::compute_app_risk(&judged, config.risk_overrides.get(&app.canonical_key).copied());

        let (asset_version_warning, asset_version_warning_i18n) = sentence(asset_version_warning);
        let (installer_format_warning, installer_format_warning_i18n) =
            sentence(installer_format_warning);
        let (blocked_reason, blocked_reason_i18n) = sentence(blocked_reason);
        let (owner_change_detail, owner_change_detail_i18n) = sentence(owner_change_detail);
        let asset_name = selected_asset.as_ref().map(|a| a.name.as_str());
        if scope_warning.is_none() && running_as_admin && admin_may_widen_scope(app, method, install_scope, facts, asset_name) {
            scope_warning = Some(msg!(AdminScopeUncertain));
        }
        let (scope_warning, scope_warning_i18n) = sentence(scope_warning);
        let (modified_warning, modified_warning_i18n) = sentence(modified_warning);
        let (repo_warning, repo_warning_i18n) = sentence(repo_warnings.remove(&app.id));
        let asset_id = selected_asset.as_ref().and_then(|a| app.release.as_ref()?.assets.iter().find(|file| file.name == a.name)?.id);
        items.push(UpdatePlanItem {
            app_id: app.id.clone(),
            app_name: app.name.clone(),
            from_version: app.current_version().map(str::to_string),
            to_version,
            management: app.management,
            method,
            winget_id,
            winget_source,
            release_url,
            command: match method {
                UpdateMethod::Apt | UpdateMethod::Flatpak | UpdateMethod::Snap => {
                    app.system_package.as_ref().and_then(system::update_command_text)
                }
                _ => app.package.as_ref().filter(|_| method.is_tool()).and_then(|p| p.update_command.clone()),
            },
            install_location: app.install_location.clone(),
            install_health: app.install_health.clone(),
            selected_asset,
            asset_candidates,
            needs_asset_selection,
            asset_version_detected,
            asset_version_mismatch,
            asset_version_not_newer,
            asset_version_warning,
            asset_version_warning_i18n,
            installer_format_warning,
            installer_format_warning_i18n,
            block_code,
            blocked_reason,
            blocked_reason_i18n,
            verification,
            requires_admin,
            modified_portable,
            locale_change,
            driver,
            install_scope,
            both_scopes,
            scope_argument: scope_argument.map(Into::into),
            installer: facts,
            scope_warning,
            scope_warning_i18n,
            needs_attention: match method {
                UpdateMethod::GithubInstaller => true,
                UpdateMethod::Winget
                | UpdateMethod::Apt
                | UpdateMethod::Flatpak
                | UpdateMethod::Snap
                | UpdateMethod::GithubDeb => requires_admin && !running_as_admin,
                _ => false,
            },
            upgrade_behavior: (method == UpdateMethod::Winget)
                .then(|| winget_check.behavior.unwrap_or(UpgradeBehavior::Unknown)),
            running_processes: running.names(),
            running_unknown: running.unknown,
            close_block: running.close_block(),
            services: running.services,
            running: running.processes,
            can_rollback: config.keep_backups
                && (method.is_tool()
                    || method == UpdateMethod::GithubPortable
                    || app.system_package.as_ref().is_some_and(SystemPackage::can_revert)),
            owner_changed,
            owner_change_detail,
            owner_change_detail_i18n,
            is_recent: app.status == AppStatus::Recent,
            phased: app.system_package.as_ref().is_some_and(|p| p.phased),
            release_age_days: app
                .release
                .as_ref()
                .and_then(|r| r.age_days)
                .or(app.package.as_ref().and_then(|p| p.age_days)),
            protected: app.protected,
            modified_warning,
            modified_warning_i18n,
            update_risk,
            switch: chosen_version.clone(),
            repo_warning,
            repo_warning_i18n,
            repo_id: app.github.as_ref().and_then(|g| g.repo_id),
            release_id: app.release.as_ref().and_then(|r| r.id).filter(|_| asset_id.is_some()),
            asset_id,
            fingerprint,
        });
    }

    // 사용자가 답해야 할 수 있는 항목을 먼저 실행해, 그 뒤에는 자리를 비워도 되게 한다.
    // npm을 먼저 바꾸면 뒤의 npm 항목이 바뀌는 중인 npm으로 실행되므로, npm 자신은 창 없이 끝나는 항목의 맨 뒤에 둔다.
    items.sort_by_key(|item| {
        let is_npm = snapshot
            .apps
            .iter()
            .any(|a| a.id == item.app_id && tool::is_npm_itself(a));
        // 한 명령으로 묶을 수 있도록 같은 관리자의 항목을 이어서 둔다.
        let group = match item.method {
            UpdateMethod::Apt => 1,
            UpdateMethod::Flatpak => 2,
            UpdateMethod::Snap => 3,
            _ => 0,
        };
        (!item.needs_attention, group, is_npm)
    });

    let also_changed = plan_apt_changes(&mut items, &snapshot.apps, &runtime.map_or_else(SystemRunner::default, UpdateRuntime::system));

    let now = Utc::now();
    let mut plan_hasher = Sha256::new();
    plan_hasher.update(now.to_rfc3339().as_bytes());
    for it in &items {
        plan_hasher.update(it.fingerprint.as_bytes());
    }
    let plan_id = format!("plan-{}", &hex::encode(plan_hasher.finalize())[..12]);

    let plan = UpdatePlan {
        schema_version: SCHEMA_VERSION.to_string(),
        plan_id,
        created_at: now.to_rfc3339(),
        fullscreen_active: sys::is_fullscreen_app_active(),
        running_as_admin,
        for_admin,
        other_account,
        download: space::estimate(&items, &staging::parent(paths, running_as_admin), &|path| match runtime {
            Some(runtime) => runtime.free_disk(path),
            None => host::free_disk_bytes(path),
        }),
        also_changed,
        admin_command: admin_command(items.iter().map(|i| (i.app_id.as_str(), i.block_code)), &items),
        items,
    };
    PlanStore::new(paths.plans_dir()).save(&plan)?;
    Ok(plan)
}

pub(crate) async fn resolve_verification_info(
    asset: &AssetChoice,
    all_assets: &[crate::model::ReleaseAsset],
    github_client: Option<&GitHubClient>,
) -> VerificationInfo {
    if let Some(digest_hex) = &asset.digest {
        return VerificationInfo::new(
            VerificationKind::GithubDigest,
            Some(digest_hex.clone()),
            Some(msg!(ChecksumGithubDigest)),
            None,
        );
    }
    if let (Some(client), Some(sum_asset)) =
        (github_client, asset::find_checksum_asset(all_assets, &asset.name))
        && let Ok(text) = client
            .fetch_text_https(&sum_asset.download_url, 2 * 1024 * 1024)
            .await
        && let Some(hash) = asset::parse_checksum_for_asset(&text, &asset.name)
    {
        return VerificationInfo {
            kind: VerificationKind::ChecksumFile,
            expected_sha256: Some(hash),
            checksum_asset_name: Some(sum_asset.name.clone()),
            checksum_asset_name_i18n: None,
            warning: None,
            warning_i18n: None,
        };
    }
    VerificationInfo::new(
        VerificationKind::None,
        None,
        None,
        Some(msg!(ChecksumMissingConfirm)),
    )
}

/// 설치된 실행 파일이 같은 버전의 공식 배포 파일 해시와 다르면 직접 수정 보호 경고를 반환한다.
pub async fn detect_local_modification(app: &AppEntry, client: &GitHubClient) -> Option<Message> {
    let gh = app.github.as_ref()?;
    let exe_str = app.executable_path.as_deref()?;
    let exe_path = Path::new(exe_str);
    if !exe_path.is_file() {
        return None;
    }
    let inst_ver = app
        .installed_version_display
        .as_deref()
        .or(app.installed_version_raw.as_deref())?;
    let exe_name = exe_path.file_name()?.to_str()?;
    let tag_package = app
        .release
        .as_ref()
        .and_then(|r| version::split_package_tag(&r.tag_name))
        .map(|(package, _)| package);

    let rel = client
        .fetch_release_by_tag(&gh.owner, &gh.repo, tag_package, inst_ver)
        .await
        .ok()??;
    let matching_asset = rel
        .assets
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case(exe_name))?;
    let expected = asset::parse_sha256_digest(matching_asset.digest.as_deref())?;
    let actual = verify::compute_file_sha256(exe_path).ok()?;
    if !actual.eq_ignore_ascii_case(&expected) {
        Some(
            msg!(LocallyModified),
        )
    } else {
        None
    }
}

/// 저장된 업데이트 계획을 검증하고 실행한다. 다른 창이나 CLI의 실행과 겹치지 않도록 잠금을 쥐고 부른다.
pub async fn execute_update_plan(
    _lock: &RunLock,
    paths: &AppPaths,
    plan_id: &str,
    consent: impl Into<Consent>,
    control: impl Into<RunControl>,
    on_progress: Option<&(dyn Fn(UpdateProgressEvent) + Send + Sync)>,
) -> Result<UpdateRunSummary> {
    staging::clean_leftovers(paths);
    let runtime = UpdateRuntime::default();
    let mut summary =
        Box::pin(execute_update_plan_with_runtime(paths, plan_id, consent, control, &runtime, on_progress)).await?;
    refresh_after(paths, &mut summary, on_progress).await;
    Ok(summary)
}

/// 시도한 항목이 있으면 프로그램 목록을 다시 읽는다.
pub(crate) async fn refresh_after(
    paths: &AppPaths,
    summary: &mut UpdateRunSummary,
    on_progress: Option<&(dyn Fn(UpdateProgressEvent) + Send + Sync)>,
) {
    let Some(last) = summary.results.iter().rfind(|r| r.was_attempted()) else {
        return;
    };
    if let Some(cb) = on_progress {
        let message = msg!(ProgressRefresh);
        cb(UpdateProgressEvent {
            app_id: last.app_id.clone(),
            app_name: last.app_name.clone(),
            item_index: summary.results.len(),
            item_total: summary.total,
            completed: OutcomeCounts::of(&summary.results),
            waiting_for: None,
            stage: "refresh".into(),
            phase: ProgressPhase::Finishing,
            cancellable: false,
            downloaded_bytes: 0,
            total_bytes: None,
            resumed_from: None,
            run_downloaded_bytes: 0,
            run_total_bytes: 0,
            run_total_incomplete: false,
            elevation_needed: false,
            download_slow: false,
            stalled_secs: None,
            downloader: None,
            downloader_hint: None,
            message: message.to_string(),
            message_i18n: message,
        });
    }
    // 업데이트는 이미 끝났으므로 목록을 다시 읽지 못해도 결과는 그대로 돌려주고 따로 알린다.
    let attempted: Vec<String> =
        summary.results.iter().filter(|r| r.was_attempted()).map(|r| r.app_id.clone()).collect();
    if let Err(e) = Box::pin(refresh::refresh_inventory(paths, &attempted)).await {
        (summary.refresh_error, summary.refresh_error_i18n) = sentence(Some(msg!(RefreshFailed, detail = e)));
    }
}

pub async fn execute_update_plan_with_runtime(
    paths: &AppPaths,
    plan_id: &str,
    consent: impl Into<Consent>,
    control: impl Into<RunControl>,
    runtime: &UpdateRuntime,
    on_progress: Option<&(dyn Fn(UpdateProgressEvent) + Send + Sync)>,
) -> Result<UpdateRunSummary> {
    let plan = PlanStore::new(paths.plans_dir()).load(plan_id)?;
    let mut snapshot = InventoryStore::new(paths.inventory_path())
        .load()?
        .ok_or_else(|| PatchCrabError::InvalidInput(msg!(InventoryMissing)))?;
    let config = load_config(paths).unwrap_or_default();
    crate::prefer_linked_repos(&mut snapshot.apps, &config);
    run_plan(paths, plan, snapshot, config, consent.into(), control, runtime, on_progress).await
}

/// 이미 읽은 계획과 목록, 설정으로 실행한다. 관리자 권한 쪽은 내용을 확인한 뒤 파일을 다시 읽지 않는다.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn run_plan(
    paths: &AppPaths,
    plan: UpdatePlan,
    mut snapshot: InventorySnapshot,
    config: AppConfig,
    consent: Consent,
    control: impl Into<RunControl>,
    runtime: &UpdateRuntime,
    on_progress: Option<&(dyn Fn(UpdateProgressEvent) + Send + Sync)>,
) -> Result<UpdateRunSummary> {
    let RunControl { cancel, stop_after_current } = control.into();
    let inv_store = InventoryStore::new(paths.inventory_path());
    let history = HistoryStore::new(paths.history_path());

    let _awake = KeepAwake::start();
    let rec = Arc::new(Recorder::start(paths, RunKind::Update, plan.items.len(), Some(&plan.plan_id)));
    let mut results: Vec<UpdateItemResult> = Vec::new();
    let mut not_run = Vec::new();
    let mut history_warnings = Vec::new();
    let mut inventory_dirty = false;
    let known_entries: HashSet<String> = snapshot
        .apps
        .iter()
        .filter_map(|a| a.registry_arp_id.as_deref())
        .map(str::to_ascii_lowercase)
        .collect();

    let running_as_admin = runtime.mock_running_as_admin.unwrap_or_else(sys::is_process_elevated);

    // 한 명령으로 함께 실행한 배포판 패키지의 결과. 차례가 된 항목부터 꺼내 쓴다.
    let service_control = runtime.services();
    let mut system_results: HashMap<String, UpdateItemResult> = HashMap::new();
    let transfers = Mutex::new(RunTransfers::new(&plan.items));
    for (index, item) in plan.items.iter().enumerate() {
        if let Some(res) = system_results.remove(&item.app_id) {
            record_history_nonfatal(&history, &rec, &res, &mut history_warnings);
            results.push(res);
            continue;
        }
        // 첫 항목의 취소는 아래에서 결과로 남긴다. 그 뒤의 항목은 시도하지 않은 것이다.
        let stopped = if results.last().is_some_and(|r| r.network_failed) && runtime.internet_lost() {
            Some(NotRunReason::NetworkLost)
        } else if stop_after_current.load(Ordering::Relaxed) {
            Some(NotRunReason::Stopped)
        } else if index > 0 && cancel.load(Ordering::Relaxed) {
            Some(NotRunReason::Cancelled)
        } else {
            None
        };
        if let Some(reason) = stopped {
            not_run.extend(plan.items[index..].iter().map(|item| NotRunItem {
                app_id: item.app_id.clone(),
                app_name: item.app_name.clone(),
                reason,
            }));
            break;
        }
        let completed = OutcomeCounts::of(&results);
        let elevation_needed = item.requires_admin && !running_as_admin;
        let resumed_from = AtomicU64::new(0);
        // winget이 받는 동안에는 받는 방법과 멈춘 시간까지 함께 알린다.
        let send = |stage: &str, cancellable: bool, dl: u64, total: Option<u64>, winget: Option<&Reading>, msg: Message| {
            rec.stage(&item.app_id, stage);
            let run = {
                let mut transfers = transfers.lock().unwrap_or_else(|e| e.into_inner());
                if stage == "download" {
                    transfers.update(index, dl, total);
                }
                transfers.sum(index)
            };
            if let Some(cb) = on_progress {
                let stalled = winget.and_then(|w| w.stalled);
                let downloader = winget.and_then(Reading::downloader);
                cb(UpdateProgressEvent {
                    app_id: item.app_id.clone(),
                    app_name: item.app_name.clone(),
                    item_index: index + 1,
                    item_total: plan.items.len(),
                    completed,
                    waiting_for: match item.method {
                        _ if stage == "wait_finish" => Some(ProgressWait::LeftoverProcess),
                        _ if stage == "wait_prompt" => Some(ProgressWait::WindowsPrompt),
                        _ if stage != "apply" => None,
                        UpdateMethod::GithubInstaller => Some(ProgressWait::InstallerWindow),
                        // npm과 uv는 권한을 요청하지 않고, 권한이 필요하면 계획에서 막는다.
                        UpdateMethod::Winget
                        | UpdateMethod::Apt
                        | UpdateMethod::Flatpak
                        | UpdateMethod::Snap
                        | UpdateMethod::GithubDeb
                            if elevation_needed =>
                        {
                            Some(ProgressWait::AdminApproval)
                        }
                        _ => None,
                    },
                    stage: stage.to_string(),
                    phase: ProgressPhase::of(stage),
                    cancellable,
                    downloaded_bytes: dl,
                    total_bytes: total,
                    resumed_from: Some(resumed_from.load(Ordering::Relaxed)).filter(|bytes| *bytes > 0),
                    run_downloaded_bytes: run.received,
                    run_total_bytes: run.total,
                    run_total_incomplete: run.incomplete,
                    elevation_needed,
                    download_slow: stalled.is_some(),
                    stalled_secs: stalled.map(|s| s.as_secs()),
                    downloader,
                    downloader_hint: stalled.and(Some(Downloader::Wininet)).filter(|hint| downloader != Some(*hint)),
                    message: msg.to_string(),
                    message_i18n: msg,
                });
            }
        };
        let emit = |stage: &str, cancellable: bool, dl: u64, total: Option<u64>, msg: Message| send(stage, cancellable, dl, total, None, msg);

        let Some(app_idx) = snapshot.apps.iter().position(|a| a.id == item.app_id) else {
            results.push(make_result(
                item,
                HistoryOutcome::Failed,
                None,
                None,
                msg!(ResultAppMissing),
                Some(msg!(NextRecreatePlan)),
                None,
                None,
                SignerComparison::Skipped,
                None,
                Vec::new(),
            ));
            continue;
        };
        let app = snapshot.apps[app_idx].clone();

        let options = &consent.of(&item.app_id);

        rec.item(&app, &method_name(item.method), item.to_version.as_deref());

        // 1. 사전 검사 (취소 가능)
        emit(
            "preflight",
            true,
            0,
            None,
            msg!(ProgressPreflight),
        );
        if cancel.load(Ordering::Relaxed) {
            let res = make_result(
                item,
                HistoryOutcome::UserCancelled,
                None,
                Some(BlockCode::UserCancelled),
                msg!(ResultCancelledBeforeRun),
                None,
                None,
                None,
                SignerComparison::Skipped,
                None,
                Vec::new(),
            );
            record_history_nonfatal(&history, &rec, &res, &mut history_warnings);
            results.push(res);
            continue;
        }

        // 계획 지문 대조. 사용자가 고른 릴리스는 목록에 없으므로 계획에 저장한 것과 대조하고, 설치된 버전이 그대로인지도 본다.
        let planned_release = item.switch.as_ref().map(|s| &s.release);
        let current_target = match item.method {
            _ if let Some(release) = planned_release => Some(release.version_raw().to_string()),
            UpdateMethod::Winget => app
                .winget
                .as_ref()
                .and_then(|w| w.available_version.clone())
                .or_else(|| app.latest_version_raw.clone()),
            _ => app.latest_version_raw.clone(),
        };
        let current_asset_digest = item.selected_asset.as_ref().and_then(|sel| {
            planned_release
                .or(app.release.as_ref())
                .and_then(|r| r.assets.iter().find(|a| a.name == sel.name))
                .and_then(|a| asset::parse_sha256_digest(a.digest.as_deref()))
        });
        let expected_for_fp = match item.verification.kind {
            VerificationKind::GithubDigest => current_asset_digest.as_deref(),
            _ => item.verification.expected_sha256.as_deref(),
        };
        let current_fp = compute_item_fingerprint(
            &app.id,
            current_target.as_deref(),
            item.method,
            item.selected_asset.as_ref().map(|a| a.name.as_str()),
            expected_for_fp,
            app.winget.as_ref().map(|w| w.package_id.as_str()),
            app.winget
                .as_ref()
                .and_then(|w| w.source.as_deref())
                .filter(|s| !s.trim().is_empty()),
        );
        let moved_on = item.switch.is_some() && app.current_version() != item.from_version.as_deref();
        if current_fp != item.fingerprint || moved_on {
            let res = make_result(
                item,
                HistoryOutcome::Failed,
                None,
                Some(BlockCode::PlanDrifted),
                msg!(ResultPlanDrifted),
                Some(msg!(NextRecreatePlan)),
                item.selected_asset.as_ref().map(|a| a.name.clone()),
                None,
                SignerComparison::Skipped,
                None,
                Vec::new(),
            );
            record_history_nonfatal(&history, &rec, &res, &mut history_warnings);
            results.push(res);
            continue;
        }

        if item.method == UpdateMethod::Winget
            && let Some((block_code, reason, next)) = verify_earlier_winget(&app, current_target.as_deref(), runtime).await
        {
            let res = make_result(
                item,
                HistoryOutcome::Failed,
                None,
                block_code,
                reason,
                Some(next),
                None,
                None,
                SignerComparison::Skipped,
                None,
                Vec::new(),
            );
            record_history_nonfatal(&history, &rec, &res, &mut history_warnings);
            results.push(res);
            continue;
        }

        // 안전 게이트 확인 (우회 불가 차단 먼저 검사)
        let scope = RunningScope { app: &app, apps: &snapshot.apps, config: &config, services: service_control };
        let mut gate = check_safety_gates(item, &scope, options, runtime, &closed::load(paths));
        let mut reopen_command = None;
        if options.close_running && gate.as_ref().is_some_and(|(code, ..)| *code == BlockCode::RunningProcess) {
            emit("close", false, 0, None, msg!(ProgressClosing, name = &app.name));
            let stopped = || cancel.load(Ordering::Relaxed) || stop_after_current.load(Ordering::Relaxed);
            let last = std::cell::Cell::new(None);
            let on_wait = |progress: CloseProgress| {
                let changed = last.replace(Some(progress.phase)) != Some(progress.phase);
                if changed && progress.phase == ClosePhase::WaitingAnswer {
                    emit("close", false, 0, None, msg!(ProgressCloseAnswer, name = &app.name));
                }
            };
            let closed =
                close::request_or_force(&scope, options.force_close, close::CLI_TOTAL_LIMIT, &stopped, &on_wait);
            rec.log.write(&closed.log_event(options.force_close));
            closed::record(paths, &closed);
            reopen_command = closed.reopen.as_ref().filter(|_| closed.closed).map(ReopenTarget::command);
            gate = check_safety_gates(item, &scope, options, runtime, &closed::load(paths));
        }
        // 멈출 서비스는 여기서 한 번만 읽는다. 위의 확인을 거친 뒤에 켜진 서비스도 같은 조건으로 다시 본다.
        let own_handling =
            installer_stops_services(&app, item.method, item.installer, item.selected_asset.as_ref(), running_as_admin);
        let services = match gate {
            Some(_) => Vec::new(),
            None => check_running(&scope, Some(runtime), own_handling, running_as_admin, &[]).services,
        };
        let gate = gate.or_else(|| service_gate(&services, item, options, running_as_admin));
        if let Some((code, mut msg, mut next)) = gate {
            let mut blocking_processes = Vec::new();
            if code == BlockCode::RunningProcess {
                blocking_processes = check_running(&scope, Some(runtime), own_handling, running_as_admin, &closed::load(paths)).processes;
                // 막은 뒤 그사이에 끝났으면 처음에 읽은 이유를 그대로 알린다.
                if !blocking_processes.is_empty() {
                    (msg, next) = running_reason(&blocking_processes);
                }
            }
            let blocked = make_result(
                item,
                HistoryOutcome::Failed,
                None,
                Some(code),
                msg,
                Some(next),
                item.selected_asset.as_ref().map(|a| a.name.clone()),
                None,
                SignerComparison::Skipped,
                None,
                Vec::new(),
            );
            let res = UpdateItemResult { reopen_command, blocking_processes, ..blocked };
            record_history_nonfatal(&history, &rec, &res, &mut history_warnings);
            results.push(res);
            continue;
        }

        let driver_before = item.driver.then(|| runtime.driver_state());
        // 멈춘 서비스는 아래에서 결과와 관계없이 되돌린다. 그 전에 꺼지면 다음에 시작할 때 알 수 있도록 먼저 적어 둔다.
        // 실행한 뒤에는 등록이 바뀌어 알 수 없으므로 폴더도 미리 구한다.
        let service_dir = scope.program_dir().filter(|_| !services.is_empty());
        let stopped = match service_control.filter(|_| !services.is_empty()) {
            None => None,
            Some(control) => {
                emit("stop_services", false, 0, None, msg!(ProgressStopServices, services = service_names(&services)));
                rec.services(&services);
                let gone = || {
                    let check = check_running(&scope, Some(runtime), own_handling, running_as_admin, &[]);
                    check.processes.is_empty() && check.services.is_empty()
                };
                match Stopped::stop(control, &services, &gone) {
                    Ok(stopped) => Some(stopped),
                    Err((reason, restored)) => {
                        rec.services_restored(&restored);
                        let failed = make_result(
                            item,
                            HistoryOutcome::Failed,
                            None,
                            Some(BlockCode::ServiceNotStopped),
                            reason,
                            Some(msg!(NextServiceNotStopped)),
                            None,
                            None,
                            SignerComparison::Skipped,
                            None,
                            Vec::new(),
                        );
                        let res = UpdateItemResult { services: restored, reopen_command, ..failed };
                        record_history_nonfatal(&history, &rec, &res, &mut history_warnings);
                        results.push(res);
                        continue;
                    }
                }
            }
        };

        let res = match item.method {
            UpdateMethod::Winget => run_winget_update(paths, &rec, item, &scope, &known_entries, &cancel, options, runtime, &send).await,
            UpdateMethod::Npm | UpdateMethod::Uv => Box::pin(run_tool_update(paths, &rec, &config, item, &app, &emit)).await,
            UpdateMethod::Apt | UpdateMethod::Flatpak | UpdateMethod::Snap => {
                let mut batch = vec![(item, &app)];
                for other in &plan.items[index + 1..] {
                    let Some(other_app) = snapshot.apps.iter().find(|a| a.id == other.app_id) else { continue };
                    let scope = RunningScope { app: other_app, apps: &snapshot.apps, config: &config, services: service_control };
                    let given = consent.of(&other.app_id);
                    // 함께 바뀌는 패키지는 명령 전체에 걸리므로 그 확인이 같은 항목끼리만 묶는다.
                    let same_command = other.method == item.method
                        && user_install(other_app) == user_install(&app)
                        && given.allow_system_changes == options.allow_system_changes;
                    // 조건에 막힌 항목은 차례가 되었을 때 그 이유를 결과로 남긴다.
                    if same_command
                        && other_app.latest_version_raw == other.to_version
                        && check_safety_gates(other, &scope, &given, runtime, &[]).is_none()
                    {
                        batch.push((other, other_app));
                    }
                }
                // 방법마다 상태가 커서 힙에 둔다. 한데 두면 Windows의 주 스레드 스택(1MB)을 넘긴다.
                let mut done =
                    Box::pin(run_system_update(paths, &rec, &config, &plan, &batch, &snapshot.apps, options, runtime, &emit)).await;
                let first = done.remove(0);
                for res in done {
                    if let Some(other) = snapshot.apps.iter_mut().find(|a| a.id == res.app_id) {
                        inventory_dirty |= apply_verified_version(other, &res, paths, &config);
                    }
                    system_results.insert(res.app_id.clone(), res);
                }
                first
            }
            UpdateMethod::GithubInstaller | UpdateMethod::GithubPortable | UpdateMethod::GithubDeb => {
                Box::pin(run_github_update(paths, &rec, item, &scope, &known_entries, cancel.clone(), options, runtime, &emit, &resumed_from)).await
            }
        };

        let res = blame_antivirus(with_install_state(res, &app, &known_entries, runtime).await);
        let mut res = match &driver_before {
            Some(before) => judge_driver(res, &app, before, &runtime.driver_state()),
            None => res,
        };
        res.reopen_command = reopen_command.filter(|_| res.install_state != Some(InstallState::Removed));
        if let Some(stopped) = stopped {
            emit("start_services", false, 0, None, msg!(ProgressStartServices, services = service_names(&services)));
            let updated = matches!(res.outcome, HistoryOutcome::Succeeded | HistoryOutcome::RebootRequired);
            let now = runtime.registry().into_iter().find(|e| app.registry_arp_id.as_ref() == Some(&e.arp_id));
            let dirs: Vec<PathBuf> =
                service_dir.into_iter().chain(now.and_then(|e| e.install_location).map(PathBuf::from)).collect();
            res.services = stopped.restore(&dirs, updated);
            rec.services_restored(&res.services);
        }
        inventory_dirty |= apply_verified_version(&mut snapshot.apps[app_idx], &res, paths, &config);
        if let Some(switch) = &item.switch {
            inventory_dirty |= move_pin(paths, &mut snapshot.apps[app_idx], switch, &res);
        }
        record_history_nonfatal(&history, &rec, &res, &mut history_warnings);
        results.push(res);
    }

    if inventory_dirty {
        inv_store.save(&snapshot)?;
    }

    let counts = OutcomeCounts::of(&results);
    rec.finish(Some(counts), not_run.len());
    Ok(UpdateRunSummary {
        schema_version: SCHEMA_VERSION.to_string(),
        plan_id: plan.plan_id,
        run_id: rec.run_id.clone(),
        total: results.len() + not_run.len(),
        succeeded: counts.succeeded,
        reboot_required: counts.reboot_required,
        user_cancelled: counts.user_cancelled,
        needs_verification: counts.needs_verification,
        failed: counts.failed,
        removed: counts.removed,
        not_run,
        admin_command: admin_command(results.iter().map(|r| (r.app_id.as_str(), r.block_code)), &plan.items),
        refresh_error: None,
        refresh_error_i18n: None,
        history_warnings: history_warnings.iter().map(Message::to_string).collect(),
        history_warnings_i18n: history_warnings,
        results,
    })
}

fn admin_command<'a>(items: impl Iterator<Item = (&'a str, Option<BlockCode>)>, planned: &[UpdatePlanItem]) -> Option<String> {
    let ids: Vec<&str> = items.filter(|(_, code)| *code == Some(BlockCode::AdminRequired)).map(|(id, _)| id).collect();
    (cfg!(windows) && !ids.is_empty()).then(|| {
        // 고른 버전을 빼고 다시 실행하면 최신 버전으로 업데이트하게 된다.
        let version = planned.iter().find_map(|i| i.switch.as_ref()).map(VersionSwitch::arguments).unwrap_or_default();
        format!("{} update {}{version}", crate::product::COMMAND, ids.join(" "))
    })
}

/// winget 패키지 ID가 같은 프로그램이 다른 범위로도 설치되어 있는지 확인한다.
fn has_other_scope(app: &AppEntry, apps: &[AppEntry]) -> bool {
    let id = |a: &AppEntry| a.winget.as_ref().map(|w| w.package_id.to_ascii_lowercase()).filter(|id| !id.is_empty());
    let entry_scope = |a: &AppEntry| a.registry_arp_id.as_deref().and_then(scope::of_entry);
    let (Some(own_id), Some(own_scope)) = (id(app), entry_scope(app)) else {
        return false;
    };
    apps.iter().any(|a| a.id != app.id && id(a).as_ref() == Some(&own_id) && entry_scope(a).is_some_and(|s| s != own_scope))
}

/// winget은 MSIX와 무설치의 범위를 패키지 정보가 아니라 스스로 정한다.
fn winget_sets_scope(app: &AppEntry) -> bool {
    let category = app.winget.as_ref().and_then(|w| w.installer_category.as_deref()).unwrap_or_default();
    ["portable", "msix"].iter().any(|c| category.trim().eq_ignore_ascii_case(c))
}

/// 제거 목록으로는 범위를 알지만 winget의 정보에는 없는 프로그램. winget이 범위를 모르면 다른 범위의 설치 파일을 빼지 않고
/// 기본 설정에 따라 현재 사용자용을 먼저 고른다. `--scope`를 넘기면 winget도 그 범위의 제거 목록에서 설치된 프로그램을 찾는다.
fn must_name_scope(app: &AppEntry, method: UpdateMethod) -> bool {
    method == UpdateMethod::Winget
        && app.winget.as_ref().is_some_and(|w| w.installed_scope.is_none())
        && app.registry_arp_id.as_deref().and_then(scope::of_entry).is_some()
        && !winget_sets_scope(app)
}

/// 관리자 권한으로 실행하면 설치 프로그램도 그 권한을 물려받아, 현재 사용자용 프로그램을 모든 사용자용으로 하나 더 설치할 수 있다.
/// 새 설치 파일이 현재 사용자용으로 정해져 있으면 그렇지 않다.
fn admin_may_widen_scope(
    app: &AppEntry,
    method: UpdateMethod,
    scope: InstallScope,
    facts: Option<InstallerFacts>,
    asset_name: Option<&str>,
) -> bool {
    scope == InstallScope::User
        && match method {
            UpdateMethod::Winget => {
                !winget_sets_scope(app) && facts.is_none_or(|f| f.scope_support != ScopeSupport::Listed)
            }
            UpdateMethod::GithubInstaller => {
                asset_name.and_then(|name| asset::asset_scope(name, &app.name)) != Some(InstallScope::User)
            }
            _ => false,
        }
}

/// winget에 넘길 `--scope` 값.
/// winget은 이 값을 받으면 범위가 적혀 있지 않은 설치 파일까지 빼므로, 새 버전에 그 범위가 있을 때만 쓸 수 있다.
fn winget_scope_argument(scope: InstallScope, facts: Option<InstallerFacts>) -> Option<&'static str> {
    facts.filter(|f| f.scope_support == ScopeSupport::Listed)?;
    match scope {
        InstallScope::Machine => Some("machine"),
        InstallScope::User => Some("user"),
        InstallScope::Unknown => None,
    }
}

/// 실행하는 계정과 권한 때문에 업데이트할 수 없는 이유와 다음 행동
fn privilege_block(
    app: &AppEntry,
    method: UpdateMethod,
    facts: Option<InstallerFacts>,
    both_scopes: bool,
    driver: bool,
    running_as_admin: bool,
    other_account: bool,
) -> Option<(BlockCode, Message, Message)> {
    let scope = scope::judge(app, KnownFolders::system()).scope;
    // 무설치 파일은 지금 있는 폴더에서 바꾸므로 어느 계정으로 실행해도 위치가 달라지지 않는다.
    if other_account && method != UpdateMethod::GithubPortable && scope != InstallScope::Machine {
        return Some((BlockCode::OtherAccount, msg!(OtherAccountBlocked), msg!(NextReopenNormal)));
    }
    if method != UpdateMethod::Winget {
        return None;
    }
    if running_as_admin && is_user_portable_winget(app) {
        return Some((BlockCode::AdminContextProhibited, msg!(UserPortableAdminRefused), msg!(NextReopenOrExclude)));
    }
    let elevation = facts.and_then(|f| f.elevation);
    if running_as_admin && elevation == Some(ElevationRequirement::ElevationProhibited) {
        return Some((BlockCode::AdminContextProhibited, msg!(ElevationProhibitedBlocked), msg!(NextReopenOrExclude)));
    }
    if let Some(need) = facts.and_then(|f| privilege::admin_need(&InstallerProfile::new(&f, scope), running_as_admin)) {
        return Some((BlockCode::AdminRequired, need.message(), msg!(NextContinueAsAdmin)));
    }
    // 드라이버는 이전 버전만 지워지면 장치를 쓸 수 없게 되므로, 권한이 필요한지 모를 때도 막는다.
    // 지금 MSI로 설치되어 있으면 새 버전도 스스로 권한을 요청하는 것으로 본다.
    let unread = facts.is_none_or(|f| f.format.is_none() && f.elevation.is_none());
    let is_msi = asset::infer_installer_kind(app) == InstallerKind::Msi
        || app.winget.as_ref().and_then(|w| w.installer_category.as_deref()).is_some_and(|c| c.eq_ignore_ascii_case("msi"));
    if !running_as_admin && driver && unread && scope == InstallScope::Machine && !is_msi {
        return Some((BlockCode::AdminRequired, msg!(AdminUnreadDriver), msg!(NextContinueAsAdmin)));
    }
    // winget은 무설치와 MSIX에 `--scope machine`을 지정하면 관리자 권한을 요구한다.
    if !running_as_admin && both_scopes && scope == InstallScope::Machine && winget_sets_scope(app) {
        return Some((BlockCode::AdminRequired, msg!(WingetAdminRequired), msg!(NextContinueAsAdmin)));
    }
    None
}

fn is_user_portable_winget(app: &AppEntry) -> bool {
    app.winget.as_ref().is_some_and(|w| {
        w.installed_scope
            .as_deref()
            .is_some_and(|s| s.trim().eq_ignore_ascii_case("user"))
            && w.installer_category
                .as_deref()
                .is_some_and(|c| c.trim().eq_ignore_ascii_case("portable"))
    })
}

/// 다시 읽은 버전을 목록에 적고 보안 정보도 그 버전으로 다시 판정한다. 목록이 바뀌었으면 `true`이다.
fn apply_verified_version(app: &mut AppEntry, res: &UpdateItemResult, paths: &AppPaths, config: &AppConfig) -> bool {
    // npm · uv와 배포판 패키지는 실패해도 다시 읽은 버전이 실제 상태이다.
    let reread = res.method.is_tool() || app.system_package.is_some();
    // 새 버전은 다른 항목이므로 이 항목의 버전은 그대로이다. 목록은 실행을 마친 뒤 다시 읽는다.
    let Some(new_ver) = res
        .verified_version
        .as_ref()
        .filter(|_| res.separate_install.is_none())
        .filter(|_| reread || matches!(res.outcome, HistoryOutcome::Succeeded | HistoryOutcome::RebootRequired))
    else {
        return false;
    };
    app.installed_version_raw = Some(new_ver.clone());
    // 목록을 다시 읽지 못해도 방금 설치한 버전이 새 버전으로 남지 않게 한다.
    if let Some(package) = app.system_package.as_mut()
        && matches!(res.outcome, HistoryOutcome::Succeeded | HistoryOutcome::RebootRequired)
    {
        (package.available_version, package.available_revision) = (None, None);
        package.runtimes.clear();
    }
    if app.sources.contains(&SourceKind::Portable) {
        let folder_name =
            app.install_location.as_deref().and_then(|p| Path::new(p).file_name().and_then(|n| n.to_str()));
        let exe_stem = app.executable_path.as_deref().and_then(|p| Path::new(p).file_stem().and_then(|n| n.to_str()));
        let matches_source_name = folder_name.is_some_and(|f| app.name.eq_ignore_ascii_case(f))
            || exe_stem.is_some_and(|s| app.name.eq_ignore_ascii_case(s));
        if matches_source_name {
            app.name = crate::detect::pe_version::strip_version_from_name(&app.name);
        }
    }
    // 새 버전으로 보안 정보도 다시 판정해 이전 취약 표시가 남지 않게 한다.
    security::refresh_app(
        app,
        &SecurityCacheStore::new(paths.security_cache_path()).load(),
        config.min_release_age_days,
        Utc::now(),
    );
    true
}

/// 고른 버전으로 바꾼 뒤 고정도 그 버전으로 옮긴다. 저장하지 못하면 고정한 버전과 다르다고 표시될 뿐이다.
/// 버전을 확인하지 못했어도 파일을 바꾼 흔적이 있으면 옮긴다. 옮기지 않으면 다음 업데이트에서 다시 최신 버전으로 바뀐다.
fn move_pin(paths: &AppPaths, app: &mut AppEntry, switch: &VersionSwitch, res: &UpdateItemResult) -> bool {
    let confirmed = matches!(res.outcome, HistoryOutcome::Succeeded | HistoryOutcome::RebootRequired);
    // 무설치 프로그램은 파일을 모두 바꾼 뒤에만 이 결과로 끝난다. 설치 파일은 아무것도 설치하지 않고 끝났을 수 있다.
    let replaced = res.method == UpdateMethod::GithubPortable || matches!(res.install_sign, Some(InstallSign::RegistryWritten | InstallSign::FileChanged));
    if !confirmed && !(res.outcome == HistoryOutcome::NeedsVerification && replaced) {
        return false;
    }
    let Ok(mut config) = crate::edit_config(paths, false) else { return false };
    // 확인하지 못했으면 목록에는 바꾸기 전의 버전이 남아 있다.
    let version = app.current_version().filter(|_| confirmed).map_or_else(|| version::display_version(switch.release.version_raw()), str::to_string);
    let Some(pin) = switch::moved_pin(switch, config.pinned_versions.get(&app.canonical_key), &version) else { return false };
    config.pinned_versions.insert(app.canonical_key.clone(), pin.clone());
    if config.write().is_err() {
        return false;
    }
    app.pin = Some(PinStatus { pin, state: PinState::default(), matches: true });
    crate::status::evaluate_pin(app);
    true
}

/// 코드가 없는 이전 형식의 문장은 원문으로 쓴다.
fn stored(text: &Option<String>, message: &Option<Message>) -> Option<Message> {
    message
        .clone()
        .or_else(|| text.as_ref().map(Message::external))
}

/// 내려받기나 파일 교체에 실패한 항목처럼 설치 상태를 아직 읽지 않은 결과를 채운다.
/// 업데이트가 지운 것이 아니므로, 없더라도 "삭제됨"으로 바꾸지 않고 확인하지 못한 것으로 둔다.
async fn with_install_state(
    res: UpdateItemResult,
    app: &AppEntry,
    known_entries: &HashSet<String>,
    runtime: &UpdateRuntime,
) -> UpdateItemResult {
    // npm · uv는 실행한 뒤 항상 도구 목록을 다시 읽는다. 읽지 않은 결과는 명령을 실행하기 전에 멈춘 것이다.
    let done = res.state_basis.is_some() || res.method.is_tool() || app.system_package.is_some();
    if done || matches!(res.outcome, HistoryOutcome::Succeeded | HistoryOutcome::RebootRequired) {
        return res;
    }
    let found_before = app.winget.as_ref().and_then(|w| w.found_by_id);
    let (probe, basis) =
        install_state::probe(app, known_entries, found_before, || runtime.registry(), &runtime.winget_exe()).await;
    let state = match probe.state(app.installed_version_raw.as_deref()) {
        InstallState::Removed => InstallState::Unknown,
        state => state,
    };
    UpdateItemResult { install_state: Some(state), state_basis: Some(basis), ..res }
}

/// 폴더를 몰라 확인하지 못한 것은 막지 않고 계획에 표시만 한다.
/// `installer_stops_services`이면 일반 권한에서는 서비스를 설치 파일에 맡기고 묻거나 막지 않는다.
/// `as_admin`이면 일반 권한에서는 보이지 않는 서비스까지 찾는다. 관리자 권한으로 이어서 실행할 계획도 실제로 실행할 때와 같게 판정한다.
fn check_running(
    scope: &RunningScope<'_>,
    runtime: Option<&UpdateRuntime>,
    installer_stops_services: bool,
    as_admin: bool,
    closed: &[ClosedProcess],
) -> RunningCheck {
    let mut check = match runtime.map(|r| (&r.mock_running, &r.mock_running_processes)) {
        Some((Some(processes), _)) => RunningCheck { processes: processes.clone(), ..RunningCheck::default() },
        Some((None, Some(names))) => RunningCheck::named(names),
        _ => {
            let mut check = scope.check();
            if as_admin {
                scope.add_services(&mut check);
            }
            check
        }
    };
    closed::mark(&mut check.processes, &scope.app.id, closed);
    if installer_stops_services {
        check.services.clear();
    }
    check
}

/// Windows Installer는 권한을 스스로 요청하고 파일을 쓰고 있는 서비스를 멈췄다가 다시 켠다.
/// 서비스가 켜진 Tailscale도 일반 권한에서 이 방법으로 정상으로 끝났다.
/// 새 버전의 형식을 읽지 못했으면 지금 설치된 형식으로 정한다.
fn installer_stops_services(
    app: &AppEntry,
    method: UpdateMethod,
    facts: Option<InstallerFacts>,
    asset: Option<&AssetChoice>,
    running_as_admin: bool,
) -> bool {
    let windows_installer = match (method, facts.and_then(|f| f.format)) {
        (UpdateMethod::Winget, Some(format)) => {
            matches!(format, InstallerFormat::WindowsInstaller | InstallerFormat::Burn | InstallerFormat::AskingMix)
                && !facts.is_some_and(|f| f.packaged_service)
        }
        (UpdateMethod::Winget, None) => {
            app.winget.as_ref().and_then(|w| w.installer_category.as_deref()).is_some_and(|c| c.eq_ignore_ascii_case("msi"))
        }
        _ => asset.is_some_and(|a| a.kind == AssetKind::InstallerMsi),
    };
    windows_installer && !running_as_admin
}

/// 실행 중인 프로세스 때문에 막은 이유와 다음 행동. 창을 닫아도 소용없는 프로세스는 무엇을 멈춰야 하는지 알린다.
fn running_reason(processes: &[RunningProcess]) -> (Message, Message) {
    let list = |names: Vec<&str>| {
        let mut names = names;
        names.sort_unstable();
        names.dedup();
        names.join(", ")
    };
    // 막힌 이유에 해당하는 프로세스의 이름만 적는다. 나머지는 `blocking_processes`에 있다.
    let names = |of: fn(&RunningProcess) -> bool| list(processes.iter().filter(|p| of(p)).map(|p| p.name.as_str()).collect());
    let parents = list(processes.iter().filter(|p| p.respawned).filter_map(|p| p.parent_name.as_deref()).collect());
    if !parents.is_empty() {
        return (msg!(ResultProcessReopened, processes = names(|p| p.respawned), parent = &parents), msg!(NextCloseParent, parent = parents));
    }
    let services = list(processes.iter().filter_map(|p| p.service_display_name.as_deref()).collect());
    if !services.is_empty() {
        return (msg!(ResultServiceProcessRunning, processes = names(|p| p.is_service), service = &services), msg!(NextStopService, service = services));
    }
    (msg!(ResultAppRunning, processes = names(|_| true)), msg!(NextCloseApp))
}

fn check_safety_gates(
    item: &UpdatePlanItem,
    scope: &RunningScope<'_>,
    options: &UpdateExecuteOptions,
    runtime: &UpdateRuntime,
    closed: &[ClosedProcess],
) -> Option<(BlockCode, Message, Message)> {
    let app = scope.app;
    let running_as_admin = runtime.running_as_admin();
    // 1. 우회 불가 차단(--allow-unverified 등으로 절대 통과하지 않음)
    if item.block_code == Some(BlockCode::OwnApp) || product::is_itself(app) {
        return Some((BlockCode::OwnApp, msg!(OwnAppNotUpdated), msg!(NextInstallOwnRelease)));
    }
    // 계획을 만든 뒤에 고정했을 수 있어 지금 설정으로 본다.
    if let Some(pin) = scope.config.pinned_versions.get(&app.canonical_key).filter(|_| item.switch.is_none()) {
        return Some((BlockCode::Pinned, msg!(PinHeld, version = &pin.version), msg!(NextUnpin)));
    }
    // 계획을 만든 창과 실행하는 창의 계정이나 권한이 다를 수 있어 다시 확인한다.
    let blocked =
        privilege_block(app, item.method, item.installer, item.both_scopes, item.driver, running_as_admin, runtime.other_account())
            .filter(|(code, ..)| *code != BlockCode::AdminRequired || !item.block_code.is_some_and(BlockCode::stays_with_admin));
    if blocked.is_some() {
        return blocked;
    }
    if cfg!(not(windows)) && item.block_code == Some(BlockCode::AdminRequired) && item.method == UpdateMethod::GithubPortable {
        return Some((BlockCode::AdminRequired, msg!(PortableAdminRequired), msg!(NextOpenReleasePage)));
    }
    if item.block_code == Some(BlockCode::AdminRequired) && !running_as_admin {
        return Some((
            BlockCode::AdminRequired,
            msg!(ToolAdminRequired),
            msg!(NextReopenAsAdmin),
        ));
    }
    if let Some(switch) = &item.switch
        && let Some((code, reason)) = switch.block(item.method)
    {
        let repo = app.github.as_ref().map_or("", |g| g.full_name.as_str());
        return Some((code, reason, msg!(NextReinstallOlder, repo = repo, tag = &switch.release.tag_name)));
    }
    if let Some(code @ BlockCode::SystemConflict) = item.block_code {
        let reason = stored(&item.blocked_reason, &item.blocked_reason_i18n).unwrap_or_else(|| msg!(SystemRemovesEssential));
        return Some((code, reason, msg!(NextUpdateInTerminal)));
    }
    if let Some(code @ (BlockCode::ScopeUnsupported | BlockCode::ScopeAmbiguous)) = item.block_code {
        let reason = stored(&item.blocked_reason, &item.blocked_reason_i18n)
            .unwrap_or_else(|| msg!(ScopeAmbiguousBlocked));
        let next = match code {
            BlockCode::ScopeUnsupported => msg!(NextKeepOrReinstallScope),
            _ => msg!(NextRemoveOtherScope),
        };
        return Some((code, reason, next));
    }
    if let Some(code @ (BlockCode::WingetUpgradeDenied | BlockCode::WingetPackageNotFound)) = item.block_code {
        let reason = stored(&item.blocked_reason, &item.blocked_reason_i18n)
            .unwrap_or_else(|| msg!(WingetUpgradeDeniedPlan));
        return Some((code, reason, msg!(NextUseOwnUpdater)));
    }
    if let Some(
        code @ (BlockCode::NoExecutableAsset
        | BlockCode::ReleaseUnread
        | BlockCode::UnsupportedAssetFormat
        | BlockCode::AssetVersionNotNewer),
    ) = item.block_code
    {
        return Some((
            code,
            stored(&item.blocked_reason, &item.blocked_reason_i18n)
                .unwrap_or_else(|| msg!(AssetStateNotRunnable)),
            match code {
                BlockCode::ReleaseUnread => msg!(NextRefreshList),
                BlockCode::AssetVersionNotNewer if item.method == UpdateMethod::Winget => msg!(NextRefreshList),
                _ => msg!(NextOpenReleasePage),
            },
        ));
    }
    if matches!(
        item.method,
        UpdateMethod::GithubInstaller | UpdateMethod::GithubPortable | UpdateMethod::GithubDeb
    ) {
        let Some(sel) = &item.selected_asset else {
            return Some((
                BlockCode::NoExecutableAsset,
                if cfg!(windows) { msg!(NoWindowsAsset) } else { msg!(NoLinuxAsset) },
                msg!(NextInstallFromReleasePage),
            ));
        };
        if item.method == UpdateMethod::GithubInstaller
            && !matches!(
                sel.kind,
                AssetKind::InstallerExe | AssetKind::InstallerMsi | AssetKind::PortableExe | AssetKind::InstallerZip
            )
        {
            return Some((
                BlockCode::UnsupportedAssetFormat,
                msg!(AssetNotRunnable),
                msg!(NextInstallFromReleasePage),
            ));
        }
        if item.asset_version_not_newer {
            return Some((
                BlockCode::AssetVersionNotNewer,
                stored(&item.asset_version_warning, &item.asset_version_warning_i18n)
                    .unwrap_or_else(|| msg!(AssetNotNewerShort)),
                msg!(NextCheckNewAsset),
            ));
        }
    }

    // 2. 별도 확인 옵션이 필요한 안전 게이트
    if item.is_downgrade() && !options.allow_downgrade {
        return Some((BlockCode::Downgrade, msg!(ResultDowngrade), msg!(NextAllowDowngrade)));
    }
    if app.protected && !options.allow_protected {
        return Some((
            BlockCode::ProtectedApp,
            msg!(ResultProtected),
            msg!(NextAllowProtected),
        ));
    }
    if item.owner_changed && !options.allow_owner_change {
        return Some((
            BlockCode::OwnerChanged,
            msg!(ResultOwnerChanged),
            msg!(NextAllowOwnerChange),
        ));
    }
    if item.phased && !options.allow_phased {
        return Some((BlockCode::RecentRelease, msg!(SystemPackagePhased), msg!(NextAllowRecent)));
    }
    if item.is_recent && !item.phased && !options.allow_recent {
        return Some((BlockCode::RecentRelease, msg!(ResultRecentRelease), msg!(NextAllowRecent)));
    }
    if item.needs_asset_selection {
        return Some((
            BlockCode::AssetSelectionRequired,
            msg!(ResultAssetAmbiguous),
            msg!(NextSelectAsset),
        ));
    }
    if item.asset_version_mismatch && !options.allow_version_mismatch {
        return Some((
            BlockCode::AssetVersionMismatch,
            stored(&item.asset_version_warning, &item.asset_version_warning_i18n)
                .unwrap_or_else(|| msg!(AssetVersionMismatchShort)),
            msg!(NextAllowVersionMismatch),
        ));
    }
    // 일반 권한으로 만든 계획을 관리자 권한 창에서 실행할 수 있어 지금 권한으로 다시 본다.
    let asset_name = item.selected_asset.as_ref().map(|a| a.name.as_str());
    let widens = running_as_admin && admin_may_widen_scope(app, item.method, item.install_scope, item.installer, asset_name);
    if (item.scope_warning.is_some() || widens) && !options.allow_scope_change {
        return Some((BlockCode::ScopeDiffers, msg!(ResultScopeDiffers), msg!(NextAllowScopeChange)));
    }
    if item.verification.kind == VerificationKind::None && !options.allow_unverified {
        return Some((
            BlockCode::UnverifiedAsset,
            msg!(ResultUnverified),
            msg!(NextAllowUnverified),
        ));
    }
    if item.upgrade_behavior.is_some_and(UpgradeBehavior::removes_first) && !options.allow_uninstall_previous {
        return Some((
            BlockCode::UninstallsPrevious,
            msg!(ResultUninstallsPrevious),
            msg!(NextAllowUninstallPrevious),
        ));
    }
    if item.driver {
        let pending = drivers::pending_deletion(app, &runtime.drivers());
        if !pending.is_empty() {
            let reason = msg!(DriverDeletePending, drivers = pending.join(", "));
            return Some((BlockCode::RebootRequiredBeforeInstall, reason, msg!(NextRebootAndRetry)));
        }
    }
    if let Some(change) = item.locale_change.as_ref().filter(|_| !options.allow_locale_change) {
        let reason = msg!(ResultLocaleDiffers, installed = &change.installed, new = &change.new);
        return Some((BlockCode::LocaleDiffers, reason, msg!(NextAllowLocaleChange)));
    }
    // 계획을 만든 뒤에 스스로 업데이트했을 수 있다. 그 파일은 사용자가 확인한 것이 아니므로 허용 옵션으로도 덮어쓰지 않는다.
    if item.method == UpdateMethod::Winget
        && let Some(modified) = runtime.details(app).modified()
    {
        let reason = modified_reason(&modified);
        if item.modified_portable.as_ref() != Some(&modified) {
            return Some((BlockCode::PortableModified, reason, msg!(NextRecreatePlan)));
        }
        if !options.allow_overwrite_modified {
            return Some((BlockCode::PortableModified, reason, msg!(NextAllowOverwriteModified)));
        }
    }
    if item.driver && !options.allow_driver_update {
        return Some((BlockCode::DriverUpdate, msg!(ResultDriverUpdate), msg!(NextAllowDriverUpdate)));
    }
    let own_handling =
        installer_stops_services(app, item.method, item.installer, item.selected_asset.as_ref(), running_as_admin);
    let check = check_running(scope, Some(runtime), own_handling, running_as_admin, closed);
    if !check.processes.is_empty() {
        let (reason, next) = running_reason(&check.processes);
        return Some((BlockCode::RunningProcess, reason, next));
    }
    service_gate(&check.services, item, options, running_as_admin)
}

/// 서비스는 관리자 권한이 있고 사용자가 확인한 때만 멈춘다. 계획의 이 항목에 없던 서비스는 확인받은 것이 아니므로 허용 옵션으로도 멈추지 않는다.
fn service_gate(
    services: &[ProgramService],
    item: &UpdatePlanItem,
    options: &UpdateExecuteOptions,
    running_as_admin: bool,
) -> Option<(BlockCode, Message, Message)> {
    if services.is_empty() {
        return None;
    }
    if !running_as_admin {
        return Some((BlockCode::AdminRequired, service_needs_admin(services), msg!(NextContinueAsAdmin)));
    }
    let blocked = |services: &[ProgramService], next| {
        Some((BlockCode::ServiceRunning, msg!(ResultServiceRunning, services = service_names(services)), next))
    };
    if !options.allow_stop_services {
        return blocked(services, msg!(NextAllowStopServices));
    }
    let unseen: Vec<_> = services.iter().filter(|s| !item.services.iter().any(|shown| shown.name.eq_ignore_ascii_case(&s.name))).cloned().collect();
    if unseen.is_empty() { None } else { blocked(&unseen, msg!(NextRecreatePlan)) }
}

fn modified_reason(modified: &ModifiedPortable) -> Message {
    match &modified.version {
        Some(version) => msg!(PortableFileModifiedVersion, file = &modified.file, version = version),
        None => msg!(PortableFileModified, file = &modified.file),
    }
}

fn service_names(services: &[ProgramService]) -> String {
    services.iter().map(|s| s.display_name.as_str()).collect::<Vec<_>>().join(", ")
}

fn service_needs_admin(services: &[ProgramService]) -> Message {
    msg!(ServiceNeedsAdmin, services = service_names(services))
}

fn user_install(app: &AppEntry) -> bool {
    app.system_package.as_ref().is_some_and(|p| p.user_install)
}

/// 고른 apt 패키지를 한꺼번에 업데이트하는 모의 실행으로 함께 바뀌는 패키지를 찾는다. 실패하면 하나씩 더해 보며 원인인 항목만 막는다.
fn plan_apt_changes(items: &mut [UpdatePlanItem], apps: &[AppEntry], runner: &SystemRunner) -> Vec<Simulated> {
    let targets = items.iter().enumerate().filter(|(_, i)| i.method == UpdateMethod::Apt && i.block_code.is_none());
    // 따로 허용해야 실행하는 항목을 함께 넣으면, 허용하지 않고 실행할 때 바뀌는 패키지가 달라진다.
    let (gated, open): (Vec<_>, Vec<_>) = targets
        .filter_map(|(index, i)| {
            let package = apps.iter().find(|a| a.id == i.app_id)?.system_package.as_ref()?;
            Some((index, i.is_recent || i.protected, package))
        })
        .partition(|(_, needs_consent, _)| *needs_consent);
    if gated.is_empty() && open.is_empty() {
        return Vec::new();
    }
    let mut blocked = Vec::new();
    let mut accepted: Vec<&SystemPackage> = open.iter().map(|(.., package)| *package).collect();
    let mut changed = match simulate_apt(runner, &accepted) {
        Ok(others) => others,
        Err(reason) if open.len() == 1 => {
            accepted.clear();
            blocked.push((open[0].0, reason));
            Vec::new()
        }
        Err(_) => {
            accepted.clear();
            let mut changed = Vec::new();
            for (index, _, package) in &open {
                match simulate_apt(runner, &[accepted.as_slice(), &[package]].concat()) {
                    Ok(others) => {
                        accepted.push(package);
                        changed = others;
                    }
                    Err(reason) => blocked.push((*index, reason)),
                }
            }
            changed
        }
    };
    for (index, _, package) in &gated {
        match simulate_apt(runner, &[accepted.as_slice(), &[package]].concat()) {
            Ok(others) => {
                let new: Vec<Simulated> = others.into_iter().filter(|c| !changed.contains(c)).collect();
                changed.extend(new);
            }
            Err(reason) => blocked.push((*index, reason)),
        }
    }
    for (index, reason) in blocked {
        items[index].block_code = Some(BlockCode::SystemConflict);
        (items[index].blocked_reason, items[index].blocked_reason_i18n) = sentence(Some(reason));
    }
    changed
}

/// 고르지 않았는데 함께 바뀌는 패키지. 업데이트할 수 없으면 그 이유를 돌려준다.
fn simulate_apt(runner: &SystemRunner, packages: &[&SystemPackage]) -> std::result::Result<Vec<Simulated>, Message> {
    if packages.is_empty() {
        return Ok(Vec::new());
    }
    let chosen: Vec<&str> = packages.iter().map(|p| p.name.as_str()).collect();
    accept_simulation(runner, &system::apt_update_action(packages)?, &chosen)
}

/// 고른 패키지나 배포판이 동작하는 데 필요한 패키지가 지워지면 사용자가 허용해도 실행하지 않는다.
pub(crate) fn accept_simulation(runner: &SystemRunner, action: &[String], chosen: &[&str]) -> std::result::Result<Vec<Simulated>, Message> {
    let simulation = runner.simulate(action);
    let removed: Vec<&str> = simulation.changes.iter().filter(|c| c.to.is_none()).map(|c| c.name.as_str()).collect();
    let essential = if removed.is_empty() {
        HashSet::new()
    } else {
        detect::system::apt::essential_packages(&runner.tools).ok_or_else(|| msg!(SystemListFailed, manager = "apt"))?
    };
    if simulation.removes_essential || removed.iter().any(|name| essential.contains(*name)) {
        return Err(msg!(SystemRemovesEssential));
    }
    if let Some(detail) = &simulation.error {
        return Err(msg!(SystemSimulationFailed, detail = detail));
    }
    let lost: Vec<&str> = removed.into_iter().filter(|name| chosen.contains(name)).collect();
    if !lost.is_empty() {
        return Err(msg!(SystemRemovesChosen, names = lost.join(", ")));
    }
    Ok(simulation.others(chosen))
}

/// `이름 이전 버전 → 새 버전`. 지워지는 패키지는 그 사실을 적는다.
pub(crate) fn describe_changes(changes: &[Simulated]) -> String {
    let removed: Vec<&str> = changes.iter().filter(|c| c.to.is_none()).map(|c| c.name.as_str()).collect();
    let changed: Vec<&str> = changes.iter().filter(|c| c.to.is_some()).map(|c| c.name.as_str()).collect();
    [
        (!removed.is_empty()).then(|| msg!(SystemRemoved, names = removed.join(", ")).to_string()),
        (!changed.is_empty()).then(|| changed.join(", ")),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" / ")
}

/// 같은 관리자의 패키지를 한 명령으로 업데이트하고, 다시 읽은 버전으로 항목마다 결과를 정한다. 결과의 순서는 `batch`와 같다.
#[allow(clippy::too_many_arguments)]
async fn run_system_update<F>(
    paths: &AppPaths,
    rec: &Recorder,
    config: &AppConfig,
    plan: &UpdatePlan,
    batch: &[(&UpdatePlanItem, &AppEntry)],
    apps: &[AppEntry],
    options: &UpdateExecuteOptions,
    runtime: &UpdateRuntime,
    emit: &F,
) -> Vec<UpdateItemResult>
where
    F: Fn(&str, bool, u64, Option<u64>, Message) + Sync,
{
    let runner = runtime.system();
    let finish = |item: &UpdatePlanItem, outcome, version, code, reason: Message, next: Option<Message>, backup_id, kept| {
        make_result(item, outcome, version, code, reason, next, None, None, SignerComparison::Skipped, backup_id, kept)
    };
    let all_failed = |code: Option<BlockCode>, reason: Message, next: Message| -> Vec<UpdateItemResult> {
        let failed = |item| finish(item, HistoryOutcome::Failed, None, code, reason.clone(), Some(next.clone()), None, Vec::new());
        batch.iter().map(|(item, _)| failed(*item)).collect()
    };
    let packages: Vec<&SystemPackage> = batch.iter().filter_map(|(_, app)| app.system_package.as_ref()).collect();
    let (first, manager) = (batch[0].0, packages[0].manager);

    let before = match detect::system::read_installed(&runner.tools, manager).await {
        Ok(installed) => installed,
        Err(_) => return all_failed(None, msg!(SystemListFailed, manager = manager.name()), msg!(NextRefreshList)),
    };
    let find = |list: &[Installed], package: &SystemPackage| list.iter().find(|i| i.is(package)).cloned();
    let drifted = batch.iter().zip(&packages).any(|((item, _), package)| {
        find(&before, package).is_none_or(|now| now.version != item.from_version || now.revision != package.revision)
    });
    if drifted {
        // 하나라도 달라졌으면 보여 준 계획과 다른 명령이 되므로 모두 실행하지 않는다.
        return all_failed(Some(BlockCode::PlanDrifted), msg!(ResultPlanDrifted), msg!(NextRefreshList));
    }

    let mut others = Vec::new();
    if manager == SystemManager::Apt {
        others = match simulate_apt(&runner, &packages) {
            Ok(others) => others,
            Err(reason) => return all_failed(Some(BlockCode::SystemConflict), reason, msg!(NextUpdateInTerminal)),
        };
        if others.iter().any(|c| !plan.also_changed.contains(c)) {
            return all_failed(Some(BlockCode::PlanDrifted), msg!(ResultPlanDrifted), msg!(NextRecreatePlan));
        }
        if !others.is_empty() && !options.allow_system_changes {
            let reason = msg!(ResultSystemChanges, packages = describe_changes(&others));
            return all_failed(Some(BlockCode::SystemChanges), reason, msg!(NextAllowSystemChanges));
        }
    }

    emit(
        "apply",
        false,
        0,
        None,
        match packages.as_slice() {
            [one] => msg!(ProgressSystemRun, manager = manager.name(), name = &one.name),
            many => msg!(ProgressSystemRunMany, manager = manager.name(), count = many.len()),
        },
    );
    let reboot_before = system::reboot_mark(&runner.tools);
    let no_remove = others.iter().all(|c| c.to.is_some());
    let done = match runner.update(&packages, no_remove, &first.app_id, rec).await {
        Ok(done) => done,
        Err(e) => return all_failed(None, e, msg!(NextSystemRetry, manager = manager.name())),
    };
    emit("post_verify", false, 0, None, msg!(ProgressPostVerify));
    let after = detect::system::read_installed(&runner.tools, manager).await;
    let run = SystemRun::new(manager, &done, &before, after, reboot_before, &runner);
    let mut kept_files = system::kept_config_files(&done.stdout);

    batch
        .iter()
        .zip(&packages)
        .map(|((item, app), package)| {
            let now = run.find(package);
            let changed = now.is_some_and(|now| now.version != item.from_version || now.revision != package.revision);
            let backup_id = now
                .filter(|now| config.keep_backups && changed && !now.unfinished && package.can_revert())
                .and_then(|now| package.revision.clone().zip(now.revision.clone()))
                .and_then(|(revision, updated_to)| {
                    let revert =
                        SystemRevert { package: (*package).clone(), version: item.from_version.clone(), revision, updated_to };
                    let record = backup::create_system_record(&paths.backups_dir(), app, revert).ok()?;
                    let _ = stored_backups::prune(&paths.backups_dir(), config.backup_max_count, config.backup_max_mb);
                    Some(record.backup_id)
                });
            // 함께 바뀐 패키지의 설정 파일은 첫 항목에 적는다.
            let is_first = item.app_id == first.app_id;
            let (kept, rest): (Vec<_>, Vec<_>) = kept_files.drain(..).partition(|path| {
                system::owns_config(&runner.tools, package, path)
                    || (is_first && !packages.iter().any(|p| system::owns_config(&runner.tools, p, path)))
            });
            kept_files = rest;
            let is_new = |now: &Installed| package.is_installed(now.version.as_deref(), now.revision.as_deref());
            let mut end = run.conclude(package, &packages, changed, is_new, kept.len());
            if is_first {
                end.reason = run.with_removed(end.reason, &packages);
            }
            if end.outcome == HistoryOutcome::Succeeded {
                let running = RunningScope { app, apps, config, services: None }.check_any();
                end.next = (!running.processes.is_empty()).then(|| msg!(NextRestartProgram));
            }
            let version = now.and_then(|now| now.version.clone());
            let version = if end.state.is_none() { version.or_else(|| item.to_version.clone()) } else { version };
            let res = finish(item, end.outcome, version, end.code, end.reason, end.next, backup_id, preserved(kept));
            UpdateItemResult {
                install_state: end.state,
                state_basis: end.state.map(|_| StateBasis::SystemPackageList),
                exit_code: done.exit_code,
                network_failed: end.network,
                ..res
            }
        })
        .collect()
}

fn preserved(paths: Vec<String>) -> Vec<PreservedConfigFile> {
    let default_file = |path: String| PreservedConfigFile { new_default_path: format!("{path}.dpkg-dist"), relative_path: path };
    paths.into_iter().map(default_file).collect()
}

/// 배포판의 관리자를 실행한 뒤 다시 읽은 상태
struct SystemRun<'a> {
    manager: SystemManager,
    done: &'a system::Done,
    after: std::result::Result<Vec<Installed>, crate::model::ToolScanErrorCode>,
    /// 실행하는 동안 새로 남은 다시 시작 표시
    reboot: Option<system::RebootMark>,
    /// 실행하는 동안 지워진 패키지
    removed: Vec<String>,
}

/// 패키지 하나의 결과. 새 버전을 확인했으면 `state`가 없다.
struct SystemEnd {
    outcome: HistoryOutcome,
    state: Option<InstallState>,
    code: Option<BlockCode>,
    reason: Message,
    next: Option<Message>,
    network: bool,
}

impl<'a> SystemRun<'a> {
    fn new(
        manager: SystemManager,
        done: &'a system::Done,
        before: &[Installed],
        after: std::result::Result<Vec<Installed>, crate::model::ToolScanErrorCode>,
        reboot_before: Option<system::RebootMark>,
        runner: &SystemRunner,
    ) -> Self {
        let removed = after.as_ref().map_or_else(
            |_| Vec::new(),
            |after| before.iter().filter(|b| !after.iter().any(|a| a.name == b.name)).map(|b| b.name.clone()).collect(),
        );
        let reboot = system::reboot_mark(&runner.tools).filter(|now| Some(now) != reboot_before.as_ref());
        Self { manager, done, after, reboot, removed: if manager == SystemManager::Apt { removed } else { Vec::new() } }
    }

    fn find(&self, package: &SystemPackage) -> Option<&Installed> {
        self.after.as_ref().ok()?.iter().find(|i| i.is(package))
    }

    /// 실제로 함께 지워진 패키지를 결과에 덧붙인다.
    fn with_removed(&self, reason: Message, updated: &[&SystemPackage]) -> Message {
        let names: Vec<&str> =
            self.removed.iter().map(String::as_str).filter(|name| !updated.iter().any(|p| p.name == *name)).collect();
        if names.is_empty() { reason } else { msg!(SystemAlsoRemoved, summary = reason, names = names.join(", ")) }
    }

    /// 명령이 실패했더라도 이 패키지는 바뀌었을 수 있고, 성공했더라도 그대로일 수 있어 다시 읽은 것으로 정한다.
    fn conclude(
        &self,
        package: &SystemPackage,
        updated: &[&SystemPackage],
        changed: bool,
        is_new: impl Fn(&Installed) -> bool,
        kept: usize,
    ) -> SystemEnd {
        let manager = self.manager.name();
        let end = |outcome, state, reason, next| SystemEnd { outcome, state, code: None, reason, next: Some(next), network: false };
        if self.after.is_err() {
            let reason = msg!(SystemListFailed, manager = manager);
            return end(HistoryOutcome::NeedsVerification, Some(InstallState::Unknown), reason, msg!(NextRefreshList));
        }
        let detail = self.done.detail();
        let Some(now) = self.find(package) else {
            let reason = msg!(ResultSystemGone, manager = manager, detail = detail);
            return end(HistoryOutcome::Failed, Some(InstallState::Removed), reason, msg!(NextUpdateInTerminal));
        };
        let state = Some(if changed { InstallState::Changed } else { InstallState::Kept });
        if now.unfinished {
            let reason = msg!(ResultSystemUnfinished, manager = manager, detail = detail);
            return end(HistoryOutcome::NeedsVerification, state, reason, msg!(NextDpkgConfigure));
        }
        if self.done.succeeded() && is_new(now) {
            if self.reboot.as_ref().is_some_and(|mark| mark.is_for(package, updated)) {
                return end(HistoryOutcome::RebootRequired, None, msg!(ResultSystemReboot), msg!(NextRestartPc));
            }
            let mut reason = msg!(ResultVersionConfirmed);
            if kept > 0 {
                reason = msg!(ResultConfigKept, summary = reason, count = kept);
            }
            return SystemEnd { outcome: HistoryOutcome::Succeeded, state: None, code: None, reason, next: None, network: false };
        }
        let outcome = match (self.done.no_root, changed) {
            (Some(NoRoot::Declined), _) => HistoryOutcome::UserCancelled,
            (_, true) => HistoryOutcome::NeedsVerification,
            (_, false) => HistoryOutcome::Failed,
        };
        if self.done.succeeded() {
            return end(outcome, state, msg!(ResultSystemUnchanged, manager = manager), msg!(NextRefreshList));
        }
        let problem = system::explain(self.manager, self.done);
        SystemEnd { outcome, state, code: problem.code, reason: problem.reason, next: Some(problem.next), network: problem.network }
    }
}

/// 받아서 확인한 `.deb`를 apt로 설치한다. 설치된 패키지의 새 버전이 아니면 설치하지 않는다.
#[allow(clippy::too_many_arguments)]
async fn run_deb_update<F>(
    rec: &Recorder,
    item: &UpdatePlanItem,
    app: &AppEntry,
    dl: &DownloadResult,
    runtime: &UpdateRuntime,
    options: &UpdateExecuteOptions,
    cancel: &AtomicBool,
    emit: &F,
) -> UpdateItemResult
where
    F: Fn(&str, bool, u64, Option<u64>, Message) + Sync,
{
    let (runner, sha256) = (runtime.system(), dl.sha256.as_str());
    let finish = |outcome, version, code, reason: Message, next: Option<Message>, kept| {
        let name = item.selected_asset.as_ref().map(|a| a.name.clone());
        make_result(item, outcome, version, code, reason, next, name, Some(sha256.to_string()), SignerComparison::Skipped, None, kept)
    };
    let failed = |code, reason, next| finish(HistoryOutcome::Failed, None, code, reason, Some(next), Vec::new());
    let Some(package) = &app.system_package else {
        return failed(None, msg!(ResultAppMissing), msg!(NextRefreshList));
    };
    let Ok(before) = detect::system::read_installed(&runner.tools, SystemManager::Apt).await else {
        return failed(None, msg!(SystemListFailed, manager = "apt"), msg!(NextRefreshList));
    };
    let Some(installed) = before.iter().find(|i| i.is(package)).filter(|i| i.version == item.from_version) else {
        return failed(Some(BlockCode::PlanDrifted), msg!(ResultPlanDrifted), msg!(NextRefreshList));
    };
    // apt는 다른 폴더에서 실행되고, 경로가 아니면 저장소의 패키지 이름으로 읽는다.
    let deb = match std::path::absolute(&dl.file_path) {
        Ok(file) => system::read_deb(&runner.tools, &file).await.map(|deb| (file, deb)),
        Err(_) => None,
    };
    let native = runner.tools.read("dpkg", &["--print-architecture"]).await;
    let (Some((file, deb)), Ok(native)) = (deb, native) else {
        return failed(None, msg!(ResultDebUnreadable), msg!(NextOpenReleasePage));
    };
    if let Some(reason) = system::deb_mismatch(&deb, package, installed.version.as_deref().unwrap_or_default(), native.trim()) {
        return failed(Some(BlockCode::UnsupportedAssetFormat), reason, msg!(NextOpenReleasePage));
    }
    let action = system::apt_file_action(&file);
    let others = match accept_simulation(&runner, &action, &[&package.name]) {
        Ok(others) => others,
        Err(reason) => return failed(Some(BlockCode::SystemConflict), reason, msg!(NextUpdateInTerminal)),
    };
    if !others.is_empty() && !options.allow_system_changes {
        let reason = msg!(ResultSystemChanges, packages = describe_changes(&others));
        return failed(Some(BlockCode::SystemChanges), reason, msg!(NextAllowSystemChanges));
    }
    // 인증을 기다리는 동안 바뀌는 것까지는 막지 못한다. 그러려면 관리자 권한으로 파일을 옮기는 인증이 한 번 더 필요하다.
    if verify::compute_file_sha256(&file).ok().as_deref() != Some(sha256) {
        return failed(None, msg!(ResultDebChanged), msg!(NextRecreatePlan));
    }
    // 화면은 적용하기 직전까지 취소할 수 있다고 알린다. 패키지를 읽고 모의 실행하는 동안 취소했을 수 있다.
    if cancel.load(Ordering::Relaxed) {
        return finish(HistoryOutcome::UserCancelled, None, Some(BlockCode::UserCancelled), msg!(ResultCancelledBeforeApply), None, Vec::new());
    }
    emit("apply", false, 0, None, msg!(ProgressSystemRun, manager = "apt", name = &package.name));
    let reboot_before = system::reboot_mark(&runner.tools);
    let args = system::apt_command(others.iter().all(|c| c.to.is_some()), &action);
    let done = match runner.run("apt-get", &args, true, &item.app_id, rec).await {
        Ok(done) => done,
        Err(e) => return failed(None, e, msg!(NextSystemRetry, manager = "apt")),
    };
    emit("post_verify", false, 0, None, msg!(ProgressPostVerify));
    let after = detect::system::read_installed(&runner.tools, SystemManager::Apt).await;
    let run = SystemRun::new(SystemManager::Apt, &done, &before, after, reboot_before, &runner);
    let version = run.find(package).and_then(|now| now.version.clone());
    let kept = system::kept_config_files(&done.stdout);
    let is_new = |now: &Installed| now.version.as_deref() == Some(deb.version.as_str());
    let end = run.conclude(package, &[package], version != item.from_version, is_new, kept.len());
    UpdateItemResult {
        install_state: end.state,
        state_basis: end.state.map(|_| StateBasis::SystemPackageList),
        exit_code: done.exit_code,
        network_failed: end.network,
        ..finish(end.outcome, version, end.code, run.with_removed(end.reason, &[package]), end.next, preserved(kept))
    }
}

async fn run_tool_update<F>(
    paths: &AppPaths,
    rec: &Recorder,
    config: &AppConfig,
    item: &UpdatePlanItem,
    app: &AppEntry,
    emit: &F,
) -> UpdateItemResult
where
    F: Fn(&str, bool, u64, Option<u64>, Message) + Sync,
{
    let finish = |outcome, version, reason: Message, next: Option<Message>, backup_id| {
        make_result(
            item,
            outcome,
            version,
            None,
            reason,
            next,
            item.command.clone(),
            None,
            SignerComparison::Skipped,
            backup_id,
            Vec::new(),
        )
    };
    let failed = |reason, next| finish(HistoryOutcome::Failed, None, reason, Some(next), None);
    let (Some(pkg), Some(target), Some(from)) = (&app.package, &item.to_version, &item.from_version) else {
        return failed(msg!(ResultToolMissing), msg!(NextRefreshList));
    };
    // 목록을 만든 뒤 터미널에서 바꿨을 수 있으므로 실행 직전에 다시 읽는다.
    match tool::read_installed(app).await {
        Err(e) => return failed(e, msg!(NextRefreshList)),
        Ok(None) => return failed(msg!(ResultToolMissing), msg!(NextRefreshList)),
        Ok(Some(now)) => {
            if now.version.as_ref() != Some(from)
                || !now.info.origin.is_public()
                || now.info.command_parts != pkg.command_parts
            {
                return failed(msg!(ResultToolChanged), msg!(NextRefreshList));
            }
        }
    }

    let manager = tool::manager_name(pkg.manager);
    emit(
        "apply",
        false,
        0,
        None,
        msg!(ProgressToolRun, manager = manager, name = &pkg.name, version = target),
    );
    let run = match tool::install_version(app, pkg, target, rec).await {
        Ok(run) => run,
        Err(e) => return failed(e, msg!(NextToolRetry)),
    };
    let exit_code = run.exit_code.map_or("-".to_string(), |c| c.to_string());
    let Some(installed) = run.installed_version else {
        return UpdateItemResult {
            install_state: Some(InstallState::Removed),
            state_basis: Some(StateBasis::ToolList),
            exit_code: run.exit_code,
            reinstall_command: item.command.clone(),
            ..failed(
                msg!(ResultToolGone, exit_code = exit_code, detail = run.error_detail),
                msg!(NextReinstallCommand),
            )
        };
    };
    let changed = &installed != from;
    let backup_id = (changed && config.keep_backups)
        .then(|| {
            let reinstall = tool::ToolReinstall {
                manager: pkg.manager,
                name: pkg.name.clone(),
                version: from.clone(),
                updated_to: installed.clone(),
            };
            let record = backup::create_reinstall_record(&paths.backups_dir(), app, reinstall).ok()?;
            let _ = stored_backups::prune(&paths.backups_dir(), config.backup_max_count, config.backup_max_mb);
            Some(record.backup_id)
        })
        .flatten();
    if run.exit_code == Some(0) && &installed == target {
        return finish(HistoryOutcome::Succeeded, Some(installed), msg!(ResultVersionConfirmed), None, backup_id);
    }
    let outcome = if changed {
        HistoryOutcome::NeedsVerification
    } else {
        HistoryOutcome::Failed
    };
    let state = if changed { InstallState::Changed } else { InstallState::Kept };
    let reason = msg!(ResultToolFailed, exit_code = exit_code, installed = &installed, detail = run.error_detail);
    UpdateItemResult {
        install_state: Some(state),
        state_basis: Some(StateBasis::ToolList),
        exit_code: run.exit_code,
        ..finish(outcome, Some(installed), reason, Some(msg!(NextToolRetry)), backup_id)
    }
}

#[allow(clippy::too_many_arguments)]
/// 이전에 확인한 결과로 만든 계획이면 winget에 지금도 같은 새 버전이 있는지 묻는다. 실행하면 안 되는 이유를 돌려준다.
async fn verify_earlier_winget(
    app: &AppEntry,
    target: Option<&str>,
    runtime: &UpdateRuntime,
) -> Option<(Option<BlockCode>, Message, Message)> {
    let info = app.winget.as_ref().filter(|w| w.lookup_failed)?;
    match winget::query_installed_id_twice(&runtime.winget_exe(), &info.package_id, info.source.as_deref()).await {
        Ok(found) if found.iter().any(|e| e.available_version.is_some() && e.available_version.as_deref() == target) => None,
        Ok(_) => Some((Some(BlockCode::PlanDrifted), msg!(ResultPlanDrifted), msg!(NextRecreatePlan))),
        Err(e) => Some((None, msg!(ResultEarlierWingetUnverified, detail = e), msg!(NextRefreshList))),
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_winget_update<F>(
    paths: &AppPaths,
    rec: &Arc<Recorder>,
    item: &UpdatePlanItem,
    scope: &RunningScope<'_>,
    known_entries: &HashSet<String>,
    cancel: &AtomicBool,
    options: &UpdateExecuteOptions,
    runtime: &UpdateRuntime,
    send: &F,
) -> UpdateItemResult
where
    F: Fn(&str, bool, u64, Option<u64>, Option<&Reading>, Message) + Sync,
{
    let result = |outcome, block_code, reason, next| {
        make_result(
            item,
            outcome,
            None,
            block_code,
            reason,
            next,
            item.winget_id.clone().filter(|id| !id.is_empty()),
            None,
            SignerComparison::Skipped,
            None,
            Vec::new(),
        )
    };
    let Some(pkg_id) = item.winget_id.as_deref().filter(|s| !s.is_empty()) else {
        return result(HistoryOutcome::Failed, None, msg!(ResultWingetIdMissing), Some(msg!(NextRefreshList)));
    };
    send("prepare", false, 0, None, None, msg!(ProgressWingetPrepare, package_id = pkg_id));
    let mut cmd = Command::new(runtime.winget_exe());
    cmd.args(["upgrade", "--id", pkg_id, "--exact"]);
    if let Some(src) = item.winget_source.as_deref() {
        cmd.args(["--source", src]);
    }
    if let Some(target_ver) = item
        .to_version
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty() && !v.eq_ignore_ascii_case("unknown"))
    {
        // 계획에 표시된 버전을 고정해 실행 시점의 임의 최신 버전 설치를 방지한다.
        cmd.args(["--version", target_ver]);
    }
    if let Some(scope) = item.scope_argument.as_deref() {
        cmd.args(["--scope", scope]);
    }
    if let Some(change) = item.locale_change.as_ref().filter(|_| options.allow_locale_change) {
        cmd.args(["--locale", &change.new]);
    }
    // 계획에서 바뀐 파일로 표시해 확인받은 항목에만 붙인다. 이 옵션은 winget의 다른 확인도 건너뛴다.
    if options.allow_overwrite_modified && item.modified_portable.is_some() {
        cmd.arg("--force");
    }
    cmd.args([
        "--accept-package-agreements",
        "--accept-source-agreements",
        "--disable-interactivity",
        // 설치 파일의 종료 코드를 읽을 수 있도록 출력 언어를 고정한다.
        "--output-locale",
        "en-US",
    ]);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let args: Vec<String> = cmd.as_std().get_args().map(|a| a.to_string_lossy().into_owned()).collect();
    let log_dir = runtime.winget_log_dir.clone().or_else(|| winget_log::system_dir().filter(|_| runtime.winget_exe.is_none()));
    let logs = winget_log::Before::read(log_dir);
    let started = Instant::now();
    let mut watch = RunWatch::start(scope, known_entries, runtime, rec);
    let mut winget = WingetWatch::new(&logs, pkg_id, runtime.read_transfer.clone(), runtime.slow_after);
    let mut received = Received::default();
    let mut told = Some(("prepare", received, None));
    let mut follow = |output: &str| {
        let reading = winget.read(output);
        received = reading.received.unwrap_or(received);
        // 화면의 문장이 1초마다 바뀌지 않게 5초 단위로 알린다.
        let stalled = reading.stalled.map(|s| s.as_secs() / 5 * 5);
        let (stage, message) = match &reading.step {
            Some(Step::Downloading(_)) => ("download", match stalled {
                Some(seconds) => msg!(ProgressWingetDownloadSlow, package_id = pkg_id, seconds = seconds as usize),
                None => msg!(ProgressWingetDownload, package_id = pkg_id),
            }),
            Some(Step::Preparing) => ("prepare", msg!(ProgressWingetPrepare, package_id = pkg_id)),
            None if started.elapsed() < WINGET_STEP_LIMIT => ("prepare", msg!(ProgressWingetPrepare, package_id = pkg_id)),
            Some(Step::Installing) | None => ("apply", msg!(ProgressWingetRun, package_id = pkg_id)),
        };
        if told.replace((stage, received, stalled)) != Some((stage, received, stalled)) {
            send(stage, reading.can_cancel(), received.bytes, received.total, Some(&reading), message);
        }
        cancel.load(Ordering::Relaxed) && reading.can_cancel()
    };
    let (code, output, stopped) = match run_watched(cmd, &mut watch.processes, &mut follow).await {
        Ok(done) => {
            // 마지막으로 읽은 뒤에 적힌 단계까지 알린다.
            if !done.2 {
                follow(&done.1);
            }
            done
        }
        Err(e) => {
            return result(
                HistoryOutcome::Failed,
                None,
                msg!(WingetRunFailed, detail = e),
                Some(msg!(NextCheckWinget)),
            );
        }
    };
    let hex = format!("{:08X}", code as u32);
    let failed = |block, reason, next| result(HistoryOutcome::Failed, block, reason, Some(next));
    let kind = sys::classify_winget_exit_code(code);
    let installer_exit_code = winget_code::installer_exit_code(&output);
    let log_name = format!("{}-{}", rec.run_id, app_file_name(pkg_id));
    let save_log = || logs.save_excerpt(paths, rec.log.redactor(), &log_name, "upgrade", pkg_id);
    let winget_log = if code == 0 { None } else { save_log() };
    rec.log.write(&Event::Command {
        app_id: &item.app_id,
        program: "winget",
        args: &args,
        exit_code: (!stopped).then_some(code),
        elapsed_ms: started.elapsed().as_millis() as u64,
        installer_exit_code: installer_exit_code.as_deref(),
        winget_log: winget_log.as_deref(),
    });
    // 성공했을 때의 출력에는 이 줄이 없다.
    let installer_exit = installer_exit_code.as_deref().and_then(|c| c.parse::<i32>().ok());
    let installer_failed = |code: i32| installer_exit == Some(code);
    let declined = || {
        result(
            HistoryOutcome::UserCancelled,
            Some(BlockCode::ElevationDeclined),
            msg!(ResultElevationDeclined),
            Some(msg!(NextApproveAdmin)),
        )
    };
    let antivirus = [Some(code), installer_exit].into_iter().flatten().find(|c| winget_code::is_antivirus_block(*c));
    let attempt = match kind {
        _ if stopped => result(HistoryOutcome::UserCancelled, Some(BlockCode::UserCancelled), msg!(ResultDownloadCancelled), None),
        _ if let Some(code) = antivirus => failed(
            Some(BlockCode::AntivirusBlocked),
            msg!(ResultAntivirusBlocked, code = winget_code::display(code)),
            msg!(NextCheckAntivirus),
        ),
        WingetExitKind::Success => result(
            HistoryOutcome::NeedsVerification,
            None,
            msg!(ResultVersionNotConfirmed),
            Some(msg!(NextCheckVersionManually)),
        ),
        WingetExitKind::RebootRequiredToFinish => result(
            HistoryOutcome::RebootRequired,
            None,
            msg!(ResultRebootToFinishCode, code = hex),
            Some(msg!(NextRestartPc)),
        ),
        WingetExitKind::UserCancelled if matches!(code as u32, 0x8007_04C7 | 1223) => declined(),
        _ if installer_failed(sys::ELEVATION_DECLINED) => declined(),
        _ if let Some(code) = installer_exit.filter(|c| sys::is_elevation_missing_code(*c)) => failed(
            Some(BlockCode::ElevationMissing),
            msg!(ResultElevationMissing, exit_code = code),
            msg!(NextRunAsAdminOrOwnUpdater),
        ),
        WingetExitKind::Other(raw) if matches!(raw as u32, 0x8A15_0019 | 0x8007_0005) => {
            let (reason, next) = winget_code::explain(raw).unwrap_or_else(|| (msg!(WingetAdminRequired), msg!(NextCheckPermission)));
            failed(Some(BlockCode::ElevationMissing), msg!(ResultWingetExplained, reason = reason, code = hex), next)
        }
        WingetExitKind::UserCancelled => result(
            HistoryOutcome::UserCancelled,
            Some(BlockCode::UserCancelled),
            msg!(ResultCancelledPermission),
            None,
        ),
        WingetExitKind::RebootRequiredForInstall => failed(
            Some(BlockCode::RebootRequiredBeforeInstall),
            msg!(ResultRebootBeforeInstall),
            msg!(NextRebootAndRetry),
        ),
        WingetExitKind::InUse => failed(
            Some(BlockCode::WingetInUse),
            msg!(ResultInUse, code = hex),
            msg!(NextCloseAllAndRetry),
        ),
        WingetExitKind::InstallInProgress => failed(
            Some(BlockCode::WingetInstallInProgress),
            msg!(ResultInstallInProgress),
            msg!(NextWaitInstall),
        ),
        WingetExitKind::AdminContextProhibited => failed(
            Some(BlockCode::AdminContextProhibited),
            msg!(ResultAdminRefused, code = hex),
            msg!(NextReopenNormal),
        ),
        WingetExitKind::InstallerTypeMismatch => failed(
            Some(BlockCode::WingetInstallerTypeMismatch),
            msg!(ResultInstallerTypeMismatch),
            msg!(NextUpdateManually),
        ),
        WingetExitKind::Other(raw_code) => match winget_code::explain(raw_code) {
            // 설치된 언어를 미리 알 수 없었던 때이다. 언어가 정해진 설치 파일만 있으면 그것이 원인일 수 있다.
            Some((reason, _)) if raw_code as u32 == 0x8A15_0010 && item.locale_change.is_none() && only_locales(scope.app).is_some() => {
                let locales = only_locales(scope.app).unwrap_or_default();
                let reason = msg!(WingetMaybeOtherLanguage, reason = reason, locales = locales);
                failed(None, msg!(ResultWingetExplained, reason = reason, code = hex), msg!(NextUseOwnUpdater))
            }
            Some((reason, next)) => {
                let reason = match &installer_exit_code {
                    Some(installer) => {
                        msg!(ResultWingetExplainedInstaller, reason = reason, installer_code = installer, code = hex)
                    }
                    None => msg!(ResultWingetExplained, reason = reason, code = hex),
                };
                failed(None, reason, next)
            }
            None => failed(
                None,
                msg!(ResultWingetFailed, exit_code = raw_code, code = hex),
                msg!(NextUnknownCode),
            ),
        },
    };

    let emit = |stage: &str, cancellable: bool, _: u64, _: Option<u64>, message: Message| {
        send(stage, cancellable, received.bytes, received.total, None, message);
    };
    emit("post_verify", false, 0, None, msg!(ProgressPostVerify));
    let ended_well = matches!(kind, WingetExitKind::Success) && !stopped;
    let attempt = UpdateItemResult {
        exit_code: (!stopped).then_some(code),
        installer_exit_code,
        network_failed: winget_code::is_network_failure(code),
        winget_log,
        ..attempt
    };
    let settled = settle(item, scope.app, known_entries, runtime, &mut watch, ended_well, &emit).await;
    let separate = match watch.entries_before.as_ref().zip(item.to_version.as_deref()) {
        Some((before, target)) if ended_well && !settled.still_running && !reached_target(item, settled.probe.version()) => {
            let associated = logs.text("upgrade", pkg_id).and_then(|text| winget_log::associated_entry(&text));
            let ran = Ran { app: scope.app, package_id: pkg_id, target, before, associated: associated.as_ref() };
            let after = runtime.registry();
            match ran.in_registry(&after) {
                Some(found) => Some(found),
                None => winget::query_installed_id_with(&runtime.winget_exe(), pkg_id, item.winget_source.as_deref())
                    .await
                    .ok()
                    .and_then(|listed| ran.in_store_packages(&listed, &after)),
            }
        }
        _ => None,
    };
    let concluded = match separate {
        Some(found) => installed_separately(attempt, settled.basis, found),
        None => conclude(item, scope.app, attempt, settled, watch.program_dir.as_deref()),
    };
    let concluded = match concluded.outcome {
        HistoryOutcome::Failed => {
            let found = failure::explain(installer_exit, &logs.installer_texts(pkg_id), rec.log.redactor());
            failure::apply(concluded, found)
        }
        _ => concluded,
    };
    let winget_log = match concluded.outcome {
        // 설치는 끝났다는데 버전을 확인하지 못했을 때도 winget이 무엇을 했는지 남긴다.
        HistoryOutcome::NeedsVerification => concluded.winget_log.clone().or_else(save_log),
        _ => concluded.winget_log.clone(),
    };
    UpdateItemResult { scope_change: watch.scope_change(scope.app, runtime), winget_log, ..concluded }
}

/// 새 버전이 다른 항목으로 설치된 것을 확인한 결과. 기존 항목이 남아 있으면 사용자가 지우도록 안내한다.
fn installed_separately(attempt: UpdateItemResult, basis: StateBasis, found: SeparateInstall) -> UpdateItemResult {
    let reason = msg!(ResultInstalledSeparately, name = &found.name, version = found.version.as_deref().unwrap_or("-"));
    let (next_action, next_action_i18n) = sentence(found.previous_remains.then(|| msg!(NextRemoveOldVersion, name = &attempt.app_name)));
    UpdateItemResult {
        outcome: HistoryOutcome::Succeeded,
        state_basis: Some(basis),
        verified_version: found.version.clone(),
        block_code: None,
        reason: reason.to_string(),
        reason_i18n: Some(reason),
        next_action,
        next_action_i18n,
        separate_install: Some(found),
        ..attempt
    }
}

/// 새 버전의 설치 파일에 모두 언어가 정해져 있으면 그 언어들
fn only_locales(app: &AppEntry) -> Option<String> {
    let locales = &app.winget.as_ref()?.installer_locales;
    (!locales.is_empty() && locales.iter().all(|l| !l.is_empty())).then(|| locales.join(", "))
}

/// 명령을 실행하는 동안 하위 프로세스를 추적하고, 명령이 끝나면 종료 코드와 출력을 돌려준다.
/// 하위 프로세스가 출력 연결을 물려받을 수 있으므로 출력이 닫히기를 끝까지 기다리지 않는다.
/// `on_tick`은 지금까지의 출력을 받고, 참을 돌려주면 명령과 하위 프로세스를 끝낸다. 끝냈는지를 함께 돌려준다.
async fn run_watched(
    mut cmd: Command,
    watch: &mut ProcessWatch,
    on_tick: &mut (dyn FnMut(&str) -> bool + Send),
) -> std::io::Result<(i32, String, bool)> {
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    if let Some(pid) = child.id() {
        watch.add_root(pid);
    }
    let stdout = child.stdout.take();
    let output: Arc<Mutex<Vec<u8>>> = Arc::default();
    let so_far = || String::from_utf8_lossy(&output.lock().unwrap_or_else(|e| e.into_inner())).into_owned();
    let into = output.clone();
    let read = tokio::spawn(async move {
        if let Some(mut stdout) = stdout {
            let mut chunk = [0u8; 4096];
            // 2초 동안 새 출력이 없고 명령이 끝났으면 호출한 쪽이 이 작업을 버린다.
            while let Ok(n) = stdout.read(&mut chunk).await {
                if n == 0 {
                    break;
                }
                into.lock().unwrap_or_else(|e| e.into_inner()).extend_from_slice(&chunk[..n]);
            }
        }
    });
    let mut stopped = false;
    let status = loop {
        tokio::select! {
            status = child.wait() => break status?,
            () = tokio::time::sleep(WATCH_POLL) => {
                watch.refresh();
                if !stopped && on_tick(&so_far()) {
                    stopped = true;
                    // 이미 끝났으면 위에서 종료 코드를 읽는다.
                    let _ = child.start_kill();
                    watch.terminate();
                }
            }
        }
    };
    let _ = tokio::time::timeout(Duration::from_secs(2), read).await;
    Ok((status.code().unwrap_or(-1), so_far(), stopped))
}

#[allow(clippy::too_many_arguments)]
/// 계획에 적은 번호의 배포 파일이 지워졌거나 달라졌는지 확인한다. 저장소나 파일을 지우고 같은 이름으로 다시 올린 것을 받지 않는다.
/// GitHub의 요청 한도를 넘었거나 응답이 없으면 막지 않는다. 받은 파일의 해시는 어느 때나 계획과 대조한다.
pub(crate) async fn is_asset_replaced(runtime: &UpdateRuntime, full_name: &str, id: u64, asset: &AssetChoice) -> bool {
    let Some(client) = runtime.github() else { return false };
    let Ok(found) = client.asset_by_id(full_name, id).await else { return false };
    !found.is_some_and(|now| {
        now.name == asset.name
            && now.size == asset.size
            && (asset.digest.is_none() || asset::parse_sha256_digest(now.digest.as_deref()) == asset.digest)
    })
}

async fn run_github_update<F>(
    paths: &AppPaths,
    rec: &Arc<Recorder>,
    item: &UpdatePlanItem,
    scope: &RunningScope<'_>,
    known_entries: &HashSet<String>,
    cancel: Arc<AtomicBool>,
    options: &UpdateExecuteOptions,
    runtime: &UpdateRuntime,
    emit: &F,
    resumed_from: &AtomicU64,
) -> UpdateItemResult
where
    F: Fn(&str, bool, u64, Option<u64>, Message) + Sync,
{
    let (app, config) = (scope.app, scope.config);
    let Some(sel) = &item.selected_asset else {
        return make_result(
            item,
            HistoryOutcome::Failed,
            None,
            Some(BlockCode::NoExecutableAsset),
            msg!(ResultNoAssetToDownload),
            Some(msg!(NextOpenReleasePage)),
            None,
            None,
            SignerComparison::Skipped,
            None,
            Vec::new(),
        );
    };

    let running_as_admin = runtime.running_as_admin();
    if let Some(short) =
        space::shortage(item, &staging::parent(paths, running_as_admin), &[], &|path| runtime.free_disk(path))
    {
        let mb = |bytes: u64| (bytes / (1024 * 1024)) as usize;
        return make_result(
            item,
            HistoryOutcome::Failed,
            None,
            Some(BlockCode::DiskSpaceLow),
            msg!(
                ResultDiskSpaceLow,
                drive = short.drive,
                required_mb = mb(short.needed_bytes) + 1,
                free_mb = mb(short.free_bytes)
            ),
            Some(msg!(NextCheckDisk)),
            Some(sel.name.clone()),
            None,
            SignerComparison::Skipped,
            None,
            Vec::new(),
        );
    }

    let staging = match Staging::create(paths, &item.app_id, running_as_admin, runtime.make_protected.as_ref()) {
        Ok(staging) => staging,
        Err(e) => {
            return make_result(
                item,
                HistoryOutcome::Failed,
                None,
                None,
                msg!(TempFolderFailed, detail = e),
                Some(msg!(NextCheckDisk)),
                Some(sel.name.clone()),
                None,
                SignerComparison::Skipped,
                None,
                Vec::new(),
            );
        }
    };
    let staging_root = staging.path().to_path_buf();
    let download_path = staging_root.join(&sel.name);

    if let (Some(id), Some(link)) = (item.asset_id, &app.github)
        && is_asset_replaced(runtime, &link.full_name, id, sel).await
    {
        return make_result(
            item,
            HistoryOutcome::Failed,
            None,
            Some(BlockCode::PlanDrifted),
            msg!(InstallAssetReplaced, file = &sel.name),
            Some(msg!(NextRecreatePlan)),
            Some(sel.name.clone()),
            None,
            SignerComparison::Skipped,
            None,
            Vec::new(),
        );
    }

    emit(
        "download",
        true,
        0,
        Some(sel.size),
        msg!(ProgressDownload, file = &sel.name),
    );
    let received = AtomicU64::new(0);
    let (retries, resumed) = (AtomicU64::new(0), AtomicU64::new(0));
    let started = Instant::now();
    let on_event = |event: DownloadEvent| match event {
        DownloadEvent::Progress { bytes, total } => {
            received.store(bytes, Ordering::Relaxed);
            emit("download", true, bytes, total, msg!(ProgressDownload, file = &sel.name));
        }
        DownloadEvent::Retry { attempt, max, wait, resumable, failure } => {
            retries.store(u64::from(attempt), Ordering::Relaxed);
            let kept = if resumable { received.load(Ordering::Relaxed) } else { 0 };
            let message = msg!(
                ProgressDownloadRetry,
                file = &sel.name,
                seconds = wait.as_secs().max(1) as usize,
                attempt = attempt as usize,
                max = max as usize,
                reason = failure.message
            );
            emit("download", true, kept, Some(sel.size), message);
        }
        DownloadEvent::Resumed { from, earlier_run } => {
            resumed.fetch_add(1, Ordering::Relaxed);
            if earlier_run {
                resumed_from.store(from, Ordering::Relaxed);
            }
        }
    };
    // 관리자 권한이면 일반 권한의 프로그램이 바꿀 수 있는 폴더의 내용을 이어 쓰지 않는다.
    let store = (!running_as_admin).then(|| ResumeStore::new(paths));
    let downloaded = download::download_resumable(
        &sel.download_url,
        &download_path,
        runtime.allow_insecure_localhost,
        cancel.clone(),
        &runtime.download,
        Some(&on_event),
        store.as_ref(),
        item.verification.expected_sha256.as_deref(),
    )
    .await;
    rec.log.write(&Event::Download {
        app_id: &item.app_id,
        file: &sel.name,
        url: &sel.download_url,
        bytes: downloaded.as_ref().map_or_else(|_| received.load(Ordering::Relaxed), |d| d.bytes),
        elapsed_ms: started.elapsed().as_millis() as u64,
        retries: retries.load(Ordering::Relaxed) as u32,
        resumed: resumed.load(Ordering::Relaxed) as u32,
        failure: downloaded.as_ref().err().map(|f| &f.message),
    });
    let dl = match downloaded {
        Ok(d) => d,
        Err(failure) => {
            let cancelled = failure.kind == FailureKind::Cancelled;
            let _ = fs::remove_dir_all(&staging_root);
            let next = match failure.kind {
                FailureKind::Http(404 | 410) => msg!(NextRefreshList),
                FailureKind::Disk => msg!(NextCheckDisk),
                _ => msg!(NextCheckNetwork),
            };
            return UpdateItemResult {
                network_failed: failure.kind == FailureKind::Network,
                ..make_result(
                    item,
                    if cancelled {
                        HistoryOutcome::UserCancelled
                    } else {
                        HistoryOutcome::Failed
                    },
                    None,
                    cancelled.then_some(BlockCode::UserCancelled),
                    failure.message,
                    (!cancelled).then_some(next),
                    Some(sel.name.clone()),
                    None,
                    SignerComparison::Skipped,
                    None,
                    Vec::new(),
                )
            };
        }
    };

    emit(
        "verify",
        true,
        dl.bytes,
        Some(dl.bytes),
        msg!(ProgressVerify),
    );
    if let Some(expected) = item.verification.expected_sha256.as_deref()
        && let Err(e) = verify::verify_sha256_or_delete(&dl.file_path, &dl.sha256, expected)
    {
        let _ = fs::remove_dir_all(&staging_root);
        return make_result(
            item,
            HistoryOutcome::Failed,
            None,
            None,
            e.message(),
            Some(msg!(NextMaybeTampered)),
            Some(sel.name.clone()),
            Some(dl.sha256),
            SignerComparison::Skipped,
            None,
            Vec::new(),
        );
    }

    // 해시는 받은 ZIP으로, 서명은 그 안에서 꺼내 실제로 실행할 파일로 확인한다.
    let to_check = if sel.kind == AssetKind::InstallerZip {
        let limits = runtime.zip_limits.clone().unwrap_or_default();
        installer_zip::extract(&dl.file_path, &staging_root.join("installer"), &limits)
    } else {
        Ok(dl.file_path.clone())
    };
    let to_check = match to_check {
        Ok(file) => file,
        Err(e) => {
            let _ = fs::remove_dir_all(&staging_root);
            return make_result(
                item,
                HistoryOutcome::Failed,
                None,
                Some(BlockCode::UnsupportedAssetFormat),
                e.message(),
                Some(msg!(NextInstallFromReleasePage)),
                Some(sel.name.clone()),
                Some(dl.sha256),
                SignerComparison::Skipped,
                None,
                Vec::new(),
            );
        }
    };
    let mut signer_cmp = verify::compare_signers(app.executable_path.as_deref().map(Path::new), &to_check);
    rec.log.write(&Event::Verified {
        app_id: &item.app_id,
        sha256: &dl.sha256,
        expected_sha256: item.verification.expected_sha256.as_deref(),
        signer: &serde_json::to_value(&signer_cmp).unwrap_or_default(),
    });
    if matches!(
        signer_cmp,
        SignerComparison::Mismatch { .. } | SignerComparison::UnsignedNew { .. }
    ) {
        let _ = fs::remove_file(&dl.file_path);
        let _ = fs::remove_dir_all(&staging_root);
        return make_result(
            item,
            HistoryOutcome::Failed,
            None,
            None,
            msg!(ResultSignerChanged),
            Some(msg!(NextCheckSource)),
            Some(sel.name.clone()),
            Some(dl.sha256),
            signer_cmp,
            None,
            Vec::new(),
        );
    }

    if cancel.load(Ordering::Relaxed) {
        let _ = fs::remove_dir_all(&staging_root);
        return make_result(
            item,
            HistoryOutcome::UserCancelled,
            None,
            Some(BlockCode::UserCancelled),
            msg!(ResultCancelledBeforeApply),
            None,
            Some(sel.name.clone()),
            Some(dl.sha256),
            signer_cmp,
            None,
            Vec::new(),
        );
    }

    match item.method {
        UpdateMethod::GithubPortable => {
            let target_path = app
                .install_location
                .as_deref()
                .map(PathBuf::from)
                .or_else(|| app.executable_path.as_deref().map(PathBuf::from));
            let Some(target) = target_path else {
                let _ = fs::remove_dir_all(&staging_root);
                return make_result(
                    item,
                    HistoryOutcome::Failed,
                    None,
                    None,
                    msg!(ResultPortablePathUnknown),
                    Some(msg!(NextCheckLocation)),
                    Some(sel.name.clone()),
                    Some(dl.sha256),
                    signer_cmp,
                    None,
                    Vec::new(),
                );
            };

            let installed_exe_path = if target.is_file() {
                Some(target.clone())
            } else {
                app.executable_path.as_deref().map(PathBuf::from)
            };
            let artifact_verified = item.verification.kind != VerificationKind::None
                && item.verification.expected_sha256.is_some();

            let extract_dir = staging_root.join("extracted");
            let mut staged_main_exe_sha256: Option<String> = None;
            let effective_stage = if matches!(sel.kind, AssetKind::PortableZip | AssetKind::PortableTar) {
                let limits = runtime.zip_limits.clone().unwrap_or_default();
                let extracted = match extract_archive(sel.kind, &dl.file_path, &extract_dir, &limits) {
                    Ok(dir) => dir,
                    Err(e) => {
                        let _ = fs::remove_dir_all(&staging_root);
                        return make_result(
                            item,
                            HistoryOutcome::Failed,
                            None,
                            None,
                            e.message(),
                            Some(msg!(NextArchiveRejected)),
                            Some(sel.name.clone()),
                            Some(dl.sha256),
                            signer_cmp,
                            None,
                            Vec::new(),
                        );
                    }
                };

                let replacement_for_hash = if target.is_file() {
                    target
                        .file_name()
                        .and_then(|n| n.to_str())
                        .and_then(|n| backup::find_replacement_exe_in_dir(&extracted, n).ok())
                } else {
                    installed_exe_path.as_deref().and_then(|old_exe| {
                        old_exe
                            .strip_prefix(&target)
                            .ok()
                            .map(|r| extracted.join(r))
                            .filter(|p| p.is_file())
                    })
                };
                if let Some(ref repl) = replacement_for_hash {
                    staged_main_exe_sha256 = verify::compute_file_sha256(repl).ok();
                }

                // 압축을 푼 뒤 교체할 주 실행 파일의 서명자를 기존 실행 파일과 비교한다.
                if let Some(old_exe_str) = app.executable_path.as_deref() {
                    let old_exe_path = Path::new(old_exe_str);
                    if let Some(exe_name) = old_exe_path.file_name().and_then(|n| n.to_str()) {
                        let direct_rel = old_exe_path
                            .strip_prefix(&target)
                            .ok()
                            .map(|r| extracted.join(r))
                            .filter(|p| p.is_file());
                        let new_main_exe = direct_rel
                            .or_else(|| backup::find_replacement_exe_in_dir(&extracted, exe_name).ok());
                        if let Some(new_exe) = new_main_exe {
                            signer_cmp = verify::compare_signers(Some(old_exe_path), &new_exe);
                            if matches!(
                                signer_cmp,
                                SignerComparison::Mismatch { .. }
                                    | SignerComparison::UnsignedNew { .. }
                            ) {
                                let _ = fs::remove_dir_all(&staging_root);
                                return make_result(
                                    item,
                                    HistoryOutcome::Failed,
                                    None,
                                    None,
                                    msg!(ResultArchiveSignerChanged),
                                    Some(msg!(NextCheckSource)),
                                    Some(sel.name.clone()),
                                    Some(dl.sha256),
                                    signer_cmp,
                                    None,
                                    Vec::new(),
                                );
                            }
                        }
                    }
                }
                extracted
            } else {
                // 단일 실행 파일 자산은 기존 실행 파일 이름(경로)을 유지해 교체한다.
                let staged_rel = if target.is_file() {
                    target.file_name().map(PathBuf::from)
                } else if let Some(exe_str) = app.executable_path.as_deref() {
                    let exe_path = Path::new(exe_str);
                    exe_path
                        .strip_prefix(&target)
                        .ok()
                        .map(Path::to_path_buf)
                        .or_else(|| exe_path.file_name().map(PathBuf::from))
                } else {
                    None
                };
                let Some(rel_exe) = staged_rel else {
                    let _ = fs::remove_dir_all(&staging_root);
                    return make_result(
                        item,
                        HistoryOutcome::Failed,
                        None,
                        None,
                        msg!(ResultExeNameUnknown),
                        Some(msg!(NextCheckExeLocation)),
                        Some(sel.name.clone()),
                        Some(dl.sha256),
                        signer_cmp,
                        None,
                        Vec::new(),
                    );
                };
                let staged_exe = extract_dir.join(&rel_exe);
                if let Some(parent) = staged_exe.parent()
                    && let Err(e) = fs::create_dir_all(parent)
                {
                    let _ = fs::remove_dir_all(&staging_root);
                    return make_result(
                        item,
                        HistoryOutcome::Failed,
                        None,
                        None,
                        msg!(TempFolderFailed, detail = e),
                        None,
                        Some(sel.name.clone()),
                        Some(dl.sha256),
                        signer_cmp,
                        None,
                        Vec::new(),
                    );
                }
                if let Err(e) = fs::copy(&dl.file_path, &staged_exe) {
                    let _ = fs::remove_dir_all(&staging_root);
                    return make_result(
                        item,
                        HistoryOutcome::Failed,
                        None,
                        None,
                        msg!(FilePrepareFailed, detail = e),
                        None,
                        Some(sel.name.clone()),
                        Some(dl.sha256),
                        signer_cmp,
                        None,
                        Vec::new(),
                    );
                }
                staged_main_exe_sha256 = Some(dl.sha256.clone());
                extract_dir
            };
            // 이름만 보고 고른 파일이므로, 바꾸기 전에 내용이 이 PC용 프로그램인지 확인한다.
            #[cfg(not(windows))]
            if !replacement_of(&effective_stage, &target, installed_exe_path.as_deref()).is_some_and(|new| detect::program::runs_on_this_pc(&new)) {
                let _ = fs::remove_dir_all(&staging_root);
                return make_result(
                    item,
                    HistoryOutcome::Failed,
                    None,
                    Some(BlockCode::UnsupportedAssetFormat),
                    msg!(ResultNotForThisPc),
                    Some(msg!(NextOpenReleasePage)),
                    Some(sel.name.clone()),
                    Some(dl.sha256),
                    signer_cmp,
                    None,
                    Vec::new(),
                );
            }

            emit(
                "backup",
                true,
                dl.bytes,
                Some(dl.bytes),
                msg!(ProgressBackup),
            );
            let mut bk = match backup::create_portable_backup_with_space_check(
                &app.id,
                &app.name,
                app.installed_version_raw.as_deref(),
                &target,
                &paths.backups_dir(),
                runtime.mock_free_disk_bytes,
            ) {
                Ok(b) => b,
                Err(e) => {
                    let _ = fs::remove_dir_all(&staging_root);
                    return make_result(
                        item,
                        HistoryOutcome::Failed,
                        None,
                        None,
                        msg!(ResultBackupFailed, detail = e),
                        Some(msg!(NextCheckDisk)),
                        Some(sel.name.clone()),
                        Some(dl.sha256),
                        signer_cmp,
                        None,
                        Vec::new(),
                    );
                }
            };

            let portable_store = PortableVersionStore::new(paths.portable_versions_path());
            bk.executable_path = installed_exe_path
                .as_ref()
                .map(|p| p.to_string_lossy().to_string());
            bk.previous_applied_version = bk
                .executable_path
                .as_deref()
                .and_then(|p| portable_store.get(p));

            if cancel.load(Ordering::Relaxed) {
                let _ = backup::delete_backup_dir(&paths.backups_dir(), &bk);
                let _ = fs::remove_dir_all(&staging_root);
                return make_result(
                    item,
                    HistoryOutcome::UserCancelled,
                    None,
                    Some(BlockCode::UserCancelled),
                    msg!(ResultCancelledBeforeReplace),
                    None,
                    Some(sel.name.clone()),
                    Some(dl.sha256),
                    signer_cmp,
                    None,
                    Vec::new(),
                );
            }

            emit(
                "apply",
                false,
                dl.bytes,
                Some(dl.bytes),
                msg!(ProgressReplace),
            );
            let overlay_outcome = match backup::apply_portable_overlay_with_hooks(
                &effective_stage,
                &target,
                &mut bk,
                runtime.fail_portable_on_rel.as_deref(),
                runtime.fail_rollback_on_rel.as_deref(),
            ) {
                Ok(o) => o,
                Err(OverlayError::PrecheckFailed { cause }) => {
                    let _ = backup::delete_backup_dir(&paths.backups_dir(), &bk);
                    let _ = fs::remove_dir_all(&staging_root);
                    return make_result(
                        item,
                        HistoryOutcome::Failed,
                        None,
                        None,
                        msg!(ResultReplacePrecheckFailed, cause = cause),
                        Some(msg!(NextCheckAssetLayout)),
                        Some(sel.name.clone()),
                        Some(dl.sha256),
                        signer_cmp,
                        None,
                        Vec::new(),
                    );
                }
                Err(OverlayError::RolledBack { cause }) => {
                    let _ = backup::delete_backup_dir(&paths.backups_dir(), &bk);
                    let _ = fs::remove_dir_all(&staging_root);
                    return make_result(
                        item,
                        HistoryOutcome::Failed,
                        None,
                        None,
                        msg!(ReplaceRolledBack, cause = cause),
                        Some(msg!(NextCheckClosed)),
                        Some(sel.name.clone()),
                        Some(dl.sha256),
                        signer_cmp,
                        None,
                        Vec::new(),
                    );
                }
                Err(OverlayError::RollbackFailed {
                    cause,
                    rollback_error,
                    backup_dir,
                    target_path,
                }) => {
                    let _ = fs::remove_dir_all(&staging_root);
                    return make_result(
                        item,
                        HistoryOutcome::Failed,
                        None,
                        None,
                        msg!(ResultReplaceRestoreFailed, cause = cause, restore_error = rollback_error),
                        Some(msg!(NextRestoreManually, backup_path = backup_dir, target_path = target_path)),
                        Some(sel.name.clone()),
                        Some(dl.sha256),
                        signer_cmp,
                        Some(bk.backup_id),
                        Vec::new(),
                    );
                }
            };

            // 파일을 모두 바꾼 뒤에만 적는다. 바꾸다 꺼졌거나 복원하지 못한 백업은 표시가 없어 저절로 지워지지 않는다.
            // 이전 버전으로 바꾼 백업은 `sweep`이 설치된 버전이 실제로 바뀐 것을 확인한 뒤에 지운다.
            if !config.keep_backups {
                bk.delete_after = item.to_version.clone();
                // 저장하지 못하면 백업이 남을 뿐이고, 사용자가 목록에서 지울 수 있다.
                let _ = backup::save_backup_meta(&bk);
            }
            // 저장하지 못하면 다음 업데이트에서 없어진 파일을 알리지 못할 뿐이다.
            let leftover_files = if bk.is_single_file {
                Vec::new()
            } else {
                PlacedFilesStore::new(paths.placed_files_dir()).replace(&effective_stage, &bk).unwrap_or_default()
            };
            // 곧 지울 백업 때문에 사용자가 보관한 백업을 지우지 않는다.
            if config.keep_backups {
                let _ = stored_backups::prune(&paths.backups_dir(), config.backup_max_count, config.backup_max_mb);
            }
            let _ = fs::remove_dir_all(&staging_root);

            emit(
                "post_verify",
                false,
                dl.bytes,
                Some(dl.bytes),
                msg!(ProgressPostVerify),
            );
            let new_ver = match &runtime.mock_reprobed_version {
                Some(mock) => Some(mock.clone()),
                None => install_state::probe_portable(app).0.version().map(str::to_string),
            };
            let installed_has_pe_version = installed_exe_path
                .as_deref()
                .and_then(crate::detect::pe_version::read_pe_metadata)
                .and_then(|m| m.best_version())
                .is_some();
            let installed_exe_sha256 = installed_exe_path
                .as_deref()
                .and_then(|p| verify::compute_file_sha256(p).ok());
            let mut result = classify_portable_post_verify(
                item,
                new_ver,
                installed_has_pe_version,
                artifact_verified,
                staged_main_exe_sha256.as_deref(),
                installed_exe_sha256.as_deref(),
                Some(sel.name.clone()),
                Some(dl.sha256),
                signer_cmp,
                Some(bk.backup_id.clone()).filter(|_| config.keep_backups),
                overlay_outcome.preserved_config_files,
            );
            result.leftover_files = leftover_files;
            // 되돌리기는 백업을 보관할 때만 제공하지만, 확인하지 못한 이전 버전의 백업이 남아 있다는 것은 알린다.
            if !config.keep_backups && item.is_downgrade() && result.outcome != HistoryOutcome::Succeeded {
                result.backup_id = Some(bk.backup_id.clone());
            }
            if matches!(
                result.outcome,
                HistoryOutcome::Succeeded | HistoryOutcome::RebootRequired
            ) && let (Some(ver), Some(exe_path), Some(exe_sha)) = (
                result.verified_version.as_deref(),
                installed_exe_path.as_deref(),
                installed_exe_sha256.as_deref(),
            ) && let Err(e) = portable_store.upsert(AppliedPortableVersion {
                canonical_key: app.canonical_key.clone(),
                executable_path: exe_path.to_string_lossy().to_string(),
                version: ver.to_string(),
                exe_sha256: exe_sha.to_string(),
                applied_at: Utc::now().to_rfc3339(),
            }) {
                let warn = msg!(VersionRecordFailed, detail = e);
                (result.next_action, result.next_action_i18n) =
                    sentence(Some(match result.next_action_i18n.take() {
                        Some(prev) => msg!(NextWithWarning, action = prev, warning = warn),
                        None => warn,
                    }));
            }
            if !config.keep_backups {
                if result.outcome == HistoryOutcome::Succeeded {
                    stored_backups::discard(paths, &bk);
                } else if result.next_action_i18n.as_ref().is_some_and(|m| m.code == MessageCode::NextCheckFolderRollback) {
                    (result.next_action, result.next_action_i18n) = sentence(Some(msg!(NextCheckVersionManually)));
                }
            }
            result
        }
        UpdateMethod::GithubInstaller => {
            if !matches!(
                sel.kind,
                AssetKind::InstallerExe | AssetKind::InstallerMsi | AssetKind::PortableExe | AssetKind::InstallerZip
            ) {
                let _ = fs::remove_dir_all(&staging_root);
                return make_result(
                    item,
                    HistoryOutcome::Failed,
                    None,
                    Some(BlockCode::UnsupportedAssetFormat),
                    msg!(ResultFormatNotRunnable),
                    Some(msg!(NextInstallFromReleasePage)),
                    Some(sel.name.clone()),
                    Some(dl.sha256),
                    signer_cmp,
                    None,
                    Vec::new(),
                );
            }

            let installer = to_check;
            // Mark of the Web 유지
            let referrer = app
                .release
                .as_ref()
                .map(|r| r.html_url.as_str())
                .filter(|s| !s.is_empty())
                .unwrap_or(&dl.final_url);
            let _ = verify::write_zone_identifier(&installer, referrer, &dl.final_url);

            let tell_open = || emit("apply", false, dl.bytes, Some(dl.bytes), msg!(ProgressInstallerOpen));
            tell_open();

            let (started, began) = (Instant::now(), std::time::SystemTime::now());
            let mut watch = RunWatch::start(scope, known_entries, runtime, rec);
            // 받은 파일은 실행한 뒤 지우므로 버전을 미리 읽는다.
            let file_version = crate::detect::pe_version::read_pe_metadata(&installer)
                .and_then(|m| m.best_version())
                .map(|v| v.trim().to_string());
            let exec_outcome = if runtime.mock_prompt_cancelled {
                ShellExecOutcome::UserCancelled
            } else if let Some(override_cmd) = &runtime.mock_installer_command_override {
                let mut cmd = Command::new(override_cmd);
                cmd.arg(&installer);
                #[cfg(windows)]
                cmd.creation_flags(CREATE_NO_WINDOW);
                match run_watched(cmd, &mut watch.processes, &mut |_| false).await {
                    Ok((code, ..)) => ShellExecOutcome::Exited(code),
                    Err(e) => ShellExecOutcome::Failed(msg!(InstallerLaunchFailed, detail = e)),
                }
            } else {
                let is_msi = installer_zip::is_msi(&installer);
                let file_for_exec = if is_msi {
                    PathBuf::from("msiexec.exe")
                } else {
                    installer.clone()
                };
                // 실패하면 이유를 읽도록 로그를 남긴다. 임시 폴더와 함께 지워진다.
                let params_for_exec =
                    is_msi.then(|| format!("/i \"{}\" /L*V \"{}\"", installer.display(), staging_root.join(MSI_LOG).display()));
                let hidden = runtime.mock_shell_exec_show_hidden;
                let mut processes = std::mem::replace(&mut watch.processes, ProcessWatch::start(None));
                let (launched, mut on_launched) = tokio::sync::oneshot::channel();
                let run = tokio::task::spawn_blocking(move || {
                    let params = params_for_exec.as_deref();
                    let outcome = sys::run_installer_watched(&file_for_exec, params, hidden, &mut processes, launched);
                    (outcome, processes)
                });
                let limit = runtime.prompt_limit.unwrap_or(PROMPT_LIMIT);
                if tokio::time::timeout(limit, &mut on_launched).await.is_err() {
                    emit("wait_prompt", false, dl.bytes, Some(dl.bytes), msg!(ProgressWaitPrompt));
                    // 확인 창에서 취소하면 보내지 않고 끝난다.
                    if on_launched.await.is_ok() {
                        tell_open();
                    }
                }
                match run.await {
                    Ok((outcome, finished)) => {
                        watch.processes = finished;
                        outcome
                    }
                    Err(e) => ShellExecOutcome::Failed(msg!(InstallerTaskFailed, detail = e)),
                }
            };
            let failed_logs = match exec_outcome {
                ShellExecOutcome::Exited(code) if code != 0 => {
                    let own = failure::read_log(&staging_root.join(MSI_LOG));
                    let temp = runtime.installer_logs();
                    own.into_iter().chain(temp.map(|dir| failure::temp_logs(&dir, began, &sel.name)).unwrap_or_default()).collect()
                }
                _ => Vec::new(),
            };
            let _ = fs::remove_dir_all(&staging_root);

            let result = |outcome, block_code, reason, next| {
                make_result(
                    item,
                    outcome,
                    None,
                    block_code,
                    reason,
                    next,
                    Some(sel.name.clone()),
                    Some(dl.sha256.clone()),
                    signer_cmp.clone(),
                    None,
                    Vec::new(),
                )
            };
            let cancelled = || {
                result(
                    HistoryOutcome::UserCancelled,
                    Some(BlockCode::UserCancelled),
                    msg!(ResultInstallCancelled),
                    None,
                )
            };
            let exit_code = match &exec_outcome {
                ShellExecOutcome::Exited(code) => Some(*code),
                _ => None,
            };
            rec.log.write(&Event::Command {
                app_id: &item.app_id,
                program: &sel.name,
                args: &[],
                exit_code,
                elapsed_ms: started.elapsed().as_millis() as u64,
                installer_exit_code: None,
                winget_log: None,
            });
            let (attempt, ended_well) = match exec_outcome {
                // 설치 파일이 시작되지 않았으므로 설치 상태를 다시 읽지 않는다. 그사이 다른 이유로 바뀐 버전을 이 실행의 결과로 보지 않게 한다.
                // 실행 확인과 관리자 권한 요청 가운데 어느 창에서 취소했는지는 Windows가 알려 주지 않는다.
                ShellExecOutcome::UserCancelled => {
                    return result(HistoryOutcome::UserCancelled, Some(BlockCode::UserCancelled), msg!(ResultPromptCancelled), None);
                }
                ShellExecOutcome::Exited(code) if sys::is_elevation_missing_code(code) => (
                    result(
                        HistoryOutcome::Failed,
                        Some(BlockCode::ElevationMissing),
                        msg!(ResultElevationMissing, exit_code = code),
                        Some(msg!(NextRunAsAdminOrOwnUpdater)),
                    ),
                    false,
                ),
                ShellExecOutcome::Failed(reason) => {
                    // 실행하지 못했으므로 설치 상태도 바뀌지 않았다.
                    return result(HistoryOutcome::Failed, None, reason, Some(msg!(NextCheckAdminApproval)));
                }
                ShellExecOutcome::Exited(code) if sys::is_user_cancelled_code(code) => (cancelled(), false),
                ShellExecOutcome::Exited(code) if winget_code::is_antivirus_block(code) => (
                    result(
                        HistoryOutcome::Failed,
                        Some(BlockCode::AntivirusBlocked),
                        msg!(ResultAntivirusBlocked, code = winget_code::display(code)),
                        Some(msg!(NextCheckAntivirus)),
                    ),
                    false,
                ),
                ShellExecOutcome::Exited(code) if sys::is_reboot_required_code(code) => (
                    result(
                        HistoryOutcome::RebootRequired,
                        None,
                        msg!(ResultRebootToFinish),
                        Some(msg!(NextRestartPc)),
                    ),
                    false,
                ),
                ShellExecOutcome::Exited(0) => (
                    result(
                        HistoryOutcome::NeedsVerification,
                        None,
                        msg!(ResultVersionNotConfirmed),
                        Some(msg!(NextCheckVersionManually)),
                    ),
                    true,
                ),
                ShellExecOutcome::Exited(code) => (
                    result(
                        HistoryOutcome::Failed,
                        None,
                        msg!(ResultInstallNotFinished, exit_code = code),
                        Some(msg!(NextRetryInstall)),
                    ),
                    false,
                ),
            };

            emit(
                "post_verify",
                false,
                dl.bytes,
                Some(dl.bytes),
                msg!(ProgressPostVerify),
            );
            let settled = settle(item, app, known_entries, runtime, &mut watch, ended_well, emit).await;
            let attempt = UpdateItemResult { exit_code, ..attempt };
            let concluded = conclude(item, app, attempt, settled, watch.program_dir.as_deref());
            let concluded = UpdateItemResult { scope_change: watch.scope_change(app, runtime), ..concluded };
            let concluded = match concluded.outcome {
                HistoryOutcome::Failed => {
                    failure::apply(concluded, failure::explain(exit_code, &failed_logs, rec.log.redactor()))
                }
                _ => concluded,
            };
            explain_unchanged_version(concluded, app, file_version.as_deref(), || watch.install_sign(app, known_entries, runtime))
        }
        UpdateMethod::GithubDeb => {
            let res = Box::pin(run_deb_update(rec, item, app, &dl, runtime, options, &cancel, emit)).await;
            let _ = fs::remove_dir_all(&staging_root);
            res
        }
        UpdateMethod::Winget
        | UpdateMethod::Npm
        | UpdateMethod::Uv
        | UpdateMethod::Apt
        | UpdateMethod::Flatpak
        | UpdateMethod::Snap => unreachable!(),
    }
}

pub(crate) fn extract_archive(kind: AssetKind, file: &Path, dest: &Path, limits: &ZipLimits) -> Result<PathBuf> {
    #[cfg(not(windows))]
    if kind == AssetKind::PortableTar {
        return crate::update::archive::extract_tar(file, dest, limits);
    }
    let _ = kind;
    verify::extract_zip_safely(file, dest, limits)
}

/// 새 파일 가운데 지금의 실행 파일을 대신할 것.
/// 폴더에서 같은 위치에 있는 파일을 먼저 찾고, 없으면 이름이 같은 실행 파일이 하나뿐일 때 그것으로 본다.
#[cfg(not(windows))]
fn replacement_of(stage: &Path, target: &Path, installed: Option<&Path>) -> Option<PathBuf> {
    let same_place = installed.and_then(|exe| exe.strip_prefix(target).ok()).filter(|rel| !rel.as_os_str().is_empty());
    let name = installed.and_then(|exe| exe.file_name()).unwrap_or_default().to_string_lossy();
    same_place
        .map(|rel| stage.join(rel))
        .filter(|path| path.is_file())
        .or_else(|| backup::find_replacement_exe_in_dir(stage, &name).ok())
}

/// 이번 실행의 모든 항목에서 받은 크기와 전체 크기. winget은 받기 시작해야 크기를 알려 준다.
struct RunTransfers(Vec<(u64, Option<u64>)>);

struct RunBytes {
    received: u64,
    total: u64,
    incomplete: bool,
}

impl RunTransfers {
    fn new(items: &[UpdatePlanItem]) -> Self {
        Self(items.iter().map(|i| (0, i.selected_asset.as_ref().map(|a| a.size))).collect())
    }

    fn update(&mut self, index: usize, received: u64, total: Option<u64>) {
        let item = &mut self.0[index];
        *item = (received, item.1.or(total));
    }

    /// 끝난 항목은 받다가 멈췄어도 전체를 받은 것으로 세어 진행률이 뒤로 가지 않게 한다.
    fn sum(&self, index: usize) -> RunBytes {
        let size = |(received, total): &(u64, Option<u64>)| total.unwrap_or(*received);
        let total: u64 = self.0.iter().map(size).sum();
        RunBytes {
            received: (self.0[..index].iter().map(size).sum::<u64>() + self.0[index].0).min(total),
            total,
            incomplete: self.0[index..].iter().any(|(_, total)| total.is_none()),
        }
    }
}

/// 받은 파일을 읽거나 옮기거나 실행하지 못한 이유가 백신이면 그렇게 알린다.
/// 이 오류는 여러 단계에서 Windows의 문장으로 돌아오며, 문장의 언어와 관계없이 끝에 오류 번호가 붙는다.
fn blame_antivirus(res: UpdateItemResult) -> UpdateItemResult {
    let code = [winget_code::VIRUS_INFECTED, winget_code::VIRUS_DELETED].into_iter().find(|code| {
        res.reason.contains(&format!("(os error {code})"))
            || res.reason_i18n.as_ref().is_some_and(|m| *m == msg!(InstallerLaunchFailedCode, code = *code as u32))
    });
    let Some(code) = code.filter(|_| res.outcome == HistoryOutcome::Failed && res.block_code.is_none()) else { return res };
    let reason = msg!(ResultAntivirusBlocked, code = winget_code::display(code));
    let (next_action, next_action_i18n) = sentence(Some(msg!(NextCheckAntivirus)));
    UpdateItemResult {
        block_code: Some(BlockCode::AntivirusBlocked),
        retry_recommended: false,
        reason: reason.to_string(),
        reason_i18n: Some(reason),
        next_action,
        next_action_i18n,
        ..res
    }
}

/// 명령을 실행하기 직전의 상태와 추적할 하위 프로세스.
struct RunWatch {
    processes: ProcessWatch,
    /// 실행한 뒤에는 등록이 없어져 알 수 없으므로 미리 구한다.
    program_dir: Option<PathBuf>,
    /// 실행하기 전부터 없던 프로그램을 업데이트가 지운 것으로 보지 않는다.
    missing_before: bool,
    /// 실행하기 직전의 제거 목록 등록 이름(소문자)과 버전. 대신 넣은 버전을 쓰는 시험에서는 비교하지 않는다.
    entries_before: Option<EntryVersions>,
    traces_before: Traces,
}

impl RunWatch {
    fn start(
        scope: &RunningScope<'_>,
        known_entries: &HashSet<String>,
        runtime: &UpdateRuntime,
        rec: &Arc<Recorder>,
    ) -> Self {
        let rec = rec.clone();
        let program_dir = scope.program_dir();
        let entries = runtime.mock_reprobed_version.is_none().then(|| runtime.registry());
        let missing_before = scope.app.sources.contains(&SourceKind::Registry)
            && entries
                .as_ref()
                .is_some_and(|e| install_state::probe_registered(scope.app, known_entries, e).0 == Probe::Gone);
        Self {
            processes: ProcessWatch::start(program_dir.as_deref())
                .with_on_root(Arc::new(move |pid, started_at| rec.child(pid, started_at))),
            program_dir,
            missing_before,
            traces_before: Traces::read(scope.app, known_entries, entries.as_deref(), runtime),
            entries_before: entries.map(|e| separate_install::versions(&e)),
        }
    }

    /// 실행하는 동안 프로그램이 실제로 설치되었는지 확인한다.
    fn install_sign(&self, app: &AppEntry, known_entries: &HashSet<String>, runtime: &UpdateRuntime) -> InstallSign {
        let entries = self.entries_before.is_some().then(|| runtime.registry());
        Traces::read(app, known_entries, entries.as_deref(), runtime).since(&self.traces_before)
    }

    /// 실행하는 동안 다른 범위에 같은 프로그램의 등록이 새로 생겼는지 확인한다.
    fn scope_change(&self, app: &AppEntry, runtime: &UpdateRuntime) -> Option<ScopeChange> {
        let before = self.entries_before.as_ref()?;
        let own = app.registry_arp_id.as_deref()?;
        let from = scope::of_entry(own)?;
        let after = runtime.registry();
        let to = after
            .iter()
            .filter(|e| !before.contains_key(&e.arp_id.to_ascii_lowercase()))
            .filter(|e| zone::same_program_name(&e.display_name, &app.name))
            .filter_map(|e| scope::of_entry(&e.arp_id))
            .find(|scope| *scope != from)?;
        let kept = after.iter().any(|e| e.arp_id.eq_ignore_ascii_case(own));
        let kind = if kept { ScopeChangeKind::Added } else { ScopeChangeKind::Moved };
        let (from_name, to_name) = (from.name()?, to.name()?);
        let message_i18n = match kind {
            ScopeChangeKind::Added => msg!(ScopeAdded, from = from_name, to = to_name),
            ScopeChangeKind::Moved => msg!(ScopeMoved, from = from_name, to = to_name),
        };
        Some(ScopeChange { kind, from, to, message: message_i18n.to_string(), message_i18n })
    }
}

/// 명령이 끝난 뒤 하위 프로세스까지 기다려 다시 읽은 설치 상태.
struct Settled {
    probe: Probe,
    basis: StateBasis,
    /// 제거 · 설치 프로그램이 아직 실행 중이라 판정하지 못함
    still_running: bool,
}

fn reached_target(item: &UpdatePlanItem, version: Option<&str>) -> bool {
    let target = item.to_version.as_deref().unwrap_or("");
    // 이전 버전으로 바꿀 때는 지금 버전이 이미 목표보다 높아, 정확히 같아야 바뀐 것이다.
    let done = if item.is_downgrade() { version::same_version } else { version::reaches };
    !target.is_empty() && version.is_some_and(|v| done(v, target))
}

/// 제거 프로그램의 복사본이 아직 지우는 중이면 "그대로 있음"으로 잘못 읽는다. 하위 프로세스가 모두 끝난 뒤 판정한다.
async fn settle<F>(
    item: &UpdatePlanItem,
    app: &AppEntry,
    known_entries: &HashSet<String>,
    runtime: &UpdateRuntime,
    watch: &mut RunWatch,
    ended_well: bool,
    emit: &F,
) -> Settled
where
    F: Fn(&str, bool, u64, Option<u64>, Message) + Sync,
{
    if let Some(mock) = runtime.mock_reprobed_version.clone() {
        // 대신 넣은 버전은 "명령이 성공했을 때 읽히는 버전"이다. winget이 실패한 항목은 그대로 있는 것으로 둔다.
        let kept = item.method == UpdateMethod::Winget && !ended_well;
        let version = if kept { app.installed_version_raw.clone() } else { Some(mock) };
        let probe = Probe::Installed { version, exe_missing: false };
        return Settled { probe, basis: StateBasis::RegistryEntry, still_running: false };
    }
    let limit = runtime.leftover_limit.unwrap_or(LEFTOVER_LIMIT);
    let grace = if ended_well { runtime.settle_grace.unwrap_or(SETTLE_GRACE) } else { Duration::ZERO };
    let found_before = app.winget.as_ref().and_then(|w| w.found_by_id);
    let started = Instant::now();
    let mut idle_since = None;
    let mut told = false;
    loop {
        watch.processes.refresh();
        let busy = watch.processes.is_busy();
        let (probe, basis) =
            install_state::probe(app, known_entries, found_before, || runtime.registry(), &runtime.winget_exe()).await;
        let probe = if watch.missing_before && probe == Probe::Gone { Probe::Unknown } else { probe };
        if reached_target(item, probe.version()) {
            return Settled { probe, basis, still_running: false };
        }
        if busy {
            idle_since = None;
            if started.elapsed() >= limit {
                return Settled { probe, basis: StateBasis::StillRunning, still_running: true };
            }
            if !told {
                emit("wait_finish", false, 0, None, msg!(ProgressWaitLeftover));
                told = true;
            }
        } else if idle_since.get_or_insert_with(Instant::now).elapsed() >= grace {
            return Settled { probe, basis, still_running: false };
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
}

/// 명령의 결과와 다시 읽은 설치 상태를 합쳐 최종 결과를 정한다.
fn conclude(
    item: &UpdatePlanItem,
    app: &AppEntry,
    attempt: UpdateItemResult,
    settled: Settled,
    program_dir: Option<&Path>,
) -> UpdateItemResult {
    let attempt = UpdateItemResult { state_basis: Some(settled.basis), ..attempt };
    let verified_version = settled.probe.version().map(str::to_string);
    let reason = attempt.reason_i18n.clone().unwrap_or_else(|| Message::external(&attempt.reason));
    let with = |outcome, state, reason: Message, next: Option<Message>| {
        let (next_action, next_action_i18n) = sentence(next);
        UpdateItemResult {
            outcome,
            install_state: state,
            verified_version: verified_version.clone(),
            reason: reason.to_string(),
            reason_i18n: Some(reason),
            next_action,
            next_action_i18n,
            ..attempt.clone()
        }
    };
    if attempt.outcome == HistoryOutcome::RebootRequired {
        // 다시 시작해야 끝나는 설치는 등록 정보가 아직 바뀌는 중일 수 있어 삭제 여부를 판정하지 않는다.
        return UpdateItemResult { verified_version, ..attempt };
    }
    if reached_target(item, verified_version.as_deref()) {
        let command_failed = item.method == UpdateMethod::Winget && attempt.outcome != HistoryOutcome::NeedsVerification;
        return if command_failed {
            let version = verified_version.as_deref().unwrap_or_default();
            with(
                HistoryOutcome::NeedsVerification,
                Some(InstallState::Changed),
                msg!(ResultFailedButInstalled, reason = reason, version = version),
                Some(msg!(NextCheckVersionManually)),
            )
        } else {
            UpdateItemResult {
                block_code: None,
                ..with(HistoryOutcome::Succeeded, None, msg!(ResultVersionConfirmed), None)
            }
        };
    }
    if settled.still_running {
        return with(
            HistoryOutcome::NeedsVerification,
            Some(InstallState::Unknown),
            msg!(ResultLeftoverRunning, reason = reason),
            Some(msg!(NextFinishThenRefresh)),
        );
    }
    let state = settled.probe.state(app.installed_version_raw.as_deref());
    if state != InstallState::Removed {
        return UpdateItemResult {
            install_state: Some(state),
            verified_version: verified_version.clone(),
            ..attempt
        };
    }
    let command = reinstall_command(item, app);
    let leftover = program_dir.filter(|d| d.is_dir());
    let next = match (&command, leftover) {
        (Some(_), Some(path)) => msg!(NextReinstallCommandLeftover, path = path.display()),
        (Some(_), None) => msg!(NextReinstallCommand),
        (None, _) => msg!(NextReinstallFromRelease),
    };
    UpdateItemResult {
        reinstall_command: command,
        ..with(HistoryOutcome::Failed, Some(state), msg!(ResultAppRemoved, reason = reason), Some(next))
    }
}

/// 지워진 프로그램을 원래와 같은 범위로 다시 설치하는 명령. 실행하지 않고 보여 주기만 한다.
fn reinstall_command(item: &UpdatePlanItem, app: &AppEntry) -> Option<String> {
    let id = item.winget_id.as_deref().filter(|_| item.method == UpdateMethod::Winget)?;
    Some(winget_reinstall_command(id, app))
}

pub(crate) fn winget_reinstall_command(id: &str, app: &AppEntry) -> String {
    let scope = app
        .winget
        .as_ref()
        .and_then(|w| w.installed_scope.as_deref())
        .map(str::to_ascii_lowercase)
        .filter(|s| s == "user" || s == "machine")
        .map(|s| format!(" --scope {s}"))
        .unwrap_or_default();
    format!("winget install --id {id} --exact{scope}")
}

/// 새 드라이버는 다시 시작해야 적용될 수 있고, 삭제가 예약된 드라이버는 다시 시작하기 전에 다시 설치할 수 없다.
fn judge_driver(res: UpdateItemResult, app: &AppEntry, before: &DriverState, after: &DriverState) -> UpdateItemResult {
    let with = |res: UpdateItemResult, reason: Option<Message>, next: Message| {
        let (next_action, next_action_i18n) = sentence(Some(next));
        let (reason, reason_i18n) = match reason {
            Some(reason) => (reason.to_string(), Some(reason)),
            None => (res.reason.clone(), res.reason_i18n.clone()),
        };
        UpdateItemResult { reason, reason_i18n, next_action, next_action_i18n, ..res }
    };
    match res.outcome {
        HistoryOutcome::Succeeded | HistoryOutcome::NeedsVerification if before.needs_restart(app, after) => {
            let res = UpdateItemResult { outcome: HistoryOutcome::RebootRequired, ..res };
            with(res, Some(msg!(ResultDriverNeedsRestart)), msg!(NextRestartPc))
        }
        // 다시 시작해야 하는지 확실하지 않아 성공으로 두고 권하기만 한다.
        HistoryOutcome::Succeeded => with(res, None, msg!(NextRestartAdvised)),
        HistoryOutcome::NeedsVerification => {
            let next = match res.next_action_i18n.clone() {
                Some(check) => msg!(NextWithWarning, action = check, warning = msg!(NextRestartAdvised)),
                None => msg!(NextRestartAdvised),
            };
            with(res, None, next)
        }
        HistoryOutcome::Failed if res.was_attempted() => {
            let pending = drivers::pending_deletion(app, &after.services);
            if pending.is_empty() {
                return res;
            }
            let reason = res.reason_i18n.clone().unwrap_or_else(|| Message::external(&res.reason));
            let reason = msg!(ResultDriverDeletePending, reason = reason, drivers = pending.join(", "));
            let next = match res.install_state {
                Some(InstallState::Removed) => msg!(NextRestartThenReinstall),
                _ => msg!(NextRebootAndRetry),
            };
            with(res, Some(reason), next)
        }
        _ => res,
    }
}

/// 기록과 로그에 쓰는 업데이트 방식의 이름
fn method_name(method: UpdateMethod) -> String {
    format!("{method:?}").to_lowercase()
}

/// 파일 이름에 쓸 수 있는 글자만 남긴다.
fn app_file_name(id: &str) -> String {
    id.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') { c } else { '_' }).take(80).collect()
}

/// 설치는 끝났으나 목표 버전이 되지 않았을 때, 제작자가 올린 설치 파일 자체에 이전 버전이 적혀 있는지 본다.
/// 받은 파일이 그 릴리스의 파일임을 GitHub의 해시로 확인했으면 설치한 것으로 끝낸다.
fn explain_unchanged_version(
    mut result: UpdateItemResult,
    app: &AppEntry,
    file_version: Option<&str>,
    install_sign: impl FnOnce() -> InstallSign,
) -> UpdateItemResult {
    let same = |a: &str, b: &str| version::compare_versions(a, b) == version::VersionCompare::Equal;
    if result.outcome == HistoryOutcome::NeedsVerification
        && matches!(result.install_state, Some(InstallState::Kept | InstallState::Changed))
        && let (Some(file), Some(installed), Some(target)) =
            (file_version, result.verified_version.as_deref(), result.to_version.as_deref())
        && same(file, installed)
        && !same(file, target)
    {
        let sign = install_sign();
        result.install_sign = Some(sign);
        // 종료 코드가 0이어도 설치 창에서 취소했을 수 있다. 설치된 흔적이 없으면 확인하지 못한 것으로 둔다.
        if sign == InstallSign::NotFound {
            return result;
        }
        let published = app.release.as_ref().filter(|r| r.version_raw() == target).zip(result.artifact_name.as_deref());
        let published = published.and_then(|(release, name)| release_file_sha256(release, name));
        if result.exit_code == Some(0) && published.is_some() && published == result.sha256 {
            let reason = msg!(ResultInstalledOwnVersion, own_version = version::display_version(installed));
            return UpdateItemResult {
                outcome: HistoryOutcome::Succeeded,
                block_code: None,
                install_state: None,
                reason: reason.to_string(),
                reason_i18n: Some(reason),
                next_action: None,
                next_action_i18n: None,
                ..result
            };
        }
        if result.install_state == Some(InstallState::Changed) {
            return result;
        }
        let reason = msg!(ResultInstallerSaysOldVersion, file_version = file, target = version::display_version(target));
        result.reason = reason.to_string();
        result.reason_i18n = Some(reason);
        (result.next_action, result.next_action_i18n) = sentence(Some(msg!(NextSkipThisVersion)));
    }
    result
}

#[allow(clippy::too_many_arguments)]
fn classify_portable_post_verify(
    item: &UpdatePlanItem,
    new_ver: Option<String>,
    installed_has_pe_version: bool,
    artifact_verified: bool,
    staged_main_exe_sha256: Option<&str>,
    installed_exe_sha256: Option<&str>,
    artifact_name: Option<String>,
    sha256: Option<String>,
    signer_comparison: SignerComparison,
    backup_id: Option<String>,
    preserved_config_files: Vec<PreservedConfigFile>,
) -> UpdateItemResult {
    // PE 버전 정보나 재확인 버전이 있으면 기존 버전 비교 기준만 적용한다.
    if new_ver.is_some() || installed_has_pe_version {
        return classify_post_verify(
            item,
            0,
            new_ver,
            artifact_name,
            sha256,
            signer_comparison,
            backup_id,
            preserved_config_files,
        );
    }

    if !artifact_verified {
        return make_result(
            item,
            HistoryOutcome::NeedsVerification,
            None,
            None,
            msg!(ResultNoVersionNoChecksum),
            Some(msg!(NextCheckVersionManually)),
            artifact_name,
            sha256,
            signer_comparison,
            backup_id,
            preserved_config_files,
        );
    }

    let hash_matched = match (staged_main_exe_sha256, installed_exe_sha256) {
        (Some(staged), Some(installed)) => staged.eq_ignore_ascii_case(installed),
        _ => false,
    };
    let target_ver = item.to_version.as_deref().filter(|v| !v.trim().is_empty());

    if hash_matched && let Some(ver) = target_ver {
        let mut reason =
            msg!(ResultHashConfirmed);
        if !preserved_config_files.is_empty() {
            reason = msg!(ResultConfigKept, summary = reason, count = preserved_config_files.len());
        }
        return make_result(
            item,
            HistoryOutcome::Succeeded,
            Some(ver.to_string()),
            None,
            reason,
            None,
            artifact_name,
            sha256,
            signer_comparison,
            backup_id,
            preserved_config_files,
        );
    }

    make_result(
        item,
        HistoryOutcome::NeedsVerification,
        None,
        None,
        msg!(ResultHashMismatch),
        Some(msg!(NextCheckFolderRollback)),
        artifact_name,
        sha256,
        signer_comparison,
        backup_id,
        preserved_config_files,
    )
}

#[allow(clippy::too_many_arguments)]
fn classify_post_verify(
    item: &UpdatePlanItem,
    exit_code: i32,
    new_ver: Option<String>,
    artifact_name: Option<String>,
    sha256: Option<String>,
    signer_comparison: SignerComparison,
    backup_id: Option<String>,
    preserved_config_files: Vec<PreservedConfigFile>,
) -> UpdateItemResult {
    let version_advanced = reached_target(item, new_ver.as_deref());

    if sys::is_reboot_required_code(exit_code) {
        return make_result(
            item,
            HistoryOutcome::RebootRequired,
            new_ver,
            None,
            msg!(ResultRebootToFinish),
            Some(msg!(NextRestartPc)),
            artifact_name,
            sha256,
            signer_comparison,
            backup_id,
            preserved_config_files,
        );
    }

    if version_advanced {
        let mut reason = msg!(ResultVersionConfirmed);
        if !preserved_config_files.is_empty() {
            reason = msg!(ResultConfigKept, summary = reason, count = preserved_config_files.len());
        }
        return make_result(
            item,
            HistoryOutcome::Succeeded,
            new_ver,
            None,
            reason,
            None,
            artifact_name,
            sha256,
            signer_comparison,
            backup_id,
            preserved_config_files,
        );
    }

    if exit_code == 0 {
        return make_result(
            item,
            HistoryOutcome::NeedsVerification,
            new_ver,
            None,
            msg!(ResultVersionNotConfirmed),
            Some(msg!(NextCheckVersionManually)),
            artifact_name,
            sha256,
            signer_comparison,
            backup_id,
            preserved_config_files,
        );
    }

    if item.method == UpdateMethod::GithubInstaller {
        return make_result(
            item,
            HistoryOutcome::Failed,
            new_ver,
            None,
            msg!(ResultInstallNotFinished, exit_code = exit_code),
            Some(msg!(NextRetryInstall)),
            artifact_name,
            sha256,
            signer_comparison,
            backup_id,
            preserved_config_files,
        );
    }

    make_result(
        item,
        HistoryOutcome::Failed,
        new_ver,
        None,
        msg!(ResultUpdateFailed, exit_code = exit_code),
        Some(msg!(NextCheckPermission)),
        artifact_name,
        sha256,
        signer_comparison,
        backup_id,
        preserved_config_files,
    )
}

#[allow(clippy::too_many_arguments)]
fn make_result(
    item: &UpdatePlanItem,
    outcome: HistoryOutcome,
    verified_version: Option<String>,
    block_code: Option<BlockCode>,
    reason: Message,
    next_action: Option<Message>,
    artifact_name: Option<String>,
    sha256: Option<String>,
    signer_comparison: SignerComparison,
    backup_id: Option<String>,
    preserved_config_files: Vec<PreservedConfigFile>,
) -> UpdateItemResult {
    let (next_action, next_action_i18n) = sentence(next_action);
    UpdateItemResult {
        app_id: item.app_id.clone(),
        app_name: item.app_name.clone(),
        method: item.method,
        from_version: item.from_version.clone(),
        to_version: item.to_version.clone(),
        verified_version,
        outcome,
        install_state: None,
        state_basis: None,
        exit_code: None,
        installer_exit_code: None,
        failure: None,
        network_failed: false,
        scope_change: None,
        separate_install: None,
        blocking_processes: Vec::new(),
        retry_recommended: block_code != Some(BlockCode::AntivirusBlocked),
        winget_log: None,
        install_sign: None,
        reinstall_command: None,
        reopen_command: None,
        services: Vec::new(),
        block_code,
        reason: reason.to_string(),
        reason_i18n: Some(reason),
        next_action,
        next_action_i18n,
        artifact_name,
        sha256,
        signer_comparison,
        can_rollback: backup_id.is_some(),
        backup_id,
        preserved_config_files,
        leftover_files: Vec::new(),
    }
}

fn record_history_nonfatal(
    store: &HistoryStore,
    rec: &Recorder,
    res: &UpdateItemResult,
    warnings: &mut Vec<Message>,
) {
    rec.log.write(&Event::ItemFinished(ItemFinished { app_id: rec.id(&res.app_id), ..res.into() }));
    let now = Utc::now();
    match store.append(HistoryRecord {
        history_id: format!("hist-{}", now.timestamp_millis()),
        app_id: res.app_id.clone(),
        app_name: res.app_name.clone(),
        timestamp: now.to_rfc3339(),
        method: method_name(res.method),
        from_version: res.from_version.clone(),
        to_version: match &res.reason_i18n {
            Some(reason) if reason.code == MessageCode::ResultInstalledOwnVersion => res.to_version.clone(),
            _ => res.verified_version.clone().or_else(|| res.to_version.clone()),
        },
        artifact_name: res.artifact_name.clone(),
        sha256: res.sha256.clone(),
        outcome: res.outcome,
        message: res.reason.clone(),
        message_i18n: res.reason_i18n.clone(),
        next_action: res.next_action.clone(),
        next_action_i18n: res.next_action_i18n.clone(),
        backup_id: res.backup_id.clone(),
        can_rollback: res.can_rollback,
        install_state: res.install_state,
        state_basis: res.state_basis,
        exit_code: res.exit_code,
        installer_exit_code: res.installer_exit_code.clone(),
        reinstall_command: res.reinstall_command.clone(),
        run_id: Some(rec.run_id.clone()),
        version_after: res.verified_version.clone(),
        target_version: res.to_version.clone(),
        winget_log: res.winget_log.clone(),
        separate_install: res.separate_install.clone(),
        install_sign: res.install_sign,
        failure: res.failure.clone(),
    }) {
        Ok(Some(corrupt_path)) => warnings.push(msg!(HistoryCorruptPreserved, path = corrupt_path)),
        Ok(None) => {}
        Err(e) => warnings.push(msg!(HistorySaveFailed, detail = e)),
    }
}

/// 무설치 프로그램의 백업을 복원하고 이력에 기록한다.
/// 백업 종류에 맞게 되돌린다. npm · uv 도구는 이전 버전을 다시 설치하고, 나머지는 백업한 파일을 되돌린다.
pub async fn rollback_any(
    _lock: &RunLock,
    paths: &AppPaths,
    app_id: &str,
    backup_id: Option<&str>,
    runner: &SystemRunner,
) -> Result<RollbackOutcome> {
    let latest = backup::list_active_backups_for_app(&paths.backups_dir(), app_id).into_iter().next();
    let apps = InventoryStore::new(paths.inventory_path()).load()?.map(|s| s.apps).unwrap_or_default();
    let rec = Recorder::start(paths, RunKind::Rollback, 1, None);
    if let Some(app) = apps.iter().find(|a| a.id == app_id) {
        rec.item(app, "rollback", latest.as_ref().and_then(|b| b.from_version.as_deref()));
        rec.stage(app_id, "apply");
    }
    let outcome = match latest {
        Some(record) if record.reinstall.is_some() && backup_id.is_none_or(|id| id == record.backup_id) => {
            rollback_tool(paths, record, &rec).await
        }
        Some(record) if record.system_revert.is_some() && backup_id.is_none_or(|id| id == record.backup_id) => {
            Box::pin(rollback_system(paths, record, &rec, runner)).await
        }
        _ => rollback_app(paths, app_id, backup_id),
    };
    let reason = outcome.as_ref().map_or_else(|e| e.message(), |_| msg!(RolledBack));
    rec.log.write(&Event::ItemFinished(ItemFinished {
        app_id: rec.id(app_id),
        method: None,
        outcome: if outcome.is_ok() { HistoryOutcome::RolledBack } else { HistoryOutcome::Failed },
        block_code: None,
        install_state: None,
        state_basis: None,
        exit_code: None,
        version_after: None,
        winget_log: None,
        reason: Some(&reason),
    }));
    rec.finish(None, 0);
    outcome
}

async fn rollback_tool(paths: &AppPaths, mut record: BackupRecord, rec: &Recorder) -> Result<RollbackOutcome> {
    let apps = InventoryStore::new(paths.inventory_path())
        .load()?
        .map(|s| s.apps)
        .unwrap_or_default();
    let app = apps
        .iter()
        .find(|a| a.id == record.app_id)
        .cloned()
        .ok_or_else(|| PatchCrabError::NotFound(Message::external(&record.app_id)))?;
    let (Some(target), Some(pkg)) = (record.reinstall.clone(), &app.package) else {
        return Err(PatchCrabError::InvalidInput(msg!(RollbackLocationUnknown)));
    };
    let scope = RunningScope { app: &app, apps: &apps, config: &load_config(paths).unwrap_or_default(), services: None };
    let running = scope.check().names();
    if !running.is_empty() {
        return Err(PatchCrabError::InvalidInput(msg!(RollbackAppRunning, processes = running.join(", "))));
    }
    let installed = tool::read_installed(&app)
        .await
        .map_err(PatchCrabError::Command)?
        .and_then(|e| e.version)
        .unwrap_or_default();
    if installed != target.updated_to {
        return Err(PatchCrabError::InvalidInput(msg!(
            RollbackToolChanged,
            installed = installed,
            updated = target.updated_to
        )));
    }
    let run = tool::install_version(&app, pkg, &target.version, rec)
        .await
        .map_err(PatchCrabError::Command)?;
    let installed = run.installed_version.unwrap_or_default();
    save_installed_version(paths, &app.id, &installed)?;
    if installed != target.version {
        return Err(PatchCrabError::Command(msg!(
            RollbackToolFailed,
            installed = installed,
            detail = run.error_detail
        )));
    }
    record.rolled_back_at = Some(Utc::now().to_rfc3339());
    backup::save_backup_meta(&record)?;
    Ok(finish_rollback(paths, record))
}

/// flatpak · snap을 업데이트하기 전의 커밋이나 리비전으로 되돌린다.
async fn rollback_system(paths: &AppPaths, mut record: BackupRecord, rec: &Recorder, runner: &SystemRunner) -> Result<RollbackOutcome> {
    let Some(revert) = record.system_revert.clone() else {
        return Err(PatchCrabError::InvalidInput(msg!(RollbackLocationUnknown)));
    };
    let manager = revert.package.manager;
    let read = || async {
        let list = detect::system::read_installed(&runner.tools, manager)
            .await
            .map_err(|_| PatchCrabError::Command(msg!(SystemListFailed, manager = manager.name())))?;
        Ok::<_, PatchCrabError>(list.into_iter().find(|i| i.is(&revert.package)))
    };
    let shown = |now: &Option<Installed>| {
        now.as_ref().map_or("-".into(), |i| {
            format!("{} ({})", i.version.as_deref().unwrap_or("-"), i.revision.as_deref().unwrap_or("-").chars().take(12).collect::<String>())
        })
    };
    let now = read().await?;
    if now.as_ref().and_then(|i| i.revision.as_deref()) != Some(revert.updated_to.as_str()) {
        let updated = revert.updated_to.chars().take(12).collect::<String>();
        return Err(PatchCrabError::InvalidInput(msg!(RollbackToolChanged, installed = shown(&now), updated = updated)));
    }
    let done = runner.revert(&revert, &record.app_id, rec).await.map_err(PatchCrabError::Command)?;
    let now = read().await?;
    if now.as_ref().and_then(|i| i.revision.as_deref()) != Some(revert.revision.as_str()) {
        return Err(PatchCrabError::Command(system::explain(manager, &done).reason));
    }
    let inv_store = InventoryStore::new(paths.inventory_path());
    if let Some(mut snap) = inv_store.load()?
        && let Some(app) = snap.apps.iter_mut().find(|a| a.id == record.app_id)
        && let Some(package) = &mut app.system_package
    {
        // 되돌리기 전의 버전이 다시 새 버전이 된다. 다음 확인 때 저장소에 다시 물어본다.
        package.available_revision = package.revision.replace(revert.revision.clone());
        package.available_version = app.installed_version_raw.clone();
        app.installed_version_raw = now.and_then(|i| i.version);
        security::refresh_app(
            app,
            &SecurityCacheStore::new(paths.security_cache_path()).load(),
            load_config(paths).unwrap_or_default().min_release_age_days,
            Utc::now(),
        );
        inv_store.save(&snap)?;
    }
    record.rolled_back_at = Some(Utc::now().to_rfc3339());
    backup::save_backup_meta(&record)?;
    Ok(finish_rollback(paths, record))
}

/// 도구를 찾지 못하면 다음 확인 때 목록에서 빠지므로 저장된 버전을 그대로 둔다.
fn save_installed_version(paths: &AppPaths, app_id: &str, installed: &str) -> Result<()> {
    let inv_store = InventoryStore::new(paths.inventory_path());
    let config = load_config(paths).unwrap_or_default();
    if let Some(mut snap) = inv_store.load()?
        && let Some(app) = snap.apps.iter_mut().find(|a| a.id == app_id)
        && !installed.is_empty()
    {
        app.installed_version_raw = Some(installed.to_string());
        app.installed_version_display = Some(version::display_version(installed));
        security::refresh_app(
            app,
            &SecurityCacheStore::new(paths.security_cache_path()).load(),
            config.min_release_age_days,
            Utc::now(),
        );
        inv_store.save(&snap)?;
    }
    Ok(())
}

pub fn rollback_app(
    paths: &AppPaths,
    app_id: &str,
    backup_id: Option<&str>,
) -> Result<RollbackOutcome> {
    rollback_app_with_runtime(paths, app_id, backup_id, &UpdateRuntime::default())
}

pub fn rollback_app_with_runtime(
    paths: &AppPaths,
    app_id: &str,
    backup_id: Option<&str>,
    runtime: &UpdateRuntime,
) -> Result<RollbackOutcome> {
    let mut backup = backup::choose_for_rollback(&paths.backups_dir(), app_id, backup_id)?;

    let inv_store = InventoryStore::new(paths.inventory_path());
    let mut snap_opt = inv_store.load()?;
    let app_exe_from_snap = snap_opt
        .as_ref()
        .and_then(|s| s.apps.iter().find(|a| a.id == app_id))
        .and_then(|a| a.executable_path.clone());
    if let Some(snap) = snap_opt.as_ref()
        && let Some(app) = snap.apps.iter().find(|a| a.id == app_id)
    {
        let current_target = if backup.is_single_file {
            app.executable_path
                .as_deref()
                .or(app.install_location.as_deref())
        } else {
            app.install_location
                .as_deref()
                .or(app.executable_path.as_deref())
        };
        let Some(cur) = current_target else {
            return Err(PatchCrabError::InvalidInput(
                msg!(RollbackLocationUnknown),
            ));
        };
        if paths::key(cur) != paths::key(&backup.target_path) {
            return Err(PatchCrabError::InvalidInput(msg!(RollbackLocationDiffers, backup_path = backup.target_path, app_path = cur)));
        }

        let running = match &runtime.mock_running_processes {
            Some(list) => list.clone(),
            None => sys::find_running_processes_for_app(
                app.install_location.as_deref(),
                app.executable_path.as_deref(),
            ),
        };
        if !running.is_empty() {
            return Err(PatchCrabError::InvalidInput(msg!(RollbackAppRunning, processes = running.join(", "))));
        }
    } else if let Some(running) = &runtime.mock_running_processes
        && !running.is_empty()
    {
        return Err(PatchCrabError::InvalidInput(msg!(RollbackAppRunning, processes = running.join(", "))));
    } else {
        let target_dir = if backup.is_single_file {
            None
        } else {
            Some(backup.target_path.as_str())
        };
        let target_exe = backup.is_single_file.then_some(backup.target_path.as_str());
        let running = sys::find_running_processes_for_app(target_dir, target_exe);
        if !running.is_empty() {
            return Err(PatchCrabError::InvalidInput(msg!(RollbackAppRunning, processes = running.join(", "))));
        }
    }

    // 되돌리기 도중 실패에 대비해 현재 영향받는 파일 상태를 임시 스냅샷으로 저장한다.
    let guard_dir = paths
        .backups_dir()
        .join("_rollback_tmp")
        .join(format!("{}-{}", backup.backup_id, Utc::now().timestamp_millis()));
    let guard = backup::snapshot_pre_rollback_state(&backup, &guard_dir)?;
    // 되돌리다 멈추면 일부 파일만 바뀌므로, 그 뒤에 백업이 저절로 지워지지 않게 한다.
    if backup.delete_after.take().is_some() {
        backup::save_backup_meta(&backup)?;
    }

    if let Err(err) =
        backup::restore_portable_backup_with_hook(&backup, runtime.fail_rollback_on_rel.as_deref())
    {
        return match backup::restore_portable_backup(&guard) {
            Ok(()) => {
                let _ = fs::remove_dir_all(&guard_dir);
                Err(PatchCrabError::InvalidInput(msg!(RollbackRestored, detail = err)))
            }
            Err(guard_err) => Err(PatchCrabError::InvalidInput(msg!(RollbackRestoreFailed, detail = err, guard_detail = guard_err, backup_path = backup.backup_dir, guard_path = guard.backup_dir))),
        };
    }

    let _ = fs::remove_dir_all(&guard_dir);

    // 되돌린 백업은 사용 완료로 기록해 다시 선택하지 못하게 하고 최신 보호에서도 해제한다.
    backup.rolled_back_at = Some(Utc::now().to_rfc3339());
    backup::save_backup_meta(&backup)?;

    let exe_for_record = backup
        .executable_path
        .as_deref()
        .or(app_exe_from_snap.as_deref())
        .or_else(|| backup.is_single_file.then_some(backup.target_path.as_str()));
    if let Some(exe_path) = exe_for_record {
        PortableVersionStore::new(paths.portable_versions_path())
            .restore_or_remove(exe_path, backup.previous_applied_version.clone())?;
    }
    if !backup.is_single_file {
        // 목록이 맞지 않으면 다음 업데이트에서 알리는 파일만 달라지므로, 되돌리기는 마친 것으로 둔다.
        let _ = PlacedFilesStore::new(paths.placed_files_dir()).restore(&backup);
    }

    let config = load_config(paths).unwrap_or_default();
    if let Some(snap) = snap_opt.as_mut()
        && let Some(app) = snap.apps.iter_mut().find(|a| a.id == app_id)
    {
        // 이전 버전을 모르던 프로그램이면 되돌린 뒤에도 모르는 것이다. 새 버전을 남겨 두면 최신으로 잘못 표시된다.
        app.installed_version_raw = backup.from_version.clone();
        security::refresh_app(
            app,
            &SecurityCacheStore::new(paths.security_cache_path()).load(),
            config.min_release_age_days,
            Utc::now(),
        );
        inv_store.save(snap)?;
    }

    Ok(finish_rollback(paths, backup))
}

fn finish_rollback(paths: &AppPaths, backup: BackupRecord) -> RollbackOutcome {
    let now = Utc::now();
    let rolled_back = msg!(RolledBack);
    let history_warning = match HistoryStore::new(paths.history_path()).append(HistoryRecord {
        history_id: format!("hist-{}", now.timestamp_millis()),
        app_id: backup.app_id.clone(),
        app_name: backup.app_name.clone(),
        timestamp: now.to_rfc3339(),
        method: "rollback".into(),
        from_version: None,
        to_version: backup.from_version.clone(),
        artifact_name: None,
        sha256: None,
        outcome: HistoryOutcome::RolledBack,
        message: rolled_back.to_string(),
        message_i18n: Some(rolled_back),
        next_action: None,
        next_action_i18n: None,
        backup_id: Some(backup.backup_id.clone()),
        can_rollback: false,
        install_state: None,
        state_basis: None,
        exit_code: None,
        installer_exit_code: None,
        reinstall_command: None,
        run_id: None,
        version_after: None,
        target_version: None,
        winget_log: None,
        separate_install: None,
        install_sign: None,
        failure: None,
    }) {
        Ok(Some(corrupt)) => Some(msg!(HistoryCorruptPreserved, path = corrupt)),
        Ok(None) => None,
        Err(e) => Some(msg!(RollbackHistoryFailed, detail = e)),
    };
    let (history_warning, history_warning_i18n) = sentence(history_warning);
    RollbackOutcome {
        backup,
        history_warning,
        history_warning_i18n,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_plan_item() -> UpdatePlanItem {
        UpdatePlanItem {
            switch: None,
            repo_warning: None,
            repo_warning_i18n: None,
            repo_id: None,
            release_id: None,
            asset_id: None,
            app_id: "mirror-12345678".into(),
            app_name: "mirror-win64".into(),
            from_version: Some("5.1".into()),
            to_version: Some("v5.2".into()),
            management: ManagementChannel::Github,
            method: UpdateMethod::GithubPortable,
            winget_id: None,
            winget_source: None,
            release_url: None,
            command: None,
            install_health: None,
            install_location: None,
            selected_asset: None,
            asset_candidates: vec![],
            needs_asset_selection: false,
            asset_version_detected: None,
            asset_version_mismatch: false,
            asset_version_not_newer: false,
            asset_version_warning: None,
            asset_version_warning_i18n: None,
            installer_format_warning: None,
            installer_format_warning_i18n: None,
            block_code: None,
            blocked_reason: None,
            blocked_reason_i18n: None,
            verification: VerificationInfo {
                kind: VerificationKind::GithubDigest,
                expected_sha256: Some("aaaa".into()),
                checksum_asset_name: None,
                checksum_asset_name_i18n: None,
                warning: None,
                warning_i18n: None,
            },
            requires_admin: false,
            modified_portable: None,
            locale_change: None,
            driver: false,
            services: Vec::new(),
            install_scope: InstallScope::Unknown,
            both_scopes: false,
            scope_argument: None,
            installer: None,
            scope_warning: None,
            scope_warning_i18n: None,
            needs_attention: false,
            upgrade_behavior: None,
            running_processes: vec![],
            running: vec![],
            running_unknown: false,
            close_block: None,
            can_rollback: true,
            owner_changed: false,
            owner_change_detail: None,
            owner_change_detail_i18n: None,
            is_recent: false,
            phased: false,
            release_age_days: Some(20),
            protected: false,
            modified_warning: None,
            modified_warning_i18n: None,
            update_risk: crate::model::UpdateRiskInfo::default(),
            fingerprint: "fp".into(),
        }
    }

    #[test]
    fn missing_or_malformed_consent_allows_nothing() {
        let read = |text: &str| Consent::from(serde_json::from_str::<AppConsents>(text).unwrap());
        let nothing = serde_json::to_value(UpdateExecuteOptions::default()).unwrap();
        for text in [
            "null", "[]", "true", "\"app\"", "{}", r#"{"allow_protected":true}"#, r#"{"other":{"allow_protected":true}}"#,
            r#"{"app":null}"#, r#"{"app":true}"#, r#"{"app":[true,true,true]}"#, r#"{"app":["allow_protected"]}"#,
            r#"{"app":{}}"#, r#"{"app":{"allow_protected":"true"}}"#, r#"{"app":{"allow_protected":1}}"#,
        ] {
            assert_eq!(serde_json::to_value(read(text).of("app")).unwrap(), nothing, "{text}");
        }
        // 한 프로그램의 값이 잘못되어도 다른 프로그램의 확인은 그대로이다.
        let mixed = read(r#"{"app":{"allow_protected":true},"broken":7}"#);
        assert!(mixed.of("app").allow_protected && !mixed.of("app").allow_recent && !mixed.of("broken").allow_protected);
    }

    /// GitHub 설치 파일은 이름에 현재 사용자용이라고 적힌 때만 범위가 정해진 것으로 본다.
    #[test]
    fn an_admin_window_trusts_only_installers_named_for_the_current_user() {
        let raw = crate::detect::winget::WingetRawEntry { id: "Acme.Sample".into(), name: "Sample".into(), ..Default::default() };
        let config = crate::model::AppConfig::default();
        let app = crate::detect::merge::merge_sources(vec![], vec![raw], vec![], &HashMap::new(), &config).remove(0);
        let widens = |scope, method, name| admin_may_widen_scope(&app, method, scope, None, Some(name));
        let (user, github) = (InstallScope::User, UpdateMethod::GithubInstaller);
        assert!(widens(user, github, "Sample-2.0-x64-setup.exe"));
        assert!(widens(user, github, "Sample-2.0-x64-machine.msi"));
        assert!(!widens(user, github, "SampleUserSetup-x64-user.exe"));
        assert!(!widens(InstallScope::Machine, github, "Sample-2.0-x64-setup.exe"));
        // 무설치 파일은 지금 폴더에서 바꾸므로 범위가 달라지지 않는다.
        assert!(!widens(user, UpdateMethod::GithubPortable, "Sample-2.0.zip"));
    }

    #[test]
    fn portable_post_verify_hash_fallback_only_when_no_pe_and_verified() {
        let item = sample_plan_item();

        // 1. PE 버전 없음 + 검증 완료 + SHA-256 일치 -> 성공
        let ok = classify_portable_post_verify(
            &item,
            None,
            false,
            true,
            Some("ABCD"),
            Some("abcd"),
            Some("mirror.zip".into()),
            Some("zipsha".into()),
            SignerComparison::Skipped,
            Some("bk-1".into()),
            vec![],
        );
        assert_eq!(ok.outcome, HistoryOutcome::Succeeded);
        assert_eq!(ok.verified_version.as_deref(), Some("v5.2"));
        assert!(ok.reason.contains("SHA-256"));

        // 2. PE 버전 있음 + 검증 완료 + SHA-256 일치 -> 확인 필요 (우회 금지)
        let has_pe = classify_portable_post_verify(
            &item,
            None,
            true,
            true,
            Some("abcd"),
            Some("abcd"),
            Some("mirror.zip".into()),
            Some("zipsha".into()),
            SignerComparison::Skipped,
            Some("bk-1".into()),
            vec![],
        );
        assert_eq!(has_pe.outcome, HistoryOutcome::NeedsVerification);
        assert!(has_pe.verified_version.is_none());

        // 3. PE 버전 없음 + 미검증 배포 파일 + SHA-256 일치 -> 확인 필요
        let unverified = classify_portable_post_verify(
            &item,
            None,
            false,
            false,
            Some("abcd"),
            Some("abcd"),
            Some("mirror.zip".into()),
            Some("zipsha".into()),
            SignerComparison::Skipped,
            Some("bk-1".into()),
            vec![],
        );
        assert_eq!(unverified.outcome, HistoryOutcome::NeedsVerification);
        assert!(unverified.reason.contains("해시 검증 정보도 없어"));

        // 4. PE 버전 없음 + 검증 완료 + SHA-256 불일치 -> 확인 필요
        let mismatch = classify_portable_post_verify(
            &item,
            None,
            false,
            true,
            Some("abcd"),
            Some("9999"),
            Some("mirror.zip".into()),
            Some("zipsha".into()),
            SignerComparison::Skipped,
            Some("bk-1".into()),
            vec![],
        );
        assert_eq!(mismatch.outcome, HistoryOutcome::NeedsVerification);
        assert!(mismatch.reason.contains("배포 파일과 달라"));
    }

    /// 버전을 확인하지 못한 결과에서는 무언가 바뀐 흔적이 있을 때만 요청한 고정을 적용한다.
    #[test]
    fn a_requested_pin_needs_a_sign_that_something_was_installed() {
        use HistoryOutcome::{Failed, NeedsVerification, RebootRequired, Succeeded, UserCancelled};
        use UpdateMethod::{GithubInstaller, GithubPortable};
        let release: crate::model::ReleaseInfo = serde_json::from_value(serde_json::json!({"tag_name": "v5.0", "display_version": "5.0", "name": null, "published_at": null, "prerelease": false, "draft": false,
            "html_url": "", "age_days": null, "assets": []}))
        .unwrap();
        let switch = VersionSwitch { release, downgrade: true, pin: true, cautions: vec![] };
        for (outcome, method, sign, expected) in [
            (Succeeded, GithubPortable, None, Some("5.1")),
            (RebootRequired, GithubInstaller, None, Some("5.1")),
            (NeedsVerification, GithubPortable, None, Some("5.0")),
            (NeedsVerification, GithubInstaller, Some(InstallSign::FileChanged), Some("5.0")),
            (NeedsVerification, GithubInstaller, Some(InstallSign::RegistryWritten), Some("5.0")),
            (NeedsVerification, GithubInstaller, Some(InstallSign::NotFound), None),
            (NeedsVerification, GithubInstaller, None, None),
            (Failed, GithubPortable, None, None),
            (UserCancelled, GithubInstaller, None, None),
        ] {
            let tmp = tempfile::tempdir().unwrap();
            let paths = AppPaths::from_root(tmp.path().join("data"));
            let mut app = crate::detect::merge::new_entry("mirror", "portable:mirror".into(), SourceKind::Portable);
            app.installed_version_raw = Some("5.1".into());
            let res = UpdateItemResult { outcome, method, install_sign: sign, ..failed(msg!(NextCheckDisk)) };
            let moved = move_pin(&paths, &mut app, &switch, &res);
            let saved = crate::load_config(&paths).unwrap().pinned_versions.remove("portable:mirror").map(|pin| pin.version);
            assert_eq!((moved, saved.as_deref()), (expected.is_some(), expected), "{outcome:?} {method:?} {sign:?}");
            assert_eq!(app.pin.map(|p| p.pin.version).as_deref(), expected);
        }
    }

    fn failed(reason: Message) -> UpdateItemResult {
        make_result(
            &sample_plan_item(),
            HistoryOutcome::Failed,
            None,
            None,
            reason,
            Some(msg!(NextCheckDisk)),
            None,
            None,
            SignerComparison::Skipped,
            None,
            vec![],
        )
    }

    /// 찾은 이유가 있으면 다음 할 일도 그 이유의 것이다. 삭제된 프로그램은 남은 파일을 먼저 옮기라는 안내를 지킨다.
    #[test]
    fn a_known_cause_decides_the_next_action() {
        let found = || failure::from_exit_code(1618);
        let told = |result: UpdateItemResult| {
            let next = result.next_action_i18n.map(|m| m.code);
            assert!(result.failure.is_some());
            (result.reason_i18n.unwrap().code, next.unwrap(), result.retry_recommended)
        };
        use MessageCode::*;
        for vague in [msg!(ResultInstallNotFinished, exit_code = 1618), msg!(ResultVersionNotConfirmed)] {
            assert_eq!(told(failure::apply(failed(vague), found())), (FailureInstallerBusy, NextWaitInstall, true));
        }
        let own = failed(msg!(ResultInstallerSaysOldVersion, version = "1.0"));
        assert_eq!(told(failure::apply(own, found())), (ResultInstallerSaysOldVersion, NextWaitInstall, true));
        let removed = UpdateItemResult {
            install_state: Some(InstallState::Removed),
            next_action_i18n: Some(msg!(NextReinstallCommand)),
            ..failed(msg!(ResultAppRemoved, reason = "x"))
        };
        assert_eq!(told(failure::apply(removed, found())).1, NextReinstallCommand);
        let blocked = UpdateItemResult { block_code: Some(BlockCode::AntivirusBlocked), ..failed(msg!(ResultVersionNotConfirmed)) };
        assert!(failure::apply(blocked, found()).failure.is_none());
    }

    #[cfg(windows)]
    #[test]
    fn finds_the_antivirus_behind_file_errors_in_any_language() {
        let os = |code| std::io::Error::from_raw_os_error(code);
        let blocked = [
            msg!(DownloadWriteFailed, detail = os(225)),
            msg!(ReplaceRolledBack, cause = os(226)),
            msg!(InstallerLaunchFailedCode, code = 225u32),
        ];
        for reason in blocked {
            let result = blame_antivirus(failed(reason.clone()));
            assert_eq!((result.block_code, result.retry_recommended), (Some(BlockCode::AntivirusBlocked), false), "{reason}");
            assert_eq!(result.next_action_i18n.unwrap().code, MessageCode::NextCheckAntivirus);
        }
        for reason in [msg!(DownloadWriteFailed, detail = os(112)), msg!(InstallerLaunchFailedCode, code = 1225u32)] {
            let result = failed(reason);
            assert_eq!(blame_antivirus(result.clone()), result);
        }
    }

    #[test]
    fn adds_up_the_run_without_going_backwards() {
        // 1번은 PatchCrab이, 0번과 2번은 winget이 받는다.
        let mut run = RunTransfers(vec![(0, None), (0, Some(100)), (0, None)]);
        let sum = |run: &RunTransfers, index| {
            let sum = run.sum(index);
            (sum.received, sum.total, sum.incomplete)
        };
        assert_eq!(sum(&run, 0), (0, 100, true));
        run.update(0, 30, None);
        assert_eq!(sum(&run, 0), (30, 130, true));
        run.update(0, 40, Some(50));
        assert_eq!(sum(&run, 0), (40, 150, true));
        run.update(1, 10, Some(100));
        assert_eq!(sum(&run, 1), (60, 150, true));
        run.update(2, 5, Some(20));
        assert_eq!(sum(&run, 2), (155, 170, false));
    }
}
