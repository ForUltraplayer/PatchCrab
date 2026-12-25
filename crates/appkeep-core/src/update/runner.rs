//! @file runner.rs
//! @brief 업데이트 계획 수립 · 지문 대조 · 단계별 실행(취소 가능/불가) · 사후 버전 재확인 · 되돌리기

use crate::github::GitHubClient;
use crate::model::{AppEntry, AppStatus, ManagementChannel, SCHEMA_VERSION, SourceKind};
use crate::security::{self, cache::SecurityCacheStore};
use crate::state::{
    AppPaths, AppliedPortableVersion, CacheStore, InventoryStore, PortableVersionStore,
};
use crate::update::asset::{self, AssetChoice, AssetKind};
use crate::update::backup::{
    self, BackupRecord, HistoryOutcome, HistoryRecord, HistoryStore, OverlayError,
    PreservedConfigFile,
};
use crate::update::sys::{self, ShellExecOutcome, WingetExitKind};
use crate::update::verify::{self, SignerComparison, ZipLimits};
use crate::{AppKeepError, DEFAULT_CACHE_TTL_SECS, Result, load_config, version};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::process::Command;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateMethod {
    Winget,
    GithubInstaller,
    GithubPortable,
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
    PlanDrifted,
    ProtectedApp,
    OwnerChanged,
    RecentRelease,
    AssetSelectionRequired,
    UnverifiedAsset,
    AssetVersionMismatch,
    AssetVersionNotNewer,
    NoExecutableAsset,
    UnsupportedAssetFormat,
    RunningProcess,
    UserCancelled,
    RebootRequiredBeforeInstall,
    WingetInUse,
    WingetInstallInProgress,
    AdminContextProhibited,
    WingetInstallerTypeMismatch,
}

impl BlockCode {
    /// CLI 종료 코드 11(사용자 확인 또는 차단 해소 필요)에 해당하는지 판별한다.
    pub fn requires_user_confirmation(self) -> bool {
        matches!(
            self,
            BlockCode::PlanDrifted
                | BlockCode::ProtectedApp
                | BlockCode::OwnerChanged
                | BlockCode::RecentRelease
                | BlockCode::AssetSelectionRequired
                | BlockCode::UnverifiedAsset
                | BlockCode::AssetVersionMismatch
                | BlockCode::AssetVersionNotNewer
                | BlockCode::NoExecutableAsset
                | BlockCode::UnsupportedAssetFormat
                | BlockCode::RunningProcess
                | BlockCode::UserCancelled
                | BlockCode::AdminContextProhibited
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerificationInfo {
    pub kind: VerificationKind,
    pub expected_sha256: Option<String>,
    pub checksum_asset_name: Option<String>,
    pub warning: Option<String>,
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
    pub installer_format_warning: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block_code: Option<BlockCode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked_reason: Option<String>,
    pub verification: VerificationInfo,
    pub requires_admin: bool,
    pub running_processes: Vec<String>,
    pub can_rollback: bool,
    pub owner_changed: bool,
    pub owner_change_detail: Option<String>,
    pub is_recent: bool,
    pub release_age_days: Option<i64>,
    pub protected: bool,
    pub modified_warning: Option<String>,
    #[serde(default)]
    pub update_risk: crate::model::UpdateRiskInfo,
    pub fingerprint: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdatePlan {
    pub schema_version: String,
    pub plan_id: String,
    pub created_at: String,
    pub fullscreen_active: bool,
    #[serde(default)]
    pub running_as_admin: bool,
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
    #[serde(default)]
    pub allow_version_mismatch: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateProgressEvent {
    pub app_id: String,
    pub app_name: String,
    pub stage: String,
    pub cancellable: bool,
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub message: String,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block_code: Option<BlockCode>,
    pub reason: String,
    pub next_action: Option<String>,
    pub artifact_name: Option<String>,
    pub sha256: Option<String>,
    pub signer_comparison: SignerComparison,
    pub backup_id: Option<String>,
    pub can_rollback: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub preserved_config_files: Vec<PreservedConfigFile>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateRunSummary {
    pub schema_version: String,
    pub plan_id: String,
    pub total: usize,
    pub succeeded: usize,
    pub reboot_required: usize,
    pub user_cancelled: usize,
    pub needs_verification: usize,
    pub failed: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub history_warnings: Vec<String>,
    pub results: Vec<UpdateItemResult>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RollbackOutcome {
    pub backup: BackupRecord,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history_warning: Option<String>,
}

/// 실행 경로 주입 구조체(운영 코드에서는 기본 OS 경로·HTTPS 전용만 사용한다).
#[derive(Default)]
pub struct UpdateRuntime {
    pub winget_exe: Option<String>,
    pub allow_insecure_localhost: bool,
    pub fail_portable_on_rel: Option<String>,
    pub fail_rollback_on_rel: Option<String>,
    pub mock_running_processes: Option<Vec<String>>,
    pub mock_reprobed_version: Option<String>,
    pub mock_installer_command_override: Option<String>,
    pub mock_free_disk_bytes: Option<u64>,
    pub mock_shell_exec_show_hidden: bool,
    pub mock_running_as_admin: Option<bool>,
    pub zip_limits: Option<ZipLimits>,
}

pub struct PlanStore(PathBuf);

impl PlanStore {
    pub fn new(dir: PathBuf) -> Self {
        Self(dir)
    }

    pub fn save(&self, plan: &UpdatePlan) -> Result<()> {
        fs::create_dir_all(&self.0)?;
        let path = self.0.join(format!("{}.json", plan.plan_id));
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, serde_json::to_vec_pretty(plan)?)?;
        if path.exists() {
            let _ = fs::remove_file(&path);
        }
        fs::rename(&tmp, &path)?;
        Ok(())
    }

    pub fn load(&self, plan_id: &str) -> Result<UpdatePlan> {
        let safe_id: String = plan_id
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .collect();
        let path = self.0.join(format!("{safe_id}.json"));
        if !path.exists() {
            return Err(AppKeepError::NotFound(format!(
                "업데이트 계획을 찾지 못함: {plan_id}"
            )));
        }
        let text = fs::read_to_string(path)?;
        Ok(serde_json::from_str(&text)?)
    }
}

pub fn choose_update_method(app: &AppEntry) -> Result<UpdateMethod> {
    match app.management {
        ManagementChannel::Both | ManagementChannel::Winget => Ok(UpdateMethod::Winget),
        ManagementChannel::Github => {
            if app.sources == [SourceKind::Portable] {
                Ok(UpdateMethod::GithubPortable)
            } else {
                Ok(UpdateMethod::GithubInstaller)
            }
        }
        ManagementChannel::Npm | ManagementChannel::Uv => Err(AppKeepError::InvalidInput(format!(
            "npm · uv 도구는 AppKeep에서 업데이트하지 않음. 상세의 업데이트 명령을 복사해 직접 실행: {}",
            app.name
        ))),
        ManagementChannel::Unmanaged => Err(AppKeepError::InvalidInput(format!(
            "연결된 업데이트 출처가 없음: {}",
            app.name
        ))),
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
    if app_ids.is_empty() {
        return Err(AppKeepError::InvalidInput(
            "업데이트할 프로그램을 1개 이상 선택하세요.".into(),
        ));
    }
    let snapshot = InventoryStore::new(paths.inventory_path())
        .load()?
        .ok_or_else(|| AppKeepError::InvalidInput("먼저 scan 또는 check를 실행하세요.".into()))?;

    let config = load_config(paths).unwrap_or_default();
    let running_as_admin = runtime
        .and_then(|r| r.mock_running_as_admin)
        .unwrap_or_else(sys::is_process_elevated);
    let mut items = Vec::new();
    let mut seen_ids = std::collections::HashSet::new();
    for app_id in app_ids {
        if !seen_ids.insert(app_id.clone()) {
            continue;
        }
        let app = snapshot
            .apps
            .iter()
            .find(|a| &a.id == app_id)
            .ok_or_else(|| AppKeepError::NotFound(app_id.clone()))?;

        let method = choose_update_method(app)?;
        let to_version = match method {
            UpdateMethod::Winget => app
                .winget
                .as_ref()
                .and_then(|w| w.available_version.clone())
                .or_else(|| app.latest_version_raw.clone()),
            _ => app.latest_version_raw.clone(),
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

        let (selected_asset, asset_candidates, needs_asset_selection, verification) = match method {
            UpdateMethod::Winget => {
                if running_as_admin && is_user_portable_winget(app) {
                    block_code = Some(BlockCode::AdminContextProhibited);
                    blocked_reason = Some(
                        "사용자 범위 포터블(winget) 프로그램은 관리자 권한에서 업데이트할 수 없습니다. AppKeep을 닫고 일반 권한으로 다시 열거나 이번에 제외하세요."
                            .into(),
                    );
                }
                (
                    None,
                    Vec::new(),
                    false,
                    VerificationInfo {
                        kind: VerificationKind::ChecksumFile,
                        expected_sha256: None,
                        checksum_asset_name: Some("winget 매니페스트 해시 검증".into()),
                        warning: None,
                    },
                )
            }
            UpdateMethod::GithubInstaller | UpdateMethod::GithubPortable => {
                let assets = app
                    .release
                    .as_ref()
                    .map(|r| r.assets.as_slice())
                    .unwrap_or(&[]);
                let (mut picked, candidates, mut needs_sel) =
                    asset::select_assets_for_app(app, assets, std::env::consts::ARCH);
                if let Some(override_name) = asset_overrides.get(&app.id) {
                    if let Some(found) = candidates
                        .iter()
                        .find(|c| c.name.eq_ignore_ascii_case(override_name))
                        .cloned()
                    {
                        picked = Some(found);
                        needs_sel = false;
                    } else {
                        return Err(AppKeepError::InvalidInput(format!(
                            "지정한 배포 파일을 찾지 못함: {override_name}"
                        )));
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
                    asset_version_not_newer = vcheck.not_newer;
                    asset_version_warning = vcheck.warning;

                    if method == UpdateMethod::GithubInstaller {
                        installer_format_warning =
                            asset::installer_format_mismatch_warning(app, sel);
                        if !matches!(
                            sel.kind,
                            AssetKind::InstallerExe
                                | AssetKind::InstallerMsi
                                | AssetKind::PortableExe
                        ) {
                            block_code = Some(BlockCode::UnsupportedAssetFormat);
                            blocked_reason = Some(
                                "선택한 파일은 직접 실행할 수 없는 형식입니다. 릴리스 페이지에서 직접 받아 설치하세요."
                                    .into(),
                            );
                        }
                    }

                    if block_code.is_none() && asset_version_not_newer {
                        block_code = Some(BlockCode::AssetVersionNotNewer);
                        blocked_reason = asset_version_warning.clone();
                    }

                    resolve_verification_info(sel, assets, github_client).await
                } else {
                    let only_archives = asset::has_only_non_executable_windows_archives(
                        assets,
                        method == UpdateMethod::GithubPortable,
                        std::env::consts::ARCH,
                    );
                    block_code = Some(if only_archives {
                        BlockCode::UnsupportedAssetFormat
                    } else {
                        BlockCode::NoExecutableAsset
                    });
                    blocked_reason = Some(if only_archives {
                        "직접 실행할 수 있는 설치 파일(.exe/.msi)이 없고 압축 파일만 제공됩니다. 릴리스 페이지에서 직접 받아 설치하세요."
                            .into()
                    } else {
                        "받을 수 있는 Windows 배포 파일이 없습니다. 릴리스 페이지에서 직접 확인하세요."
                            .into()
                    });
                    VerificationInfo {
                        kind: VerificationKind::None,
                        expected_sha256: None,
                        checksum_asset_name: None,
                        warning: blocked_reason.clone(),
                    }
                };
                (picked, candidates, needs_sel, ver_info)
            }
        };

        let running_processes = match runtime.and_then(|r| r.mock_running_processes.clone()) {
            Some(mocked) => mocked,
            None => sys::find_running_processes_for_app(
                app.install_location.as_deref(),
                app.executable_path.as_deref(),
            ),
        };

        let modified_warning = if let Some(w) = &app.modified_warning {
            Some(w.clone())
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
                format!(
                    "{} → {}",
                    g.original_full_name.as_deref().unwrap_or("이전 소유자"),
                    g.full_name
                )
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

        items.push(UpdatePlanItem {
            app_id: app.id.clone(),
            app_name: app.name.clone(),
            from_version: app.installed_version_raw.clone(),
            to_version,
            management: app.management,
            method,
            winget_id,
            winget_source,
            release_url,
            selected_asset,
            asset_candidates,
            needs_asset_selection,
            asset_version_detected,
            asset_version_mismatch,
            asset_version_not_newer,
            asset_version_warning,
            installer_format_warning,
            block_code,
            blocked_reason,
            verification,
            requires_admin: sys::requires_admin_for_app(app),
            running_processes,
            can_rollback: method == UpdateMethod::GithubPortable,
            owner_changed,
            owner_change_detail,
            is_recent: app.status == AppStatus::Recent,
            release_age_days: app.release.as_ref().and_then(|r| r.age_days),
            protected: app.protected,
            modified_warning,
            update_risk: crate::risk::compute_app_risk(
                app,
                config.risk_overrides.get(&app.canonical_key).copied(),
            ),
            fingerprint,
        });
    }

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
        items,
    };
    PlanStore::new(paths.plans_dir()).save(&plan)?;
    Ok(plan)
}

async fn resolve_verification_info(
    asset: &AssetChoice,
    all_assets: &[crate::model::ReleaseAsset],
    github_client: Option<&GitHubClient>,
) -> VerificationInfo {
    if let Some(digest_hex) = &asset.digest {
        return VerificationInfo {
            kind: VerificationKind::GithubDigest,
            expected_sha256: Some(digest_hex.clone()),
            checksum_asset_name: Some("GitHub 릴리스 digest".into()),
            warning: None,
        };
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
            warning: None,
        };
    }
    VerificationInfo {
        kind: VerificationKind::None,
        expected_sha256: None,
        checksum_asset_name: None,
        warning: Some(
            "SHA-256 검증 정보를 찾지 못했습니다. 진행하려면 별도 확인이 필요합니다.".into(),
        ),
    }
}

/// 설치된 실행 파일이 같은 버전의 공식 배포 파일 해시와 다르면 직접 수정 보호 경고를 반환한다.
pub async fn detect_local_modification(app: &AppEntry, client: &GitHubClient) -> Option<String> {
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

    let rel = client
        .fetch_release_by_tag(&gh.owner, &gh.repo, inst_ver)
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
            "설치된 실행 파일이 같은 버전의 공식 배포 파일과 다릅니다. 직접 수정한 프로그램이라면 '덮어쓰지 않음' 보호를 권장합니다."
                .to_string(),
        )
    } else {
        None
    }
}

/// 저장된 업데이트 계획을 검증하고 실행한다.
pub async fn execute_update_plan(
    paths: &AppPaths,
    plan_id: &str,
    options: &UpdateExecuteOptions,
    cancel: Arc<AtomicBool>,
    on_progress: Option<&(dyn Fn(UpdateProgressEvent) + Send + Sync)>,
) -> Result<UpdateRunSummary> {
    let runtime = UpdateRuntime::default();
    execute_update_plan_with_runtime(paths, plan_id, options, cancel, &runtime, on_progress).await
}

pub async fn execute_update_plan_with_runtime(
    paths: &AppPaths,
    plan_id: &str,
    options: &UpdateExecuteOptions,
    cancel: Arc<AtomicBool>,
    runtime: &UpdateRuntime,
    on_progress: Option<&(dyn Fn(UpdateProgressEvent) + Send + Sync)>,
) -> Result<UpdateRunSummary> {
    let plan = PlanStore::new(paths.plans_dir()).load(plan_id)?;
    let config = load_config(paths).unwrap_or_default();
    let inv_store = InventoryStore::new(paths.inventory_path());
    let mut snapshot = inv_store
        .load()?
        .ok_or_else(|| AppKeepError::InvalidInput("인벤토리가 없습니다.".into()))?;
    let history = HistoryStore::new(paths.history_path());

    let mut results = Vec::new();
    let mut history_warnings = Vec::new();
    let mut inventory_dirty = false;

    for item in &plan.items {
        let emit = |stage: &str, cancellable: bool, dl: u64, total: Option<u64>, msg: String| {
            if let Some(cb) = on_progress {
                cb(UpdateProgressEvent {
                    app_id: item.app_id.clone(),
                    app_name: item.app_name.clone(),
                    stage: stage.to_string(),
                    cancellable,
                    downloaded_bytes: dl,
                    total_bytes: total,
                    message: msg,
                });
            }
        };

        let Some(app_idx) = snapshot.apps.iter().position(|a| a.id == item.app_id) else {
            results.push(make_result(
                item,
                HistoryOutcome::Failed,
                None,
                None,
                "인벤토리에서 프로그램을 찾지 못했습니다.",
                Some("목록을 새로 확인한 뒤 다시 계획을 세우세요."),
                None,
                None,
                SignerComparison::Skipped,
                None,
                Vec::new(),
            ));
            continue;
        };
        let app = snapshot.apps[app_idx].clone();

        // 1. 사전 검사 (취소 가능)
        emit(
            "preflight",
            true,
            0,
            None,
            "계획 일치 여부와 안전 조건을 확인하는 중...".into(),
        );
        if cancel.load(Ordering::Relaxed) {
            let res = make_result(
                item,
                HistoryOutcome::UserCancelled,
                None,
                Some(BlockCode::UserCancelled),
                "사용자가 실행 전에 취소했습니다.",
                None,
                None,
                None,
                SignerComparison::Skipped,
                None,
                Vec::new(),
            );
            record_history_nonfatal(&history, &res, &mut history_warnings);
            results.push(res);
            continue;
        }

        // 계획 지문 대조
        let current_target = match item.method {
            UpdateMethod::Winget => app
                .winget
                .as_ref()
                .and_then(|w| w.available_version.clone())
                .or_else(|| app.latest_version_raw.clone()),
            _ => app.latest_version_raw.clone(),
        };
        let current_asset_digest = item.selected_asset.as_ref().and_then(|sel| {
            app.release
                .as_ref()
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
        if current_fp != item.fingerprint {
            let res = make_result(
                item,
                HistoryOutcome::Failed,
                None,
                Some(BlockCode::PlanDrifted),
                "계획을 만든 뒤 버전·배포 파일·해시 정보가 바뀌어 실행하지 않았습니다.",
                Some("새로 확인 후 업데이트 계획을 다시 생성하세요."),
                item.selected_asset.as_ref().map(|a| a.name.clone()),
                None,
                SignerComparison::Skipped,
                None,
                Vec::new(),
            );
            record_history_nonfatal(&history, &res, &mut history_warnings);
            results.push(res);
            continue;
        }

        // 안전 게이트 확인 (우회 불가 차단 먼저 검사)
        if let Some((code, msg, next)) = check_safety_gates(item, &app, options, runtime) {
            let res = make_result(
                item,
                HistoryOutcome::Failed,
                None,
                Some(code),
                &msg,
                Some(&next),
                item.selected_asset.as_ref().map(|a| a.name.clone()),
                None,
                SignerComparison::Skipped,
                None,
                Vec::new(),
            );
            record_history_nonfatal(&history, &res, &mut history_warnings);
            results.push(res);
            continue;
        }

        let res = match item.method {
            UpdateMethod::Winget => run_winget_update(item, &app, runtime, &emit).await,
            UpdateMethod::GithubInstaller | UpdateMethod::GithubPortable => {
                run_github_update(paths, &config, item, &app, cancel.clone(), runtime, &emit).await
            }
        };

        if matches!(
            res.outcome,
            HistoryOutcome::Succeeded | HistoryOutcome::RebootRequired
        ) && let Some(new_ver) = &res.verified_version
        {
            let target_app = &mut snapshot.apps[app_idx];
            target_app.installed_version_raw = Some(new_ver.clone());
            if target_app.sources.contains(&SourceKind::Portable) {
                let folder_name = target_app
                    .install_location
                    .as_deref()
                    .and_then(|p| Path::new(p).file_name().and_then(|n| n.to_str()));
                let exe_stem = target_app
                    .executable_path
                    .as_deref()
                    .and_then(|p| Path::new(p).file_stem().and_then(|n| n.to_str()));
                let matches_source_name = folder_name
                    .is_some_and(|f| target_app.name.eq_ignore_ascii_case(f))
                    || exe_stem.is_some_and(|s| target_app.name.eq_ignore_ascii_case(s));
                if matches_source_name {
                    let cleaned = crate::detect::pe_version::strip_version_from_name(&target_app.name);
                    if cleaned != target_app.name {
                        target_app.name = cleaned;
                    }
                }
            }
            // 새 버전으로 보안 정보도 다시 판정해 이전 취약 표시가 남지 않게 한다.
            security::refresh_app(
                target_app,
                &SecurityCacheStore::new(paths.security_cache_path()).load(),
                config.min_release_age_days,
                Utc::now(),
            );
            inventory_dirty = true;
        }
        record_history_nonfatal(&history, &res, &mut history_warnings);
        results.push(res);
    }

    if inventory_dirty {
        inv_store.save(&snapshot)?;
    }

    let mut summary = UpdateRunSummary {
        schema_version: SCHEMA_VERSION.to_string(),
        plan_id: plan.plan_id,
        total: results.len(),
        succeeded: 0,
        reboot_required: 0,
        user_cancelled: 0,
        needs_verification: 0,
        failed: 0,
        history_warnings,
        results,
    };
    for r in &summary.results {
        match r.outcome {
            HistoryOutcome::Succeeded => summary.succeeded += 1,
            HistoryOutcome::RebootRequired => summary.reboot_required += 1,
            HistoryOutcome::UserCancelled => summary.user_cancelled += 1,
            HistoryOutcome::NeedsVerification => summary.needs_verification += 1,
            HistoryOutcome::Failed | HistoryOutcome::RolledBack => summary.failed += 1,
        }
    }
    Ok(summary)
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

fn check_safety_gates(
    item: &UpdatePlanItem,
    app: &AppEntry,
    options: &UpdateExecuteOptions,
    runtime: &UpdateRuntime,
) -> Option<(BlockCode, String, String)> {
    let running_as_admin = runtime
        .mock_running_as_admin
        .unwrap_or_else(sys::is_process_elevated);
    // 1. 우회 불가 차단(--allow-unverified 등으로 절대 통과하지 않음)
    if item.block_code == Some(BlockCode::AdminContextProhibited)
        || (item.method == UpdateMethod::Winget
            && running_as_admin
            && is_user_portable_winget(app))
    {
        return Some((
            BlockCode::AdminContextProhibited,
            "사용자 범위 포터블(winget) 프로그램은 관리자 권한에서 업데이트할 수 없습니다."
                .into(),
            "AppKeep을 닫은 뒤 일반 권한으로 다시 열거나 이 항목을 제외하고 진행하세요.".into(),
        ));
    }
    if let Some(code @ (BlockCode::NoExecutableAsset | BlockCode::UnsupportedAssetFormat | BlockCode::AssetVersionNotNewer)) =
        item.block_code
    {
        return Some((
            code,
            item.blocked_reason
                .clone()
                .unwrap_or_else(|| "실행할 수 없는 배포 파일 상태입니다.".into()),
            "릴리스 페이지를 직접 열어 확인하세요.".into(),
        ));
    }
    if matches!(
        item.method,
        UpdateMethod::GithubInstaller | UpdateMethod::GithubPortable
    ) {
        let Some(sel) = &item.selected_asset else {
            return Some((
                BlockCode::NoExecutableAsset,
                "받을 수 있는 Windows 배포 파일이 없습니다.".into(),
                "릴리스 페이지에서 직접 받아 설치하세요.".into(),
            ));
        };
        if item.method == UpdateMethod::GithubInstaller
            && !matches!(
                sel.kind,
                AssetKind::InstallerExe | AssetKind::InstallerMsi | AssetKind::PortableExe
            )
        {
            return Some((
                BlockCode::UnsupportedAssetFormat,
                "선택한 파일은 직접 실행할 수 없는 형식입니다.".into(),
                "릴리스 페이지에서 직접 받아 설치하세요.".into(),
            ));
        }
        if item.asset_version_not_newer {
            return Some((
                BlockCode::AssetVersionNotNewer,
                item.asset_version_warning
                    .clone()
                    .unwrap_or_else(|| "배포 파일 버전이 현재 설치 버전 이하입니다.".into()),
                "릴리스 페이지에 새 버전 파일이 올라왔는지 확인하세요.".into(),
            ));
        }
    }

    // 2. 별도 확인 옵션이 필요한 안전 게이트
    if app.protected && !options.allow_protected {
        return Some((
            BlockCode::ProtectedApp,
            "덮어쓰지 않음으로 보호된 프로그램입니다.".into(),
            "보호를 해제하거나 --allow-protected 옵션으로 명시 확인하세요.".into(),
        ));
    }
    if item.owner_changed && !options.allow_owner_change {
        return Some((
            BlockCode::OwnerChanged,
            "저장소 소유자가 변경된 프로그램입니다.".into(),
            "변경된 소유자를 확인한 뒤 별도 확인 옵션(--allow-owner-change)을 지정하세요.".into(),
        ));
    }
    if item.is_recent && !options.allow_recent {
        return Some((
            BlockCode::RecentRelease,
            "최소 경과일 미만(새로 나옴) 릴리스입니다.".into(),
            "경과일을 확인한 뒤 별도 확인 옵션(--allow-recent)을 지정하세요.".into(),
        ));
    }
    if item.needs_asset_selection {
        return Some((
            BlockCode::AssetSelectionRequired,
            "설치할 배포 파일 후보가 여러 개이거나 모호해 선택이 필요합니다.".into(),
            "확인 화면 또는 --asset 옵션으로 사용할 파일을 고르세요.".into(),
        ));
    }
    if item.asset_version_mismatch && !options.allow_version_mismatch {
        return Some((
            BlockCode::AssetVersionMismatch,
            item.asset_version_warning
                .clone()
                .unwrap_or_else(|| "배포 파일 버전이 릴리스 버전과 다릅니다.".into()),
            "파일 내용을 확인한 뒤 별도 확인 옵션(--allow-version-mismatch)을 지정하세요.".into(),
        ));
    }
    if item.verification.kind == VerificationKind::None && !options.allow_unverified {
        return Some((
            BlockCode::UnverifiedAsset,
            "SHA-256 검증 정보가 없어 자동 실행을 차단했습니다.".into(),
            "릴리스 페이지를 확인한 뒤 별도 확인 옵션(--allow-unverified)을 지정하세요.".into(),
        ));
    }
    let running = match &runtime.mock_running_processes {
        Some(list) => list.clone(),
        None => sys::find_running_processes_for_app(
            app.install_location.as_deref(),
            app.executable_path.as_deref(),
        ),
    };
    if !running.is_empty() {
        return Some((
            BlockCode::RunningProcess,
            format!("프로그램이 실행 중입니다: {}", running.join(", ")),
            "강제 종료하지 않습니다. 프로그램을 직접 닫은 뒤 다시 확인하세요.".into(),
        ));
    }
    None
}

async fn run_winget_update<F>(
    item: &UpdatePlanItem,
    app: &AppEntry,
    runtime: &UpdateRuntime,
    emit: &F,
) -> UpdateItemResult
where
    F: Fn(&str, bool, u64, Option<u64>, String) + Sync,
{
    let Some(pkg_id) = item.winget_id.as_deref().filter(|s| !s.is_empty()) else {
        return make_result(
            item,
            HistoryOutcome::Failed,
            None,
            None,
            "정확한 winget 패키지 ID가 없습니다.",
            Some("목록을 새로 확인하세요."),
            None,
            None,
            SignerComparison::Skipped,
            None,
            Vec::new(),
        );
    };
    emit(
        "apply",
        false,
        0,
        None,
        format!("winget으로 {pkg_id} 업데이트 실행 중 (취소 불가)..."),
    );
    let exe = runtime
        .winget_exe
        .clone()
        .unwrap_or_else(sys::resolve_winget_exe);
    let mut cmd = Command::new(&exe);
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
    cmd.args([
        "--accept-package-agreements",
        "--accept-source-agreements",
        "--disable-interactivity",
    ]);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let output = match cmd.output().await {
        Ok(o) => o,
        Err(e) => {
            return make_result(
                item,
                HistoryOutcome::Failed,
                None,
                None,
                &format!("winget 실행 실패: {e}"),
                Some("winget 설치 상태를 확인하세요."),
                Some(pkg_id.to_string()),
                None,
                SignerComparison::Skipped,
                None,
                Vec::new(),
            );
        }
    };
    let code = output.status.code().unwrap_or(-1);
    match sys::classify_winget_exit_code(code) {
        WingetExitKind::UserCancelled => make_result(
            item,
            HistoryOutcome::UserCancelled,
            None,
            Some(BlockCode::UserCancelled),
            "사용자가 업데이트 또는 권한 요청을 취소했습니다.",
            None,
            Some(pkg_id.to_string()),
            None,
            SignerComparison::Skipped,
            None,
            Vec::new(),
        ),
        WingetExitKind::RebootRequiredForInstall => make_result(
            item,
            HistoryOutcome::Failed,
            None,
            Some(BlockCode::RebootRequiredBeforeInstall),
            "이전 작업으로 인한 재부팅이 필요해 설치를 시작하지 못했습니다 (종료 코드 0x8A15010A).",
            Some("작업을 저장하고 PC를 재부팅한 뒤 업데이트를 다시 실행하세요."),
            Some(pkg_id.to_string()),
            None,
            SignerComparison::Skipped,
            None,
            Vec::new(),
        ),
        WingetExitKind::InUse => make_result(
            item,
            HistoryOutcome::Failed,
            None,
            Some(BlockCode::WingetInUse),
            &format!("프로그램 또는 파일이 사용 중이어서 업데이트하지 못했습니다 (0x{:08X}).", code as u32),
            Some("실행 중인 프로그램과 관련 창을 모두 닫은 뒤 다시 시도하세요."),
            Some(pkg_id.to_string()),
            None,
            SignerComparison::Skipped,
            None,
            Vec::new(),
        ),
        WingetExitKind::InstallInProgress => make_result(
            item,
            HistoryOutcome::Failed,
            None,
            Some(BlockCode::WingetInstallInProgress),
            "다른 설치 작업이 이미 진행 중입니다 (0x8A150102).",
            Some("진행 중인 설치가 끝난 뒤 다시 시도하세요."),
            Some(pkg_id.to_string()),
            None,
            SignerComparison::Skipped,
            None,
            Vec::new(),
        ),
        WingetExitKind::AdminContextProhibited => make_result(
            item,
            HistoryOutcome::Failed,
            None,
            Some(BlockCode::AdminContextProhibited),
            &format!(
                "관리자 권한으로 실행 중이어서 winget이 이 프로그램의 업데이트를 거부했습니다 (0x{:08X}).",
                code as u32
            ),
            Some("AppKeep을 닫은 뒤 일반 권한으로 다시 열어 업데이트를 실행하세요."),
            Some(pkg_id.to_string()),
            None,
            SignerComparison::Skipped,
            None,
            Vec::new(),
        ),
        WingetExitKind::InstallerTypeMismatch => make_result(
            item,
            HistoryOutcome::Failed,
            None,
            Some(BlockCode::WingetInstallerTypeMismatch),
            "현재 설치된 방식과 새 패키지의 설치 형식이 달라 winget으로 자동 업데이트할 수 없습니다 (0x8A15008E).",
            Some("기존 설치 방식을 확인한 뒤 릴리스 페이지나 공식 설치 파일로 직접 업데이트하세요."),
            Some(pkg_id.to_string()),
            None,
            SignerComparison::Skipped,
            None,
            Vec::new(),
        ),
        WingetExitKind::RebootRequiredToFinish => {
            emit(
                "post_verify",
                false,
                0,
                None,
                "설치된 버전을 다시 확인하는 중...".into(),
            );
            let new_ver = reprobe_version(app, runtime).await;
            make_result(
                item,
                HistoryOutcome::RebootRequired,
                new_ver,
                None,
                &format!("업데이트를 마쳤지만 적용을 위해 PC 재부팅이 필요합니다 (0x{:08X}).", code as u32),
                Some("작업을 저장한 뒤 PC를 다시 시작하세요."),
                Some(pkg_id.to_string()),
                None,
                SignerComparison::Skipped,
                None,
                Vec::new(),
            )
        }
        WingetExitKind::Success => {
            emit(
                "post_verify",
                false,
                0,
                None,
                "설치된 버전을 다시 확인하는 중...".into(),
            );
            let new_ver = reprobe_version(app, runtime).await;
            classify_post_verify(
                item,
                code,
                new_ver,
                Some(pkg_id.to_string()),
                None,
                SignerComparison::Skipped,
                None,
                Vec::new(),
            )
        }
        WingetExitKind::Other(raw_code) => make_result(
            item,
            HistoryOutcome::Failed,
            None,
            None,
            &format!("winget 업데이트 실패 (종료 코드 {raw_code} / 0x{:08X})", raw_code as u32),
            Some("프로그램을 닫고 권한과 네트워크 상태를 확인한 뒤 다시 시도하세요."),
            Some(pkg_id.to_string()),
            None,
            SignerComparison::Skipped,
            None,
            Vec::new(),
        ),
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_github_update<F>(
    paths: &AppPaths,
    config: &crate::model::AppConfig,
    item: &UpdatePlanItem,
    app: &AppEntry,
    cancel: Arc<AtomicBool>,
    runtime: &UpdateRuntime,
    emit: &F,
) -> UpdateItemResult
where
    F: Fn(&str, bool, u64, Option<u64>, String) + Sync,
{
    let Some(sel) = &item.selected_asset else {
        return make_result(
            item,
            HistoryOutcome::Failed,
            None,
            Some(BlockCode::NoExecutableAsset),
            "다운로드할 배포 파일이 없습니다.",
            Some("릴리스 페이지를 직접 열어 확인하세요."),
            None,
            None,
            SignerComparison::Skipped,
            None,
            Vec::new(),
        );
    };

    let staging_root = paths
        .downloads_staging_dir()
        .join(format!("{}-{}", item.app_id, Utc::now().format("%Y%m%d%H%M%S%3f")));
    let download_path = staging_root.join(&sel.name);

    emit(
        "download",
        true,
        0,
        Some(sel.size),
        format!("{} 다운로드 중...", sel.name),
    );
    let dl_cb = |bytes: u64, total: Option<u64>| {
        emit(
            "download",
            true,
            bytes,
            total,
            format!("{} 다운로드 중...", sel.name),
        );
    };
    let dl = match verify::download_file_with_sha256(
        &sel.download_url,
        &download_path,
        runtime.allow_insecure_localhost,
        cancel.clone(),
        Some(&dl_cb),
    )
    .await
    {
        Ok(d) => d,
        Err(e) => {
            let cancelled = cancel.load(Ordering::Relaxed);
            let _ = fs::remove_dir_all(&staging_root);
            return make_result(
                item,
                if cancelled {
                    HistoryOutcome::UserCancelled
                } else {
                    HistoryOutcome::Failed
                },
                None,
                cancelled.then_some(BlockCode::UserCancelled),
                &e.to_string(),
                Some("네트워크 상태를 확인한 뒤 다시 시도하세요."),
                Some(sel.name.clone()),
                None,
                SignerComparison::Skipped,
                None,
                Vec::new(),
            );
        }
    };

    emit(
        "verify",
        true,
        dl.bytes,
        Some(dl.bytes),
        "파일 해시와 서명을 검증하는 중...".into(),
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
            &e.to_string(),
            Some("손상되었거나 변조된 파일일 수 있으므로 배포 페이지를 확인하세요."),
            Some(sel.name.clone()),
            Some(dl.sha256),
            SignerComparison::Skipped,
            None,
            Vec::new(),
        );
    }

    let mut signer_cmp =
        verify::compare_signers(app.executable_path.as_deref().map(Path::new), &dl.file_path);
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
            "새 배포 파일의 서명자가 기존 프로그램과 다르거나 서명이 사라졌습니다.",
            Some("배포 출처와 릴리스 공지를 직접 확인하세요."),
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
            "사용자가 적용 전에 취소했습니다.",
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
                    "무설치 프로그램 경로를 확인할 수 없습니다.",
                    Some("프로그램 위치를 확인한 뒤 목록을 새로 확인하세요."),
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
            let effective_stage = if sel.kind == AssetKind::PortableZip {
                let limits = runtime.zip_limits.clone().unwrap_or_default();
                let extracted = match verify::extract_zip_safely(&dl.file_path, &extract_dir, &limits)
                {
                    Ok(dir) => dir,
                    Err(e) => {
                        let _ = fs::remove_dir_all(&staging_root);
                        return make_result(
                            item,
                            HistoryOutcome::Failed,
                            None,
                            None,
                            &e.to_string(),
                            Some("보안 기준을 통과하지 못한 압축 파일이므로 릴리스 페이지를 확인하세요."),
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
                                    "압축 안의 실행 파일 서명자가 기존 프로그램과 다르거나 서명이 사라졌습니다.",
                                    Some("배포 출처와 릴리스 공지를 직접 확인하세요."),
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
                        "교체할 기존 실행 파일 이름을 확인할 수 없어 단일 실행 파일 교체를 중단했습니다.",
                        Some("프로그램 폴더의 실행 파일 위치를 확인한 뒤 다시 스캔하세요."),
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
                        &format!("임시 폴더 생성 실패: {e}"),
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
                        &format!("파일 준비 실패: {e}"),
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

            emit(
                "backup",
                true,
                dl.bytes,
                Some(dl.bytes),
                "기존 폴더를 백업하는 중...".into(),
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
                        &format!("백업 생성 실패: {e}"),
                        Some("디스크 여유 공간과 권한을 확인하세요."),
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
                    "사용자가 파일 교체 직전에 취소했습니다.",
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
                "새 파일로 교체하는 중 (취소 불가)...".into(),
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
                        &format!("교체 준비 실패 (대상 파일 변경 없음): {cause}"),
                        Some("배포 파일 구성과 기존 실행 파일 이름을 확인하세요."),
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
                        &format!("교체 실패 (원래 상태로 복원됨): {cause}"),
                        Some("프로그램이 닫혀 있는지 확인하고 다시 시도하세요."),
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
                        &format!("교체 실패 및 자동 복원 실패: {cause} (복원 오류: {rollback_error})"),
                        Some(&format!(
                            "백업 폴더({backup_dir}\\payload)의 파일을 대상 위치({target_path})로 직접 복사해 복원하세요."
                        )),
                        Some(sel.name.clone()),
                        Some(dl.sha256),
                        signer_cmp,
                        Some(bk.backup_id),
                        Vec::new(),
                    );
                }
            };

            let _ = backup::prune_backups(
                &paths.backups_dir(),
                config.backup_max_count,
                config.backup_max_mb,
            );
            let _ = fs::remove_dir_all(&staging_root);

            emit(
                "post_verify",
                false,
                dl.bytes,
                Some(dl.bytes),
                "설치된 버전을 다시 확인하는 중...".into(),
            );
            let new_ver = reprobe_version(app, runtime).await;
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
                Some(bk.backup_id),
                overlay_outcome.preserved_config_files,
            );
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
                let warn = format!("적용된 버전 기록 저장에 실패했습니다: {e}");
                result.next_action = Some(match result.next_action.take() {
                    Some(prev) => format!("{prev} ({warn})"),
                    None => warn,
                });
            }
            result
        }
        UpdateMethod::GithubInstaller => {
            if !matches!(
                sel.kind,
                AssetKind::InstallerExe | AssetKind::InstallerMsi | AssetKind::PortableExe
            ) {
                let _ = fs::remove_dir_all(&staging_root);
                return make_result(
                    item,
                    HistoryOutcome::Failed,
                    None,
                    Some(BlockCode::UnsupportedAssetFormat),
                    "실행할 수 없는 파일 형식입니다.",
                    Some("릴리스 페이지에서 직접 받아 설치하세요."),
                    Some(sel.name.clone()),
                    Some(dl.sha256),
                    signer_cmp,
                    None,
                    Vec::new(),
                );
            }

            // Mark of the Web 유지
            let referrer = app
                .release
                .as_ref()
                .map(|r| r.html_url.as_str())
                .filter(|s| !s.is_empty())
                .unwrap_or(&dl.final_url);
            let _ = verify::write_zone_identifier(&dl.file_path, referrer, &dl.final_url);

            emit(
                "apply",
                false,
                dl.bytes,
                Some(dl.bytes),
                "설치 프로그램을 여는 중 (취소 불가)...".into(),
            );

            let exec_outcome = if let Some(override_cmd) = &runtime.mock_installer_command_override {
                let mut cmd = Command::new(override_cmd);
                cmd.arg(&dl.file_path);
                #[cfg(windows)]
                cmd.creation_flags(CREATE_NO_WINDOW);
                match cmd.status().await {
                    Ok(s) => ShellExecOutcome::Exited(s.code().unwrap_or(-1)),
                    Err(e) => ShellExecOutcome::Failed(format!("설치 파일 실행 실패: {e}")),
                }
            } else {
                let is_msi = sel.kind == AssetKind::InstallerMsi;
                let file_for_exec = if is_msi {
                    PathBuf::from("msiexec.exe")
                } else {
                    dl.file_path.clone()
                };
                let params_for_exec = is_msi.then(|| format!("/i \"{}\"", dl.file_path.display()));
                let hidden = runtime.mock_shell_exec_show_hidden;
                match tokio::task::spawn_blocking(move || {
                    #[cfg(windows)]
                    if hidden {
                        use windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE;
                        return sys::run_installer_via_shell_execute_with_show(
                            &file_for_exec,
                            params_for_exec.as_deref(),
                            SW_HIDE,
                        );
                    }
                    sys::run_installer_via_shell_execute(
                        &file_for_exec,
                        params_for_exec.as_deref(),
                    )
                })
                .await
                {
                    Ok(o) => o,
                    Err(e) => ShellExecOutcome::Failed(format!("설치 실행 작업 실패: {e}")),
                }
            };

            let code = match exec_outcome {
                ShellExecOutcome::Exited(c) => c,
                ShellExecOutcome::UserCancelled => {
                    let _ = fs::remove_dir_all(&staging_root);
                    return make_result(
                        item,
                        HistoryOutcome::UserCancelled,
                        None,
                        Some(BlockCode::UserCancelled),
                        "사용자가 설치 또는 관리자 권한 요청을 취소했습니다.",
                        None,
                        Some(sel.name.clone()),
                        Some(dl.sha256),
                        signer_cmp,
                        None,
                        Vec::new(),
                    );
                }
                ShellExecOutcome::Failed(msg) => {
                    let _ = fs::remove_dir_all(&staging_root);
                    return make_result(
                        item,
                        HistoryOutcome::Failed,
                        None,
                        None,
                        &msg,
                        Some("관리자 권한 승인 여부와 설치 파일 상태를 확인하세요."),
                        Some(sel.name.clone()),
                        Some(dl.sha256),
                        signer_cmp,
                        None,
                        Vec::new(),
                    );
                }
            };
            let _ = fs::remove_dir_all(&staging_root);

            if sys::is_user_cancelled_code(code) {
                return make_result(
                    item,
                    HistoryOutcome::UserCancelled,
                    None,
                    Some(BlockCode::UserCancelled),
                    "사용자가 설치 또는 관리자 권한 요청을 취소했습니다.",
                    None,
                    Some(sel.name.clone()),
                    Some(dl.sha256),
                    signer_cmp,
                    None,
                    Vec::new(),
                );
            }

            emit(
                "post_verify",
                false,
                dl.bytes,
                Some(dl.bytes),
                "설치된 버전을 다시 확인하는 중...".into(),
            );
            let new_ver = reprobe_version(app, runtime).await;
            classify_post_verify(
                item,
                code,
                new_ver,
                Some(sel.name.clone()),
                Some(dl.sha256),
                signer_cmp,
                None,
                Vec::new(),
            )
        }
        UpdateMethod::Winget => unreachable!(),
    }
}

async fn reprobe_version(app: &AppEntry, runtime: &UpdateRuntime) -> Option<String> {
    if let Some(mock) = &runtime.mock_reprobed_version {
        return Some(mock.clone());
    }
    if app.sources == [SourceKind::Portable]
        && let Some(exe) = app.executable_path.as_deref()
        && let Some(meta) = crate::detect::pe_version::read_pe_metadata(Path::new(exe))
        && let Some(v) = meta.best_version()
    {
        return Some(v);
    }
    if let Some(arp) = app.registry_arp_id.as_deref() {
        let reg_apps = crate::detect::registry::scan_registry();
        if let Some(found) = reg_apps
            .into_iter()
            .find(|r| r.arp_id.eq_ignore_ascii_case(arp))
            && let Some(v) = found.display_version
        {
            return Some(v);
        }
    }
    if let Some(wg_id) = app.winget.as_ref().map(|w| w.package_id.as_str()) {
        let (wg_list, _) = crate::detect::winget::scan_winget().await;
        if let Some(found) = wg_list
            .into_iter()
            .find(|w| w.id.eq_ignore_ascii_case(wg_id))
            && let Some(v) = found.version
        {
            return Some(v);
        }
    }
    None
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
            "실행 파일에 버전 정보가 없고 배포 파일의 체크섬 검증도 없어 새 버전 적용을 자동으로 확정하지 못했습니다.",
            Some("목록을 새로 확인하거나 프로그램을 열어 버전을 직접 확인하세요."),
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
            "실행 파일에 버전 정보가 없어 검증된 배포 파일의 주 실행 파일 SHA-256 일치로 업데이트를 확인했습니다."
                .to_string();
        if !preserved_config_files.is_empty() {
            reason.push_str(&format!(
                " 기존 설정 파일 {}개를 유지했습니다.",
                preserved_config_files.len()
            ));
        }
        return make_result(
            item,
            HistoryOutcome::Succeeded,
            Some(ver.to_string()),
            None,
            &reason,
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
        "실행 파일에 버전 정보가 없고 설치된 주 실행 파일의 SHA-256이 배포 파일과 일치하지 않아 업데이트를 확정하지 못했습니다.",
        Some("설치 폴더의 실행 파일 상태를 확인하고 필요하면 되돌리기를 실행하세요."),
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
    let target = item.to_version.as_deref().unwrap_or("");
    let version_advanced = new_ver.as_deref().is_some_and(|nv| {
        if target.is_empty() {
            return false;
        }
        matches!(
            version::compare_versions(nv, target),
            version::VersionCompare::Equal | version::VersionCompare::Newer
        )
    });

    if sys::is_reboot_required_code(exit_code) {
        return make_result(
            item,
            HistoryOutcome::RebootRequired,
            new_ver,
            None,
            "업데이트를 마쳤지만 적용을 위해 PC 재부팅이 필요합니다.",
            Some("작업을 저장한 뒤 PC를 다시 시작하세요."),
            artifact_name,
            sha256,
            signer_comparison,
            backup_id,
            preserved_config_files,
        );
    }

    if version_advanced {
        let mut reason = "설치된 버전이 새 버전으로 확인되었습니다.".to_string();
        if !preserved_config_files.is_empty() {
            reason.push_str(&format!(
                " 기존 설정 파일 {}개를 유지했습니다.",
                preserved_config_files.len()
            ));
        }
        return make_result(
            item,
            HistoryOutcome::Succeeded,
            new_ver,
            None,
            &reason,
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
            "실행은 끝났지만 설치된 버전이 새 버전으로 확인되지 않았습니다.",
            Some("목록을 새로 확인하거나 프로그램을 열어 버전을 직접 확인하세요."),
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
            &format!("설치가 끝나지 않음(취소했거나 실패함, 종료 코드 {exit_code})"),
            Some("설치 창에서 취소했다면 다시 시도하고, 실패했다면 프로그램 종료 여부와 권한을 확인하세요."),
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
        &format!("업데이트 실패 (종료 코드 {exit_code})"),
        Some("프로그램을 닫고 권한을 확인한 뒤 다시 시도하세요."),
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
    reason: &str,
    next_action: Option<&str>,
    artifact_name: Option<String>,
    sha256: Option<String>,
    signer_comparison: SignerComparison,
    backup_id: Option<String>,
    preserved_config_files: Vec<PreservedConfigFile>,
) -> UpdateItemResult {
    UpdateItemResult {
        app_id: item.app_id.clone(),
        app_name: item.app_name.clone(),
        method: item.method,
        from_version: item.from_version.clone(),
        to_version: item.to_version.clone(),
        verified_version,
        outcome,
        block_code,
        reason: reason.to_string(),
        next_action: next_action.map(str::to_string),
        artifact_name,
        sha256,
        signer_comparison,
        can_rollback: backup_id.is_some(),
        backup_id,
        preserved_config_files,
    }
}

fn record_history_nonfatal(
    store: &HistoryStore,
    res: &UpdateItemResult,
    warnings: &mut Vec<String>,
) {
    let now = Utc::now();
    match store.append(HistoryRecord {
        history_id: format!("hist-{}", now.timestamp_millis()),
        app_id: res.app_id.clone(),
        app_name: res.app_name.clone(),
        timestamp: now.to_rfc3339(),
        method: format!("{:?}", res.method).to_lowercase(),
        from_version: res.from_version.clone(),
        to_version: res.verified_version.clone().or_else(|| res.to_version.clone()),
        artifact_name: res.artifact_name.clone(),
        sha256: res.sha256.clone(),
        outcome: res.outcome,
        message: res.reason.clone(),
        next_action: res.next_action.clone(),
        backup_id: res.backup_id.clone(),
        can_rollback: res.can_rollback,
    }) {
        Ok(Some(corrupt_path)) => warnings.push(format!(
            "기존 기록 파일이 손상되어 별도 보존했습니다: {corrupt_path}"
        )),
        Ok(None) => {}
        Err(e) => warnings.push(format!(
            "업데이트 결과는 완료되었지만 기록 저장에 실패했습니다: {e}"
        )),
    }
}

fn normalize_path_cmp(raw: &str) -> String {
    raw.trim()
        .trim_matches('"')
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_ascii_lowercase()
}

/// 무설치 프로그램의 백업을 복원하고 이력에 기록한다.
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
    let all_backups = backup::list_backups_for_app(&paths.backups_dir(), app_id);
    let active_backups: Vec<&BackupRecord> = all_backups
        .iter()
        .filter(|b| b.rolled_back_at.is_none())
        .collect();
    if active_backups.is_empty() {
        if let Some(req_id) = backup_id
            && all_backups.iter().any(|b| b.backup_id == req_id && b.rolled_back_at.is_some())
        {
            return Err(AppKeepError::InvalidInput(format!(
                "이미 되돌리기를 완료한 백업입니다: {req_id}"
            )));
        }
        return Err(AppKeepError::NotFound(format!("되돌릴 백업이 없음: {app_id}")));
    }

    let latest_active = active_backups[0];
    let mut backup = match backup_id {
        Some(req_id) => {
            if let Some(found) = all_backups.iter().find(|b| b.backup_id == req_id) {
                if found.rolled_back_at.is_some() {
                    return Err(AppKeepError::InvalidInput(format!(
                        "이미 되돌리기를 완료한 백업입니다: {req_id}"
                    )));
                }
                if found.backup_id != latest_active.backup_id {
                    return Err(AppKeepError::InvalidInput(format!(
                        "파일 섞임을 막기 위해 가장 최근 백업({})부터 차례로만 되돌릴 수 있습니다.",
                        latest_active.backup_id
                    )));
                }
                found.clone()
            } else {
                return Err(AppKeepError::NotFound(format!(
                    "되돌릴 백업을 찾지 못함: {req_id}"
                )));
            }
        }
        None => latest_active.clone(),
    };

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
            return Err(AppKeepError::InvalidInput(
                "현재 프로그램 설치 위치를 확인할 수 없어 되돌리기를 중단했습니다.".into(),
            ));
        };
        if normalize_path_cmp(cur) != normalize_path_cmp(&backup.target_path) {
            return Err(AppKeepError::InvalidInput(format!(
                "백업 대상 위치({})가 현재 프로그램 위치({})와 달라 되돌리기를 차단했습니다.",
                backup.target_path, cur
            )));
        }

        let running = match &runtime.mock_running_processes {
            Some(list) => list.clone(),
            None => sys::find_running_processes_for_app(
                app.install_location.as_deref(),
                app.executable_path.as_deref(),
            ),
        };
        if !running.is_empty() {
            return Err(AppKeepError::InvalidInput(format!(
                "프로그램이 실행 중이라 되돌릴 수 없습니다: {}. 직접 닫은 뒤 다시 시도하세요.",
                running.join(", ")
            )));
        }
    } else if let Some(running) = &runtime.mock_running_processes
        && !running.is_empty()
    {
        return Err(AppKeepError::InvalidInput(format!(
            "프로그램이 실행 중이라 되돌릴 수 없습니다: {}. 직접 닫은 뒤 다시 시도하세요.",
            running.join(", ")
        )));
    } else {
        let target_dir = if backup.is_single_file {
            None
        } else {
            Some(backup.target_path.as_str())
        };
        let target_exe = backup.is_single_file.then_some(backup.target_path.as_str());
        let running = sys::find_running_processes_for_app(target_dir, target_exe);
        if !running.is_empty() {
            return Err(AppKeepError::InvalidInput(format!(
                "프로그램이 실행 중이라 되돌릴 수 없습니다: {}. 직접 닫은 뒤 다시 시도하세요.",
                running.join(", ")
            )));
        }
    }

    // 되돌리기 도중 실패에 대비해 현재 영향받는 파일 상태를 임시 스냅샷으로 저장한다.
    let guard_dir = paths
        .backups_dir()
        .join("_rollback_tmp")
        .join(format!("{}-{}", backup.backup_id, Utc::now().timestamp_millis()));
    let guard = backup::snapshot_pre_rollback_state(&backup, &guard_dir)?;

    if let Err(err) =
        backup::restore_portable_backup_with_hook(&backup, runtime.fail_rollback_on_rel.as_deref())
    {
        return match backup::restore_portable_backup(&guard) {
            Ok(()) => {
                let _ = fs::remove_dir_all(&guard_dir);
                Err(AppKeepError::InvalidInput(format!(
                    "되돌리기 도중 실패하여 되돌리기 전 상태로 복원했습니다: {err}"
                )))
            }
            Err(guard_err) => Err(AppKeepError::InvalidInput(format!(
                "되돌리기 실패 및 직전 상태 복원 실패: {err} / 직전 복원 오류: {guard_err} / 백업 위치: {} / 직전 상태 위치: {}",
                backup.backup_dir, guard.backup_dir
            ))),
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

    let config = load_config(paths).unwrap_or_default();
    if let Some(snap) = snap_opt.as_mut()
        && let Some(app) = snap.apps.iter_mut().find(|a| a.id == app_id)
        && let Some(prev) = &backup.from_version
    {
        app.installed_version_raw = Some(prev.clone());
        security::refresh_app(
            app,
            &SecurityCacheStore::new(paths.security_cache_path()).load(),
            config.min_release_age_days,
            Utc::now(),
        );
        inv_store.save(snap)?;
    }

    let now = Utc::now();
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
        message: "백업에서 이전 버전으로 되돌렸습니다.".into(),
        next_action: None,
        backup_id: Some(backup.backup_id.clone()),
        can_rollback: false,
    }) {
        Ok(Some(corrupt)) => Some(format!("기존 기록 파일이 손상되어 별도 보존했습니다: {corrupt}")),
        Ok(None) => None,
        Err(e) => Some(format!("되돌리기는 완료되었지만 기록 저장에 실패했습니다: {e}")),
    };
    Ok(RollbackOutcome {
        backup,
        history_warning,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_plan_item() -> UpdatePlanItem {
        UpdatePlanItem {
            app_id: "mirror-12345678".into(),
            app_name: "mirror-win64".into(),
            from_version: Some("5.1".into()),
            to_version: Some("v5.2".into()),
            management: ManagementChannel::Github,
            method: UpdateMethod::GithubPortable,
            winget_id: None,
            winget_source: None,
            release_url: None,
            selected_asset: None,
            asset_candidates: vec![],
            needs_asset_selection: false,
            asset_version_detected: None,
            asset_version_mismatch: false,
            asset_version_not_newer: false,
            asset_version_warning: None,
            installer_format_warning: None,
            block_code: None,
            blocked_reason: None,
            verification: VerificationInfo {
                kind: VerificationKind::GithubDigest,
                expected_sha256: Some("aaaa".into()),
                checksum_asset_name: None,
                warning: None,
            },
            requires_admin: false,
            running_processes: vec![],
            can_rollback: true,
            owner_changed: false,
            owner_change_detail: None,
            is_recent: false,
            release_age_days: Some(20),
            protected: false,
            modified_warning: None,
            update_risk: crate::model::UpdateRiskInfo::default(),
            fingerprint: "fp".into(),
        }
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
        assert!(unverified.reason.contains("체크섬 검증"));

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
        assert!(mismatch.reason.contains("일치하지 않아"));
    }
}
