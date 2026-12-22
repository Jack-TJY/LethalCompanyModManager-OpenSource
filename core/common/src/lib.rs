use std::sync::{
    Arc,
    atomic::{AtomicU8, Ordering},
};

use serde::Serialize;
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(tag = "code", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AppError {
    OperationBusy,
    OperationFailed,
    DataUnavailable,
    InvalidProfileName,
    ProfileNotFound,
    ProfileIncomplete,
    ModSettingUnavailable,
    ModSettingReadOnly,
    ModSettingInvalidText,
    ModSettingInvalidJson,
    ModSettingChanged,
    ModSettingTooLarge,
    ModSettingInvalidValue,
    ModSettingPresetInvalid,
    ModSettingPresetMismatch,
    InstallPlanChanged,
    DependencyMissing,
    DependencyConflict,
    DependencyCycle,
    DependencyLimit,
    DependencyDisabled,
    PackageNotInstalled,
    PackageChangeBlocked,
    PackageUpdateInvalid,
    ProfileAlreadyExists,
    LegacyRecoveryPending,
    LocalImportChanged,
    LocalImportUnsafe,
    ShareInvalid,
    ShareTooLarge,
    ShareIntegrityMismatch,
    LibraryPackageInUse,
    LibraryPackageNotFound,
    PackageLoaderUnsupported,
    PackageFileConflict,
    InstallRecoveryPending,
    PackageDownloadFailed,
    PackageDownloadTooLarge,
    PackageInvalid,
    Cancelled,
    GameAlreadyRunning,
    GameUnavailable,
    LaunchFailed,
    LaunchTimedOut,
    ModNotLoaded,
    BootstrapConflict,
    RecoveryPending,
    RecoveryConflict,
    CatalogInvalidQuery,
    CatalogInvalidLink,
    CatalogNotFound,
    CatalogUnavailable,
    CatalogBusy,
    CatalogInvalidResponse,
    ProtocolQueueFull,
    NavigatorBridgeUnavailable,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    Downloading,
    Extracting,
    Copying,
    Publishing,
    Preparing,
    Starting,
    Running,
    Cleaning,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskProgress {
    pub task_id: Uuid,
    pub stage: Stage,
    pub bytes_done: u64,
    pub bytes_total: Option<u64>,
    pub cancellable: bool,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskState {
    Succeeded,
    Failed,
    Cancelled,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskFinished {
    pub task_id: Uuid,
    pub state: TaskState,
    pub error: Option<AppError>,
}

pub struct TaskCtx {
    pub id: Uuid,
    pub control: Arc<TaskControl>,
    pub emit: Box<dyn Fn(TaskProgress) + Send + Sync>,
}

#[derive(Default)]
pub struct TaskControl(AtomicU8);

const WORKING: u8 = 0;
const CANCELLED: u8 = 1;
const COMMITTING: u8 = 2;

impl TaskControl {
    pub fn request_cancel(&self) -> bool {
        self.0
            .compare_exchange(WORKING, CANCELLED, Ordering::Relaxed, Ordering::Relaxed)
            .is_ok()
    }
}

impl TaskCtx {
    pub fn check_cancelled(&self) -> Result<(), AppError> {
        if self.control.0.load(Ordering::Relaxed) == CANCELLED {
            return Err(AppError::Cancelled);
        }
        Ok(())
    }

    pub fn begin_commit(&self, stage: Stage) -> Result<(), AppError> {
        self.control
            .0
            .compare_exchange(WORKING, COMMITTING, Ordering::Relaxed, Ordering::Relaxed)
            .map_err(|_| AppError::Cancelled)?;
        self.progress(stage, 0, None, false);
        Ok(())
    }

    pub fn progress(&self, stage: Stage, done: u64, total: Option<u64>, cancellable: bool) {
        (self.emit)(TaskProgress {
            task_id: self.id,
            stage,
            bytes_done: done,
            bytes_total: total,
            cancellable,
        });
    }
}
