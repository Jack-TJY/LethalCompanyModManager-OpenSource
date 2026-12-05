use std::{
    collections::HashSet,
    fs::{self, File},
    io::{self, Read, Write},
    path::Path,
    time::{Duration, Instant},
};

use lcmm_common::{AppError, Stage, TaskCtx};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;
use zip::ZipArchive;

use crate::{
    PLUGIN, PRELOADER, Profile, deployment, profile_delete,
    resolve::{PlanPackage, Version},
    write_json,
};

pub const PREVIEW_REVISION: &str = "m0-morecompany-1.14.0-bepinex-5.4.2305";
pub const PROXY_SHA: &str = "8c6cdbc38836dee87e3368f5de1994d7c0ccebf29e4ce7aba3c0981f9375412c";
pub const PROXY_SOURCE: &str = "bootstrap/winhttp.dll";
const MAX_DOWNLOAD: u64 = 500 * 1024 * 1024;
const MAX_EXTRACTED: u64 = MAX_DOWNLOAD;
const MAX_CACHE_BYTES: u64 = 256 * 1024 * 1024;
const PENDING_PACKAGE_PREFIX: &str = "pending-package-";
const BAD: AppError = AppError::PackageInvalid;
const IO: AppError = AppError::DataUnavailable;

#[derive(Clone, Copy, Serialize)]
pub(super) struct Package {
    namespace: &'static str,
    name: &'static str,
    version: &'static str,
    pub(super) sha256: &'static str,
    pub(super) dependencies: &'static [&'static str],
}

pub(super) const PACKAGES: [Package; 2] = [
    Package {
        namespace: "BepInEx",
        name: "BepInExPack",
        version: "5.4.2305",
        sha256: "f99b6302b6bdca5bab26f275c261cca448b29bbac34eaa5cbebb42c4246fb244",
        dependencies: &[],
    },
    Package {
        namespace: "notnotnotswipez",
        name: "MoreCompany",
        version: "1.14.0",
        sha256: "dba111a2744478ce927cf2493ace871214c11339f3a6768bdc552b1d5554a1dc",
        dependencies: &["BepInEx-BepInExPack-5.4.2100"],
    },
];

impl Package {
    pub(super) fn version(self) -> Version {
        Version {
            namespace: self.namespace.into(),
            name: self.name.into(),
            version: self.version.into(),
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallPlan {
    profile_id: Uuid,
    revision: &'static str,
    installed: bool,
    packages: [Package; 2],
}

#[derive(Deserialize)]
struct Manifest {
    namespace: Option<String>,
    name: String,
    version_number: String,
    dependencies: Vec<String>,
}

pub(super) fn plan(profile: Profile) -> InstallPlan {
    InstallPlan {
        profile_id: profile.id,
        revision: PREVIEW_REVISION,
        installed: profile.installed,
        packages: PACKAGES,
    }
}

pub(super) fn install(staging: &Path, runtime: &Path, task: &TaskCtx) -> Result<(), AppError> {
    task.check_cancelled()?;
    let stage = tempfile::Builder::new()
        .prefix("install-")
        .tempdir_in(staging)
        .map_err(|_| IO)?;
    let candidate = stage.path().join("runtime");
    fs::create_dir(&candidate).map_err(|_| IO)?;
    let client = client()?;

    for package in PACKAGES {
        let archive = stage.path().join(format!("{}.zip", package.name));
        let mut output = File::create_new(&archive).map_err(|_| IO)?;
        if download(&client, &package.version(), &mut output, task)? != package.sha256 {
            return Err(BAD);
        }
        drop(output);
        let dependencies: Vec<_> = package
            .dependencies
            .iter()
            .map(|item| item.to_string())
            .collect();
        task.progress(Stage::Extracting, 0, None, true);
        extract(
            &package.version(),
            &dependencies,
            &archive,
            &candidate,
            task,
            true,
        )?;
    }
    if !candidate.join(PRELOADER).is_file()
        || !candidate.join(PLUGIN).is_file()
        || sha256_file(&candidate.join(PROXY_SOURCE)).ok().as_deref() != Some(PROXY_SHA)
    {
        return Err(BAD);
    }

    task.begin_commit(Stage::Publishing)?;
    write_json(&candidate.join("lock.json"), &serde_json::json!({
        "schema": 1, "source": "thunderstore", "revision": PREVIEW_REVISION, "packages": PACKAGES,
    })).map_err(|_| IO)?;
    if runtime.exists() {
        return Err(AppError::ProfileIncomplete);
    }
    fs::rename(candidate, runtime).map_err(|_| IO)
}

pub(super) fn client() -> Result<reqwest::blocking::Client, AppError> {
    reqwest::blocking::Client::builder()
        .https_only(true)
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(90))
        .user_agent(concat!(
            "LethalCompanyModManager/",
            env!("CARGO_PKG_VERSION")
        ))
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            let url = attempt.url();
            let trusted = url.scheme() == "https"
                && url.port().is_none()
                && url.username().is_empty()
                && url.password().is_none()
                && matches!(
                    url.host_str(),
                    Some("thunderstore.io" | "cdn.thunderstore.io" | "ccdn.thunderstore.io")
                );
            if trusted && attempt.previous().len() < 5 {
                attempt.follow()
            } else {
                attempt.error("Unexpected redirect")
            }
        }))
        .build()
        .map_err(|_| AppError::PackageDownloadFailed)
}

pub(super) fn stage_package(
    client: &reqwest::blocking::Client,
    package: &PlanPackage,
    cache: &Path,
    runtime: &Path,
    task: &TaskCtx,
) -> Result<(String, Vec<String>), AppError> {
    stage_package_checked(client, package, cache, runtime, task, None)
}

pub(super) fn stage_package_checked(
    client: &reqwest::blocking::Client,
    package: &PlanPackage,
    cache: &Path,
    runtime: &Path,
    task: &TaskCtx,
    locked_digest: Option<&str>,
) -> Result<(String, Vec<String>), AppError> {
    let version = &package.version;
    let expected = PACKAGES
        .iter()
        .find(|pinned| {
            let pinned = pinned.version();
            pinned.key() == version.key() && pinned.version == version.version
        })
        .map(|pinned| pinned.sha256);
    if expected
        .zip(locked_digest)
        .is_some_and(|(pinned, locked)| pinned != locked)
    {
        return Err(AppError::ShareIntegrityMismatch);
    }
    let expected = expected.or(locked_digest);
    let key = hash_name(version);
    let prefix = format!("{key}-");
    for entry in fs::read_dir(cache).map_err(|_| IO)? {
        task.check_cancelled()?;
        let entry = entry.map_err(|_| IO)?;
        let name = entry.file_name();
        let Some(digest) = name
            .to_str()
            .and_then(|name| name.strip_prefix(&prefix)?.strip_suffix(".zip"))
            .filter(|digest| valid_digest(digest))
        else {
            continue;
        };
        let path = entry.path();
        if !entry.file_type().map_err(|_| IO)?.is_file()
            || expected.is_some_and(|expected| expected != digest)
            || archive_digest(&path, task)?.as_deref() != Some(digest)
        {
            continue;
        }
        task.progress(Stage::Extracting, 0, None, true);
        let files = extract(version, &package.dependencies, &path, runtime, task, false)?;
        return Ok((digest.to_owned(), files));
    }

    let mut pending = tempfile::Builder::new()
        .prefix(PENDING_PACKAGE_PREFIX)
        .tempfile_in(cache)
        .map_err(|_| IO)?;
    let digest = download(client, version, pending.as_file_mut(), task)?;
    if expected.is_some_and(|expected| expected != digest) {
        return Err(if locked_digest.is_some() {
            AppError::ShareIntegrityMismatch
        } else {
            BAD
        });
    }
    pending.as_file().sync_all().map_err(|_| IO)?;
    task.progress(Stage::Extracting, 0, None, true);
    let files = extract(
        version,
        &package.dependencies,
        pending.path(),
        runtime,
        task,
        false,
    )?;
    // An archive larger than the whole cache can still be installed from staging.
    if pending.as_file().metadata().map_err(|_| IO)?.len() > MAX_CACHE_BYTES {
        return Ok((digest, files));
    }
    let destination = cache.join(format!("{prefix}{digest}.zip"));
    pending.persist(&destination).map_err(|_| IO)?;
    prune_cache(cache, Some(&destination))?;
    Ok((digest, files))
}

fn hash_name(package: &Version) -> String {
    hex::encode(Sha256::digest(package.full_name().to_ascii_lowercase()))
}

pub(super) fn valid_digest(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn archive_digest(path: &Path, task: &TaskCtx) -> Result<Option<String>, AppError> {
    let mut file = File::open(path).map_err(|_| IO)?;
    if file.metadata().map_err(|_| IO)?.len() > MAX_DOWNLOAD {
        return Ok(None);
    }
    let mut hash = Sha256::new();
    let mut buffer = [0; 32 * 1024];
    let mut bytes = 0;
    loop {
        task.check_cancelled()?;
        let read = file.read(&mut buffer).map_err(|_| IO)?;
        if read == 0 {
            return Ok(Some(hex::encode(hash.finalize())));
        }
        bytes += read as u64;
        if bytes > MAX_DOWNLOAD {
            return Ok(None);
        }
        hash.update(&buffer[..read]);
    }
}

pub(super) fn recover_pending_downloads(data_root: &Path) {
    let cache = data_root.join("cache");
    let packages = cache.join("packages");
    if [&cache, &packages]
        .into_iter()
        .any(|directory| profile_delete::require_directory(directory, IO).is_err())
    {
        return;
    }
    let Ok(entries) = fs::read_dir(packages) else {
        return;
    };
    for entry in entries.flatten() {
        // A file may still be open outside the manager. Retry on the next recovery or cache prune.
        let _ = remove_pending_download(&entry);
    }
}

fn remove_pending_download(entry: &fs::DirEntry) -> io::Result<bool> {
    if !entry
        .file_name()
        .to_str()
        .is_some_and(|name| name.starts_with(PENDING_PACKAGE_PREFIX))
    {
        return Ok(false);
    }
    let metadata = entry.metadata()?;
    if !metadata.is_file() || deployment::is_reparse(&metadata) {
        return Ok(false);
    }
    fs::remove_file(entry.path())?;
    Ok(true)
}

pub(super) fn prune_cache(cache: &Path, keep: Option<&Path>) -> Result<(), AppError> {
    fs::create_dir_all(cache).map_err(|_| IO)?;
    let mut entries = Vec::new();
    let mut total = 0u64;
    for entry in fs::read_dir(cache).map_err(|_| IO)? {
        let entry = entry.map_err(|_| IO)?;
        if remove_pending_download(&entry).map_err(|_| IO)? {
            continue;
        }
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if !entry.file_type().map_err(|_| IO)?.is_file() {
            continue;
        }
        if name
            .strip_suffix(".zip")
            .and_then(|name| name.split_once('-'))
            .is_some_and(|(key, digest)| valid_digest(key) && valid_digest(digest))
        {
            let metadata = entry.metadata().map_err(|_| IO)?;
            total = total.saturating_add(metadata.len());
            if keep != Some(entry.path().as_path()) {
                entries.push((metadata.modified().ok(), metadata.len(), entry.path()));
            }
        }
    }
    entries.sort_unstable();
    for (_, size, path) in entries {
        if total <= MAX_CACHE_BYTES {
            break;
        }
        fs::remove_file(path).map_err(|_| IO)?;
        total -= size;
    }
    Ok(())
}

fn download(
    client: &reqwest::blocking::Client,
    package: &Version,
    output: &mut File,
    task: &TaskCtx,
) -> Result<String, AppError> {
    let net = AppError::PackageDownloadFailed;
    task.check_cancelled()?;
    task.progress(Stage::Downloading, 0, None, true);
    task.check_cancelled()?;
    let response = client
        .get(format!(
            "https://thunderstore.io/package/download/{}/{}/{}/",
            package.namespace, package.name, package.version
        ))
        .send()
        .and_then(reqwest::blocking::Response::error_for_status);
    task.check_cancelled()?;
    let response = response.map_err(|_| net)?;
    let total = response.content_length();
    transfer(response, output, total, task)
}

fn transfer(
    mut response: impl Read,
    output: &mut impl Write,
    total: Option<u64>,
    task: &TaskCtx,
) -> Result<String, AppError> {
    let net = AppError::PackageDownloadFailed;
    if total.is_some_and(|length| length > MAX_DOWNLOAD) {
        return Err(AppError::PackageDownloadTooLarge);
    }
    let mut hash = Sha256::new();
    let mut bytes = 0;
    let mut buffer = [0; 32 * 1024];
    let mut last_progress = Instant::now();
    loop {
        task.check_cancelled()?;
        let read = response.read(&mut buffer);
        task.check_cancelled()?;
        let read = read.map_err(|_| net)?;
        if read == 0 {
            break;
        }
        bytes += read as u64;
        if bytes > MAX_DOWNLOAD {
            return Err(AppError::PackageDownloadTooLarge);
        }
        output.write_all(&buffer[..read]).map_err(|_| IO)?;
        hash.update(&buffer[..read]);
        if last_progress.elapsed() >= Duration::from_millis(200) {
            task.progress(Stage::Downloading, bytes, total, true);
            last_progress = Instant::now();
        }
    }
    task.progress(Stage::Downloading, bytes, total, true);
    task.check_cancelled()?;
    if total.is_some_and(|total| total != bytes) {
        return Err(net);
    }
    Ok(hex::encode(hash.finalize()))
}

fn extract(
    package: &Version,
    dependencies: &[String],
    archive: &Path,
    runtime: &Path,
    task: &TaskCtx,
    prototype: bool,
) -> Result<Vec<String>, AppError> {
    let mut zip = ZipArchive::new(File::open(archive).map_err(|_| IO)?).map_err(|_| BAD)?;
    if zip.len() > 1024 {
        return Err(BAD);
    }
    let manifest: Manifest;
    {
        let entry = zip.by_name("manifest.json").map_err(|_| BAD)?;
        if entry.size() > 8192 || !entry.is_file() {
            return Err(BAD);
        }
        let mut bytes = Vec::new();
        entry.take(8193).read_to_end(&mut bytes).map_err(|_| BAD)?;
        if bytes.len() > 8192 {
            return Err(BAD);
        }
        let json = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
        manifest = serde_json::from_slice(json).map_err(|_| BAD)?;
    }
    let normalized = |deps: &[String]| {
        deps.iter()
            .map(|item| item.to_ascii_lowercase())
            .collect::<HashSet<_>>()
    };
    if manifest
        .namespace
        .as_ref()
        .is_some_and(|namespace| !namespace.eq_ignore_ascii_case(&package.namespace))
        || !manifest.name.eq_ignore_ascii_case(&package.name)
        || manifest.version_number != package.version
        || normalized(&manifest.dependencies) != normalized(dependencies)
    {
        return Err(BAD);
    }

    let mut expanded: u64 = 0;
    let mut seen = HashSet::new();
    let mut files = Vec::new();
    for index in 0..zip.len() {
        task.check_cancelled()?;
        let mut entry = zip.by_index(index).map_err(|_| BAD)?;
        entry.enclosed_name().ok_or(BAD)?;
        let normalized_name = entry.name().map_err(|_| BAD)?.replace('\\', "/");
        let name = normalized_name
            .strip_suffix('/')
            .unwrap_or(&normalized_name);
        if !valid_name(name)
            || !seen.insert(name.to_ascii_lowercase())
            || entry.is_symlink()
            || (!entry.is_dir() && !entry.is_file())
        {
            return Err(BAD);
        }
        if entry.is_dir() {
            continue;
        }
        expanded = expanded.checked_add(entry.size()).ok_or(BAD)?;
        if expanded > MAX_EXTRACTED {
            return Err(BAD);
        }
        let Some(relative) = destination(package, name, prototype) else {
            continue;
        };
        let destination = runtime.join(&relative);
        fs::create_dir_all(destination.parent().ok_or(BAD)?).map_err(|_| IO)?;
        let mut output = File::create_new(destination).map_err(|error| {
            if error.kind() == io::ErrorKind::AlreadyExists {
                AppError::PackageFileConflict
            } else {
                IO
            }
        })?;
        let size = entry.size();
        let mut actual = 0;
        let mut buffer = [0; 32 * 1024];
        loop {
            task.check_cancelled()?;
            let read = entry.read(&mut buffer).map_err(|_| BAD)?;
            if read == 0 {
                break;
            }
            actual += read as u64;
            if actual > size {
                return Err(BAD);
            }
            output.write_all(&buffer[..read]).map_err(|_| IO)?;
        }
        if actual != size {
            return Err(BAD);
        }
        output.sync_all().map_err(|_| IO)?;
        files.push(relative);
    }
    files.sort_unstable();
    Ok(files)
}

fn destination(package: &Version, name: &str, prototype: bool) -> Option<String> {
    if package.is_loader() {
        return match name {
            "BepInExPack/winhttp.dll" => Some(PROXY_SOURCE.to_owned()),
            name if name.starts_with("BepInExPack/BepInEx/") => {
                name.strip_prefix("BepInExPack/").map(str::to_owned)
            }
            _ => None,
        };
    }
    if prototype {
        return name
            .starts_with("BepInEx/plugins/")
            .then(|| name.to_owned());
    }
    let lower = name.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "manifest.json"
            | "icon.png"
            | "readme.md"
            | "changelog.md"
            | "doorstop_config.ini"
            | ".doorstop_version"
            | "winhttp.dll"
            | "winmm.dll"
            | "version.dll"
    ) {
        return None;
    }
    let inner = if lower.starts_with("bepinex/") {
        &name[8..]
    } else {
        name
    };
    let section = inner.split_once('/').filter(|(prefix, _)| {
        matches!(
            prefix.to_ascii_lowercase().as_str(),
            "config" | "core" | "patchers" | "plugins" | "monomod"
        )
    });
    let (group, relative) = match section {
        Some((group, rest)) => (group.to_ascii_lowercase(), rest),
        None => (
            if lower.ends_with(".mm.dll") {
                "monomod"
            } else {
                "plugins"
            }
            .to_owned(),
            inner,
        ),
    };
    if group == "config" {
        return Some(format!("BepInEx/config/{relative}"));
    }
    Some(format!(
        "BepInEx/{group}/{}-{}/{relative}",
        package.namespace, package.name
    ))
}

pub(super) fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.split('/').all(|part| {
            !part.is_empty()
                && !part.ends_with(['.', ' '])
                && !part.contains(['\\', ':', '<', '>', '"', '|', '?', '*'])
                && !part.chars().any(char::is_control)
                && !matches!(
                    part.split('.')
                        .next()
                        .unwrap_or("")
                        .to_ascii_uppercase()
                        .as_str(),
                    "CON"
                        | "PRN"
                        | "AUX"
                        | "NUL"
                        | "COM1"
                        | "COM2"
                        | "COM3"
                        | "COM4"
                        | "COM5"
                        | "COM6"
                        | "COM7"
                        | "COM8"
                        | "COM9"
                        | "LPT1"
                        | "LPT2"
                        | "LPT3"
                        | "LPT4"
                        | "LPT5"
                        | "LPT6"
                        | "LPT7"
                        | "LPT8"
                        | "LPT9"
                )
        })
}

pub(super) fn sha256_file(path: &Path) -> io::Result<String> {
    let mut bytes = Vec::new();
    File::open(path)?
        .take(1024 * 1024 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > 1024 * 1024 {
        return Err(io::Error::other("bootstrap file exceeds size limit"));
    }
    Ok(hex::encode(Sha256::digest(bytes)))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use lcmm_common::TaskControl;
    use zip::{ZipWriter, write::SimpleFileOptions};

    use super::*;

    #[test]
    fn rejects_windows_archive_paths_that_can_escape_or_alias() {
        for name in [
            "../evil.dll",
            "/absolute.dll",
            "BepInEx//plugins/library.dll",
            "BepInEx/plugins/../file.dll",
            "BepInEx/plugins/CON.dll",
            "BepInEx/plugins/alternate.dll:stream",
            "BepInEx/plugins/A.dll.",
            "BepInEx\\plugins\\A.dll",
        ] {
            assert!(!valid_name(name), "{name}");
        }
        assert!(valid_name("BepInEx/plugins/MoreCompany.dll"));
    }

    fn sample_zip(manifest: &[u8], names: &[&str]) -> tempfile::NamedTempFile {
        let mut archive = tempfile::NamedTempFile::new().unwrap();
        let mut zip = ZipWriter::new(archive.as_file_mut());
        zip.start_file("manifest.json", SimpleFileOptions::default())
            .unwrap();
        zip.write_all(manifest).unwrap();
        for name in names {
            zip.start_file(*name, SimpleFileOptions::default()).unwrap();
            zip.write_all(b"sample data").unwrap();
        }
        zip.finish().unwrap();
        archive
    }

    fn sample_task() -> TaskCtx {
        TaskCtx {
            id: Uuid::new_v4(),
            control: Arc::default(),
            emit: Box::new(|_| {}),
        }
    }

    fn sample_version() -> Version {
        Version {
            namespace: "Fixture".into(),
            name: "Sample".into(),
            version: "1.0.0".into(),
        }
    }

    #[test]
    fn verifies_manifest_identity_and_places_synthetic_package_files() {
        let directory = tempfile::tempdir().unwrap();
        let manifest = b"\xef\xbb\xbf{\"namespace\":\"Fixture\",\"name\":\"Sample\",\"version_number\":\"1.0.0\",\"dependencies\":[]}";
        let archive = sample_zip(
            manifest,
            &[
                "plain.dll",
                r"BepInEx\plugins/resources\data",
                "config/sample.cfg",
                "patchers/example.dll",
                "winhttp.dll",
            ],
        );
        let names = extract(
            &sample_version(),
            &[],
            archive.path(),
            directory.path(),
            &sample_task(),
            false,
        )
        .unwrap();
        assert_eq!(
            names,
            [
                "BepInEx/config/sample.cfg",
                "BepInEx/patchers/Fixture-Sample/example.dll",
                "BepInEx/plugins/Fixture-Sample/plain.dll",
                "BepInEx/plugins/Fixture-Sample/resources/data",
            ]
        );
        for name in names {
            assert_eq!(
                fs::read(directory.path().join(name)).unwrap(),
                b"sample data"
            );
        }
        assert!(!directory.path().join("winhttp.dll").exists());
        assert_eq!(
            extract(
                &sample_version(),
                &["Fixture-Other-1.0.0".into()],
                archive.path(),
                directory.path(),
                &sample_task(),
                false
            ),
            Err(BAD)
        );
    }

    #[test]
    fn validates_windows_separators_before_deploying_entries() {
        let manifest = br#"{"name":"Sample","version_number":"1.0.0","dependencies":[]}"#;
        for names in [
            vec![r"BepInEx\plugins\..\escape.dll"],
            vec![r"\absolute.dll"],
            vec![r"C:\escape.dll"],
            vec![r"BepInEx\config\a.cfg", "BepInEx/config/A.cfg"],
        ] {
            let directory = tempfile::tempdir().unwrap();
            let archive = sample_zip(manifest, &names);
            assert_eq!(
                extract(
                    &sample_version(),
                    &[],
                    archive.path(),
                    directory.path(),
                    &sample_task(),
                    false
                ),
                Err(BAD),
                "{names:?}"
            );
        }
    }

    #[test]
    fn invalid_zip_and_file_collisions_leave_existing_content_intact() {
        let directory = tempfile::tempdir().unwrap();
        let manifest = br#"{"name":"Sample","version_number":"1.0.0","dependencies":[]}"#;
        let archive = sample_zip(manifest, &["config/sample.cfg"]);
        let path = directory.path().join("BepInEx/config/sample.cfg");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, b"original").unwrap();
        assert_eq!(
            extract(
                &sample_version(),
                &[],
                archive.path(),
                directory.path(),
                &sample_task(),
                false
            ),
            Err(AppError::PackageFileConflict)
        );
        let invalid = sample_zip(manifest, &["../escape.dll"]);
        assert_eq!(
            extract(
                &sample_version(),
                &[],
                invalid.path(),
                directory.path(),
                &sample_task(),
                false
            ),
            Err(BAD)
        );
        fs::write(invalid.path(), "not an archive").unwrap();
        assert_eq!(
            extract(
                &sample_version(),
                &[],
                invalid.path(),
                directory.path(),
                &sample_task(),
                false
            ),
            Err(BAD)
        );
        assert_eq!(fs::read(path).unwrap(), b"original");
    }

    #[test]
    fn download_supports_large_packages_with_a_size_limit() {
        let size = 500 * 1024 * 1024;
        assert!(
            transfer(
                io::repeat(0).take(size),
                &mut io::sink(),
                Some(size),
                &sample_task()
            )
            .is_ok()
        );
        assert_eq!(
            transfer(io::empty(), &mut io::sink(), Some(size + 1), &sample_task()),
            Err(AppError::PackageDownloadTooLarge)
        );
        assert_eq!(
            transfer(
                io::repeat(0).take(size + 1),
                &mut io::sink(),
                None,
                &sample_task()
            ),
            Err(AppError::PackageDownloadTooLarge)
        );
    }

    #[test]
    fn cancellation_during_a_download_discards_the_next_chunk() {
        struct CancelDuringRead(Arc<TaskControl>);
        impl Read for CancelDuringRead {
            fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
                assert!(self.0.request_cancel());
                buffer[0] = b'a';
                Ok(1)
            }
        }
        let task = sample_task();
        let mut output = Vec::new();
        assert_eq!(
            transfer(
                CancelDuringRead(task.control.clone()),
                &mut output,
                Some(1),
                &task
            ),
            Err(AppError::Cancelled)
        );
        assert!(output.is_empty());
    }
}
