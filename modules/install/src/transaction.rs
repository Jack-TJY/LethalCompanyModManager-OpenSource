use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::{self, Read, Write},
    path::Path,
};

use lcmm_common::{AppError, Stage, TaskCtx};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::{
    PLUGIN, PRELOADER,
    deployment::is_reparse,
    packages::{self, PACKAGES, PREVIEW_REVISION, PROXY_SHA, PROXY_SOURCE},
    resolve::{ResolvedPlan, Version},
    write_json,
};

const IO: AppError = AppError::DataUnavailable;
const INCOMPLETE: AppError = AppError::ProfileIncomplete;
pub(super) const ROLLBACK: &str = ".runtime-rollback";
const LOCK: &str = "lock.json";
const MAX_LOCK_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Default)]
pub(super) struct RuntimeState {
    pub(super) baseline: Option<String>,
    pub(super) packages: Vec<InstalledPackage>,
    pub(super) legacy: bool,
    pub(super) local_mods: Vec<crate::local_import::LocalMod>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct InstalledPackage {
    #[serde(flatten)]
    pub(super) version: Version,
    pub(super) sha256: String,
    pub(super) direct: bool,
    #[serde(default = "enabled_by_default")]
    pub(super) enabled: bool,
    #[serde(default)]
    pub(super) declared_dependencies: Vec<String>,
    pub(super) files: Vec<String>,
}

fn enabled_by_default() -> bool {
    true
}

#[derive(Deserialize, Serialize)]
struct Lock {
    schema: u32,
    source: String,
    revision: String,
    packages: Vec<InstalledPackage>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    local_mods: Vec<crate::local_import::LocalMod>,
}

#[derive(Deserialize)]
struct LegacyLock {
    source: String,
    revision: String,
    packages: Vec<LegacyPackage>,
}

#[derive(Deserialize)]
struct LegacyPackage {
    #[serde(flatten)]
    version: Version,
    sha256: String,
}

fn lock_bytes(runtime: &Path) -> Result<Option<Vec<u8>>, AppError> {
    match fs::symlink_metadata(runtime) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Ok(metadata) if metadata.is_dir() && !is_reparse(&metadata) => {}
        _ => return Err(INCOMPLETE),
    }
    let metadata = fs::symlink_metadata(runtime.join(LOCK)).map_err(|_| INCOMPLETE)?;
    if !metadata.is_file() || is_reparse(&metadata) || metadata.len() > MAX_LOCK_BYTES {
        return Err(INCOMPLETE);
    }
    let mut bytes = Vec::new();
    File::open(runtime.join(LOCK))
        .and_then(|file| file.take(MAX_LOCK_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|_| INCOMPLETE)?;
    if bytes.len() as u64 > MAX_LOCK_BYTES {
        return Err(INCOMPLETE);
    }
    Ok(Some(bytes))
}

pub(super) fn archive_references(runtime: &Path) -> Result<Vec<(Version, String)>, AppError> {
    let Some(bytes) = lock_bytes(runtime)? else {
        return Ok(Vec::new());
    };
    let value: serde_json::Value = serde_json::from_slice(&bytes).map_err(|_| INCOMPLETE)?;
    if !matches!(
        value.get("schema").and_then(serde_json::Value::as_u64),
        Some(1..=4)
    ) {
        return Err(INCOMPLETE);
    }
    let lock: LegacyLock = serde_json::from_value(value).map_err(|_| INCOMPLETE)?;
    if lock.source != "thunderstore" {
        return Err(INCOMPLETE);
    }
    lock.packages
        .into_iter()
        .map(|package| {
            if !package.version.valid() || !packages::valid_digest(&package.sha256) {
                return Err(INCOMPLETE);
            }
            Ok((package.version, package.sha256))
        })
        .collect()
}

pub(super) fn state(runtime: &Path) -> Result<RuntimeState, AppError> {
    let Some(bytes) = lock_bytes(runtime)? else {
        return Ok(RuntimeState::default());
    };
    let value: serde_json::Value = serde_json::from_slice(&bytes).map_err(|_| INCOMPLETE)?;
    let (packages, local_mods, legacy) =
        match value.get("schema").and_then(serde_json::Value::as_u64) {
            Some(1) => (legacy_packages(runtime, value)?, Vec::new(), true),
            Some(schema @ (2..=4)) => {
                let lock: Lock = serde_json::from_value(value).map_err(|_| INCOMPLETE)?;
                if lock.source != "thunderstore"
                    || (schema == 2 && lock.packages.iter().any(|package| !package.enabled))
                    || (schema < 4 && !lock.local_mods.is_empty())
                {
                    return Err(INCOMPLETE);
                }
                (lock.packages, lock.local_mods, false)
            }
            _ => return Err(INCOMPLETE),
        };
    validate_runtime(runtime)?;
    let mut identities = BTreeSet::new();
    let mut files = BTreeSet::new();
    for package in &packages {
        if !package.version.valid()
            || !packages::valid_digest(&package.sha256)
            || !identities.insert(package.version.key())
            || !package.files.iter().all(|file| {
                packages::valid_name(file)
                    && (file == PROXY_SOURCE || file.starts_with("BepInEx/"))
                    && files.insert(file.to_ascii_lowercase())
                    && is_regular_file(&runtime.join(storage_path(package, file)))
            })
        {
            return Err(INCOMPLETE);
        }
    }
    for item in &local_mods {
        if item.files.is_empty()
            || !item.files.iter().all(|file| {
                crate::local_import::valid_import_file(file)
                    && files.insert(file.to_ascii_lowercase())
                    && is_regular_file(&runtime.join(file))
            })
        {
            return Err(INCOMPLETE);
        }
    }
    if !packages
        .iter()
        .any(|package| package.version == Version::loader() && package.enabled)
    {
        return Err(INCOMPLETE);
    }
    Ok(RuntimeState {
        baseline: Some(hex::encode(Sha256::digest(&bytes))),
        packages,
        legacy,
        local_mods,
    })
}

fn legacy_packages(
    runtime: &Path,
    value: serde_json::Value,
) -> Result<Vec<InstalledPackage>, AppError> {
    let lock: LegacyLock = serde_json::from_value(value).map_err(|_| INCOMPLETE)?;
    if lock.source != "thunderstore"
        || lock.revision != PREVIEW_REVISION
        || lock.packages.len() != PACKAGES.len()
        || !runtime.join(PLUGIN).is_file()
    {
        return Err(INCOMPLETE);
    }
    lock.packages
        .into_iter()
        .zip(PACKAGES)
        .map(|(package, expected)| {
            if package.version != expected.version() || package.sha256 != expected.sha256 {
                return Err(INCOMPLETE);
            }
            let (direct, files) = if package.version.is_loader() {
                (false, vec![PRELOADER.to_owned(), PROXY_SOURCE.to_owned()])
            } else {
                (true, vec![PLUGIN.to_owned()])
            };
            Ok(InstalledPackage {
                version: package.version,
                sha256: package.sha256,
                direct,
                enabled: true,
                declared_dependencies: expected
                    .dependencies
                    .iter()
                    .map(|item| item.to_string())
                    .collect(),
                files,
            })
        })
        .collect()
}

fn validate_runtime(runtime: &Path) -> Result<(), AppError> {
    if !is_regular_file(&runtime.join(PRELOADER)) || !is_regular_file(&runtime.join(PROXY_SOURCE)) {
        return Err(INCOMPLETE);
    }
    if packages::sha256_file(&runtime.join(PROXY_SOURCE))
        .ok()
        .as_deref()
        != Some(PROXY_SHA)
    {
        return Err(INCOMPLETE);
    }
    Ok(())
}

fn is_regular_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_file() && !is_reparse(&metadata))
}

pub(super) fn apply(
    root: &Path,
    runtime: &Path,
    plan: &ResolvedPlan,
    replace: Option<&Version>,
    task: &TaskCtx,
) -> Result<(), AppError> {
    let mut existing = state(runtime)?;
    if existing.baseline != plan.baseline || plan.installed {
        return Err(AppError::InstallPlanChanged);
    }
    let previous = replace
        .map(|version| take_package(&mut existing, version))
        .transpose()?;
    let mut skipped = omitted(previous.as_ref());
    let mut replacing = previous.is_some();
    let stage = staging(root, task)?;
    let candidate = stage.path().join("runtime");
    fs::create_dir(&candidate).map_err(|_| IO)?;
    if plan.packages.iter().any(|package| !package.installed) {
        let cache = crate::library::package_cache(root, true)?;
        let client = packages::client()?;
        for package in plan.packages.iter().filter(|package| !package.installed) {
            let is_root = package.version.key() == plan.root.key();
            let expected = if is_root {
                plan.library_digest.as_deref()
            } else {
                None
            };
            let (sha256, files) = packages::stage_package_checked(
                &client, package, &cache, &candidate, task, expected,
            )
            .map_err(|error| match error {
                AppError::ShareIntegrityMismatch => AppError::PackageInvalid,
                other => other,
            })?;
            let old = existing
                .packages
                .iter()
                .position(|item| item.version.key() == package.version.key())
                .map(|index| existing.packages.remove(index));
            if old.is_some() {
                skipped.extend(omitted(old.as_ref()));
                replacing = true;
            }
            let mut installed = InstalledPackage {
                version: package.version.clone(),
                direct: old.as_ref().is_some_and(|item| item.direct)
                    || is_root && previous.as_ref().is_none_or(|item| item.direct),
                enabled: true,
                sha256,
                declared_dependencies: package.dependencies.clone(),
                files,
            };
            if is_root && previous.as_ref().is_some_and(|item| !item.enabled) {
                relocate(&candidate, &mut installed, false, task)?;
            }
            existing.packages.push(installed);
        }
    }
    if existing.baseline.is_some() {
        copy_runtime(runtime, &candidate, task, &skipped, replacing)?;
    }
    if replace.is_none()
        && let Some(installed) = existing
            .packages
            .iter_mut()
            .find(|item| item.version.key() == plan.root.key())
    {
        installed.direct = true;
    }
    finish(runtime, &candidate, existing, plan.revision, task)
}

pub(super) fn edit(
    root: &Path,
    runtime: &Path,
    mut existing: RuntimeState,
    version: &Version,
    enabled: Option<bool>,
    revision: Uuid,
    task: &TaskCtx,
) -> Result<(), AppError> {
    let mut package = take_package(&mut existing, version)?;
    let stage = staging(root, task)?;
    let candidate = stage.path().join("runtime");
    let skipped = omitted(enabled.is_none().then_some(&package));
    copy_runtime(runtime, &candidate, task, &skipped, false)?;
    if let Some(enabled) = enabled {
        relocate(&candidate, &mut package, enabled, task)?;
        existing.packages.push(package);
    }
    finish(runtime, &candidate, existing, revision, task)
}

/// Keep the existing lock byte-for-byte. These are optional user files.
pub(super) fn supplement(
    root: &Path,
    runtime: &Path,
    source: &crate::LocalImportPlan,
    files: &[String],
    task: &TaskCtx,
) -> Result<(), AppError> {
    let stage = staging(root, task)?;
    let candidate = stage.path().join("runtime");
    copy_runtime(runtime, &candidate, task, &BTreeSet::new(), false)?;
    source.copy_missing(files, &candidate, task)?;
    state(&candidate)?;
    crate::deployment::ensure_stopped()?;
    task.begin_commit(Stage::Publishing)?;
    publish(runtime, &candidate, true)
}

fn staging(root: &Path, task: &TaskCtx) -> Result<tempfile::TempDir, AppError> {
    task.check_cancelled()?;
    tempfile::Builder::new()
        .prefix("install-")
        .tempdir_in(root.join("staging"))
        .map_err(|_| IO)
}

fn take_package(state: &mut RuntimeState, version: &Version) -> Result<InstalledPackage, AppError> {
    let index = state
        .packages
        .iter()
        .position(|package| package.version == *version)
        .ok_or(AppError::InstallPlanChanged)?;
    Ok(state.packages.remove(index))
}

pub(super) fn write_lock(
    candidate: &Path,
    packages: Vec<InstalledPackage>,
    local_mods: Vec<crate::local_import::LocalMod>,
    revision: Uuid,
) -> Result<(), AppError> {
    write_json(
        &candidate.join(LOCK),
        &Lock {
            schema: if local_mods.is_empty() { 3 } else { 4 },
            source: "thunderstore".into(),
            revision: revision.to_string(),
            packages,
            local_mods,
        },
    )
    .map_err(|_| IO)?;
    state(candidate)?;
    Ok(())
}

fn finish(
    runtime: &Path,
    candidate: &Path,
    state_before: RuntimeState,
    revision: Uuid,
    task: &TaskCtx,
) -> Result<(), AppError> {
    write_lock(
        candidate,
        state_before.packages,
        state_before.local_mods,
        revision,
    )?;
    crate::deployment::ensure_stopped()?;
    task.begin_commit(Stage::Publishing)?;
    publish(runtime, candidate, state_before.baseline.is_some())
}

fn is_config(relative: &str) -> bool {
    relative.to_ascii_lowercase().starts_with("bepinex/config/")
}

pub(super) fn storage_path(package: &InstalledPackage, file: &str) -> String {
    file_location(&package.version, package.enabled, file)
}

fn file_location(version: &Version, enabled: bool, file: &str) -> String {
    if enabled || is_config(file) {
        file.to_owned()
    } else {
        format!(".disabled/{}-{}/{file}", version.namespace, version.name)
    }
}

fn omitted(package: Option<&InstalledPackage>) -> BTreeSet<String> {
    let mut paths = BTreeSet::from([LOCK.to_owned()]);
    if let Some(package) = package {
        paths.extend(
            package
                .files
                .iter()
                .filter(|file| !is_config(file))
                .map(|file| storage_path(package, file).to_ascii_lowercase()),
        );
    }
    paths
}

pub(super) fn relocate(
    runtime: &Path,
    package: &mut InstalledPackage,
    enabled: bool,
    task: &TaskCtx,
) -> Result<(), AppError> {
    for file in &package.files {
        task.check_cancelled()?;
        let from = runtime.join(storage_path(package, file));
        let to = runtime.join(file_location(&package.version, enabled, file));
        if from == to {
            continue;
        }
        let missing =
            fs::symlink_metadata(&to).is_err_and(|error| error.kind() == io::ErrorKind::NotFound);
        if !missing {
            return Err(AppError::PackageFileConflict);
        }
        fs::create_dir_all(to.parent().ok_or(IO)?).map_err(copy_error)?;
        fs::rename(from, to).map_err(copy_error)?;
    }
    package.enabled = enabled;
    Ok(())
}

pub(super) fn copy_runtime(
    source: &Path,
    target: &Path,
    task: &TaskCtx,
    skip: &BTreeSet<String>,
    keep_config: bool,
) -> Result<(), AppError> {
    task.check_cancelled()?;
    task.progress(Stage::Copying, 0, None, true);
    fs::create_dir_all(target).map_err(copy_error)?;
    copy_tree(source, source, target, task, skip, keep_config)
}

fn copy_tree(
    root: &Path,
    source: &Path,
    target: &Path,
    task: &TaskCtx,
    skip: &BTreeSet<String>,
    keep_config: bool,
) -> Result<(), AppError> {
    for item in fs::read_dir(source).map_err(|_| IO)? {
        task.check_cancelled()?;
        let item = item.map_err(|_| IO)?;
        let path = item.path();
        let relative = path
            .strip_prefix(root)
            .map_err(|_| IO)?
            .to_str()
            .map(|name| name.replace('\\', "/").to_ascii_lowercase());
        if relative.as_ref().is_some_and(|name| skip.contains(name)) {
            continue;
        }
        let metadata = fs::symlink_metadata(&path).map_err(|_| IO)?;
        if is_reparse(&metadata) {
            return Err(AppError::PackageFileConflict);
        }
        let destination = target.join(item.file_name());
        if metadata.is_dir() {
            fs::create_dir_all(&destination).map_err(copy_error)?;
            copy_tree(root, &path, &destination, task, skip, keep_config)?;
        } else if metadata.is_file() {
            let preserve = keep_config && relative.as_deref().is_some_and(is_config);
            copy_file(&path, &destination, preserve, task)?;
        }
    }
    Ok(())
}

pub(super) fn copy_file(
    source: &Path,
    target: &Path,
    preserve: bool,
    task: &TaskCtx,
) -> Result<(), AppError> {
    let mut output = match File::create_new(target) {
        Err(error)
            if preserve
                && error.kind() == io::ErrorKind::AlreadyExists
                && is_regular_file(target) =>
        {
            fs::OpenOptions::new()
                .write(true)
                .truncate(true)
                .open(target)
        }
        other => other,
    }
    .map_err(copy_error)?;
    let mut input = File::open(source).map_err(|_| IO)?;
    let mut buffer = [0; 32 * 1024];
    loop {
        task.check_cancelled()?;
        let size = input.read(&mut buffer).map_err(|_| IO)?;
        if size == 0 {
            break;
        }
        output.write_all(&buffer[..size]).map_err(|_| IO)?;
    }
    output.sync_all().map_err(|_| IO)
}

fn copy_error(error: io::Error) -> AppError {
    match error.kind() {
        io::ErrorKind::AlreadyExists | io::ErrorKind::NotADirectory => {
            AppError::PackageFileConflict
        }
        _ => IO,
    }
}

fn publish(runtime: &Path, candidate: &Path, existing: bool) -> Result<(), AppError> {
    let rollback = runtime.with_file_name(ROLLBACK);
    if existing {
        fs::rename(runtime, &rollback).map_err(|_| IO)?;
    } else if !matches!(fs::symlink_metadata(runtime), Err(error) if error.kind() == io::ErrorKind::NotFound)
    {
        return Err(AppError::InstallPlanChanged);
    }
    if fs::rename(candidate, runtime).is_err() {
        if existing && fs::rename(&rollback, runtime).is_err() {
            return Err(AppError::InstallRecoveryPending);
        }
        return Err(IO);
    }
    if existing {
        // The new runtime is committed. Startup completes cleanup if removing the backup fails.
        let _ = fs::remove_dir_all(rollback);
    }
    Ok(())
}

pub(super) fn recover(runtime: &Path) -> Result<(), AppError> {
    let rollback = runtime.with_file_name(ROLLBACK);
    let pending = AppError::InstallRecoveryPending;
    match fs::symlink_metadata(&rollback) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Ok(metadata) if metadata.is_dir() && !is_reparse(&metadata) => {}
        _ => return Err(pending),
    }
    match fs::symlink_metadata(runtime) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            state(&rollback).map_err(|_| pending)?;
            fs::rename(rollback, runtime).map_err(|_| pending)
        }
        Ok(_) => {
            state(runtime).map_err(|_| pending)?;
            fs::remove_dir_all(rollback).map_err(|_| pending)
        }
        Err(_) => Err(pending),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_publish_restores_previous_runtime() {
        let directory = tempfile::tempdir().unwrap();
        let runtime = directory.path().join("runtime");
        fs::create_dir(&runtime).unwrap();
        fs::write(runtime.join(LOCK), "original").unwrap();
        let missing = directory.path().join("missing");
        assert_eq!(publish(&runtime, &missing, true), Err(IO));
        assert_eq!(fs::read_to_string(runtime.join(LOCK)).unwrap(), "original");
        assert!(!runtime.with_file_name(ROLLBACK).exists());
    }

    #[test]
    fn legacy_receipts_claim_only_verified_prototype_paths() {
        let directory = tempfile::tempdir().unwrap();
        let plugin = directory.path().join(PLUGIN);
        fs::create_dir_all(plugin.parent().unwrap()).unwrap();
        fs::write(plugin, b"prototype").unwrap();
        let old = serde_json::json!({
            "schema": 1, "source": "thunderstore", "revision": PREVIEW_REVISION, "packages": PACKAGES,
        });
        let packages = legacy_packages(directory.path(), old).unwrap();
        assert_eq!(packages[0].version, Version::loader());
        assert!(!packages[0].direct);
        assert_eq!(packages[0].files, [PRELOADER, PROXY_SOURCE]);
        assert!(packages[1].direct);
        assert_eq!(packages[1].files, [PLUGIN]);
    }

    #[test]
    fn existing_receipts_default_to_enabled_and_relocation_leaves_configs_in_place() {
        let mut package: InstalledPackage = serde_json::from_value(serde_json::json!({
            "namespace": "Fixture", "name": "Example", "version": "1.0.0",
            "sha256": "fixture", "direct": true,
            "files": ["BepInEx/plugins/package.dll", "BepInEx/config/user.cfg"],
        }))
        .unwrap();
        assert!(package.enabled);
        let data = tempfile::tempdir().unwrap();
        let root = data.path();
        for file in &package.files {
            let path = root.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, file.as_bytes()).unwrap();
        }
        let task = TaskCtx {
            id: Uuid::new_v4(),
            control: Default::default(),
            emit: Box::new(|_| {}),
        };
        relocate(root, &mut package, false, &task).unwrap();
        assert!(!root.join(&package.files[0]).exists());
        assert!(
            root.join(storage_path(&package, &package.files[0]))
                .is_file()
        );
        assert_eq!(
            storage_path(&package, &package.files[1]),
            package.files[1].as_str()
        );
        let omitted_files = omitted(Some(&package));
        assert_eq!(omitted_files.len(), 2);
        assert!(omitted_files.contains(".disabled/fixture-example/bepinex/plugins/package.dll"));
        relocate(root, &mut package, true, &task).unwrap();
        assert_eq!(
            fs::read(root.join(&package.files[0])).unwrap(),
            package.files[0].as_bytes()
        );
    }

    #[test]
    fn update_copy_preserves_user_config_over_archive_defaults() {
        let old = tempfile::tempdir().unwrap();
        let next = tempfile::tempdir().unwrap();
        let file = "BepInEx/config/package.cfg";
        for (root, contents) in [(old.path(), "user choice"), (next.path(), "new default")] {
            fs::create_dir_all(root.join("BepInEx/config")).unwrap();
            fs::write(root.join(file), contents).unwrap();
        }
        fs::write(old.path().join(LOCK), "previous").unwrap();
        let task = TaskCtx {
            id: Uuid::new_v4(),
            control: Default::default(),
            emit: Box::new(|_| {}),
        };
        copy_runtime(old.path(), next.path(), &task, &omitted(None), true).unwrap();
        assert_eq!(
            fs::read_to_string(next.path().join(file)).unwrap(),
            "user choice"
        );
        assert!(!next.path().join(LOCK).exists());
    }
}
