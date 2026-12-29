//! @file mod.rs
//! @brief PatchCrab 2단계 업데이트 실행 엔진 모듈 진입점

#[cfg(not(windows))]
pub mod archive;
pub mod asset;
pub mod backup;
pub mod close;
pub mod closed;
pub mod download;
pub mod failure;
pub mod drivers;
pub mod handoff;
pub mod installer_zip;
pub mod placed_files;
pub mod host;
pub mod install_sign;
pub mod install_state;
pub mod privilege;
pub mod reopen;
pub mod resume;
pub mod run_lock;
pub mod run_slot;
pub mod runner;
pub mod running;
pub mod separate_install;
pub mod services;
pub mod space;
pub mod staging;
pub mod switch;
pub mod stored_backups;
pub mod sys;
pub mod system;
pub mod tool;
pub mod verify;
pub mod winget_code;
pub mod winget_watch;

pub use backup::{
    BackupRecord, HistoryLoadResult, HistoryOutcome, HistoryRecord, HistoryStore, OverlayError,
    OverlayOutcome, PreservedConfigFile,
};
pub use failure::{FailureCode, FailureSource, InstallFailure};
pub use close::{CLOSE_LIMIT, CloseOutcome, ClosePhase, CloseProgress, close_app, close_app_or_force, force_close_app};
pub use install_state::{InstallState, StateBasis};
pub use runner::{
    AppConsents, BlockCode, Consent, NotRunItem, NotRunReason, OutcomeCounts, PlanStore, ProgressPhase, ProgressWait, RollbackOutcome, RunControl, ScopeChange, ScopeChangeKind, UpdateExecuteOptions, UpdateItemResult, UpdateMethod,
    UpdatePlan, UpdatePlanItem, UpdateProgressEvent, UpdateRunSummary, UpdateRuntime,
    VerificationInfo, VerificationKind, choose_update_method, compute_item_fingerprint,
    execute_update_plan, execute_update_plan_with_runtime, prepare_admin_plan, prepare_update_plan,
    prepare_update_plan_with_client, prepare_version_plan, rollback_any, rollback_app, rollback_app_with_runtime,
};
pub use reopen::ReopenTarget;
pub use run_lock::RunLock;
pub use system::refresh_package_index;
pub use run_slot::{RunGuard, RunSlot};
pub use separate_install::SeparateInstall;
pub use space::{DiskShortage, DownloadEstimate};
pub use running::{CloseBlock, RunningProcess, started_by};
pub use switch::{VersionRequest, VersionSwitch};
pub use verify::SignerComparison;
