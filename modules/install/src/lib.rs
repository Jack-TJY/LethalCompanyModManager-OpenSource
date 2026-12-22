mod deployment;
mod library;
mod local_import;
mod local_signatures;
mod manage;
mod migration;
mod mod_config;
mod navigator_bridge;
mod packages;
mod profile_delete;
mod resolve;
#[cfg(test)]
mod resolved_tests;
mod sharing;
mod transaction;

use std::{
    fs::{self, File, OpenOptions, TryLockError},
    io::{self, Write},
    path::{Path, PathBuf},
};

use lcmm_catalog::{Catalog, Detail, PackageRef};
use lcmm_common::{AppError, TaskCtx};
use lcmm_profile::ProfileFile;
use serde::{Serialize, de::DeserializeOwned};
use uuid::Uuid;

pub use lcmm_profile::Profile;
pub use library::SharedLibrary;
pub use local_import::LocalImportPlan;
pub use manage::{ChangeKind, ChangePlan, InstalledMod, UpdateOptions};
pub use mod_config::ModSetting;
pub use mod_config::form::{
    FieldEdit, FieldKey, FormFile, FormTarget, ModForm, ModTarget, PresetDiff, SettingAvailability,
};
pub use navigator_bridge::{BRIDGE_DIRECTORY, BRIDGE_FILE, BridgeState};
pub use packages::{InstallPlan, PREVIEW_REVISION};
pub use resolve::{PlanError, ResolvedPlan};
pub use sharing::{SharedExport, SharedImportPlan};

#[derive(Serialize)]
#[serde(untagged)]
pub enum InstallPreview {
    Legacy(InstallPlan),
    Resolved(ResolvedPlan),
}

const DATA_ERROR: AppError = AppError::DataUnavailable;
const LOG: &str = "BepInEx/LogOutput.log";
const PRELOADER: &str = "BepInEx/core/BepInEx.Preloader.dll";
const PLUGIN: &str = "BepInEx/plugins/MoreCompany.dll";

#[derive(Clone)]
pub struct Store {
    root: PathBuf,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileLog {
    pub more_company_loaded: bool,
    pub chainloader_started: bool,
    pub plugin_load_attempts: usize,
    pub plugin_load_errors: usize,
    pub lines: Vec<String>,
}

impl Store {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    pub fn list_profiles(&self) -> Result<Vec<Profile>, AppError> {
        let entries = match fs::read_dir(self.root.join("profiles")) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(_) => return Err(DATA_ERROR),
        };
        let mut profiles = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|_| DATA_ERROR)?;
            if let Some(id) = entry
                .file_name()
                .to_str()
                .and_then(|value| Uuid::parse_str(value).ok())
            {
                profiles.push(self.profile(id)?);
            }
        }
        profiles.sort_by(|left, right| left.name.cmp(&right.name).then(left.id.cmp(&right.id)));
        Ok(profiles)
    }

    pub fn profile_name(&self, id: Uuid) -> Result<String, AppError> {
        let _lock = self.lock()?;
        Ok(self.profile_file(id)?.name)
    }

    pub fn create_profile(&self, name: &str) -> Result<Profile, AppError> {
        let id = Uuid::new_v4();
        let file = ProfileFile::new(id, name)?;
        let _lock = self.lock()?;
        self.clean_staging()?;
        let stage = self.stage_profile(&file)?;
        self.publish_profile(stage, id)?;
        self.profile(id)
    }

    pub fn rename_profile(&self, id: Uuid, name: &str) -> Result<(), AppError> {
        let file = ProfileFile::new(id, name)?;
        let _lock = self.lock()?;
        self.profile_file(id)?;
        write_json(&self.profile_directory(id).join("profile.json"), &file).map_err(|_| DATA_ERROR)
    }

    fn stage_profile(&self, file: &ProfileFile) -> Result<tempfile::TempDir, AppError> {
        let profiles = self.root.join("profiles");
        fs::create_dir_all(&profiles).map_err(|_| DATA_ERROR)?;
        let stage = tempfile::Builder::new()
            .prefix("install-profile-")
            .tempdir_in(self.root.join("staging"))
            .map_err(|_| DATA_ERROR)?;
        write_json(&stage.path().join("profile.json"), file).map_err(|_| DATA_ERROR)?;
        Ok(stage)
    }

    fn publish_profile(&self, stage: tempfile::TempDir, id: Uuid) -> Result<(), AppError> {
        let destination = self.profile_directory(id);
        match fs::symlink_metadata(&destination) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Ok(_) => return Err(AppError::ProfileAlreadyExists),
            Err(_) => return Err(DATA_ERROR),
        }
        fs::rename(stage.path(), destination).map_err(|_| DATA_ERROR)
    }

    pub fn preview(&self, id: Uuid) -> Result<InstallPlan, AppError> {
        Ok(packages::plan(self.profile(id)?))
    }

    pub fn install(&self, id: Uuid, revision: &str, task: &TaskCtx) -> Result<(), AppError> {
        let _lock = self.lock()?;
        transaction::recover(&self.runtime(id))?;
        if revision != PREVIEW_REVISION || self.profile(id)?.installed {
            return Err(AppError::InstallPlanChanged);
        }
        self.clean_staging()?;
        packages::install(&self.root, &self.runtime(id), task)
    }

    pub fn preview_resolved(
        &self,
        id: Uuid,
        root: Detail,
        catalog: &Catalog,
    ) -> Result<ResolvedPlan, PlanError> {
        self.preview_with_metadata(id, root.into(), catalog)
    }

    pub fn preview_requested(
        &self,
        id: Uuid,
        package: &PackageRef,
        catalog: &Catalog,
    ) -> Result<ResolvedPlan, PlanError> {
        self.preview_with_metadata(id, self.package_metadata(package, catalog, false)?, catalog)
    }

    fn preview_with_metadata(
        &self,
        id: Uuid,
        root: resolve::Metadata,
        catalog: &Catalog,
    ) -> Result<ResolvedPlan, PlanError> {
        let runtime = self.snapshot(id)?;
        resolve::plan(id, runtime, root, |package| {
            self.package_metadata(package, catalog, false)
        })
    }

    fn package_metadata(
        &self,
        package: &PackageRef,
        catalog: &Catalog,
        refresh: bool,
    ) -> Result<resolve::Metadata, AppError> {
        if package.version.is_some()
            && let Some(metadata) = self.cached_package_metadata(package, None)
        {
            return Ok(metadata);
        }
        catalog
            .detail(package, refresh)
            .map(|result| result.data.into())
            .or_else(|error| {
                if package.version.is_none()
                    && matches!(error, AppError::CatalogUnavailable | AppError::CatalogBusy)
                {
                    return self.cached_package_metadata(package, None).ok_or(error);
                }
                Err(error)
            })
    }

    pub fn apply_resolved(&self, plan: &ResolvedPlan, task: &TaskCtx) -> Result<(), AppError> {
        let _lock = self.lock()?;
        self.profile_file(plan.profile_id)?;
        let runtime = self.runtime(plan.profile_id);
        transaction::recover(&runtime)?;
        self.clean_staging()?;
        transaction::apply(&self.root, &runtime, plan, None, task)
    }

    pub fn launch_modded(
        &self,
        directory: &Path,
        id: Uuid,
        task: &TaskCtx,
    ) -> Result<(), AppError> {
        let _lock = self.lock()?;
        self.profile_file(id)?;
        let runtime = self.runtime(id);
        transaction::recover(&runtime)?;
        let state = transaction::state(&runtime)?;
        if state.baseline.is_none() {
            return Err(AppError::ProfileIncomplete);
        }
        deployment::launch(self, directory, &runtime, state.legacy, task)
    }

    pub fn launch_vanilla(&self, directory: &Path) -> Result<(), LaunchError> {
        let _lock = self.lock()?;
        deployment::ensure_stopped()?;
        deployment::recover(self, false)?;
        lcmm_steam::launch_vanilla(directory).map_err(LaunchError::Steam)
    }

    pub fn recover_startup(&self) -> Result<(), AppError> {
        let _lock = self.lock()?;
        packages::recover_pending_downloads(&self.root);
        let profiles = self.root.join("profiles");
        match fs::read_dir(profiles) {
            Ok(entries) => {
                for entry in entries {
                    let entry = entry.map_err(|_| DATA_ERROR)?;
                    if let Some(id) = entry
                        .file_name()
                        .to_str()
                        .and_then(|name| Uuid::parse_str(name).ok())
                    {
                        self.profile_file(id)?;
                        transaction::recover(&self.runtime(id))?;
                    }
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(_) => return Err(DATA_ERROR),
        }
        self.clean_staging()?;
        let _ = self.trim_shared_library();
        deployment::recover(self, false)
    }

    /// The profile's BepInEx root, where the Navigator Radar finds its bridge (M2-09).
    pub fn profile_runtime(&self, id: Uuid) -> Result<PathBuf, AppError> {
        self.profile_file(id)?;
        Ok(self.runtime(id))
    }

    pub fn log(&self, id: Uuid) -> Result<ProfileLog, AppError> {
        if !self.profile(id)?.installed {
            return Err(AppError::ProfileIncomplete);
        }
        deployment::read_log(&self.runtime(id))
    }

    fn profile(&self, id: Uuid) -> Result<Profile, AppError> {
        let file = self.profile_file(id)?;
        let installed =
            transaction::state(&self.runtime(id)).is_ok_and(|state| state.baseline.is_some());
        Ok(Profile {
            id,
            name: file.name,
            installed,
        })
    }

    fn profile_file(&self, id: Uuid) -> Result<ProfileFile, AppError> {
        let directory = self.profile_directory(id);
        let path = directory.join("profile.json");
        for (path, is_directory) in [(&directory, true), (&path, false)] {
            let metadata = fs::symlink_metadata(path).map_err(|error| {
                if error.kind() == io::ErrorKind::NotFound {
                    AppError::ProfileNotFound
                } else {
                    DATA_ERROR
                }
            })?;
            if deployment::is_reparse(&metadata)
                || if is_directory {
                    !metadata.is_dir()
                } else {
                    !metadata.is_file()
                }
            {
                return Err(DATA_ERROR);
            }
        }
        let file: ProfileFile = read_json(&path).map_err(|error| {
            if error.kind() == io::ErrorKind::NotFound {
                AppError::ProfileNotFound
            } else {
                DATA_ERROR
            }
        })?;
        if !file.matches(id) {
            return Err(DATA_ERROR);
        }
        Ok(file)
    }

    fn profile_directory(&self, id: Uuid) -> PathBuf {
        self.root.join("profiles").join(id.to_string())
    }

    fn runtime(&self, id: Uuid) -> PathBuf {
        self.profile_directory(id).join("runtime")
    }

    // Cold-start protocol previews race the installed-mod list and settings scan.
    // Only retry lock acquisition for snapshots. Mutations still fail immediately.
    fn snapshot_lock(&self) -> Result<File, AppError> {
        for delay in [10, 20, 40, 80, 160, 320] {
            match self.lock() {
                Err(AppError::OperationBusy) => {
                    std::thread::sleep(std::time::Duration::from_millis(delay))
                }
                result => return result,
            }
        }
        self.lock()
    }

    fn lock(&self) -> Result<File, AppError> {
        fs::create_dir_all(&self.root).map_err(|_| DATA_ERROR)?;
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.root.join("operation.lock"))
            .map_err(|_| DATA_ERROR)?;
        file.try_lock().map_err(|error| match error {
            TryLockError::WouldBlock => AppError::OperationBusy,
            TryLockError::Error(_) => DATA_ERROR,
        })?;
        Ok(file)
    }

    fn clean_staging(&self) -> Result<(), AppError> {
        let staging = self.root.join("staging");
        fs::create_dir_all(&staging).map_err(|_| DATA_ERROR)?;
        profile_delete::require_directory(&staging, DATA_ERROR)?;
        for entry in fs::read_dir(staging).map_err(|_| DATA_ERROR)? {
            let entry = entry.map_err(|_| DATA_ERROR)?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if !entry.file_type().map_err(|_| DATA_ERROR)?.is_dir() {
                continue;
            }
            if name.starts_with("install-") {
                fs::remove_dir_all(entry.path()).map_err(|_| DATA_ERROR)?;
            } else if name.starts_with(profile_delete::STAGING_PREFIX)
                && fs::symlink_metadata(entry.path()).is_ok_and(|m| !deployment::is_reparse(&m))
            {
                // A deletion has already left the profile list. An externally
                // locked file can delay cleanup without blocking other profiles.
                let _ = fs::remove_dir_all(entry.path());
            }
        }
        Ok(())
    }
}

#[derive(Debug, Serialize)]
#[serde(untagged)]
pub enum LaunchError {
    App(AppError),
    Steam(lcmm_steam::SteamError),
}

impl From<AppError> for LaunchError {
    fn from(error: AppError) -> Self {
        Self::App(error)
    }
}

fn read_json<T: DeserializeOwned>(path: &Path) -> io::Result<T> {
    serde_json::from_reader(File::open(path)?).map_err(io::Error::other)
}

fn write_json<T: Serialize>(path: &Path, value: &T) -> io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("missing parent"))?;
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    serde_json::to_writer_pretty(&mut temp, value).map_err(io::Error::other)?;
    temp.write_all(b"\n")?;
    temp.as_file().sync_all()?;
    temp.persist(path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use lcmm_common::TaskControl;
    use std::sync::Arc;

    #[test]
    fn startup_snapshot_waits_for_short_contention_but_preserves_exclusive_writes() {
        let data = tempfile::tempdir().unwrap();
        let store = Store::new(data.path().to_owned());
        let profile = store.create_profile("Preview").unwrap();
        let held = store.lock().unwrap();
        assert!(matches!(
            store.create_profile("Blocked"),
            Err(AppError::OperationBusy)
        ));
        let release = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(45));
            drop(held);
        });
        assert!(store.installed_mods(profile.id).unwrap().is_empty());
        release.join().unwrap();
        let _held = store.lock().unwrap();
        assert!(matches!(
            store.snapshot(profile.id),
            Err(AppError::OperationBusy)
        ));
        assert_eq!(store.list_profiles().unwrap().len(), 1);
    }

    #[test]
    fn startup_recovers_only_abandoned_package_downloads() {
        let data = tempfile::tempdir().unwrap();
        let store = Store::new(data.path().to_path_buf());
        let cache = data.path().join("cache/packages");
        store.recover_startup().unwrap();
        assert!(!cache.exists());
        fs::create_dir_all(&cache).unwrap();

        let pending = cache.join("pending-package-interrupted");
        let cached = cache.join(format!("{}-{}.zip", "a".repeat(64), "b".repeat(64)));
        let unrelated = cache.join("notes.txt");
        let directory = cache.join("pending-package-directory");
        fs::write(&pending, b"incomplete download").unwrap();
        fs::write(&cached, b"cached archive").unwrap();
        fs::write(&unrelated, b"unrelated file").unwrap();
        fs::create_dir(&directory).unwrap();

        let active_operation = store.lock().unwrap();
        assert_eq!(store.recover_startup(), Err(AppError::OperationBusy));
        assert!(pending.is_file());
        drop(active_operation);

        store.recover_startup().unwrap();
        assert!(!pending.exists());
        assert_eq!(fs::read(cached).unwrap(), b"cached archive");
        assert_eq!(fs::read(unrelated).unwrap(), b"unrelated file");
        assert!(directory.is_dir());
        store.recover_startup().unwrap();
    }

    #[test]
    fn cancelled_install_leaves_the_profile_unmodified() {
        let data = tempfile::tempdir().unwrap();
        let store = Store::new(data.path().to_path_buf());
        let profile = store.create_profile("隔离配置").unwrap();
        let task = TaskCtx {
            id: Uuid::new_v4(),
            control: Arc::new(TaskControl::default()),
            emit: Box::new(|_| {}),
        };
        assert!(task.control.request_cancel());

        assert_eq!(
            store.install(profile.id, PREVIEW_REVISION, &task),
            Err(AppError::Cancelled)
        );
        assert!(!store.runtime(profile.id).exists());
        assert!(!store.profile(profile.id).unwrap().installed);
    }

    #[test]
    fn builds_an_install_plan_for_the_selected_profile_only() {
        let data = tempfile::tempdir().unwrap();
        let store = Store::new(data.path().to_path_buf());
        let first = store.create_profile("第一个配置").unwrap();
        let second = store.create_profile("第二个配置").unwrap();

        let plan = serde_json::to_value(store.preview(first.id).unwrap()).unwrap();
        assert_eq!(plan["profileId"], first.id.to_string());
        assert_eq!(plan["packages"][0]["version"], "5.4.2305");
        assert_eq!(plan["packages"][1]["name"], "MoreCompany");
        assert_ne!(first.id, second.id);
        assert!(!store.runtime(second.id).exists());
    }
}
