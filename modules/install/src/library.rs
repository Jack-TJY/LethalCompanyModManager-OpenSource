use std::collections::BTreeMap;

use lcmm_catalog::PackageRef;
use serde::Deserialize;

use crate::{
    packages,
    resolve::{Metadata, Version, version_number},
};

use super::*;

const SOURCE: &str = "thunderstore";
const MAX_UNUSED_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedLibrary {
    entries: Vec<LibraryEntry>,
    unknown_archives: usize,
    unknown_bytes: u64,
    can_remove: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LibraryEntry {
    id: String,
    #[serde(flatten)]
    version: Version,
    source: &'static str,
    sha256: String,
    bytes: u64,
    profiles: Vec<LibraryProfile>,
}

#[derive(Clone, Serialize)]
struct LibraryProfile {
    id: Uuid,
    name: String,
}

#[derive(Serialize, Deserialize)]
struct ArchiveRecord {
    schema: u32,
    source: String,
    #[serde(flatten)]
    version: Version,
    sha256: String,
}

#[derive(Default)]
struct References {
    versions: BTreeMap<String, Version>,
    profiles: BTreeMap<String, Vec<LibraryProfile>>,
}

impl Store {
    pub fn list_shared_library(&self) -> Result<SharedLibrary, AppError> {
        let _lock = self.snapshot_lock()?;
        let cache = package_cache(&self.root, false)?;
        let refs = self.library_references();
        let mut library = SharedLibrary {
            entries: Vec::new(),
            unknown_archives: 0,
            unknown_bytes: 0,
            can_remove: refs.is_ok(),
        };
        let refs = refs.unwrap_or_default();
        for archive in archives(&cache)? {
            let bytes = archive.metadata.len();
            if let Some(version) = identify(&archive, &refs) {
                let profiles = refs.profiles.get(&archive.id).cloned().unwrap_or_default();
                library.entries.push(LibraryEntry {
                    sha256: archive.digest().into(),
                    id: archive.id,
                    version,
                    source: SOURCE,
                    bytes,
                    profiles,
                });
            } else {
                library.unknown_archives += 1;
                library.unknown_bytes = library.unknown_bytes.saturating_add(bytes);
            }
        }
        library.entries.sort_by(|left, right| {
            left.version
                .key()
                .cmp(&right.version.key())
                .then_with(|| {
                    version_number(&right.version.version)
                        .cmp(&version_number(&left.version.version))
                })
                .then_with(|| left.id.cmp(&right.id))
        });
        Ok(library)
    }

    pub fn remove_shared_package(&self, id: &str) -> Result<(), AppError> {
        let _lock = self.lock()?;
        if split_key(id).is_none() {
            return Err(AppError::LibraryPackageNotFound);
        }
        let id = id.to_ascii_lowercase();
        let cache = package_cache(&self.root, false)?;
        let refs = self.library_references()?;
        if refs.profiles.contains_key(&id) {
            return Err(AppError::LibraryPackageInUse);
        }
        let archive = Archive::from_path(cache.join(format!("{id}.zip")))
            .filter(|archive| identify(archive, &refs).is_some())
            .ok_or(AppError::LibraryPackageNotFound)?;
        archive.remove()
    }

    pub(super) fn trim_shared_library(&self) -> Result<(), AppError> {
        self.trim_to(MAX_UNUSED_BYTES)
    }

    fn trim_to(&self, limit: u64) -> Result<(), AppError> {
        let cache = package_cache(&self.root, false)?;
        let candidates = archives(&cache)?;
        if candidates.iter().fold(0u64, |sum, archive| {
            sum.saturating_add(archive.metadata.len())
        }) <= limit
        {
            return Ok(());
        }
        let refs = self.library_references()?;
        let mut unused: Vec<_> = candidates
            .into_iter()
            .filter(|archive| {
                !refs.profiles.contains_key(&archive.id) && identify(archive, &refs).is_some()
            })
            .collect();
        trim_unused(&mut unused, limit)
    }

    pub fn preview_library_install(
        &self,
        id: Uuid,
        package: &PackageRef,
        archive_id: &str,
        catalog: &Catalog,
    ) -> Result<ResolvedPlan, PlanError> {
        let missing = AppError::LibraryPackageNotFound;
        let (_, digest) = split_key(archive_id).ok_or(missing)?;
        let version = Version {
            namespace: package.namespace.clone(),
            name: package.name.clone(),
            version: package.version.clone().ok_or(missing)?,
        };
        if !version.valid() || archive_key(&version, digest) != archive_id {
            return Err(missing.into());
        }
        let runtime = self.snapshot(id)?;
        if runtime.packages.iter().any(|installed| {
            installed.version.key() == version.key()
                && installed.version.version == version.version
                && !installed.sha256.eq_ignore_ascii_case(digest)
        }) {
            return Err(AppError::PackageFileConflict.into());
        }
        let root = match self.cached_package_metadata(package, Some(digest)) {
            Some(root) => root,
            None => catalog.detail(package, false)?.data.into(),
        };
        // Try the entire graph locally first. An outdated cached dependency must
        // not prevent the regular resolver from finding a newer compatible one.
        let local = resolve::plan(id, runtime, root.clone(), |request| {
            self.cached_package_metadata(request, None)
                .ok_or(AppError::CatalogUnavailable)
        });
        let mut plan = match local {
            Err(error)
                if matches!(
                    error.code,
                    AppError::CatalogUnavailable | AppError::DependencyConflict
                ) =>
            {
                self.preview_with_metadata(id, root, catalog)?
            }
            result => result?,
        };
        plan.library_digest = Some(digest.to_owned());
        Ok(plan)
    }

    pub(super) fn cached_package_metadata(
        &self,
        request: &PackageRef,
        expected: Option<&str>,
    ) -> Option<Metadata> {
        let cache = package_cache(&self.root, false).ok()?;
        if let Some(number) = &request.version {
            let version = Version {
                namespace: request.namespace.clone(),
                name: request.name.clone(),
                version: number.clone(),
            };
            if !version.valid() {
                return None;
            }
            return packages::cached_metadata(&cache, &version, expected);
        }
        let key = format!("{}/{}", request.namespace, request.name).to_ascii_lowercase();
        let mut versions: Vec<_> = archives(&cache)
            .ok()?
            .into_iter()
            .filter_map(|archive| read_record(&archive))
            .filter(|version| version.key() == key)
            .collect();
        versions.sort_by_key(|version| std::cmp::Reverse(version_number(&version.version)));
        versions.dedup_by(|left, right| left.version == right.version);
        versions
            .iter()
            .find_map(|version| packages::cached_metadata(&cache, version, expected))
    }

    fn library_references(&self) -> Result<References, AppError> {
        let profiles = self.root.join("profiles");
        if !dir_exists(&profiles)? {
            return Ok(References::default());
        }
        let mut refs = References::default();
        for entry in fs::read_dir(profiles).map_err(|_| DATA_ERROR)? {
            let entry = entry.map_err(|_| DATA_ERROR)?;
            let Some(id) = entry
                .file_name()
                .to_str()
                .and_then(|name| Uuid::parse_str(name).ok())
            else {
                continue;
            };
            let profile = self.profile_file(id)?;
            let runtime = self.runtime(id);
            if dir_exists(&runtime.with_file_name(transaction::ROLLBACK))? {
                return Err(AppError::InstallRecoveryPending);
            }
            for (version, digest) in transaction::archive_references(&runtime)? {
                let key = archive_key(&version, &digest);
                refs.versions.insert(key.clone(), version);
                refs.profiles.entry(key).or_default().push(LibraryProfile {
                    id,
                    name: profile.name.clone(),
                });
            }
        }
        for profiles in refs.profiles.values_mut() {
            profiles.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
        }
        Ok(refs)
    }
}

fn trim_unused(archives: &mut [Archive], limit: u64) -> Result<(), AppError> {
    let mut total = archives.iter().fold(0u64, |sum, archive| {
        sum.saturating_add(archive.metadata.len())
    });
    archives.sort_by(|a, b| {
        a.metadata
            .modified()
            .ok()
            .cmp(&b.metadata.modified().ok())
            .then(a.id.cmp(&b.id))
    });
    for archive in archives {
        if total <= limit {
            break;
        }
        archive.remove()?;
        total = total.saturating_sub(archive.metadata.len());
    }
    Ok(())
}

pub(super) fn package_cache(root: &Path, create: bool) -> Result<PathBuf, AppError> {
    let parent = root.join("cache");
    let cache = parent.join("packages");
    for directory in [&parent, &cache] {
        if create && !dir_exists(directory)? {
            fs::create_dir(directory).map_err(|_| DATA_ERROR)?;
        }
        if !dir_exists(directory)? {
            break;
        }
    }
    Ok(cache)
}

fn dir_exists(path: &Path) -> Result<bool, AppError> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() && !deployment::is_reparse(&metadata) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        _ => Err(DATA_ERROR),
    }
}

pub(super) fn archive_key(version: &Version, sha256: &str) -> String {
    format!(
        "{}-{}",
        packages::hash_name(version),
        sha256.to_ascii_lowercase()
    )
}

fn split_key(id: &str) -> Option<(&str, &str)> {
    let (key, digest) = id.split_once('-')?;
    (packages::valid_digest(key) && packages::valid_digest(digest)).then_some((key, digest))
}

pub(super) struct Archive {
    pub(super) id: String,
    pub(super) path: PathBuf,
    metadata: fs::Metadata,
}

impl Archive {
    pub(super) fn from_path(path: PathBuf) -> Option<Self> {
        let id = path
            .file_name()?
            .to_str()?
            .strip_suffix(".zip")?
            .to_ascii_lowercase();
        split_key(&id)?;
        let metadata = fs::symlink_metadata(&path).ok()?;
        (metadata.is_file() && !deployment::is_reparse(&metadata)).then_some(Self {
            id,
            path,
            metadata,
        })
    }

    pub(super) fn digest(&self) -> &str {
        &self.id[65..]
    }

    fn remove(&self) -> Result<(), AppError> {
        let has_record = read_record(self).is_some();
        fs::remove_file(&self.path).map_err(|_| DATA_ERROR)?;
        if has_record {
            let _ = fs::remove_file(self.path.with_extension("json"));
        }
        Ok(())
    }
}

pub(super) fn archives(cache: &Path) -> Result<Vec<Archive>, AppError> {
    if !dir_exists(cache)? {
        return Ok(Vec::new());
    }
    let mut archives = Vec::new();
    for entry in fs::read_dir(cache).map_err(|_| DATA_ERROR)? {
        if let Some(archive) = Archive::from_path(entry.map_err(|_| DATA_ERROR)?.path()) {
            archives.push(archive);
        }
    }
    Ok(archives)
}

pub(super) fn remember(cache: &Path, version: &Version, sha256: &str) -> Result<(), AppError> {
    let path = cache.join(format!("{}.json", archive_key(version, sha256)));
    if fs::symlink_metadata(&path).is_ok() {
        // Never overwrite an unrelated file, and avoid rewriting records on cache hits.
        return Ok(());
    }
    write_json(
        &path,
        &ArchiveRecord {
            schema: 1,
            source: SOURCE.into(),
            version: version.clone(),
            sha256: sha256.into(),
        },
    )
    .map_err(|_| DATA_ERROR)
}

fn read_record(archive: &Archive) -> Option<Version> {
    let path = archive.path.with_extension("json");
    let metadata = fs::symlink_metadata(&path).ok()?;
    if !metadata.is_file() || deployment::is_reparse(&metadata) || metadata.len() > 4096 {
        return None;
    }
    use std::io::Read;
    let record: ArchiveRecord = serde_json::from_reader(File::open(path).ok()?.take(4097)).ok()?;
    (record.schema == 1
        && record.source == SOURCE
        && record.version.valid()
        && record.sha256 == archive.digest()
        && archive_key(&record.version, &record.sha256) == archive.id)
        .then_some(record.version)
}

fn identify(archive: &Archive, refs: &References) -> Option<Version> {
    read_record(archive)
        .or_else(|| refs.versions.get(&archive.id).cloned())
        .or_else(|| {
            let version = packages::archive_manifest_identity(&archive.path)?;
            (archive_key(&version, archive.digest()) == archive.id).then_some(version)
        })
}

#[cfg(test)]
mod tests;
