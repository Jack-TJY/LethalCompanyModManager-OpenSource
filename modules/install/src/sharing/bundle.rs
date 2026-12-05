use std::{io::Read, sync::Arc};

use lcmm_share::MAX_FILE_BYTES;
use serde::Deserialize;
use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

use super::*;

#[cfg(test)]
mod tests;

const MANIFEST: &str = "profile.json";
const INDEX: &str = "local-mods.json";
// Existing readers ignore the ZIP comment and continue reading the same entries.
const NAME_COMMENT: &str = "LCMM profile name: ";
const PREFIX: &str = "local/";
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
    }

    fn validate(&self, manifest: &Manifest) -> Result<BTreeSet<String>, AppError> {
        if self.schema != 1
            || !manifest.manual_mods.is_empty()
            || (manifest.loader.is_none() && !self.mods.is_empty())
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
            if !valid_payload(path) || !names.insert(path.to_lowercase()) {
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

pub(super) fn contents(runtime: &Path) -> Result<(Manifest, Index), AppError> {
    let mut state = read_state(runtime)?;
    let local_mods = std::mem::take(&mut state.local_mods);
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
    };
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
    pub fn export_shared_archive(
        &self,
        id: Uuid,
        selected: &[String],
        destination: &Path,
    ) -> Result<(), AppError> {
        let _lock = self.lock()?;
        let profile = self.profile_file(id)?;
        let runtime = self.shared_runtime(id)?;
        let (mut manifest, index) = contents(&runtime)?;
        add_settings(&runtime, &mut manifest, selected)?;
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
            return prepare_bundle(manifest, Some(bundle), |package| {
                catalog.detail(package, true).map(|entry| entry.data.into())
            });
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
    if !index.mods.is_empty() {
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

impl Snapshot {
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
            let mut file = File::create_new(output).map_err(|error| {
                if error.kind() == io::ErrorKind::AlreadyExists {
                    AppError::PackageFileConflict
                } else {
                    DATA_ERROR
                }
            })?;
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
