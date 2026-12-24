use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;

use lcmm_common::Stage;
use lcmm_steam::VanillaStatus;
use serde::Deserialize;
use sha2::{Digest, Sha256};

use super::*;
use crate::{
    local_signatures::{SIGNATURES, Signature},
    packages::PROXY_SHA,
    resolve::{PlanPackage, Version},
    transaction::InstalledPackage,
};

const RECORDED_DIRS: [&str; 3] = ["plugins", "patchers", "config"];
// Copied into the new profile without an entry in its lock. A profile is
// incomplete once a recorded file is missing, and players add and delete songs.
const UNRECORDED_DIRS: [&str; 2] = ["core", "Custom Songs"];
pub(super) const CORE: &str = "BepInEx/core/";
// `BepInEx/core` as shipped in the pinned BepInExPack. The new profile gets its
// own verified copies, so anything else found there was added by a mod.
const LOADER_CORE: [&str; 18] = [
    "0Harmony.dll",
    "0Harmony.xml",
    "0Harmony20.dll",
    "BepInEx.Harmony.dll",
    "BepInEx.Harmony.xml",
    "BepInEx.Preloader.dll",
    "BepInEx.Preloader.xml",
    "BepInEx.dll",
    "BepInEx.xml",
    "HarmonyXInterop.dll",
    "Mono.Cecil.Mdb.dll",
    "Mono.Cecil.Pdb.dll",
    "Mono.Cecil.Rocks.dll",
    "Mono.Cecil.dll",
    "MonoMod.RuntimeDetour.dll",
    "MonoMod.RuntimeDetour.xml",
    "MonoMod.Utils.dll",
    "MonoMod.Utils.xml",
];
const MAX_ENTRIES: usize = 8192;
const MAX_BYTES: u64 = 512 * 1024 * 1024;

pub(super) mod support;
#[cfg(test)]
mod tests;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(super) struct LocalMod {
    pub(super) name: String,
    pub(super) files: Vec<String>,
    pub(super) verified: Option<Version>,
}

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
struct DeclaredManifest {
    name: String,
    #[serde(rename = "versionNumber", alias = "version_number")]
    version_number: String,
    #[serde(default)]
    dependencies: Vec<String>,
}

#[derive(Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct ImportItem {
    path: String,
    #[serde(flatten)]
    item: LocalMod,
    declared: Option<DeclaredManifest>,
    unresolved_dependencies: Vec<String>,
    duplicate_binary: bool,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalImportPlan {
    pub revision: Uuid,
    items: Vec<ImportItem>,
    issues: BTreeSet<String>,
    left_out: BTreeSet<String>,
    pub(super) unsupported_loader: bool,
    #[serde(skip)]
    directory: PathBuf,
    #[serde(skip)]
    pub(super) fingerprints: BTreeMap<String, String>,
}

impl LocalImportPlan {
    /// Supply only previewed files missing from a staged share. Never replace a
    /// package default, a bundled file, or a setting chosen by the sender.
    pub(super) fn copy_missing(
        &self,
        files: &[String],
        runtime: &Path,
        task: &TaskCtx,
    ) -> Result<(), AppError> {
        lcmm_steam::detect(Some(&self.directory)).map_err(|_| AppError::GameUnavailable)?;
        self.copy_missing_files(files, runtime, task)
    }

    fn copy_missing_files(
        &self,
        files: &[String],
        runtime: &Path,
        task: &TaskCtx,
    ) -> Result<(), AppError> {
        for (i, file) in files.iter().enumerate() {
            task.check_cancelled()?;
            task.progress(Stage::Copying, i as u64, Some(files.len() as u64), true);
            if !runtime.join(file).is_file() {
                self.copy_checked(file, runtime, false, task)?;
            }
        }
        Ok(())
    }

    fn copy_checked(
        &self,
        file: &str,
        runtime: &Path,
        preserve: bool,
        task: &TaskCtx,
    ) -> Result<(), AppError> {
        let expected = self
            .fingerprints
            .get(file)
            .ok_or(AppError::LocalImportChanged)?;
        let source = checked_file(&self.directory, file)?;
        let target = runtime.join(file);
        fs::create_dir_all(target.parent().ok_or(DATA_ERROR)?).map_err(|_| DATA_ERROR)?;
        transaction::copy_file(&source, &target, preserve, task)?;
        if fingerprint(&target)? != *expected {
            return Err(AppError::LocalImportChanged);
        }
        Ok(())
    }
}

impl Store {
    pub fn preview_local_import(&self, directory: &Path) -> Result<LocalImportPlan, AppError> {
        let game = lcmm_steam::detect(Some(directory)).map_err(|_| AppError::GameUnavailable)?;
        let unsupported = match game.vanilla_status {
            VanillaStatus::Ready => false,
            VanillaStatus::Doorstop4 => {
                let proxy = game.directory.join("winhttp.dll");
                !fs::symlink_metadata(&proxy)
                    .is_ok_and(|m| m.is_file() && !deployment::is_reparse(&m))
                    || packages::sha256_file(&proxy).ok().as_deref() != Some(PROXY_SHA)
            }
            _ => true,
        };
        scan(&game.directory, unsupported)
    }

    pub fn apply_local_import(
        &self,
        approved: &LocalImportPlan,
        selected: &[String],
        id: Uuid,
        name: &str,
        task: &TaskCtx,
    ) -> Result<(), AppError> {
        let profile = ProfileFile::new(id, name)?;
        let _lock = self.lock()?;
        deployment::ensure_stopped()?;
        deployment::recover(self, false)?;
        task.check_cancelled()?;
        let fresh = self.preview_local_import(&approved.directory)?;
        if fresh.unsupported_loader {
            return Err(AppError::BootstrapConflict);
        }
        if fresh.fingerprints != approved.fingerprints
            || fresh.items != approved.items
            || fresh.issues != approved.issues
            || fresh.unsupported_loader != approved.unsupported_loader
        {
            return Err(AppError::LocalImportChanged);
        }
        let items: Vec<_> = fresh
            .items
            .iter()
            .filter(|item| selected.contains(&item.path))
            .collect();
        if items.is_empty()
            || items.len() != selected.len()
            || !items.iter().any(|item| holds_mod(&item.path))
        {
            return Err(AppError::LocalImportUnsafe);
        }
        if !duplicate_binaries(items.iter().copied(), &fresh.fingerprints).is_empty() {
            return Err(AppError::PackageFileConflict);
        }
        self.clean_staging()?;
        let stage = self.stage_profile(&profile)?;
        let runtime = stage.path().join("runtime");
        fs::create_dir(&runtime).map_err(|_| DATA_ERROR)?;
        let cache = crate::library::package_cache(&self.root, true)?;
        let loader = PlanPackage {
            version: Version::loader(),
            installed: false,
            enabled: true,
            size: 0,
            required_by: BTreeSet::new(),
            dependencies: Vec::new(),
        };
        let (sha256, files) =
            packages::stage_package(&packages::client()?, &loader, &cache, &runtime, task)?;
        task.progress(Stage::Copying, 0, None, true);
        let local = copy_items(&fresh, &items, &files, &runtime, task)?;
        transaction::write_lock(
            &runtime,
            vec![InstalledPackage {
                version: loader.version,
                sha256,
                direct: false,
                enabled: true,
                declared_dependencies: Vec::new(),
                files,
            }],
            local,
            approved.revision,
        )?;
        deployment::ensure_stopped()?;
        task.begin_commit(Stage::Publishing)?;
        self.publish_profile(stage, id)
    }
}

/// Copy the selected items and return the ones the profile lock should record.
fn copy_items(
    plan: &LocalImportPlan,
    items: &[&ImportItem],
    loader_files: &[String],
    runtime: &Path,
    task: &TaskCtx,
) -> Result<Vec<LocalMod>, AppError> {
    let from_loader = |file: &str| {
        loader_files
            .iter()
            .any(|owned| owned.eq_ignore_ascii_case(file))
    };
    let mut recorded = Vec::new();
    for selected in items {
        let mut item = selected.item.clone();
        for file in &item.files {
            // The verified loader always keeps its own core files.
            if file.starts_with(CORE) && from_loader(file) {
                continue;
            }
            plan.copy_checked(file, runtime, file.starts_with("BepInEx/config/"), task)?;
        }
        // A user config may replace a loader default. Keep its original
        // ownership in the loader receipt so each path has one owner.
        item.files
            .retain(|file| valid_import_file(file) && !from_loader(file));
        if !item.files.is_empty() {
            recorded.push(item);
        }
    }
    Ok(recorded)
}

fn holds_mod(path: &str) -> bool {
    path.starts_with("BepInEx/plugins/") || path.starts_with("BepInEx/patchers/")
}

/// Whether a profile lock may record this path as a local file.
pub(super) fn valid_import_file(file: &str) -> bool {
    packages::valid_name(file) && inside(file, &RECORDED_DIRS)
}

/// Whether this is a file in `BepInEx/core` that the loader does not ship.
pub(super) fn added_library(file: &str) -> bool {
    file.strip_prefix(CORE).is_some_and(|name| {
        !LOADER_CORE
            .iter()
            .any(|owned| owned.eq_ignore_ascii_case(name))
    })
}

fn copyable(file: &str) -> bool {
    valid_import_file(file) || (packages::valid_name(file) && inside(file, &UNRECORDED_DIRS))
}

fn inside(file: &str, directories: &[&str]) -> bool {
    directories.iter().any(|dir| {
        file.strip_prefix("BepInEx/")
            .and_then(|path| path.strip_prefix(dir))
            .is_some_and(|path| path.starts_with('/'))
    })
}

pub(super) fn checked_file(root: &Path, relative: &str) -> Result<PathBuf, AppError> {
    if !copyable(relative) {
        return Err(AppError::LocalImportUnsafe);
    }
    let mut path = root.to_owned();
    let mut parts = relative.split('/').peekable();
    while let Some(part) = parts.next() {
        path.push(part);
        let metadata = fs::symlink_metadata(&path).map_err(|_| AppError::LocalImportChanged)?;
        if deployment::is_reparse(&metadata)
            || if parts.peek().is_some() {
                !metadata.is_dir()
            } else {
                !metadata.is_file()
            }
        {
            return Err(AppError::LocalImportUnsafe);
        }
    }
    Ok(path)
}

pub(super) fn scan(root: &Path, unsupported_loader: bool) -> Result<LocalImportPlan, AppError> {
    let mut plan = LocalImportPlan {
        revision: Uuid::new_v4(),
        items: Vec::new(),
        issues: BTreeSet::new(),
        left_out: BTreeSet::new(),
        unsupported_loader,
        directory: root.to_owned(),
        fingerprints: BTreeMap::new(),
    };
    let bep = root.join("BepInEx");
    match fs::symlink_metadata(&bep) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(plan),
        Ok(m) if m.is_dir() && !deployment::is_reparse(&m) => {}
        _ => {
            plan.issues.insert("BepInEx".into());
            return Ok(plan);
        }
    }
    plan.left_out = left_out(&bep)?;
    let mut budget = (0, 0);
    // Songs come last, so a large collection cannot use up the budget for mods.
    for category in RECORDED_DIRS.into_iter().chain(UNRECORDED_DIRS) {
        let relative = format!("BepInEx/{category}");
        let directory = root.join(&relative);
        match fs::symlink_metadata(&directory) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Ok(m) if m.is_dir() && !deployment::is_reparse(&m) => {}
            _ => {
                plan.issues.insert(relative);
                continue;
            }
        }
        let mut names = BTreeSet::new();
        for entry in fs::read_dir(&directory).map_err(|_| DATA_ERROR)? {
            let entry = entry.map_err(|_| DATA_ERROR)?;
            let path = format!("{relative}/{}", entry.file_name().to_string_lossy());
            if path.starts_with(CORE) && !added_library(&path) {
                continue;
            }
            if !names.insert(path.to_lowercase()) {
                return Err(AppError::PackageFileConflict);
            }
            let mut files = BTreeMap::new();
            if !collect(root, &path, &mut files, &mut budget)? {
                plan.issues.insert(path);
                continue;
            }
            if files.is_empty() {
                continue;
            }
            let declared = declared_manifest(root, &path, &files);
            let verified = recognize(files.keys().map(String::as_str), |path| {
                Ok(files[path].clone())
            })?
            .map(Signature::version);
            let name = verified
                .as_ref()
                .map(|v| v.name.clone())
                .or_else(|| declared.as_ref().map(|m| m.name.clone()))
                .unwrap_or_else(|| entry.file_name().to_string_lossy().into_owned());
            plan.items.push(ImportItem {
                path,
                item: LocalMod {
                    name,
                    files: files.keys().cloned().collect(),
                    verified,
                },
                declared,
                unresolved_dependencies: Vec::new(),
                duplicate_binary: false,
            });
            plan.fingerprints.extend(files);
        }
    }
    let known: BTreeSet<_> = plan
        .items
        .iter()
        .filter_map(|item| item.item.verified.as_ref())
        .map(Version::full_name)
        .collect();
    for item in &mut plan.items {
        let signature = item.item.verified.as_ref().and_then(|version| {
            SIGNATURES
                .iter()
                .find(|signature| signature.matches_identity(version))
        });
        let dependencies: Vec<&str> = if let Some(signature) = signature {
            signature.dependencies.to_vec()
        } else {
            item.declared
                .iter()
                .flat_map(|manifest| manifest.dependencies.iter().map(String::as_str))
                .collect()
        };
        item.unresolved_dependencies = dependencies
            .into_iter()
            .filter(|dep| {
                !known.contains(*dep)
                    && !Version::parse(dep)
                        .is_some_and(|v| v.resolved_dependency() == Version::loader())
            })
            .map(str::to_owned)
            .collect();
    }
    plan.items.sort_by(|left, right| left.path.cmp(&right.path));
    let duplicates: BTreeSet<_> = duplicate_binaries(plan.items.iter(), &plan.fingerprints)
        .into_iter()
        .map(str::to_owned)
        .collect();
    for item in &mut plan.items {
        item.duplicate_binary = duplicates.contains(item.path.as_str());
    }
    Ok(plan)
}

/// Entries directly under `BepInEx` that the import does not cover, apart from
/// what the loader and this manager write there while the game runs.
pub(super) fn left_out(bep: &Path) -> Result<BTreeSet<String>, AppError> {
    let mut names = BTreeSet::new();
    for entry in fs::read_dir(bep).map_err(|_| DATA_ERROR)? {
        let name = entry.map_err(|_| DATA_ERROR)?.file_name();
        let name = name.to_string_lossy();
        let covered = RECORDED_DIRS
            .iter()
            .chain(&UNRECORDED_DIRS)
            .chain(&["cache", "lcmm"])
            .any(|known| known.eq_ignore_ascii_case(&name));
        if !covered && !name.to_ascii_lowercase().starts_with("logoutput.") {
            names.insert(format!("BepInEx/{name}"));
        }
    }
    Ok(names)
}

fn duplicate_binaries<'a>(
    items: impl Iterator<Item = &'a ImportItem>,
    fingerprints: &BTreeMap<String, String>,
) -> BTreeSet<&'a str> {
    let mut owners = BTreeMap::new();
    let mut conflicts = BTreeSet::new();
    // BepInEx only searches core for dependencies, so a DLL there cannot load
    // a second plugin.
    for item in items.filter(|item| !item.path.starts_with(CORE)) {
        for file in &item.item.files {
            let filename = file
                .rsplit('/')
                .next()
                .unwrap_or_default()
                .to_ascii_lowercase();
            if filename.ends_with(".dll")
                && let Some(previous) =
                    owners.insert((filename, &fingerprints[file]), item.path.as_str())
            {
                conflicts.insert(previous);
                conflicts.insert(item.path.as_str());
            }
        }
    }
    conflicts
}

fn collect(
    root: &Path,
    relative: &str,
    files: &mut BTreeMap<String, String>,
    budget: &mut (usize, u64),
) -> Result<bool, AppError> {
    budget.0 += 1;
    if budget.0 > MAX_ENTRIES || relative.len() > 512 || !copyable(relative) {
        return Ok(false);
    }
    let path = root.join(relative);
    let metadata = fs::symlink_metadata(&path).map_err(|_| DATA_ERROR)?;
    if deployment::is_reparse(&metadata) {
        return Ok(false);
    }
    if metadata.is_dir() {
        let mut names = BTreeSet::new();
        for entry in fs::read_dir(&path).map_err(|_| DATA_ERROR)? {
            let name = entry.map_err(|_| DATA_ERROR)?.file_name();
            let Some(name) = name.to_str() else {
                return Ok(false);
            };
            if !names.insert(name.to_lowercase()) {
                return Err(AppError::PackageFileConflict);
            }
            if !collect(root, &format!("{relative}/{name}"), files, budget)? {
                return Ok(false);
            }
        }
    } else if metadata.is_file() {
        budget.1 = budget.1.saturating_add(metadata.len());
        if budget.1 > MAX_BYTES {
            return Ok(false);
        }
        // Use the known loader's defaults rather than carrying over loader paths
        // or a configuration that redirects BepInEx outside the new profile.
        if !relative.eq_ignore_ascii_case("BepInEx/config/BepInEx.cfg") {
            files.insert(relative.to_owned(), fingerprint(&path)?);
        }
    } else {
        return Ok(false);
    }
    Ok(true)
}

fn fingerprint(path: &Path) -> Result<String, AppError> {
    let mut source = File::open(path)
        .map_err(|_| DATA_ERROR)?
        .take(MAX_BYTES + 1);
    let mut hasher = Sha256::new();
    let mut buffer = [0_u8; 32 * 1024];
    loop {
        let size = source.read(&mut buffer).map_err(|_| DATA_ERROR)?;
        if size == 0 {
            break;
        }
        hasher.update(&buffer[..size]);
    }
    if source.limit() == 0 {
        return Err(AppError::LocalImportUnsafe);
    }
    Ok(hex::encode(hasher.finalize()))
}

fn declared_manifest(
    root: &Path,
    group: &str,
    files: &BTreeMap<String, String>,
) -> Option<DeclaredManifest> {
    let path = format!("{group}/manifest.json");
    let manifest = files
        .contains_key(&path)
        .then(|| {
            let full = root.join(&path);
            if fs::metadata(&full).ok()?.len() > 8192 {
                return None;
            }
            read_json::<DeclaredManifest>(&full).ok()
        })
        .flatten()?;
    Some(manifest)
}

fn recognize<'a>(
    paths: impl Iterator<Item = &'a str>,
    mut fingerprint: impl FnMut(&str) -> Result<String, AppError>,
) -> Result<Option<&'static Signature>, AppError> {
    let mut section = "";
    let mut group = "";
    let mut files = Vec::new();
    for path in paths {
        let Some((category, rest)) = path
            .strip_prefix("BepInEx/")
            .and_then(|rest| rest.split_once('/'))
        else {
            return Ok(None);
        };
        if !matches!(category, "plugins" | "patchers") {
            return Ok(None);
        }
        let (parent, name) = rest.split_once('/').unwrap_or((rest, rest));
        if files.is_empty() {
            section = category;
            group = parent;
        } else if section != category || group != parent {
            return Ok(None);
        }
        if !matches!(
            name.to_ascii_lowercase().as_str(),
            "manifest.json"
                | "icon.png"
                | "readme.md"
                | "changelog.md"
                | "installing.txt"
                | "license"
                | "license.txt"
        ) {
            files.push((path, name));
        }
    }
    for signature in SIGNATURES {
        if signature.matches_layout(section, &files)
            && signature.matches_payload(&files, &mut fingerprint)?
        {
            return Ok(Some(signature));
        }
    }
    Ok(None)
}

pub(super) fn recognize_existing(runtime: &Path, items: &mut [LocalMod]) {
    for item in items {
        item.verified = recognize(item.files.iter().map(String::as_str), |path| {
            fingerprint(&checked_file(runtime, path)?)
        })
        .ok()
        .flatten()
        .map(Signature::version);
    }
}
