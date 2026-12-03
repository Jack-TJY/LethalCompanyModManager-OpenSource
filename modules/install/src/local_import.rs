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

const IMPORT_DIRS: [&str; 3] = ["plugins", "patchers", "config"];
const MAX_ENTRIES: usize = 8192;
const MAX_BYTES: u64 = 512 * 1024 * 1024;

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
    unsupported_loader: bool,
    #[serde(skip)]
    directory: PathBuf,
    #[serde(skip)]
    fingerprints: BTreeMap<String, String>,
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
            || items
                .iter()
                .all(|item| item.path.starts_with("BepInEx/config/"))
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
        let cache = self.root.join("cache/packages");
        packages::prune_cache(&cache, None)?;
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
        let mut local = Vec::new();
        task.progress(Stage::Copying, 0, None, true);
        for selected in items {
            let mut item = selected.item.clone();
            // A user config may replace a loader default. Keep its original
            // ownership in the loader receipt so each path has one owner.
            for file in &item.files {
                let source = checked_file(&fresh.directory, file)?;
                let target = runtime.join(file);
                fs::create_dir_all(target.parent().ok_or(DATA_ERROR)?).map_err(|_| DATA_ERROR)?;
                transaction::copy_file(
                    &source,
                    &target,
                    file.starts_with("BepInEx/config/"),
                    task,
                )?;
                if fingerprint(&target)? != fresh.fingerprints[file] {
                    return Err(AppError::LocalImportChanged);
                }
            }
            item.files
                .retain(|file| !files.iter().any(|owned| owned.eq_ignore_ascii_case(file)));
            if !item.files.is_empty() {
                local.push(item);
            }
        }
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

pub(super) fn valid_import_file(file: &str) -> bool {
    packages::valid_name(file)
        && IMPORT_DIRS.iter().any(|dir| {
            file.strip_prefix("BepInEx/")
                .and_then(|path| path.strip_prefix(dir))
                .is_some_and(|path| path.starts_with('/'))
        })
}

pub(super) fn checked_file(root: &Path, relative: &str) -> Result<PathBuf, AppError> {
    if !valid_import_file(relative) {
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

fn scan(root: &Path, unsupported_loader: bool) -> Result<LocalImportPlan, AppError> {
    let mut plan = LocalImportPlan {
        revision: Uuid::new_v4(),
        items: Vec::new(),
        issues: BTreeSet::new(),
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
    let mut budget = (0, 0);
    for category in IMPORT_DIRS {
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

fn duplicate_binaries<'a>(
    items: impl Iterator<Item = &'a ImportItem>,
    fingerprints: &BTreeMap<String, String>,
) -> BTreeSet<&'a str> {
    let mut owners = BTreeMap::new();
    let mut conflicts = BTreeSet::new();
    for item in items {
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
    if budget.0 > MAX_ENTRIES || relative.len() > 512 || !valid_import_file(relative) {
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
