//! @file backup.rs
//! @brief 무설치 프로그램 백업 · 사용자 데이터/설정 보존 교체 · 자동 복원 · 되돌리기 · 이력 저장소

use crate::message::{Message, MessageCode};
use crate::model::SCHEMA_VERSION;
use crate::state::write_json_atomic;
use crate::update::failure::InstallFailure;
use crate::update::host;
use crate::update::install_sign::InstallSign;
use crate::update::install_state::{InstallState, StateBasis};
use crate::update::separate_install::SeparateInstall;
use crate::update::system::SystemRevert;
use crate::update::tool::ToolReinstall;
use crate::{PatchCrabError, Result};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fmt;
use std::fs;
use std::path::{Component, Path, PathBuf};

/// 백업 폴더마다 있는 기록
const META: &str = "meta.json";
/// 지우는 동안 백업을 옮겨 두는 폴더
pub(crate) const REMOVING: &str = "_removing";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreservedConfigFile {
    pub relative_path: String,
    pub new_default_path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupRecord {
    pub backup_id: String,
    pub app_id: String,
    pub app_name: String,
    pub from_version: Option<String>,
    pub created_at: String,
    pub target_path: String,
    pub is_single_file: bool,
    pub backup_dir: String,
    pub payload_dir: String,
    pub size_bytes: u64,
    #[serde(default)]
    pub overwritten_files: Vec<String>,
    #[serde(default)]
    pub added_files: Vec<String>,
    #[serde(default)]
    pub preserved_config_files: Vec<PreservedConfigFile>,
    #[serde(default)]
    pub skipped_symlinks: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rolled_back_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub executable_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_applied_version: Option<crate::state::AppliedPortableVersion>,
    /// npm · uv 도구는 파일을 복사하지 않고 이전 버전을 다시 설치해 되돌린다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reinstall: Option<ToolReinstall>,
    /// flatpak · snap은 저장소에 남아 있는 이전 커밋이나 리비전으로 되돌린다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_revert: Option<SystemRevert>,
    /// 백업을 보관하지 않는 설정에서 만든 백업. 이 버전이 설치된 것을 확인하면 지운다.
    /// 파일을 모두 바꾼 뒤에만 적는다. 일부만 바뀌었을 수 있는 백업에는 없으므로 저절로 지워지지 않는다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delete_after: Option<String>,
}

impl BackupRecord {
    /// 바꿀 파일의 목록까지 저장한 백업. 그 전에 꺼졌으면 되돌리는 데 쓸 수 없다.
    /// npm · uv · flatpak · snap은 파일을 복사하지 않아 목록이 없다.
    pub(crate) fn is_complete(&self) -> bool {
        let lists_files = !self.overwritten_files.is_empty() || !self.added_files.is_empty();
        lists_files || self.reinstall.is_some() || self.system_revert.is_some()
    }

    /// 되돌리는 데 쓸 수 있고 아직 쓰지 않은 백업
    pub(crate) fn is_active(&self) -> bool {
        self.rolled_back_at.is_none() && self.is_complete()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverlayOutcome {
    pub preserved_config_files: Vec<PreservedConfigFile>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OverlayError {
    RolledBack {
        cause: Message,
    },
    RollbackFailed {
        cause: Message,
        rollback_error: Message,
        backup_dir: String,
        target_path: String,
    },
    PrecheckFailed {
        cause: Message,
    },
}

impl fmt::Display for OverlayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OverlayError::PrecheckFailed { cause } => cause.fmt(f),
            OverlayError::RolledBack { cause } => msg!(ReplaceRolledBack, cause = cause).fmt(f),
            OverlayError::RollbackFailed {
                cause,
                rollback_error,
                backup_dir,
                target_path,
            } => msg!(
                ReplaceRestoreFailedPaths,
                cause = cause,
                restore_error = rollback_error,
                backup_path = backup_dir,
                target_path = target_path
            )
            .fmt(f),
        }
    }
}

impl std::error::Error for OverlayError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HistoryOutcome {
    Succeeded,
    RebootRequired,
    UserCancelled,
    NeedsVerification,
    Failed,
    RolledBack,
    /// 삭제한 뒤 목록에서 없어진 것을 확인함
    Uninstalled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryRecord {
    pub history_id: String,
    pub app_id: String,
    pub app_name: String,
    pub timestamp: String,
    pub method: String,
    pub from_version: Option<String>,
    pub to_version: Option<String>,
    pub artifact_name: Option<String>,
    pub sha256: Option<String>,
    pub outcome: HistoryOutcome,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_i18n: Option<Message>,
    pub next_action: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_action_i18n: Option<Message>,
    pub backup_id: Option<String>,
    pub can_rollback: bool,
    /// 성공하지 못한 업데이트를 실행한 뒤 다시 읽은 설치 상태와 근거
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub install_state: Option<InstallState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state_basis: Option<StateBasis>,
    /// 이전 버전을 등록하는 설치 파일이 실제로 설치했는지 확인한 근거. 이 값이 없던 버전의 기록에는 없다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub install_sign: Option<InstallSign>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installer_exit_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reinstall_command: Option<String>,
    /// 로그에서 같은 실행의 줄을 찾는 값
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    /// 실행한 뒤 다시 읽은 버전. `to_version`은 읽지 못하면 목표 버전이라 둘을 구분할 수 없다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version_after: Option<String>,
    /// 설치하려던 버전
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_version: Option<String>,
    /// 보관한 winget 로그 사본의 파일 이름(`logs\winget` 아래)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub winget_log: Option<String>,
    /// 새 버전이 기존 등록을 바꾸지 않고 다른 항목으로 설치됨
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub separate_install: Option<SeparateInstall>,
    /// 종료 코드와 설치 로그에서 찾은 실패 이유
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<InstallFailure>,
}

impl HistoryRecord {
    /// 결과만 있는 기록. 나머지는 부르는 쪽에서 채운다.
    pub fn new(app_id: &str, app_name: &str, method: &str, outcome: HistoryOutcome, message: Message) -> Self {
        let now = Utc::now();
        Self {
            history_id: format!("hist-{}", now.timestamp_millis()),
            app_id: app_id.into(),
            app_name: app_name.into(),
            timestamp: now.to_rfc3339(),
            method: method.into(),
            outcome,
            message: message.to_string(),
            message_i18n: Some(message),
            from_version: None,
            to_version: None,
            artifact_name: None,
            sha256: None,
            next_action: None,
            next_action_i18n: None,
            backup_id: None,
            can_rollback: false,
            install_state: None,
            state_basis: None,
            install_sign: None,
            exit_code: None,
            installer_exit_code: None,
            reinstall_command: None,
            run_id: None,
            version_after: None,
            target_version: None,
            winget_log: None,
            separate_install: None,
            failure: None,
        }
    }
}

/// 기록에는 막힌 이유의 코드가 없어 문장의 코드로 구분한다. 화면이 쓰는 `src/updateRun.ts`의 `ADMIN_REASONS`와 같아야 한다(`tests/product.rs`가 확인).
pub const ADMIN_REASONS: [MessageCode; 8] = [
    MessageCode::WingetPackagedServiceNeedsAdmin,
    MessageCode::AdminRequiredByPackage,
    MessageCode::AdminUndeclared,
    MessageCode::AdminUnreadDriver,
    MessageCode::ServiceNeedsAdmin,
    MessageCode::ToolAdminRequired,
    MessageCode::PortableAdminRequired,
    MessageCode::WingetAdminRequired,
];

impl HistoryRecord {
    /// 관리자 권한이 없어 시작하지 않은 기록. 바뀐 것이 없으므로 사용자에게는 실패와 나누어 알린다.
    pub fn not_started_for_admin(&self) -> bool {
        self.outcome == HistoryOutcome::Failed
            && self.install_state.is_none()
            && self.message_i18n.as_ref().is_some_and(|m| ADMIN_REASONS.contains(&m.code))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryLoadResult {
    pub entries: Vec<HistoryRecord>,
    pub corrupted_backup_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct HistoryFile {
    schema_version: String,
    entries: Vec<HistoryRecord>,
}

pub struct HistoryStore(PathBuf);

impl HistoryStore {
    pub fn new(path: PathBuf) -> Self {
        Self(path)
    }

    /// 이 프로그램의 가장 최근 기록이 알려 준, 삭제된 뒤에도 남은 폴더
    pub fn leftover_folder(&self, app_id: &str) -> Result<Option<PathBuf>> {
        Ok(self
            .load()?
            .into_iter()
            .find(|r| r.app_id == app_id)
            .and_then(|r| r.next_action_i18n)
            .and_then(|next| next.find(MessageCode::NextReinstallCommandLeftover)?.text("path").map(PathBuf::from)))
    }

    pub fn load(&self) -> Result<Vec<HistoryRecord>> {
        if !self.0.exists() {
            return Ok(Vec::new());
        }
        let text = fs::read_to_string(&self.0)?;
        let parsed: HistoryFile = serde_json::from_str(&text)?;
        Ok(parsed.entries)
    }

    /// 기록 파일이 손상되어 있으면 원본을 `history.corrupt-<시각>.json`으로 보존하고 빈 목록을 반환한다.
    pub fn load_preserving_corrupt(&self) -> Result<HistoryLoadResult> {
        if !self.0.exists() {
            return Ok(HistoryLoadResult {
                entries: Vec::new(),
                corrupted_backup_path: None,
            });
        }
        let text = fs::read_to_string(&self.0)?;
        match serde_json::from_str::<HistoryFile>(&text) {
            Ok(parsed) => Ok(HistoryLoadResult {
                entries: parsed.entries,
                corrupted_backup_path: None,
            }),
            Err(_) => {
                let ts = Utc::now().format("%Y%m%d%H%M%S%3f");
                let backup_name = format!("history.corrupt-{ts}.json");
                let backup_path = self
                    .0
                    .parent()
                    .map(|p| p.join(&backup_name))
                    .unwrap_or_else(|| PathBuf::from(&backup_name));
                fs::rename(&self.0, &backup_path)?;
                Ok(HistoryLoadResult {
                    entries: Vec::new(),
                    corrupted_backup_path: Some(backup_path.to_string_lossy().to_string()),
                })
            }
        }
    }

    /// 기록을 추가한다. 기존 파일이 손상된 경우 이름을 바꿔 보존한 경로를 반환한다.
    pub fn append(&self, record: HistoryRecord) -> Result<Option<String>> {
        let loaded = self.load_preserving_corrupt()?;
        let mut entries = loaded.entries;
        entries.insert(0, record);
        entries.truncate(500);
        let file = HistoryFile {
            schema_version: SCHEMA_VERSION.to_string(),
            entries,
        };
        write_json_atomic(&self.0, &file)?;
        Ok(loaded.corrupted_backup_path)
    }
}

/// 백업이나 새 파일을 `dst` 자리에 놓는다.
#[cfg(windows)]
fn place_file(src: &Path, dst: &Path) -> std::io::Result<u64> {
    fs::copy(src, dst)
}

/// 기존 파일의 권한을 유지하고, 새 파일에 실행 권한이 있으면 더한다.
#[cfg(not(windows))]
fn place_file(src: &Path, dst: &Path) -> std::io::Result<u64> {
    replace_file(src, dst, |new, old| old.map_or(new, |old| old | (new & 0o111)))
}

/// 교체하는 동안 새 내용을 쓰는 파일. 파일 이름은 255바이트까지만 쓸 수 있어 긴 이름은 앞부분만 쓴다.
#[cfg(not(windows))]
fn unfinished_file(dst: &Path) -> PathBuf {
    let name = dst.file_name().unwrap_or_default().to_string_lossy();
    dst.with_file_name(format!(".{}.patchcrab-new", &name[..name.floor_char_boundary(240)]))
}

/// 교체하다가 끊겨 남은 파일을 지운다.
#[cfg(not(windows))]
fn remove_unfinished(dst: &Path) -> std::io::Result<()> {
    let tmp = unfinished_file(dst);
    if tmp.symlink_metadata().is_ok() { fs::remove_file(&tmp) } else { Ok(()) }
}

/// Windows는 옆에 따로 쓰지 않으므로 남는 파일이 없다.
#[cfg(windows)]
fn remove_unfinished(_dst: &Path) -> std::io::Result<()> {
    Ok(())
}

/// 같은 폴더에 다 쓴 뒤 이름을 바꿔 놓는다. 중간에 끊겨도 이전 파일이 남고, 실행 중인 파일도 내용이 섞이지 않는다.
/// 권한은 새 파일의 것과 이미 있던 파일의 것으로 정해, 이름을 바꾸기 전에 준다.
#[cfg(not(windows))]
fn replace_file(src: &Path, dst: &Path, mode_of: impl Fn(u32, Option<u32>) -> u32) -> std::io::Result<u64> {
    use std::os::unix::fs::{PermissionsExt, symlink};
    remove_unfinished(dst)?;
    let tmp = unfinished_file(dst);
    let placed = (|| {
        if src.is_symlink() {
            symlink(fs::read_link(src)?, &tmp)?;
            return fs::rename(&tmp, dst).map(|()| 0);
        }
        let bytes = fs::copy(src, &tmp)?;
        let mode = |path: &Path| fs::symlink_metadata(path).ok().filter(|m| m.is_file()).map(|m| m.permissions().mode() & 0o777);
        fs::set_permissions(&tmp, fs::Permissions::from_mode(mode_of(mode(src).unwrap_or(0o644), mode(dst))))?;
        fs::File::open(&tmp)?.sync_all()?;
        fs::rename(&tmp, dst)?;
        Ok(bytes)
    })();
    if placed.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    placed
}

/// 실행 파일 하나를 바꿀 때 쓰는 실제 위치. `~/.local/bin/이름`이 다른 곳의 파일을 가리키는 링크이면 링크는 두고 그 파일을 바꾼다.
fn real_file(path: &Path) -> PathBuf {
    if cfg!(windows) || !path.is_symlink() {
        return path.to_path_buf();
    }
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// 대상이 없는 링크도 있는 것으로 본다.
fn is_present(path: &Path) -> bool {
    path.exists() || (cfg!(not(windows)) && path.is_symlink())
}

/// Linux의 압축과 프로그램 폴더에는 링크가 함께 들어 있어, 링크도 파일처럼 백업하고 교체한다.
const KEEPS_LINKS: bool = cfg!(not(windows));

/// 프로그램 폴더 안의 폴더가 다른 곳을 가리키는 링크이면 그 안의 파일은 백업에 없으므로 바꾸지 않는다.
fn crosses_link(root: &Path, relative: &Path) -> bool {
    KEEPS_LINKS && relative.ancestors().skip(1).any(|dir| !dir.as_os_str().is_empty() && root.join(dir).is_symlink())
}

/// 기존 무설치 폴더 또는 단일 실행 파일을 백업 폴더로 복사하고 메타데이터를 저장한다.
pub fn create_portable_backup(
    app_id: &str,
    app_name: &str,
    from_version: Option<&str>,
    target_path: &Path,
    backups_dir: &Path,
) -> Result<BackupRecord> {
    create_portable_backup_with_space_check(
        app_id,
        app_name,
        from_version,
        target_path,
        backups_dir,
        None,
    )
}

pub fn create_portable_backup_with_space_check(
    app_id: &str,
    app_name: &str,
    from_version: Option<&str>,
    target_path: &Path,
    backups_dir: &Path,
    free_space_override: Option<u64>,
) -> Result<BackupRecord> {
    if !target_path.exists() {
        return Err(PatchCrabError::InvalidInput(msg!(BackupTargetMissing, path = target_path.display())));
    }

    let is_single_file = target_path.is_file();
    let mut skipped_symlinks = Vec::new();
    let estimated_bytes = if is_single_file {
        fs::metadata(target_path)?.len()
    } else {
        measure_dir_size_strict(target_path, target_path, &mut skipped_symlinks)?
    };
    let required_bytes = estimated_bytes.saturating_add((estimated_bytes / 10).max(16 * 1024 * 1024));
    let free_bytes = free_space_override.or_else(|| host::free_disk_bytes(backups_dir));
    if let Some(free) = free_bytes
        && free < required_bytes
    {
        return Err(PatchCrabError::InvalidInput(msg!(BackupDiskSpaceLow, required_mb = (required_bytes + 1_048_575) / 1_048_576, free_mb = free / 1_048_576)));
    }

    let now = Utc::now();
    let backup_id = format!(
        "bk-{}-{}",
        now.format("%Y%m%d%H%M%S"),
        now.timestamp_subsec_millis()
    );
    let backup_dir = backups_dir.join(sanitize_path_segment(app_id)).join(&backup_id);
    let payload_dir = backup_dir.join("payload");
    fs::create_dir_all(&payload_dir)?;

    let mut copy_skipped = Vec::new();
    let size_bytes = if is_single_file {
        let file_name = target_path
            .file_name()
            .ok_or_else(|| PatchCrabError::InvalidInput(msg!(BackupFileNameUnknown)))?;
        let dst = payload_dir.join(file_name);
        match fs::copy(target_path, &dst) {
            Ok(n) => n,
            Err(e) => {
                let _ = fs::remove_dir_all(&backup_dir);
                return Err(PatchCrabError::Io(e));
            }
        }
    } else {
        match copy_dir_recursive_strict(target_path, target_path, &payload_dir, &mut copy_skipped) {
            Ok(n) => n,
            Err(e) => {
                let _ = fs::remove_dir_all(&backup_dir);
                return Err(e);
            }
        }
    };

    let record = BackupRecord {
        backup_id,
        app_id: app_id.to_string(),
        app_name: app_name.to_string(),
        from_version: from_version.map(str::to_string),
        created_at: now.to_rfc3339(),
        target_path: target_path.to_string_lossy().to_string(),
        is_single_file,
        backup_dir: backup_dir.to_string_lossy().to_string(),
        payload_dir: payload_dir.to_string_lossy().to_string(),
        size_bytes,
        overwritten_files: Vec::new(),
        added_files: Vec::new(),
        preserved_config_files: Vec::new(),
        skipped_symlinks: if copy_skipped.is_empty() {
            skipped_symlinks
        } else {
            copy_skipped
        },
        rolled_back_at: None,
        executable_path: None,
        previous_applied_version: None,
        reinstall: None,
        system_revert: None,
        delete_after: None,
    };
    save_backup_meta(&record)?;
    Ok(record)
}

/// npm · uv 도구를 되돌릴 때 다시 설치할 버전을 기록한다. 파일은 복사하지 않는다.
pub fn create_reinstall_record(
    backups_dir: &Path,
    app: &crate::model::AppEntry,
    reinstall: ToolReinstall,
) -> Result<BackupRecord> {
    create_version_record(backups_dir, app, Some(reinstall.version.clone()), Some(reinstall), None)
}

/// flatpak · snap을 되돌릴 커밋이나 리비전을 기록한다.
pub fn create_system_record(
    backups_dir: &Path,
    app: &crate::model::AppEntry,
    revert: SystemRevert,
) -> Result<BackupRecord> {
    create_version_record(backups_dir, app, revert.version.clone(), None, Some(revert))
}

fn create_version_record(
    backups_dir: &Path,
    app: &crate::model::AppEntry,
    from_version: Option<String>,
    reinstall: Option<ToolReinstall>,
    system_revert: Option<SystemRevert>,
) -> Result<BackupRecord> {
    let now = Utc::now();
    let backup_id = format!("bk-{}-{}", now.format("%Y%m%d%H%M%S"), now.timestamp_subsec_millis());
    let backup_dir = backups_dir.join(sanitize_path_segment(&app.id)).join(&backup_id);
    fs::create_dir_all(&backup_dir)?;
    let record = BackupRecord {
        backup_id,
        app_id: app.id.clone(),
        app_name: app.name.clone(),
        from_version,
        created_at: now.to_rfc3339(),
        target_path: app.install_location.clone().unwrap_or_default(),
        is_single_file: false,
        payload_dir: backup_dir.join("payload").to_string_lossy().to_string(),
        backup_dir: backup_dir.to_string_lossy().to_string(),
        size_bytes: 0,
        overwritten_files: Vec::new(),
        added_files: Vec::new(),
        preserved_config_files: Vec::new(),
        skipped_symlinks: Vec::new(),
        rolled_back_at: None,
        executable_path: None,
        previous_applied_version: None,
        reinstall,
        system_revert,
        delete_after: None,
    };
    save_backup_meta(&record)?;
    Ok(record)
}

pub fn save_backup_meta(record: &BackupRecord) -> Result<()> {
    cut_here();
    write_json_atomic(&Path::new(&record.backup_dir).join(META), record)?;
    cut_here();
    Ok(())
}

/// 시험에서 이 자리에 왔을 때 프로세스가 꺼진 것처럼 멈춘다.
#[cfg(not(test))]
fn cut_here() {}
#[cfg(test)]
use tests::cut_here;

/// 기존 사용자 설정 파일인지 판별한다(기존 파일이 있을 때만 보존 대상).
pub fn is_user_config_file(rel: &Path) -> bool {
    let ext = rel
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    if matches!(
        ext.as_str(),
        "ini" | "cfg" | "conf" | "toml" | "yaml" | "yml"
    ) {
        return true;
    }
    if matches!(ext.as_str(), "json" | "xml") {
        let stem = rel
            .file_stem()
            .and_then(|s| s.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        return stem.contains("config")
            || stem.contains("settings")
            || stem.contains("preferences");
    }
    false
}

/// 대상 폴더에서 교체할 실행 파일 이름과 정확히 일치하는 단일 exe를 찾는다.
/// 0개이거나 2개 이상이면 오교체를 막기 위해 오류를 반환한다.
pub fn find_replacement_exe_in_dir(dir: &Path, expected_exe_name: &str) -> Result<PathBuf> {
    let expected = expected_exe_name.trim();
    if expected.is_empty() {
        return Err(PatchCrabError::InvalidInput(
            msg!(ReplaceExeNameUnknown),
        ));
    }
    let mut files = Vec::new();
    let mut skipped = Vec::new();
    collect_relative_files_strict(dir, dir, &mut files, &mut skipped)?;
    if cfg!(not(windows)) {
        return find_replacement_program(dir, &files, expected);
    }
    let matches: Vec<PathBuf> = files
        .into_iter()
        .filter(|rel| {
            rel.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
                && rel
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.eq_ignore_ascii_case(expected))
        })
        .map(|rel| dir.join(rel))
        .collect();

    match matches.len() {
        1 => Ok(matches.into_iter().next().unwrap()),
        0 => Err(PatchCrabError::InvalidInput(msg!(ReplaceExeNotFound, file = expected))),
        n => Err(PatchCrabError::InvalidInput(msg!(ReplaceExeAmbiguous, file = expected, count = n))),
    }
}

/// 이름이 같은 실행 파일을 찾고, 없으면 버전과 CPU 표시를 뺀 이름이 같은 것을 찾는다.
/// Linux에서는 `tool-1.2-linux-x86_64`를 `tool`로 바꿔 두고 쓰는 사람이 많다.
fn find_replacement_program(dir: &Path, files: &[PathBuf], expected: &str) -> Result<PathBuf> {
    use crate::detect::{pe_version, program};
    let programs: Vec<&PathBuf> = files.iter().filter(|rel| program::read_binary(&dir.join(rel)).is_some()).collect();
    let plain = |path: &Path| {
        let name = pe_version::strip_version_from_name(&program::stem(path));
        pe_version::strip_version_from_name(&program::without_platform(&name)).to_lowercase()
    };
    let named: Vec<&&PathBuf> = programs.iter().filter(|rel| rel.file_name().is_some_and(|n| n == expected)).collect();
    let found = if named.is_empty() {
        programs.iter().filter(|rel| plain(rel) == plain(Path::new(expected))).collect()
    } else {
        named
    };
    match found.as_slice() {
        [only] => Ok(dir.join(only)),
        [] => Err(PatchCrabError::InvalidInput(msg!(ReplaceExeNotFound, file = expected))),
        many => Err(PatchCrabError::InvalidInput(msg!(ReplaceExeAmbiguous, file = expected, count = many.len()))),
    }
}

/// 새 파일을 기존 폴더 위에 덮어쓴다(기존 설정·사용자 데이터는 보존).
/// 교체 전에 영향받을 전체 파일 목록을 `meta.json`에 먼저 저장한다.
/// 도중 실패하면 실제로 건드린 파일만 백업에서 복원하고 복원 성패를 구분해 반환한다.
pub fn apply_portable_overlay(
    staging_dir: &Path,
    target_path: &Path,
    backup: &mut BackupRecord,
    fail_on_rel_path: Option<&str>,
) -> std::result::Result<OverlayOutcome, OverlayError> {
    apply_portable_overlay_with_hooks(staging_dir, target_path, backup, fail_on_rel_path, None)
}

pub fn apply_portable_overlay_with_hooks(
    staging_dir: &Path,
    target_path: &Path,
    backup: &mut BackupRecord,
    fail_on_rel_path: Option<&str>,
    fail_rollback_on_rel: Option<&str>,
) -> std::result::Result<OverlayOutcome, OverlayError> {
    if backup.is_single_file {
        let file_name = target_path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| OverlayError::PrecheckFailed {
                cause: msg!(TargetExeNameUnknown),
            })?;
        let replacement = find_replacement_exe_in_dir(staging_dir, file_name).map_err(|e| {
            OverlayError::PrecheckFailed {
                cause: e.message(),
            }
        })?;
        space_for(&real_file(target_path), fs::metadata(&replacement).map_or(0, |m| m.len()))?;
        backup.overwritten_files = vec![file_name.to_string()];
        backup.added_files.clear();
        backup.preserved_config_files.clear();
        save_backup_meta(backup).map_err(|e| OverlayError::PrecheckFailed {
            cause: msg!(ReplaceListSaveFailed, detail = e),
        })?;

        if fail_on_rel_path.is_some_and(|p| p.eq_ignore_ascii_case(file_name)) {
            return Err(OverlayError::PrecheckFailed {
                cause: msg!(InjectedFailure, path = file_name),
            });
        }
        if let Err(err) = place_file(&replacement, &real_file(target_path)) {
            return match restore_portable_backup_subset(
                backup,
                &backup.overwritten_files,
                &[],
                fail_rollback_on_rel,
            ) {
                Ok(()) => Err(OverlayError::RolledBack {
                    cause: Message::external(&err),
                }),
                Err(rb_err) => Err(OverlayError::RollbackFailed {
                    cause: Message::external(&err),
                    rollback_error: rb_err.message(),
                    backup_dir: backup.backup_dir.clone(),
                    target_path: backup.target_path.clone(),
                }),
            };
        }
        return Ok(OverlayOutcome {
            preserved_config_files: Vec::new(),
        });
    }

    let mut staged_files = Vec::new();
    let mut staged_skipped = Vec::new();
    collect_relative_files_strict(staging_dir, staging_dir, &mut staged_files, &mut staged_skipped)
        .map_err(|e| OverlayError::PrecheckFailed {
            cause: msg!(ReplaceListReadFailed, detail = e),
        })?;

    // 1단계: 대상 폴더를 건드리기 전에 덮어쓸·추가할·보존할 파일 목록을 계산해 저장한다.
    let mut planned_overwrite = Vec::new();
    let mut planned_add = Vec::new();
    let mut preserved_configs = Vec::new();
    let mut preserved_set = HashSet::new();
    let new_defaults_root = Path::new(&backup.backup_dir).join("new-defaults");

    for rel in &staged_files {
        let rel_str = entry_name(rel);
        let dst = target_path.join(rel);
        if crosses_link(target_path, rel) {
            return Err(OverlayError::PrecheckFailed {
                cause: msg!(ReplaceThroughLink, path = rel_str),
            });
        }
        if is_present(&dst) {
            if is_user_config_file(rel) {
                let default_dst = new_defaults_root.join(rel);
                preserved_configs.push(PreservedConfigFile {
                    relative_path: rel_str.clone(),
                    new_default_path: default_dst.to_string_lossy().to_string(),
                });
                preserved_set.insert(rel_str);
            } else {
                planned_overwrite.push(rel_str);
            }
        } else {
            planned_add.push(rel_str);
        }
    }

    // 새 파일을 옆에 다 쓴 뒤 바꾸므로 대상 디스크에도 자리가 있어야 한다.
    let staged_bytes: u64 =
        staged_files.iter().filter_map(|rel| fs::symlink_metadata(staging_dir.join(rel)).ok()).map(|m| m.len()).sum();
    space_for(target_path, staged_bytes)?;

    backup.overwritten_files = planned_overwrite;
    backup.added_files = planned_add;
    backup.preserved_config_files = preserved_configs.clone();
    save_backup_meta(backup).map_err(|e| OverlayError::PrecheckFailed {
        cause: msg!(ReplaceListSaveFailed, detail = e),
    })?;

    // 보존할 설정 파일의 새 기본본은 대상 폴더 밖(백업 폴더/new-defaults)에 복사해 안내한다.
    for rel in &staged_files {
        let rel_str = entry_name(rel);
        if preserved_set.contains(&rel_str) {
            let src = staging_dir.join(rel);
            let default_dst = new_defaults_root.join(rel);
            if let Some(parent) = default_dst.parent() {
                fs::create_dir_all(parent).map_err(|e| OverlayError::PrecheckFailed {
                    cause: msg!(NewConfigKeepFailed, detail = e),
                })?;
            }
            place_file(&src, &default_dst).map_err(|e| OverlayError::PrecheckFailed {
                cause: msg!(NewConfigCopyFailed, detail = e),
            })?;
        }
    }

    // 2단계: 실제 교체 수행(보존된 설정 파일은 건드리지 않음).
    let mut applied_overwrite = Vec::new();
    let mut applied_add = Vec::new();
    let mut created_dirs: Vec<PathBuf> = Vec::new();

    for rel in &staged_files {
        let rel_str = entry_name(rel);
        if preserved_set.contains(&rel_str) {
            continue;
        }
        let src = staging_dir.join(rel);
        let dst = target_path.join(rel);
        let existed = is_present(&dst);
        if let Some(parent) = dst.parent()
            && !parent.exists()
        {
            if let Err(err) = fs::create_dir_all(parent) {
                return handle_overlay_failure(
                    backup,
                    &applied_overwrite,
                    &applied_add,
                    &created_dirs,
                    msg!(FolderCreateFailed, path = rel_str, detail = err),
                    fail_rollback_on_rel,
                );
            }
            created_dirs.push(parent.to_path_buf());
        }
        // 복사를 시작하기 전에 목록에 넣어, 복사 도중 잘린(truncated) 실패 파일도 복원 대상에 포함한다.
        if existed {
            applied_overwrite.push(rel_str.clone());
        } else {
            applied_add.push(rel_str.clone());
        }
        if fail_on_rel_path.is_some_and(|p| p.eq_ignore_ascii_case(&rel_str)) {
            return handle_overlay_failure(
                backup,
                &applied_overwrite,
                &applied_add,
                &created_dirs,
                msg!(ReplaceFileError, path = rel_str),
                fail_rollback_on_rel,
            );
        }
        cut_here();
        if let Err(err) = place_file(&src, &dst) {
            return handle_overlay_failure(
                backup,
                &applied_overwrite,
                &applied_add,
                &created_dirs,
                msg!(FileCopyFailed, path = rel_str, detail = err),
                fail_rollback_on_rel,
            );
        }
    }

    Ok(OverlayOutcome {
        preserved_config_files: preserved_configs,
    })
}

#[cfg(windows)]
fn space_for(_target: &Path, _bytes: u64) -> std::result::Result<(), OverlayError> {
    Ok(())
}

#[cfg(not(windows))]
fn space_for(target: &Path, bytes: u64) -> std::result::Result<(), OverlayError> {
    let mb = |bytes: u64| (bytes / (1024 * 1024)) as usize;
    match host::free_disk_bytes(target) {
        Some(free) if free < bytes => Err(OverlayError::PrecheckFailed {
            cause: msg!(
                ReplaceDiskSpaceLow,
                drive = host::volume_root(target).unwrap_or_default().display(),
                required_mb = mb(bytes) + 1,
                free_mb = mb(free)
            ),
        }),
        _ => Ok(()),
    }
}

fn handle_overlay_failure(
    backup: &BackupRecord,
    applied_overwrite: &[String],
    applied_add: &[String],
    created_dirs: &[PathBuf],
    cause: Message,
    fail_rollback_on_rel: Option<&str>,
) -> std::result::Result<OverlayOutcome, OverlayError> {
    let rb = restore_portable_backup_subset(
        backup,
        applied_overwrite,
        applied_add,
        fail_rollback_on_rel,
    );
    for dir in created_dirs.iter().rev() {
        let _ = fs::remove_dir(dir);
    }
    match rb {
        Ok(()) => Err(OverlayError::RolledBack { cause }),
        Err(rb_err) => Err(OverlayError::RollbackFailed {
            cause,
            rollback_error: rb_err.message(),
            backup_dir: backup.backup_dir.clone(),
            target_path: backup.target_path.clone(),
        }),
    }
}

/// 백업 기록의 `overwritten_files`만 복원하고 `added_files`만 제거한다.
/// 업데이트가 건드리지 않은 사용자 데이터와 설정은 절대 덮어쓰지 않는다.
pub fn restore_portable_backup(backup: &BackupRecord) -> Result<()> {
    restore_portable_backup_subset(
        backup,
        &backup.overwritten_files,
        &backup.added_files,
        None,
    )
}

pub fn restore_portable_backup_with_hook(
    backup: &BackupRecord,
    fail_on_rel_path: Option<&str>,
) -> Result<()> {
    restore_portable_backup_subset(
        backup,
        &backup.overwritten_files,
        &backup.added_files,
        fail_on_rel_path,
    )
}

fn files_match_size_and_sha256(a: &Path, b: &Path) -> Result<bool> {
    #[cfg(not(windows))]
    {
        use std::os::unix::fs::PermissionsExt;
        let (link_a, link_b) = (fs::read_link(a).ok(), fs::read_link(b).ok());
        if link_a.is_some() || link_b.is_some() {
            return Ok(link_a == link_b);
        }
        let mode = |p: &Path| fs::metadata(p).map(|m| m.permissions().mode() & 0o777);
        if mode(a)? != mode(b)? {
            return Ok(false);
        }
    }
    let meta_a = fs::metadata(a)?;
    let meta_b = fs::metadata(b)?;
    if meta_a.len() != meta_b.len() {
        return Ok(false);
    }
    let ha = crate::update::verify::compute_file_sha256(a)?;
    let hb = crate::update::verify::compute_file_sha256(b)?;
    Ok(ha.eq_ignore_ascii_case(&hb))
}

/// 백업의 권한까지 되돌린다. 새 파일이 더한 실행 권한은 남기지 않는다.
fn restore_file(src: &Path, dst: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    fs::copy(src, dst)?;
    #[cfg(not(windows))]
    replace_file(src, dst, |backed_up, _| backed_up)?;
    Ok(())
}

fn restore_portable_backup_subset(
    backup: &BackupRecord,
    overwritten_files: &[String],
    added_files: &[String],
    fail_on_rel_path: Option<&str>,
) -> Result<()> {
    let target = Path::new(&backup.target_path);
    let payload = Path::new(&backup.payload_dir);

    if backup.is_single_file {
        let file_name = target
            .file_name()
            .ok_or_else(|| PatchCrabError::InvalidInput(msg!(TargetFileNameUnknown)))?;
        if let Some(name) = file_name.to_str()
            && fail_on_rel_path.is_some_and(|p| p.eq_ignore_ascii_case(name))
        {
            return Err(PatchCrabError::Io(std::io::Error::other(msg!(InjectedFailure, path = name))));
        }
        let src = payload.join(file_name);
        if !src.exists() {
            return Err(PatchCrabError::NotFound(msg!(BackupSourceMissing)));
        }
        let target = &real_file(target);
        remove_unfinished(target)?;
        if target.exists() && files_match_size_and_sha256(&src, target).unwrap_or(false) {
            return Ok(());
        }
        restore_file(&src, target)?;
        if !files_match_size_and_sha256(&src, target)? {
            return Err(PatchCrabError::Io(std::io::Error::other(
                msg!(RestoreVerifyFailed),
            )));
        }
        return Ok(());
    }

    if overwritten_files.is_empty() && added_files.is_empty() {
        return Err(PatchCrabError::InvalidInput(
            msg!(BackupListMissing),
        ));
    }

    for added in added_files {
        let rel = validate_relative_entry(added)?;
        if fail_on_rel_path.is_some_and(|p| p.eq_ignore_ascii_case(added)) {
            return Err(PatchCrabError::Io(std::io::Error::other(msg!(InjectedFailure, path = added))));
        }
        let p = target.join(&rel);
        if crosses_link(target, &rel) {
            return Err(PatchCrabError::InvalidInput(msg!(ReplaceThroughLink, path = added)));
        }
        remove_unfinished(&p)?;
        if p.is_file() || (KEEPS_LINKS && p.is_symlink()) {
            fs::remove_file(&p)?;
            if is_present(&p) {
                return Err(PatchCrabError::Io(std::io::Error::other(msg!(AddedFileDeleteFailed, path = added))));
            }
        }
    }

    for rel_str in overwritten_files {
        let rel = validate_relative_entry(rel_str)?;
        if fail_on_rel_path.is_some_and(|p| p.eq_ignore_ascii_case(rel_str)) {
            return Err(PatchCrabError::Io(std::io::Error::other(msg!(InjectedFailure, path = rel_str))));
        }
        let src = payload.join(&rel);
        if !is_present(&src) {
            return Err(PatchCrabError::NotFound(msg!(BackupSourceFileMissing, path = rel_str)));
        }
        let dst = target.join(&rel);
        let through_link = crosses_link(target, &rel);
        if !through_link {
            remove_unfinished(&dst)?;
        }
        // 대상이 백업과 크기·해시가 이미 같으면 쓰지 않고 성공 처리해 잠긴 파일 오탐을 막는다.
        if is_present(&dst) && files_match_size_and_sha256(&src, &dst).unwrap_or(false) {
            continue;
        }
        if through_link {
            return Err(PatchCrabError::InvalidInput(msg!(ReplaceThroughLink, path = rel_str)));
        }
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent)?;
        }
        restore_file(&src, &dst)?;
        if !files_match_size_and_sha256(&src, &dst)? {
            return Err(PatchCrabError::Io(std::io::Error::other(msg!(RestoreVerifyFileFailed, path = rel_str))));
        }
    }
    Ok(())
}

/// 되돌리기 도중 실패에 대비해 현재 대상의 영향받는 파일만 임시 폴더에 저장한다.
pub fn snapshot_pre_rollback_state(backup: &BackupRecord, guard_dir: &Path) -> Result<BackupRecord> {
    if guard_dir.exists() {
        fs::remove_dir_all(guard_dir)?;
    }
    let payload_dir = guard_dir.join("payload");
    fs::create_dir_all(&payload_dir)?;

    let target = Path::new(&backup.target_path);
    let mut guard_overwrite = Vec::new();
    let mut guard_add = Vec::new();

    if backup.is_single_file {
        let file_name = target
            .file_name()
            .ok_or_else(|| PatchCrabError::InvalidInput(msg!(TargetFileNameUnknown)))?;
        if target.exists() {
            fs::copy(target, payload_dir.join(file_name))?;
        }
        guard_overwrite.push(file_name.to_string_lossy().to_string());
    } else {
        for rel_str in backup.overwritten_files.iter().chain(backup.added_files.iter()) {
            let rel = validate_relative_entry(rel_str)?;
            let src = target.join(&rel);
            if src.is_file() || (KEEPS_LINKS && src.is_symlink()) {
                let dst = payload_dir.join(&rel);
                if let Some(parent) = dst.parent() {
                    fs::create_dir_all(parent)?;
                }
                place_file(&src, &dst)?;
                guard_overwrite.push(rel_str.clone());
            } else {
                guard_add.push(rel_str.clone());
            }
        }
    }

    Ok(BackupRecord {
        backup_id: format!("guard-{}", backup.backup_id),
        app_id: backup.app_id.clone(),
        app_name: backup.app_name.clone(),
        from_version: None,
        created_at: Utc::now().to_rfc3339(),
        target_path: backup.target_path.clone(),
        is_single_file: backup.is_single_file,
        backup_dir: guard_dir.to_string_lossy().to_string(),
        payload_dir: payload_dir.to_string_lossy().to_string(),
        size_bytes: 0,
        overwritten_files: guard_overwrite,
        added_files: guard_add,
        preserved_config_files: Vec::new(),
        skipped_symlinks: Vec::new(),
        rolled_back_at: None,
        executable_path: None,
        previous_applied_version: None,
        reinstall: None,
        system_revert: None,
        delete_after: None,
    })
}

/// 되돌리는 데 쓸 수 있는 백업만 최신순으로 반환한다.
pub fn list_active_backups_for_app(backups_dir: &Path, app_id: &str) -> Vec<BackupRecord> {
    list_backups_for_app(backups_dir, app_id).into_iter().filter(BackupRecord::is_active).collect()
}

/// 되돌릴 백업을 정한다. ID를 주지 않으면 가장 최신 백업이고, 파일이 섞이지 않게 최신 백업부터만 되돌릴 수 있다.
pub fn choose_for_rollback(backups_dir: &Path, app_id: &str, backup_id: Option<&str>) -> Result<BackupRecord> {
    let all = list_backups_for_app(backups_dir, app_id);
    let latest = all.iter().find(|b| b.is_active());
    let Some(id) = backup_id else {
        return latest.cloned().ok_or_else(|| PatchCrabError::NotFound(msg!(NoBackupFor, app_id = app_id)));
    };
    match (all.iter().find(|b| b.backup_id == id), latest) {
        (Some(found), _) if found.rolled_back_at.is_some() => {
            Err(PatchCrabError::InvalidInput(msg!(BackupAlreadyUsed, backup_id = id)))
        }
        (Some(found), _) if !found.is_complete() => Err(PatchCrabError::InvalidInput(msg!(BackupListMissing))),
        (Some(found), Some(latest)) if found.backup_id != latest.backup_id => {
            Err(PatchCrabError::InvalidInput(msg!(BackupOrderRequired, backup_id = &latest.backup_id)))
        }
        (Some(found), _) => Ok(found.clone()),
        (None, None) => Err(PatchCrabError::NotFound(msg!(NoBackupFor, app_id = app_id))),
        (None, Some(_)) => Err(PatchCrabError::NotFound(msg!(BackupNotFound, backup_id = id))),
    }
}

/// 바꾼 파일이 없거나 이미 복원해 필요 없는 백업을 지운다.
/// 기록부터 지워, 폴더를 다 지우지 못해도 되돌릴 수 있는 백업으로 보이지 않는다.
pub fn delete_backup_dir(backups_dir: &Path, backup: &BackupRecord) -> Result<bool> {
    let dir = Path::new(&backup.backup_dir);
    if !backups_dir.is_dir() || check_inside_root(dir, &fs::canonicalize(backups_dir)?)?.is_none() {
        return Ok(false);
    }
    remove_meta(dir)?;
    let moved = move_out(backups_dir, dir)?;
    let _ = dir.parent().map(fs::remove_dir);
    delete_moved(backups_dir, &moved)?;
    Ok(true)
}

fn remove_meta(dir: &Path) -> Result<()> {
    match fs::remove_file(dir.join(META)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}

/// 지울 백업을 백업 폴더 안의 `_removing`으로 옮긴다. 사용 중인 파일이 있으면 여기에서 멈추므로 백업이 반만 지워지지 않는다.
pub(crate) fn move_out(backups_dir: &Path, dir: &Path) -> Result<PathBuf> {
    let canon_root = fs::canonicalize(backups_dir)?;
    check_inside_root(dir, &canon_root)?;
    let holding = backups_dir.join(REMOVING);
    fs::create_dir_all(&holding)?;
    let moved = holding.join(dir.file_name().unwrap_or_default());
    if dir != moved {
        remove_dir_inside_root(&moved, &canon_root)?;
        cut_here();
        fs::rename(dir, &moved)?;
        cut_here();
    }
    Ok(moved)
}

/// `_removing`으로 옮긴 백업을 지운다. 기록이 남아 있으면 바꾼 파일의 목록을 아직 넘기지 않은 것이므로 기록부터 지운다.
pub(crate) fn delete_moved(backups_dir: &Path, moved: &Path) -> Result<()> {
    remove_meta(moved)?;
    cut_here();
    let removed = remove_dir_inside_root(moved, &fs::canonicalize(backups_dir)?);
    let _ = fs::remove_dir(backups_dir.join(REMOVING));
    removed.map(|_| ())
}

/// 백업 폴더의 기록. 복사하다가 멈춘 폴더에는 없다.
pub(crate) fn read_backup_meta(dir: &Path) -> Option<BackupRecord> {
    let mut record: BackupRecord = serde_json::from_str(&fs::read_to_string(dir.join(META)).ok()?).ok()?;
    // meta.json에 적힌 경로 문자열 대신 실제로 읽은 폴더 경로를 신뢰한다.
    record.backup_dir = dir.to_string_lossy().to_string();
    record.payload_dir = dir.join("payload").to_string_lossy().to_string();
    for file in &mut record.preserved_config_files {
        file.new_default_path = dir.join("new-defaults").join(&file.relative_path).to_string_lossy().to_string();
    }
    Some(record)
}

pub fn list_backups_for_app(backups_dir: &Path, app_id: &str) -> Vec<BackupRecord> {
    let app_dir = backups_dir.join(sanitize_path_segment(app_id));
    let Ok(entries) = fs::read_dir(app_dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry_res in entries {
        let Ok(entry) = entry_res else {
            continue;
        };
        let actual_dir = entry.path();
        if is_real_dir(&actual_dir) {
            out.extend(read_backup_meta(&actual_dir));
        }
    }
    out.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    out
}

pub fn find_backup(
    backups_dir: &Path,
    app_id: &str,
    backup_id: Option<&str>,
) -> Option<BackupRecord> {
    let list = list_active_backups_for_app(backups_dir, app_id);
    match backup_id {
        Some(id) => list.into_iter().find(|b| b.backup_id == id),
        None => list.into_iter().next(),
    }
}

/// 한도에 맞추려고 지울 백업과, 지운 뒤에 남는 용량
#[derive(Debug, Default)]
pub(crate) struct PrunePlan {
    pub remove: Vec<(PathBuf, BackupRecord)>,
    pub remaining_bytes: u64,
}

/// 앱별 최대 보관 개수와 전체 최대 용량(MB)을 넘는 오래된 백업을 고른다.
/// 앱별 최신 백업 1개는 용량 상한을 넘더라도 고르지 않는다.
pub(crate) fn plan_prune(backups_dir: &Path, max_count_per_app: usize, max_total_mb: u64) -> Result<PrunePlan> {
    if !backups_dir.is_dir() {
        return Ok(PrunePlan::default());
    }
    let keep_per_app = max_count_per_app.max(1);
    let mut plan = PrunePlan::default();
    let mut removable_candidates: Vec<(PathBuf, BackupRecord)> = Vec::new();

    for app_entry_res in fs::read_dir(backups_dir)? {
        let app_entry = app_entry_res?;
        let app_path = app_entry.path();
        let internal = app_entry.file_name().to_str().is_some_and(|n| n.starts_with('_'));
        if internal || !is_real_dir(&app_path) {
            continue;
        }
        let mut records: Vec<(PathBuf, BackupRecord)> = Vec::new();
        for bk_res in fs::read_dir(&app_path)? {
            let actual_dir = bk_res?.path();
            if is_real_dir(&actual_dir)
                && let Some(rec) = read_backup_meta(&actual_dir)
            {
                records.push((actual_dir, rec));
            }
        }
        records.sort_by(|a, b| b.1.created_at.cmp(&a.1.created_at));
        let mut active_seen = 0usize;
        for (actual_dir, rec) in records {
            if rec.rolled_back_at.is_some() {
                // 이미 되돌린 백업은 보호 대상에서 제외하고 정리 후보로 둔다.
                removable_candidates.push((actual_dir, rec));
                continue;
            }
            // 쓸 수 없거나 곧 지울 백업이 최신 자리를 차지해 보관한 백업을 밀어내지 않게 한다.
            if !rec.is_complete() || rec.delete_after.is_some() {
                continue;
            }
            if active_seen == 0 {
                // 앱별 최신 활성 백업은 어떤 상한 조건에서도 보존한다.
                plan.remaining_bytes = plan.remaining_bytes.saturating_add(rec.size_bytes);
            } else if active_seen >= keep_per_app {
                plan.remove.push((actual_dir, rec));
            } else {
                removable_candidates.push((actual_dir, rec));
            }
            active_seen += 1;
        }
    }

    let limit_bytes = max_total_mb.saturating_mul(1024 * 1024);
    plan.remaining_bytes = plan
        .remaining_bytes
        .saturating_add(removable_candidates.iter().map(|(_, r)| r.size_bytes).sum::<u64>());
    removable_candidates.sort_by(|a, b| a.1.created_at.cmp(&b.1.created_at));
    for (actual_dir, rec) in removable_candidates {
        if plan.remaining_bytes <= limit_bytes {
            break;
        }
        plan.remaining_bytes = plan.remaining_bytes.saturating_sub(rec.size_bytes);
        plan.remove.push((actual_dir, rec));
    }
    Ok(plan)
}

/// 링크나 정션이 아닌 폴더
fn is_real_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
}

/// 백업 폴더 안의 실제 폴더인지 확인하고 정규화한 경로를 돌려준다. 폴더가 없으면 `None`이다.
/// 다른 백업을 가리키는 링크를 따라가지 않도록, 링크는 백업 폴더 안을 가리켜도 거절한다.
pub(crate) fn check_inside_root(dir: &Path, canon_root: &Path) -> Result<Option<PathBuf>> {
    let Ok(canon_dir) = fs::canonicalize(dir) else {
        return Ok(None);
    };
    if !is_real_dir(dir) || !canon_dir.starts_with(canon_root) || canon_dir == *canon_root {
        return Err(PatchCrabError::InvalidInput(msg!(BackupDeleteOutsideRoot, path = dir.display())));
    }
    Ok(Some(canon_dir))
}

pub(crate) fn remove_dir_inside_root(dir: &Path, canon_root: &Path) -> Result<bool> {
    let Some(canon_dir) = check_inside_root(dir, canon_root)? else {
        return Ok(false);
    };
    fs::remove_dir_all(&canon_dir)?;
    Ok(true)
}

/// 백업 기록에 적는 상대 경로. Linux에서 `\\`는 파일 이름에 쓸 수 있는 글자이다.
pub(crate) fn entry_name(relative: &Path) -> String {
    let text = relative.to_string_lossy();
    if cfg!(windows) { text.replace('\\', "/") } else { text.into_owned() }
}

fn validate_relative_entry(raw: &str) -> Result<PathBuf> {
    if raw.is_empty() || raw.contains('\0') || (cfg!(windows) && raw.contains(':')) {
        return Err(PatchCrabError::InvalidInput(msg!(BackupPathInvalid, path = raw)));
    }
    let norm = if cfg!(windows) { raw.replace('\\', "/") } else { raw.to_string() };
    if norm.starts_with('/') {
        return Err(PatchCrabError::InvalidInput(msg!(BackupPathAbsolute, path = raw)));
    }
    let mut out = PathBuf::new();
    for comp in Path::new(&norm).components() {
        match comp {
            Component::Normal(seg) => out.push(seg),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(PatchCrabError::InvalidInput(msg!(BackupPathUnsafe, path = raw)));
            }
        }
    }
    if out.as_os_str().is_empty() {
        return Err(PatchCrabError::InvalidInput(msg!(BackupPathEmpty, path = raw)));
    }
    Ok(out)
}

/// 폴더 안 파일의 크기를 더한다. 링크가 가리키는 파일은 세지 않는다.
pub(crate) fn folder_size(dir: &Path) -> Result<u64> {
    measure_dir_size_strict(dir, dir, &mut Vec::new())
}

fn measure_dir_size_strict(root: &Path, dir: &Path, skipped: &mut Vec<String>) -> Result<u64> {
    let mut bytes = 0u64;
    for entry_res in fs::read_dir(dir)? {
        let entry = entry_res?;
        let path = entry.path();
        let meta = fs::symlink_metadata(&path)?;
        if meta.file_type().is_symlink() {
            if let Ok(rel) = path.strip_prefix(root).map(entry_name)
                && !KEEPS_LINKS
            {
                skipped.push(rel);
            }
            continue;
        }
        if meta.is_dir() {
            bytes = bytes.saturating_add(measure_dir_size_strict(root, &path, skipped)?);
        } else if meta.is_file() {
            bytes = bytes.saturating_add(meta.len());
        }
    }
    Ok(bytes)
}

/// 폴더의 내용을 새 폴더로 복사한다.
pub(crate) fn copy_folder(from: &Path, to: &Path) -> Result<()> {
    copy_dir_recursive_strict(from, from, to, &mut Vec::new()).map(|_| ())
}

fn copy_dir_recursive_strict(
    root: &Path,
    src: &Path,
    dst: &Path,
    skipped: &mut Vec<String>,
) -> Result<u64> {
    let mut bytes = 0u64;
    fs::create_dir_all(dst)?;
    for entry_res in fs::read_dir(src)? {
        let entry = entry_res?;
        let path = entry.path();
        let meta = fs::symlink_metadata(&path)?;
        let target = dst.join(entry.file_name());
        if meta.file_type().is_symlink() {
            if KEEPS_LINKS {
                place_file(&path, &target)?;
            } else if let Ok(rel) = path.strip_prefix(root) {
                skipped.push(entry_name(rel));
            }
            continue;
        }
        if meta.is_dir() {
            bytes = bytes.saturating_add(copy_dir_recursive_strict(root, &path, &target, skipped)?);
        } else if meta.is_file() {
            bytes = bytes.saturating_add(fs::copy(&path, &target)?);
        }
    }
    Ok(bytes)
}

pub(crate) fn collect_relative_files_strict(
    root: &Path,
    dir: &Path,
    out: &mut Vec<PathBuf>,
    skipped: &mut Vec<String>,
) -> Result<()> {
    for entry_res in fs::read_dir(dir)? {
        let entry = entry_res?;
        let path = entry.path();
        let meta = fs::symlink_metadata(&path)?;
        if meta.file_type().is_symlink() && !KEEPS_LINKS {
            if let Ok(rel) = path.strip_prefix(root) {
                skipped.push(entry_name(rel));
            }
            continue;
        }
        if meta.is_dir() {
            collect_relative_files_strict(root, &path, out, skipped)?;
        } else if meta.is_file() || meta.file_type().is_symlink() {
            let rel = path
                .strip_prefix(root)
                .map_err(|e| PatchCrabError::InvalidInput(msg!(BackupRelativePathFailed, detail = e)))?;
            out.push(rel.to_path_buf());
        }
    }
    out.sort();
    Ok(())
}

pub(crate) fn sanitize_path_segment(raw: &str) -> String {
    raw.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::testing::program;
    use crate::update::stored_backups::prune;
    use std::cell::Cell;

    thread_local! {
        static STEPS_LEFT: Cell<Option<usize>> = const { Cell::new(None) };
    }

    pub(super) fn cut_here() {
        match STEPS_LEFT.get() {
            Some(0) => {
                STEPS_LEFT.set(None);
                panic!("꺼짐");
            }
            left => STEPS_LEFT.set(left.map(|n| n - 1)),
        }
    }

    /// `work`를 하는 동안 `steps`번째 단계에서 프로세스가 꺼진 것처럼 멈춘다. 끝까지 갔으면 참이다.
    pub(crate) fn finishes_within(steps: usize, work: impl FnOnce()) -> bool {
        STEPS_LEFT.set(Some(steps));
        let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).is_ok();
        STEPS_LEFT.set(None);
        done
    }

    #[test]
    fn overlay_preserves_user_data_and_rolls_back_on_failure() {
        let tmp = tempfile::tempdir().unwrap();
        let app_dir = tmp.path().join("app");
        let stage = tmp.path().join("stage");
        let backups = tmp.path().join("backups");
        fs::create_dir_all(&app_dir).unwrap();
        fs::create_dir_all(&stage).unwrap();

        fs::write(app_dir.join("app.exe"), b"v1-binary").unwrap();
        fs::write(app_dir.join("user-settings.json"), b"{\"theme\":\"dark\"}").unwrap();
        fs::write(stage.join("app.exe"), b"v2-binary").unwrap();
        fs::write(stage.join("new-lib.dll"), b"dll-v2").unwrap();

        // 실패 주입: 두 번째 파일에서 실패하면 v1 복원 및 신규 파일 제거, 사용자 설정 유지
        let mut bk = create_portable_backup(
            "demo-11111111",
            "Demo",
            Some("1.0.0"),
            &app_dir,
            &backups,
        )
        .unwrap();
        let err = apply_portable_overlay(&stage, &app_dir, &mut bk, Some("new-lib.dll"));
        assert!(matches!(err, Err(OverlayError::RolledBack { .. })));
        assert_eq!(fs::read(app_dir.join("app.exe")).unwrap(), b"v1-binary");
        assert!(!app_dir.join("new-lib.dll").exists());
        assert_eq!(
            fs::read(app_dir.join("user-settings.json")).unwrap(),
            b"{\"theme\":\"dark\"}"
        );

        // 정상 교체 후 사용자 설정 보존 + 명시적 되돌리기
        std::thread::sleep(std::time::Duration::from_millis(10));
        let mut bk2 = create_portable_backup(
            "demo-11111111",
            "Demo",
            Some("1.0.0"),
            &app_dir,
            &backups,
        )
        .unwrap();
        apply_portable_overlay(&stage, &app_dir, &mut bk2, None).unwrap();
        assert_eq!(fs::read(app_dir.join("app.exe")).unwrap(), b"v2-binary");
        assert!(app_dir.join("new-lib.dll").exists());
        assert_eq!(
            fs::read(app_dir.join("user-settings.json")).unwrap(),
            b"{\"theme\":\"dark\"}"
        );

        restore_portable_backup(&bk2).unwrap();
        assert_eq!(fs::read(app_dir.join("app.exe")).unwrap(), b"v1-binary");
        assert!(!app_dir.join("new-lib.dll").exists());
        assert_eq!(
            fs::read(app_dir.join("user-settings.json")).unwrap(),
            b"{\"theme\":\"dark\"}"
        );

        // 보관 개수 정리
        let removed = prune(&backups, 1, 1024).unwrap();
        assert_eq!(removed, 1);
    }

    #[test]
    fn repro_rollback_preserves_post_update_user_data() {
        let tmp = tempfile::tempdir().unwrap();
        let app_dir = tmp.path().join("app");
        let stage = tmp.path().join("stage");
        let backups = tmp.path().join("backups");
        fs::create_dir_all(&app_dir).unwrap();
        fs::create_dir_all(&stage).unwrap();

        fs::write(app_dir.join("app.exe"), b"v1-binary").unwrap();
        fs::write(app_dir.join("user.db"), b"before-update").unwrap();
        fs::write(stage.join("app.exe"), b"v2-binary").unwrap();
        fs::write(stage.join("extra.dll"), b"dll-v2").unwrap();

        let mut bk = create_portable_backup(
            "demo-33333333",
            "Demo",
            Some("1.0.0"),
            &app_dir,
            &backups,
        )
        .unwrap();
        apply_portable_overlay(&stage, &app_dir, &mut bk, None).unwrap();

        // 업데이트 이후 사용자가 바꾼 데이터는 되돌리기 때도 보존되어야 함
        fs::write(app_dir.join("user.db"), b"after-update-user-change").unwrap();

        restore_portable_backup(&bk).unwrap();
        assert_eq!(fs::read(app_dir.join("app.exe")).unwrap(), b"v1-binary");
        assert!(!app_dir.join("extra.dll").exists());
        assert_eq!(
            fs::read(app_dir.join("user.db")).unwrap(),
            b"after-update-user-change"
        );
    }

    #[test]
    fn repro_overlay_persists_manifest_before_mutating_target() {
        let tmp = tempfile::tempdir().unwrap();
        let app_dir = tmp.path().join("app");
        let stage = tmp.path().join("stage");
        let backups = tmp.path().join("backups");
        fs::create_dir_all(&app_dir).unwrap();
        fs::create_dir_all(&stage).unwrap();

        fs::write(app_dir.join("app.exe"), b"v1").unwrap();
        fs::write(stage.join("app.exe"), b"v2").unwrap();
        fs::write(stage.join("b.dll"), b"dll").unwrap();

        let mut bk = create_portable_backup(
            "demo-44444444",
            "Demo",
            Some("1.0.0"),
            &app_dir,
            &backups,
        )
        .unwrap();
        let _ = apply_portable_overlay(&stage, &app_dir, &mut bk, Some("b.dll"));

        let meta_text = fs::read_to_string(Path::new(&bk.backup_dir).join("meta.json")).unwrap();
        let saved: BackupRecord = serde_json::from_str(&meta_text).unwrap();
        assert!(saved.overwritten_files.iter().any(|f| f == "app.exe"));
        assert!(saved.added_files.iter().any(|f| f == "b.dll"));
    }

    #[test]
    fn repro_prune_backups_protects_latest_per_app_and_ignores_meta_path() {
        let tmp = tempfile::tempdir().unwrap();
        let app_dir = tmp.path().join("app");
        let backups = tmp.path().join("backups");
        let innocent_outside = tmp.path().join("outside-keep");
        fs::create_dir_all(&app_dir).unwrap();
        fs::create_dir_all(&innocent_outside).unwrap();
        fs::write(innocent_outside.join("important.txt"), b"do-not-delete").unwrap();
        fs::write(app_dir.join("app.exe"), vec![1u8; 2048]).unwrap();

        let bk1 = create_portable_backup(
            "demo-55555555",
            "Demo",
            Some("1.0.0"),
            &app_dir,
            &backups,
        )
        .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(15));
        let mut bk2 = create_portable_backup(
            "demo-55555555",
            "Demo",
            Some("2.0.0"),
            &app_dir,
            &backups,
        )
        .unwrap();
        bk2.overwritten_files = vec!["app.exe".into()];
        save_backup_meta(&bk2).unwrap();

        // meta.json의 backup_dir 문자열을 외부 경로로 변조
        let mut tampered = bk1.clone();
        tampered.backup_dir = innocent_outside.to_string_lossy().to_string();
        tampered.overwritten_files = vec!["app.exe".into()];
        fs::write(
            Path::new(&bk1.backup_dir).join("meta.json"),
            serde_json::to_vec_pretty(&tampered).unwrap(),
        )
        .unwrap();

        // 용량 상한이 0MB라도 앱별 최신 백업(bk2)은 남아야 하고 외부 폴더는 절대 지우지 말아야 함
        let _ = prune(&backups, 1, 0).unwrap();
        assert!(innocent_outside.join("important.txt").exists());
        assert!(Path::new(&bk2.backup_dir).exists());
        assert!(!Path::new(&bk1.backup_dir).exists());
    }

    #[test]
    fn leftover_folder_comes_from_the_latest_record_of_the_app() {
        let tmp = tempfile::tempdir().unwrap();
        let store = HistoryStore::new(tmp.path().join("history.json"));
        let leftover = |path: &str| msg!(NextReinstallCommandLeftover, path = path);
        let save = |app_id: &str, next: Option<Message>| {
            let record = serde_json::json!({
                "history_id": "h", "app_id": app_id, "app_name": "Sample", "timestamp": "2026-01-01T00:00:00Z", "method": "winget",
                "from_version": null, "to_version": null, "artifact_name": null, "sha256": null, "outcome": "failed", "message": "",
                "next_action": null, "next_action_i18n": next, "backup_id": null, "can_rollback": false,
            });
            store.append(serde_json::from_value(record).unwrap()).unwrap();
        };
        assert_eq!(store.leftover_folder("a").unwrap(), None);
        save("a", Some(msg!(NextWithWarning, action = leftover("old"), warning = msg!(NextRestartAdvised))));
        assert_eq!(store.leftover_folder("a").unwrap(), Some(PathBuf::from("old")));
        save("b", Some(leftover("other")));
        assert_eq!(store.leftover_folder("a").unwrap(), Some(PathBuf::from("old")));
        // 다시 설치한 뒤에는 이전 기록의 폴더를 열지 않는다.
        save("a", None);
        assert_eq!(store.leftover_folder("a").unwrap(), None);
    }

    #[test]
    fn repro_history_corrupt_file_is_preserved_not_overwritten() {
        let tmp = tempfile::tempdir().unwrap();
        let hist_path = tmp.path().join("history.json");
        fs::write(&hist_path, b"{not-valid-json").unwrap();

        let store = HistoryStore::new(hist_path.clone());
        let corrupt_path = store
            .append(HistoryRecord {
                history_id: "hist-1".into(),
                app_id: "demo-11111111".into(),
                app_name: "Demo".into(),
                timestamp: Utc::now().to_rfc3339(),
                method: "winget".into(),
                from_version: Some("1.0.0".into()),
                to_version: Some("2.0.0".into()),
                artifact_name: None,
                sha256: None,
                outcome: HistoryOutcome::Succeeded,
                message: "ok".into(),
                message_i18n: None,
                next_action: None,
                next_action_i18n: None,
                backup_id: None,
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
            })
            .unwrap();
        assert!(corrupt_path.is_some());

        let preserved: Vec<PathBuf> = fs::read_dir(tmp.path())
            .unwrap()
            .filter_map(|e| e.ok().map(|x| x.path()))
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("history.corrupt-"))
            })
            .collect();
        assert_eq!(preserved.len(), 1);
        assert_eq!(fs::read(&preserved[0]).unwrap(), b"{not-valid-json");
    }

    #[test]
    fn overlay_reports_rollback_failure_with_backup_path() {
        let tmp = tempfile::tempdir().unwrap();
        let app_dir = tmp.path().join("app");
        let stage = tmp.path().join("stage");
        let backups = tmp.path().join("backups");
        fs::create_dir_all(&app_dir).unwrap();
        fs::create_dir_all(&stage).unwrap();
        fs::write(app_dir.join("a.exe"), b"v1").unwrap();
        fs::write(stage.join("a.exe"), b"v2").unwrap();
        fs::write(stage.join("b.dll"), b"dll").unwrap();

        let mut bk = create_portable_backup(
            "demo-66666666",
            "Demo",
            Some("1.0.0"),
            &app_dir,
            &backups,
        )
        .unwrap();
        let err = apply_portable_overlay_with_hooks(
            &stage,
            &app_dir,
            &mut bk,
            Some("b.dll"),
            Some("a.exe"),
        )
        .unwrap_err();
        match err {
            OverlayError::RollbackFailed { backup_dir, .. } => {
                assert_eq!(backup_dir, bk.backup_dir);
            }
            other => panic!("expected RollbackFailed, got {other:?}"),
        }
    }

    #[test]
    fn replacement_exe_must_match_existing_name_uniquely() {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir_all(tmp.path().join("sub")).unwrap();
        fs::write(tmp.path().join("other.exe"), program(b"wrong")).unwrap();
        assert!(find_replacement_exe_in_dir(tmp.path(), "tool.exe").is_err());

        fs::write(tmp.path().join("tool.exe"), program(b"one")).unwrap();
        assert_eq!(
            find_replacement_exe_in_dir(tmp.path(), "tool.exe").unwrap(),
            tmp.path().join("tool.exe")
        );

        fs::write(tmp.path().join("sub").join("tool.exe"), program(b"two")).unwrap();
        assert!(find_replacement_exe_in_dir(tmp.path(), "tool.exe").is_err());
    }

    #[test]
    fn overlay_preserves_existing_user_config_files_and_saves_new_defaults() {
        let tmp = tempfile::tempdir().unwrap();
        let app_dir = tmp.path().join("app");
        let stage = tmp.path().join("stage");
        let backups = tmp.path().join("backups");
        fs::create_dir_all(&app_dir).unwrap();
        fs::create_dir_all(&stage).unwrap();

        fs::write(app_dir.join("tool.exe"), b"v1").unwrap();
        fs::write(app_dir.join("config.ini"), b"custom=1").unwrap();
        fs::write(app_dir.join("app-settings.json"), b"{\"lang\":\"ko\"}").unwrap();
        fs::write(stage.join("tool.exe"), b"v2").unwrap();
        fs::write(stage.join("config.ini"), b"default=0").unwrap();
        fs::write(stage.join("app-settings.json"), b"{\"lang\":\"en\"}").unwrap();
        fs::write(stage.join("default.toml"), b"new=true").unwrap();

        let mut bk = create_portable_backup(
            "demo-77777777",
            "Demo",
            Some("1.0.0"),
            &app_dir,
            &backups,
        )
        .unwrap();
        let outcome = apply_portable_overlay(&stage, &app_dir, &mut bk, None).unwrap();
        assert_eq!(fs::read(app_dir.join("tool.exe")).unwrap(), b"v2");
        assert_eq!(fs::read(app_dir.join("config.ini")).unwrap(), b"custom=1");
        assert_eq!(
            fs::read(app_dir.join("app-settings.json")).unwrap(),
            b"{\"lang\":\"ko\"}"
        );
        // 없던 설정 파일은 새로 설치됨
        assert_eq!(fs::read(app_dir.join("default.toml")).unwrap(), b"new=true");
        assert_eq!(outcome.preserved_config_files.len(), 2);
        for p in &outcome.preserved_config_files {
            assert!(Path::new(&p.new_default_path).is_file());
        }
        // 자료 폴더를 옮겨도 새 위치의 파일을 가리킨다.
        let moved = tmp.path().join("moved");
        fs::rename(&backups, &moved).unwrap();
        let found = find_backup(&moved, "demo-77777777", None).unwrap();
        assert_eq!(found.preserved_config_files.len(), 2);
        for p in &found.preserved_config_files {
            assert!(Path::new(&p.new_default_path).starts_with(&moved) && Path::new(&p.new_default_path).is_file());
        }
    }

    #[test]
    fn backup_rejects_insufficient_disk_space() {
        let tmp = tempfile::tempdir().unwrap();
        let app_dir = tmp.path().join("app");
        let backups = tmp.path().join("backups");
        fs::create_dir_all(&app_dir).unwrap();
        fs::write(app_dir.join("tool.exe"), vec![7u8; 4096]).unwrap();

        let err = create_portable_backup_with_space_check(
            "demo-88888888",
            "Demo",
            Some("1.0.0"),
            &app_dir,
            &backups,
            Some(1024),
        );
        assert!(err.is_err());
        assert!(!backups.exists());
    }

    #[test]
    fn repro_mid_copy_truncated_file_is_restored_and_verified() {
        // 기존 코드: fail_on_rel_path 발생 시 applied_overwrite에 넣지 않고 handle_overlay_failure를 호출함.
        // 실제 복사 도중 대상 파일이 잘린(truncated) 상태에서 실패하는 시나리오를 재현하기 위해
        // 디렉터리를 읽기 전용으로 만들 수 없는 환경 대신, 파일이 미리 잘린 상태에서 실패한 경우와 동일하게 검증함.
        let tmp = tempfile::tempdir().unwrap();
        let app_dir = tmp.path().join("app");
        let stage = tmp.path().join("stage");
        let backups = tmp.path().join("backups");
        fs::create_dir_all(&app_dir).unwrap();
        fs::create_dir_all(&stage).unwrap();

        fs::write(app_dir.join("app.exe"), b"v1-original-full-content").unwrap();
        fs::write(stage.join("app.exe"), b"v2-replacement-content").unwrap();

        let mut bk = create_portable_backup(
            "demo-99999999",
            "Demo",
            Some("1.0.0"),
            &app_dir,
            &backups,
        )
        .unwrap();

        // 복사 시작 후 app.exe가 잘린 상태에서 copy가 실패한 상황을 흉내냄(app.exe를 잘린 뒤 실패 주입)
        fs::write(app_dir.join("app.exe"), b"TRUNC").unwrap();
        let err = apply_portable_overlay(&stage, &app_dir, &mut bk, Some("app.exe"));
        assert!(matches!(err, Err(OverlayError::RolledBack { .. })));
        assert_eq!(
            fs::read(app_dir.join("app.exe")).unwrap(),
            b"v1-original-full-content",
            "복사 도중 잘린 파일은 반드시 원래 내용으로 복원되고 검증되어야 함"
        );
    }

    // Linux에서는 파일이 읽기 전용이어도 폴더에 쓸 수 있으면 바꿀 수 있다.
    #[test]
    fn records_are_replaced_without_removing_the_old_file_first() {
        let tmp = tempfile::tempdir().unwrap();
        let store = HistoryStore::new(tmp.path().join("history.json"));
        fs::write(tmp.path().join("history.json"), r#"{"schema_version":"2.0","entries":[]}"#).unwrap();
        // 새 내용으로 바꾸지 못해도 이전 기록은 남는다.
        #[cfg(windows)]
        let blocked = std::os::windows::fs::OpenOptionsExt::share_mode(fs::OpenOptions::new().read(true), 1).open(tmp.path().join("history.json")).unwrap();
        #[cfg(unix)]
        let folder_mode = |mode| fs::set_permissions(tmp.path(), std::os::unix::fs::PermissionsExt::from_mode(mode)).unwrap();
        #[cfg(unix)]
        folder_mode(0o555);
        let record: HistoryRecord = serde_json::from_value(serde_json::json!({
            "history_id": "h", "app_id": "a", "app_name": "A", "timestamp": "2026-12-26T00:00:00Z", "method": "npm", "outcome": "succeeded", "message": "", "can_rollback": false,
        }))
        .unwrap();
        assert!(store.append(record.clone()).is_err());
        assert!(store.load().unwrap().is_empty());
        #[cfg(windows)]
        drop(blocked);
        #[cfg(unix)]
        folder_mode(0o755);
        store.append(record).unwrap();
        // 이전 버전을 모르는 기록도 저장하고 읽는다.
        assert_eq!(store.load().unwrap()[0].from_version, None);
    }

    /// 링크와 실행 권한이 든 폴더를 바꾸고 되돌린다.
    #[cfg(not(windows))]
    #[test]
    fn links_and_modes_survive_an_update_and_a_rollback() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let tmp = tempfile::tempdir().unwrap();
        let [app, stage, backups] = ["app", "stage", "backups"].map(|name| tmp.path().join(name));
        let write = |path: PathBuf, text: &str, mode: u32| {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, text).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
        };
        let mode = |path: PathBuf| fs::symlink_metadata(path).unwrap().permissions().mode() & 0o777;
        write(app.join("run"), "old", 0o750);
        write(app.join("plain"), "old", 0o600);
        write(app.join("user.txt"), "mine", 0o640);
        write(app.join("settings.toml"), "mine", 0o600);
        symlink("run", app.join("alias")).unwrap();
        let long = "가".repeat(84);
        write(app.join(&long), "old", 0o644);

        write(stage.join("run"), "new", 0o755);
        write(stage.join("plain"), "new", 0o755);
        write(stage.join("added"), "new", 0o755);
        write(stage.join("settings.toml"), "default", 0o644);
        write(stage.join(&long), "new", 0o644);
        symlink("plain", stage.join("alias")).unwrap();

        let mut backup = create_portable_backup("demo-1", "Demo", None, &app, &backups).unwrap();
        let outcome = apply_portable_overlay(&stage, &app, &mut backup, None).unwrap();
        assert_eq!((mode(app.join("run")), mode(app.join("plain"))), (0o751, 0o711));
        assert_eq!(fs::read_link(app.join("alias")).unwrap(), Path::new("plain"));
        assert_eq!(fs::read_to_string(app.join("settings.toml")).unwrap(), "mine");
        assert_eq!(fs::read_to_string(&outcome.preserved_config_files[0].new_default_path).unwrap(), "default");
        assert_eq!(fs::read_to_string(app.join(&long)).unwrap(), "new");

        // 바꾸다가 끊겨 남은 파일은 되돌릴 때 지운다.
        let left = [unfinished_file(&app.join("run")), unfinished_file(&app.join("added")), unfinished_file(&app.join(&long))];
        assert!(left.iter().all(|path| path.file_name().unwrap().len() <= 255));
        left.iter().for_each(|path| fs::write(path, "half").unwrap());
        restore_portable_backup(&backup).unwrap();
        assert!(left.iter().all(|path| !path.exists()));
        assert_eq!((mode(app.join("run")), mode(app.join("plain")), mode(app.join("user.txt"))), (0o750, 0o600, 0o640));
        assert_eq!(fs::read_link(app.join("alias")).unwrap(), Path::new("run"));
        assert_eq!(fs::read_to_string(app.join(&long)).unwrap(), "old");
        assert!(!app.join("added").exists());
    }

    /// `~/.local/bin`의 링크로 쓰는 실행 파일 하나를 바꾸면 링크는 그대로 두고 가리키는 파일을 바꾼다.
    #[cfg(not(windows))]
    #[test]
    fn a_linked_program_is_replaced_at_its_real_place() {
        use std::os::unix::fs::symlink;
        let tmp = tempfile::tempdir().unwrap();
        let [real, bin, stage] = ["tools", "bin", "stage"].map(|name| tmp.path().join(name));
        [&real, &bin, &stage].iter().for_each(|dir| fs::create_dir(dir).unwrap());
        fs::write(real.join("tool-1.0"), program(b"old")).unwrap();
        fs::write(stage.join("tool"), program(b"new")).unwrap();
        symlink(real.join("tool-1.0"), bin.join("tool")).unwrap();
        let link = bin.join("tool");
        let mut backup = create_portable_backup("demo-2", "Demo", Some("1.0"), &link, &tmp.path().join("backups")).unwrap();
        apply_portable_overlay(&stage, &link, &mut backup, None).unwrap();
        assert_eq!(fs::read(real.join("tool-1.0")).unwrap(), program(b"new"));
        fs::write(unfinished_file(&real.join("tool-1.0")), "half").unwrap();
        restore_portable_backup(&backup).unwrap();
        assert_eq!(fs::read(real.join("tool-1.0")).unwrap(), program(b"old"));
        assert!(link.is_symlink() && fs::read_dir(&real).unwrap().count() == 1);
    }

    #[cfg(windows)]
    #[test]
    fn restore_skips_write_for_identical_readonly_file() {
        let tmp = tempfile::tempdir().unwrap();
        let app_dir = tmp.path().join("app");
        let stage = tmp.path().join("stage");
        let backups = tmp.path().join("backups");
        fs::create_dir_all(&app_dir).unwrap();
        fs::create_dir_all(&stage).unwrap();

        let locked_path = app_dir.join("a_same.dll");
        fs::write(&locked_path, b"unchanged-content").unwrap();
        fs::write(stage.join("a_same.dll"), b"new-content").unwrap();

        let mut bk = create_portable_backup(
            "demo-10101010",
            "Demo",
            Some("1.0.0"),
            &app_dir,
            &backups,
        )
        .unwrap();

        // 대상 파일을 읽기 전용으로 만들어 fs::copy는 실패하지만 내용은 백업과 동일함
        let mut perms = fs::metadata(&locked_path).unwrap().permissions();
        perms.set_readonly(true);
        fs::set_permissions(&locked_path, perms).unwrap();

        let res = apply_portable_overlay(&stage, &app_dir, &mut bk, None);
        // TempDir 정리를 위해 읽기 전용 해제
        let mut perms_back = fs::metadata(&locked_path).unwrap().permissions();
        perms_back.set_readonly(false);
        let _ = fs::set_permissions(&locked_path, perms_back);

        assert!(
            matches!(res, Err(OverlayError::RolledBack { .. })),
            "백업과 내용이 동일한 잠긴/읽기 전용 파일은 쓰기 생략으로 복원 성공 처리되어야 함: {res:?}"
        );
    }
}
