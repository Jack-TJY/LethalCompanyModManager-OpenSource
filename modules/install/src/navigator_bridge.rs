//! Navigator Radar companion plugin (M2-09): checks and installs the bridge DLL in a profile.
//!
//! The manager owns exactly one file, `BepInEx/plugins/LCMM-NavigatorBridge/LCMM.NavigatorBridge.dll`.
//! It is not a package in the profile lock, so sharing and the installed-mod list ignore it,
//! and package installs carry it over with the rest of the runtime.

use std::{
    fs, io,
    io::Read,
    path::{Path, PathBuf},
};

use lcmm_common::AppError;
use serde::Serialize;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::{DATA_ERROR, Store, deployment, transaction};

pub const BRIDGE_DIRECTORY: &str = "BepInEx/plugins/LCMM-NavigatorBridge";
pub const BRIDGE_FILE: &str = "LCMM.NavigatorBridge.dll";
const MAX_BRIDGE_SIZE: u64 = 8 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BridgeState {
    /// The profile has the bundled bridge.
    Installed,
    /// No bridge in the profile.
    Missing,
    /// A different bridge build is in the profile.
    Outdated,
    /// The profile has no installed loader yet, so there is nowhere to put the bridge.
    ProfileIncomplete,
}

impl Store {
    pub fn navigator_bridge_state(
        &self,
        id: Uuid,
        bundled: &[u8],
    ) -> Result<BridgeState, AppError> {
        self.profile_file(id)?;
        let runtime = self.runtime(id);
        match transaction::state(&runtime) {
            Ok(state) if state.baseline.is_some() => bridge_state(&runtime, bundled),
            Ok(_) | Err(AppError::ProfileIncomplete) => Ok(BridgeState::ProfileIncomplete),
            Err(error) => Err(error),
        }
    }

    /// Writes the bundled bridge into the profile. Refused while the game runs, because
    /// BepInEx loads plugins straight from the profile and keeps the DLL open.
    pub fn install_navigator_bridge(&self, id: Uuid, bundled: &[u8]) -> Result<(), AppError> {
        if bundled.is_empty() {
            return Err(AppError::NavigatorBridgeUnavailable);
        }
        let _lock = self.lock()?;
        self.profile_file(id)?;
        let runtime = self.runtime(id);
        transaction::recover(&runtime)?;
        if transaction::state(&runtime)?.baseline.is_none() {
            return Err(AppError::ProfileIncomplete);
        }
        deployment::ensure_stopped()?;
        install_bridge(&runtime, bundled)
    }
}

fn bridge_state(runtime: &Path, bundled: &[u8]) -> Result<BridgeState, AppError> {
    let Some(path) = bridge_path(runtime)? else {
        return Ok(BridgeState::Missing);
    };
    match read_bridge(&path)? {
        None => Ok(BridgeState::Missing),
        Some(installed) if Sha256::digest(&installed) == Sha256::digest(bundled) => {
            Ok(BridgeState::Installed)
        }
        Some(_) => Ok(BridgeState::Outdated),
    }
}

fn install_bridge(runtime: &Path, bundled: &[u8]) -> Result<(), AppError> {
    let directory = ensure_directory(runtime)?;
    let target = directory.join(BRIDGE_FILE);
    if let Ok(metadata) = fs::symlink_metadata(&target)
        && (!metadata.is_file() || deployment::is_reparse(&metadata))
    {
        return Err(AppError::PackageFileConflict);
    }
    let temporary = directory.join(format!("{BRIDGE_FILE}.tmp"));
    let written = fs::write(&temporary, bundled).and_then(|()| fs::rename(&temporary, &target));
    if written.is_err() {
        let _ = fs::remove_file(&temporary);
        return Err(DATA_ERROR);
    }
    Ok(())
}

/// The bridge file path if every folder on the way is a plain directory; `None` if one is missing.
fn bridge_path(runtime: &Path) -> Result<Option<PathBuf>, AppError> {
    let mut path = runtime.to_path_buf();
    for part in BRIDGE_DIRECTORY.split('/') {
        path.push(part);
        match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.is_dir() && !deployment::is_reparse(&metadata) => {}
            Ok(_) => return Err(AppError::PackageFileConflict),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(DATA_ERROR),
        }
    }
    Ok(Some(path.join(BRIDGE_FILE)))
}

fn read_bridge(path: &Path) -> Result<Option<Vec<u8>>, AppError> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(DATA_ERROR),
    };
    if !metadata.is_file() || deployment::is_reparse(&metadata) {
        return Err(AppError::PackageFileConflict);
    }
    if metadata.len() > MAX_BRIDGE_SIZE {
        // Not our build; offer to replace it.
        return Ok(Some(Vec::new()));
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .and_then(|file| file.take(MAX_BRIDGE_SIZE).read_to_end(&mut bytes))
        .map_err(|_| DATA_ERROR)?;
    Ok(Some(bytes))
}

fn ensure_directory(runtime: &Path) -> Result<PathBuf, AppError> {
    let mut path = runtime.to_path_buf();
    for part in BRIDGE_DIRECTORY.split('/') {
        path.push(part);
        match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.is_dir() && !deployment::is_reparse(&metadata) => {}
            Ok(_) => return Err(AppError::PackageFileConflict),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                fs::create_dir(&path).map_err(|_| DATA_ERROR)?;
            }
            Err(_) => return Err(DATA_ERROR),
        }
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BRIDGE: &[u8] = b"MZ synthetic bridge build 1";

    #[test]
    fn profiles_without_a_loader_report_incomplete_and_refuse_install() {
        let data = tempfile::tempdir().unwrap();
        let store = Store::new(data.path().to_path_buf());
        let profile = store.create_profile("空配置").unwrap();
        assert_eq!(
            store.navigator_bridge_state(profile.id, BRIDGE),
            Ok(BridgeState::ProfileIncomplete)
        );
        assert_eq!(
            store.install_navigator_bridge(profile.id, BRIDGE),
            Err(AppError::ProfileIncomplete)
        );
        assert_eq!(
            store.install_navigator_bridge(profile.id, &[]),
            Err(AppError::NavigatorBridgeUnavailable)
        );
        assert_eq!(
            store.navigator_bridge_state(Uuid::new_v4(), BRIDGE),
            Err(AppError::ProfileNotFound)
        );
    }

    #[test]
    fn missing_then_installed_then_outdated() {
        let runtime = tempfile::tempdir().unwrap();
        let runtime = runtime.path();
        fs::create_dir_all(runtime.join("BepInEx/plugins")).unwrap();
        assert_eq!(bridge_state(runtime, BRIDGE), Ok(BridgeState::Missing));
        install_bridge(runtime, BRIDGE).unwrap();
        let installed = runtime.join(BRIDGE_DIRECTORY).join(BRIDGE_FILE);
        assert_eq!(fs::read(&installed).unwrap(), BRIDGE);
        assert_eq!(bridge_state(runtime, BRIDGE), Ok(BridgeState::Installed));
        let newer = b"MZ synthetic bridge build 2";
        assert_eq!(bridge_state(runtime, newer), Ok(BridgeState::Outdated));
        install_bridge(runtime, newer).unwrap();
        assert_eq!(bridge_state(runtime, newer), Ok(BridgeState::Installed));
        assert!(
            !installed
                .with_file_name(format!("{BRIDGE_FILE}.tmp"))
                .exists()
        );
        // Only the bridge folder is created; nothing else in the runtime changes.
        let plugins: Vec<_> = fs::read_dir(runtime.join("BepInEx/plugins"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(plugins, ["LCMM-NavigatorBridge"]);
    }

    #[test]
    fn foreign_shapes_at_the_bridge_path_are_conflicts() {
        let runtime = tempfile::tempdir().unwrap();
        let runtime = runtime.path();
        fs::create_dir_all(runtime.join(BRIDGE_DIRECTORY).join(BRIDGE_FILE)).unwrap();
        assert_eq!(
            bridge_state(runtime, BRIDGE),
            Err(AppError::PackageFileConflict)
        );
        assert_eq!(
            install_bridge(runtime, BRIDGE),
            Err(AppError::PackageFileConflict)
        );
        let other = tempfile::tempdir().unwrap();
        fs::create_dir_all(other.path().join("BepInEx")).unwrap();
        fs::write(other.path().join("BepInEx/plugins"), b"not a folder").unwrap();
        assert_eq!(
            bridge_state(other.path(), BRIDGE),
            Err(AppError::PackageFileConflict)
        );
    }
}
