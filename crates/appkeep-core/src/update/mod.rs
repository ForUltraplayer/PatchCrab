//! @file mod.rs
//! @brief AppKeep 2단계 업데이트 실행 엔진 모듈 진입점

pub mod asset;
pub mod backup;
pub mod runner;
pub mod sys;
pub mod tool;
pub mod verify;

pub use backup::{
    BackupRecord, HistoryLoadResult, HistoryOutcome, HistoryRecord, HistoryStore, OverlayError,
    OverlayOutcome, PreservedConfigFile,
};
pub use runner::{
    BlockCode, OutcomeCounts, PlanStore, ProgressWait, RollbackOutcome, UpdateExecuteOptions, UpdateItemResult, UpdateMethod,
    UpdatePlan, UpdatePlanItem, UpdateProgressEvent, UpdateRunSummary, UpdateRuntime,
    VerificationInfo, VerificationKind, choose_update_method, compute_item_fingerprint,
    execute_update_plan, execute_update_plan_with_runtime, prepare_update_plan,
    prepare_update_plan_with_client, rollback_any, rollback_app, rollback_app_with_runtime,
};
pub use verify::SignerComparison;
