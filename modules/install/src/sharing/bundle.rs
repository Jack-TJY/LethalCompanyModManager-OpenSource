use std::{io::Read, sync::Arc};

use lcmm_share::MAX_FILE_BYTES;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

use super::*;
use crate::local_import::support::{BOOMBOX, Support, TRANSLATIONS, TRANSLATOR, song};
use crate::local_import::{CORE, added_library};

#[cfg(test)]
mod tests;

const MANIFEST: &str = "profile.json";
const INDEX: &str = "local-mods.json";
// Existing readers ignore the ZIP comment and continue reading the same entries.
const NAME_COMMENT: &str = "LCMM profile name: ";
const PREFIX: &str = "local/";
const SONGS: &str = "BepInEx/Custom Songs";
const MAX_PAYLOAD: u64 = 512 * 1024 * 1024;
const MAX_ARCHIVE: u64 = MAX_PAYLOAD + 8 * 1024 * 1024;
const MAX_FILES: usize = 8192;
const INVALID: AppError = AppError::ShareInvalid;
const TOO_LARGE: AppError = AppError::ShareTooLarge;

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Index {
    schema: u32,
    mods: Vec<Attachment>,
    pub(super) recognized: Vec<String>,
    // Schema 2 adds libraries and translations. Schema 3 adds selected songs.
    // Keep the oldest compatible format when possible.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) extras: Vec<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Attachment {
    name: String,
    files: Vec<String>,
}

#[derive(Clone)]
pub(super) struct Snapshot {
    file: Arc<tempfile::NamedTempFile>,
    pub(super) index: Arc<Index>,
    pub(super) profile_name: Option<String>,
    bytes: u64,
}

impl Index {
    pub(super) fn names(&self) -> Vec<String> {
        self.mods.iter().map(|item| item.name.clone()).collect()
    }

    fn paths(&self) -> impl Iterator<Item = &str> {
        self.mods
            .iter()
            .flat_map(|item| item.files.iter().map(String::as_str))
            .chain(self.extras.iter().map(String::as_str))
    }

    /// Settings that the bundled translation files need to take effect.
    pub(super) fn translation_settings(&self) -> impl Iterator<Item = &'static str> {
        TRANSLATIONS
            .into_iter()
            .filter(|(folder, _)| self.extras.iter().any(|path| path.starts_with(folder)))
            .map(|(_, setting)| setting)
    }

    fn validate(&self, manifest: &Manifest) -> Result<BTreeSet<String>, AppError> {
        if self.schema != schema(&self.extras)
            || !manifest.manual_mods.is_empty()
            || (manifest.loader.is_none() && self.paths().next().is_some())
            || !self.extras.iter().all(|path| valid_extra(path))
            || !self
                .mods
                .iter()
                .flat_map(|item| &item.files)
                .all(|path| valid_payload(path))
            || self
                .mods
                .iter()
                .any(|item| !valid_display_name(&item.name) || item.files.is_empty())
        {
            return Err(INVALID);
        }
        let mut unique = BTreeSet::new();
        if self.recognized.iter().any(|name| {
            !unique.insert(name)
                || !manifest
                    .packages
                    .iter()
                    .any(|item| shared_version(item).full_name() == *name && pinned_signature(item))
        }) {
            return Err(INVALID);
        }
        let mut entries = BTreeSet::from([MANIFEST.to_owned(), INDEX.to_owned()]);
        let mut names = BTreeSet::new();
        for path in self.paths() {
            if entries.len() >= MAX_FILES + 2 {
                return Err(TOO_LARGE);
            }
            if !names.insert(path.to_lowercase()) {
                return Err(INVALID);
            }
            entries.insert(format!("{PREFIX}{path}"));
        }
        Ok(entries)
    }
}

fn pinned_signature(package: &Package) -> bool {
    SIGNATURES.iter().any(|signature| {
        signature.matches_identity(&shared_version(package))
            && signature.archive_sha256 == package.sha256
    })
}

fn valid_payload(path: &str) -> bool {
    (path.starts_with("BepInEx/plugins/") || path.starts_with("BepInEx/patchers/"))
        && crate::local_import::valid_import_file(path)
}

fn schema(extras: &[String]) -> u32 {
    if extras.is_empty() {
        1
    } else if extras.iter().any(|path| song(path)) {
        3
    } else {
        2
    }
}

/// Files that mods need outside the plugin and patcher folders.
fn valid_extra(path: &str) -> bool {
    packages::valid_name(path)
        && (added_library(path)
            || song(path)
            || TRANSLATIONS
                .iter()
                .any(|(folder, _)| path.starts_with(folder)))
}

/// Every file below `folder`. Links and unreadable names go to `skipped`.
fn walk(runtime: &Path, folder: &str, skipped: &mut Vec<String>) -> Result<Vec<String>, AppError> {
    let mut files = Vec::new();
    let mut pending = vec![folder.trim_end_matches('/').to_owned()];
    while let Some(relative) = pending.pop() {
        let path = runtime.join(&relative);
        let metadata = match fs::symlink_metadata(&path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(_) => return Err(DATA_ERROR),
        };
        if deployment::is_reparse(&metadata) || !packages::valid_name(&relative) {
            skipped.push(relative);
        } else if metadata.is_dir() {
            for entry in fs::read_dir(&path).map_err(|_| DATA_ERROR)? {
                let name = entry.map_err(|_| DATA_ERROR)?.file_name();
                pending.push(format!("{relative}/{}", name.to_string_lossy()));
            }
        } else {
            files.push(relative);
        }
        if files.len() + pending.len() > MAX_FILES {
            return Err(TOO_LARGE);
        }
    }
    files.sort();
    Ok(files)
}

/// What the archive cannot carry, so the export window can say so. Settings
/// directly in `BepInEx/config` have their own list there.
pub(super) fn left_out(runtime: &Path) -> Result<Vec<String>, AppError> {
    let mut left_out = Vec::new();
    for folder in [CORE]
        .into_iter()
        .chain(TRANSLATIONS.map(|(folder, _)| folder))
    {
        walk(runtime, folder, &mut left_out)?;
    }
    if let Some(config) = config_directory(runtime)? {
        for entry in fs::read_dir(config).map_err(|_| DATA_ERROR)? {
            let entry = entry.map_err(|_| DATA_ERROR)?;
            let folder = format!("BepInEx/config/{}/", entry.file_name().to_string_lossy());
            if entry.file_type().map_err(|_| DATA_ERROR)?.is_dir()
                && !TRANSLATIONS
                    .iter()
                    .any(|(known, _)| known.eq_ignore_ascii_case(&folder))
            {
                left_out.push(folder.trim_end_matches('/').to_owned());
            }
        }
        left_out.extend(crate::local_import::left_out(&runtime.join("BepInEx"))?);
    }
    left_out.sort();
    Ok(left_out)
}

/// Package-owned tracks will be restored from the pinned package. Never
/// silently include personal audio or add unrelated files from Custom Songs.
pub(super) fn song_choices(
    runtime: &Path,
    state: &transaction::RuntimeState,
    skipped: &mut Vec<String>,
) -> Result<Vec<String>, AppError> {
    if state.packages.is_empty() {
        return Ok(Vec::new());
    }
    let owned: BTreeSet<_> = state
        .packages
        .iter()
        .flat_map(|package| &package.files)
        .map(|file| file.to_lowercase())
        .collect();
    let mut songs = Vec::new();
    for path in walk(runtime, SONGS, skipped)? {
        if !song(&path) {
            skipped.push(path);
        } else if !owned.contains(&path.to_lowercase()) {
            songs.push(path);
        }
    }
    Ok(songs)
}

pub(super) fn describe(
    runtime: &Path,
    mut state: transaction::RuntimeState,
) -> Result<(Manifest, Index), AppError> {
    let local_mods = std::mem::take(&mut state.local_mods);
    let owned: BTreeSet<_> = state
        .packages
        .iter()
        .flat_map(|package| &package.files)
        .map(|file| file.to_lowercase())
        .collect();
    let mut manifest = export_manifest(state)?;
    let mut installed: BTreeSet<_> = manifest
        .packages
        .iter()
        .map(|item| shared_version(item).key())
        .collect();
    let mut index = Index {
        schema: 1,
        mods: Vec::new(),
        recognized: Vec::new(),
        extras: Vec::new(),
    };
    if manifest.loader.is_some() {
        // Packages bring their own libraries when they are downloaded again.
        index.extras = walk(runtime, CORE, &mut Vec::new())?;
        index
            .extras
            .retain(|path| added_library(path) && !owned.contains(&path.to_lowercase()));
        for (folder, _) in TRANSLATIONS {
            index.extras.extend(walk(runtime, folder, &mut Vec::new())?);
        }
        index.schema = schema(&index.extras);
    }
    for local in local_mods {
        let name = display_name(&local);
        let files: Vec<_> = local
            .files
            .into_iter()
            .filter(|path| !path.starts_with("BepInEx/config/"))
            .collect();
        if files.is_empty() {
            continue;
        }
        if let Some(version) = local.verified
            && let Some(signature) = SIGNATURES
                .iter()
                .find(|entry| entry.matches_identity(&version))
            && installed.insert(version.key())
        {
            manifest.packages.push(export_package(
                version,
                signature.archive_sha256.to_owned(),
                true,
                true,
            ));
        } else {
            index.mods.push(Attachment { name, files });
        }
    }
    manifest
        .packages
        .sort_by_key(|item| shared_version(item).key());
    index.recognized = manifest
        .packages
        .iter()
        .filter(|item| pinned_signature(item))
        .map(|item| shared_version(item).full_name())
        .collect();
    index.validate(&manifest)?;
    Ok((manifest, index))
}

impl Store {
    pub fn preview_shared_file_for_game(
        &self,
        path: &Path,
        catalog: &Catalog,
        directory: Option<&Path>,
    ) -> Result<SharedImportPlan, PlanError> {
        let mut plan = self.preview_shared_file(path, catalog)?;
        // An unavailable manual installation must never block a normal import.
        if (plan.has_translator || plan.has_boombox)
            && let Some(directory) = directory
            && let Ok(local) = self.preview_local_import(directory)
            && !local.unsupported_loader
            && let Some(snapshot) = &plan.bundle
        {
            plan.local_files = snapshot.missing_files(&local, &plan.manifest)?;
            if !plan.local_files.is_empty() {
                plan.local_source = Some(local);
            }
        }
        Ok(plan)
    }

    pub fn export_shared_archive(
        &self,
        id: Uuid,
        selected: &[String],
        destination: &Path,
    ) -> Result<(), AppError> {
        self.export_shared_archive_with_songs(id, selected, &[], destination)
    }

    pub fn export_shared_archive_with_songs(
        &self,
        id: Uuid,
        selected: &[String],
        songs: &[String],
        destination: &Path,
    ) -> Result<(), AppError> {
        let _lock = self.lock()?;
        let profile = self.profile_file(id)?;
        let runtime = self.shared_runtime(id)?;
        let state = read_state(&runtime)?;
        if !songs.is_empty() {
            let mut available: BTreeSet<_> = song_choices(&runtime, &state, &mut Vec::new())?
                .into_iter()
                .collect();
            if !songs.iter().all(|path| available.remove(path)) {
                return Err(INVALID);
            }
        }
        let (mut manifest, mut index) = describe(&runtime, state)?;
        add_settings(&runtime, &mut manifest, selected)?;
        index.extras.extend_from_slice(songs);
        index.schema = schema(&index.extras);
        index.validate(&manifest)?;
        let parent = destination.parent().ok_or(DATA_ERROR)?;
        let mut output = tempfile::NamedTempFile::new_in(parent).map_err(|_| DATA_ERROR)?;
        write_archive(
            &runtime,
            &manifest,
            &index,
            &profile.name,
            output.as_file_mut(),
        )?;
        output.as_file().sync_all().map_err(|_| DATA_ERROR)?;
        output.persist(destination).map_err(|_| DATA_ERROR)?;
        Ok(())
    }

    pub fn preview_shared_file(
        &self,
        path: &Path,
        catalog: &Catalog,
    ) -> Result<SharedImportPlan, PlanError> {
        let metadata = fs::symlink_metadata(path).map_err(|_| DATA_ERROR)?;
        if !metadata.is_file() || deployment::is_reparse(&metadata) {
            return Err(INVALID.into());
        }
        let file = File::open(path).map_err(|_| DATA_ERROR)?;
        if path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("lcmm"))
        {
            let (manifest, bundle) = read_archive(file)?;
            return self.prepare_cached_import(manifest, Some(bundle), catalog);
        }
        let bytes = read_limited(file)?;
        self.preview_shared_import(std::str::from_utf8(&bytes).map_err(|_| INVALID)?, catalog)
    }
}

fn write_archive(
    runtime: &Path,
    manifest: &Manifest,
    index: &Index,
    profile_name: &str,
    output: &mut File,
) -> Result<(), AppError> {
    let json = serde_json::to_vec(index).map_err(|_| INVALID)?;
    if json.len() > MAX_FILE_BYTES {
        return Err(TOO_LARGE);
    }
    let mut zip = ZipWriter::new(output);
    zip.set_comment(format!("{NAME_COMMENT}{profile_name}"))
        .map_err(|_| DATA_ERROR)?;
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for (name, data) in [(MANIFEST, manifest.encode()?), (INDEX, json)] {
        zip.start_file(name, options).map_err(|_| DATA_ERROR)?;
        zip.write_all(&data).map_err(|_| DATA_ERROR)?;
    }
    if index.paths().next().is_some() {
        let metadata = fs::symlink_metadata(runtime).map_err(|_| DATA_ERROR)?;
        if !metadata.is_dir() || deployment::is_reparse(&metadata) {
            return Err(INVALID);
        }
    }
    let mut remaining = MAX_PAYLOAD;
    for path in index.paths() {
        let path_on_disk = crate::local_import::checked_file(runtime, path)?;
        let file = File::open(path_on_disk).map_err(|_| DATA_ERROR)?;
        if file.metadata().map_err(|_| DATA_ERROR)?.len() > remaining {
            return Err(TOO_LARGE);
        }
        zip.start_file(format!("{PREFIX}{path}"), options)
            .map_err(|_| DATA_ERROR)?;
        let copied = io::copy(&mut file.take(remaining + 1), &mut zip).map_err(|_| DATA_ERROR)?;
        remaining = remaining.checked_sub(copied).ok_or(TOO_LARGE)?;
    }
    zip.finish().map_err(|_| DATA_ERROR)?;
    Ok(())
}

fn read_limited(reader: impl Read) -> Result<Vec<u8>, AppError> {
    let mut bytes = Vec::new();
    reader
        .take(MAX_FILE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| INVALID)?;
    if bytes.len() > MAX_FILE_BYTES {
        return Err(TOO_LARGE);
    }
    Ok(bytes)
}

fn read_archive(input: impl Read) -> Result<(Manifest, Snapshot), AppError> {
    let mut snapshot = tempfile::NamedTempFile::new().map_err(|_| DATA_ERROR)?;
    if io::copy(&mut input.take(MAX_ARCHIVE + 1), snapshot.as_file_mut()).map_err(|_| DATA_ERROR)?
        > MAX_ARCHIVE
    {
        return Err(TOO_LARGE);
    }
    let mut zip =
        ZipArchive::new(snapshot.reopen().map_err(|_| DATA_ERROR)?).map_err(|_| INVALID)?;
    if zip.len() > MAX_FILES + 2 {
        return Err(TOO_LARGE);
    }
    let bytes = read_limited(zip.by_name(MANIFEST).map_err(|_| INVALID)?)?;
    let manifest = Manifest::decode(std::str::from_utf8(&bytes).map_err(|_| INVALID)?)?;
    let json = read_limited(zip.by_name(INDEX).map_err(|_| INVALID)?)?;
    let index: Index = serde_json::from_slice(&json).map_err(|_| INVALID)?;
    let mut expected = index.validate(&manifest)?;
    let mut bytes = 0u64;
    for position in 0..zip.len() {
        let entry = zip.by_index(position).map_err(|_| INVALID)?;
        let name = entry.name().map_err(|_| INVALID)?;
        if !entry.is_file() || entry.is_symlink() || !expected.remove(name.as_ref()) {
            return Err(INVALID);
        }
        if name.starts_with(PREFIX) {
            bytes = bytes
                .checked_add(entry.size())
                .filter(|n| *n <= MAX_PAYLOAD)
                .ok_or(TOO_LARGE)?;
        }
    }
    if !expected.is_empty() {
        return Err(INVALID);
    }
    let profile_name = std::str::from_utf8(zip.comment())
        .ok()
        .and_then(|comment| comment.strip_prefix(NAME_COMMENT))
        .and_then(|name| ProfileFile::new(Uuid::nil(), name).ok())
        .map(|profile| profile.name);
    Ok((
        manifest,
        Snapshot {
            file: Arc::new(snapshot),
            index: Arc::new(index),
            profile_name,
            bytes,
        },
    ))
}

impl SharedImportPlan {
    pub fn omit_local_files(&mut self) {
        self.local_source = None;
        self.local_files.clear();
    }
}

impl Index {
    fn plugin(&self, name: &str) -> Option<&str> {
        crate::local_import::support::plugin(self.paths(), name)
    }

    pub(super) fn has_translator(&self) -> bool {
        self.plugin(TRANSLATOR).is_some()
    }

    pub(super) fn has_boombox(&self) -> bool {
        self.plugin(BOOMBOX).is_some()
    }
}

impl Snapshot {
    // A name alone cannot establish compatibility. Match the actual plugin
    // bytes before offering any of the local installation's supporting files.
    fn matches_plugin(&self, local: &LocalImportPlan, name: &str) -> Result<bool, AppError> {
        let Some(path) = self.index.plugin(name) else {
            return Ok(false);
        };
        let Some(expected) = local.plugin_digest(name) else {
            return Ok(false);
        };
        let mut zip =
            ZipArchive::new(self.file.reopen().map_err(|_| DATA_ERROR)?).map_err(|_| INVALID)?;
        let entry = zip
            .by_name(&format!("{PREFIX}{path}"))
            .map_err(|_| INVALID)?;
        const LIMIT: u64 = 1024 * 1024;
        if entry.size() > LIMIT {
            return Ok(false);
        }
        let mut bytes = Vec::new();
        entry
            .take(LIMIT + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| INVALID)?;
        Ok(bytes.len() <= LIMIT as usize && hex::encode(Sha256::digest(bytes)) == expected)
    }

    fn missing_files(
        &self,
        local: &LocalImportPlan,
        manifest: &Manifest,
    ) -> Result<Vec<String>, AppError> {
        let translator = self.matches_plugin(local, TRANSLATOR)?;
        let boombox = self.matches_plugin(local, BOOMBOX)?;
        let mut supplied: BTreeSet<_> = self.index.paths().map(str::to_lowercase).collect();
        for setting in &manifest.settings {
            supplied.insert(format!("bepinex/config/{}", setting.name.to_lowercase()));
        }
        // Keep a sender's translation pack intact, including deliberately
        // omitted settings. Legacy shares could not carry translation data.
        let support = Support {
            translator,
            boombox,
            translation_data: translator && self.index.translation_settings().next().is_none(),
            songs: boombox && !self.index.extras.iter().any(|path| song(path)),
        };
        Ok(support
            .candidates(local)
            .filter(|path| !supplied.contains(&path.to_lowercase()))
            .cloned()
            .collect())
    }

    pub(super) fn extract(
        &self,
        runtime: &Path,
        task: &TaskCtx,
    ) -> Result<Vec<LocalMod>, AppError> {
        let mut zip =
            ZipArchive::new(self.file.reopen().map_err(|_| DATA_ERROR)?).map_err(|_| INVALID)?;
        let mut buffer = [0u8; 32 * 1024];
        let mut done = 0;
        for path in self.index.paths() {
            task.check_cancelled()?;
            let mut entry = zip
                .by_name(&format!("{PREFIX}{path}"))
                .map_err(|_| INVALID)?;
            let output = runtime.join(path);
            fs::create_dir_all(output.parent().ok_or(INVALID)?).map_err(|error| {
                if error.kind() == io::ErrorKind::AlreadyExists {
                    AppError::PackageFileConflict
                } else {
                    DATA_ERROR
                }
            })?;
            // The shared translation is the one in use, like shared settings.
            if path.starts_with("BepInEx/config/") && output.is_file() {
                fs::remove_file(&output).map_err(|_| DATA_ERROR)?;
            }
            let mut file = match File::create_new(output) {
                Ok(file) => file,
                // A verified package keeps its own library.
                Err(error)
                    if error.kind() == io::ErrorKind::AlreadyExists && path.starts_with(CORE) =>
                {
                    done += entry.size();
                    continue;
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                    return Err(AppError::PackageFileConflict);
                }
                Err(_) => return Err(DATA_ERROR),
            };
            let size = entry.size();
            let mut written = 0;
            loop {
                task.check_cancelled()?;
                let n = entry.read(&mut buffer).map_err(|_| INVALID)?;
                if n == 0 {
                    break;
                }
                written += n as u64;
                if written > size {
                    return Err(INVALID);
                }
                file.write_all(&buffer[..n]).map_err(|_| DATA_ERROR)?;
            }
            if written != size {
                return Err(INVALID);
            }
            file.sync_all().map_err(|_| DATA_ERROR)?;
            done += written;
            task.progress(Stage::Extracting, done, Some(self.bytes), true);
        }
        Ok(self
            .index
            .mods
            .iter()
            .map(|item| LocalMod {
                name: item.name.clone(),
                files: item.files.clone(),
                verified: None,
            })
            .collect())
    }
}
