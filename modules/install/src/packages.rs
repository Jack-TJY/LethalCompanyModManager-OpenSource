use std::{
    collections::HashSet,
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, Write},
    path::Path,
    time::{Duration, Instant},
};

use lcmm_catalog::Dependency;
use lcmm_common::{AppError, Stage, TaskCtx};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;
use zip::ZipArchive;

use crate::{
    PLUGIN, PRELOADER, Profile, deployment, library, profile_delete,
    resolve::{Metadata, PlanPackage, Version},
    write_json,
};

pub const PREVIEW_REVISION: &str = "m0-morecompany-1.14.0-bepinex-5.4.2305";
pub const PROXY_SHA: &str = "8c6cdbc38836dee87e3368f5de1994d7c0ccebf29e4ce7aba3c0981f9375412c";
pub const PROXY_SOURCE: &str = "bootstrap/winhttp.dll";
const MAX_DOWNLOAD: u64 = 500 * 1024 * 1024;
const MAX_EXTRACTED: u64 = MAX_DOWNLOAD;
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

pub(super) fn install(root: &Path, runtime: &Path, task: &TaskCtx) -> Result<(), AppError> {
    task.check_cancelled()?;
    let stage = tempfile::Builder::new()
        .prefix("install-")
        .tempdir_in(root.join("staging"))
        .map_err(|_| IO)?;
    let candidate = stage.path().join("runtime");
    fs::create_dir(&candidate).map_err(|_| IO)?;
    let cache = library::package_cache(root, true)?;
    let client = client()?;

    for package in PACKAGES {
        let planned = PlanPackage {
            version: package.version(),
            installed: false,
            enabled: true,
            size: 0,
            required_by: Default::default(),
            dependencies: package
                .dependencies
                .iter()
                .map(|item| item.to_string())
                .collect(),
        };
        stage_with_download(&planned, &cache, &candidate, task, None, true, |output| {
            download(&client, &planned.version, output, task)
        })?;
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
    stage_with_download(
        package,
        cache,
        runtime,
        task,
        locked_digest,
        false,
        |output| download(client, &package.version, output, task),
    )
}

fn stage_with_download(
    package: &PlanPackage,
    cache: &Path,
    runtime: &Path,
    task: &TaskCtx,
    locked_digest: Option<&str>,
    prototype: bool,
    fetch: impl FnOnce(&mut File) -> Result<String, AppError>,
) -> Result<(String, Vec<String>), AppError> {
    let version = &package.version;
    let expected = pinned_digest(version);
    if expected
        .zip(locked_digest)
        .is_some_and(|(pinned, locked)| !pinned.eq_ignore_ascii_case(locked))
    {
        return Err(AppError::ShareIntegrityMismatch);
    }
    let expected = expected.or(locked_digest);
    if let Some((archive, file)) = verified_archive(cache, version, expected, Some(task))? {
        task.progress(Stage::Extracting, 0, None, true);
        let files = extract_file(
            version,
            &package.dependencies,
            file,
            runtime,
            task,
            prototype,
        )?;
        let _ = library::remember(cache, version, archive.digest());
        return Ok((archive.digest().to_owned(), files));
    }

    let mut pending = tempfile::Builder::new()
        .prefix(PENDING_PACKAGE_PREFIX)
        .tempfile_in(cache)
        .map_err(|_| IO)?;
    let digest = fetch(pending.as_file_mut())?;
    if expected.is_some_and(|expected| !expected.eq_ignore_ascii_case(&digest)) {
        return Err(if locked_digest.is_some() {
            AppError::ShareIntegrityMismatch
        } else {
            BAD
        });
    }
    pending.as_file().sync_all().map_err(|_| IO)?;
    task.progress(Stage::Extracting, 0, None, true);
    let files = extract_file(
        version,
        &package.dependencies,
        pending.reopen().map_err(|_| IO)?,
        runtime,
        task,
        prototype,
    )?;
    let destination = cache.join(format!("{}.zip", library::archive_key(version, &digest)));
    pending.persist(&destination).map_err(|_| IO)?;
    let _ = library::remember(cache, version, &digest);
    Ok((digest, files))
}

pub(super) fn hash_name(package: &Version) -> String {
    hex::encode(Sha256::digest(package.full_name().to_ascii_lowercase()))
}

pub(super) fn valid_digest(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn pinned_digest(version: &Version) -> Option<&'static str> {
    PACKAGES
        .iter()
        .find(|pinned| {
            let pinned = pinned.version();
            pinned.key() == version.key() && pinned.version == version.version
        })
        .map(|pinned| pinned.sha256)
}

fn open_archive(path: &Path) -> Result<File, AppError> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_FLAG_OPEN_REPARSE_POINT keeps archived packages inside the managed cache.
        options.custom_flags(0x0020_0000);
    }
    if !fs::symlink_metadata(path)
        .is_ok_and(|info| info.is_file() && !deployment::is_reparse(&info))
    {
        return Err(IO);
    }
    let file = options.open(path).map_err(|_| IO)?;
    let metadata = file.metadata().map_err(|_| IO)?;
    if !metadata.is_file() || deployment::is_reparse(&metadata) || metadata.len() > MAX_DOWNLOAD {
        return Err(BAD);
    }
    Ok(file)
}

fn verified_archive(
    cache: &Path,
    version: &Version,
    expected: Option<&str>,
    task: Option<&TaskCtx>,
) -> Result<Option<(library::Archive, File)>, AppError> {
    if expected.is_some_and(|digest| !valid_digest(digest)) {
        return Ok(None);
    }
    let mut candidates: Vec<_> = if let Some(digest) = expected {
        library::Archive::from_path(
            cache.join(format!("{}.zip", library::archive_key(version, digest))),
        )
        .into_iter()
        .collect()
    } else {
        let prefix = format!("{}-", hash_name(version));
        library::archives(cache)?
            .into_iter()
            .filter(|archive| archive.id.starts_with(&prefix))
            .collect()
    };
    candidates.sort_unstable_by(|a, b| a.id.cmp(&b.id));
    for archive in candidates {
        if let Some(task) = task {
            task.check_cancelled()?;
        }
        let Ok(mut file) = open_archive(&archive.path) else {
            continue;
        };
        match archive_digest(&mut file, task) {
            Ok(Some(digest)) if digest == archive.digest() => {
                file.rewind().map_err(|_| IO)?;
                return Ok(Some((archive, file)));
            }
            Err(AppError::Cancelled) => return Err(AppError::Cancelled),
            _ => continue,
        }
    }
    Ok(None)
}

pub(super) fn cached_metadata(
    cache: &Path,
    version: &Version,
    expected: Option<&str>,
) -> Option<Metadata> {
    let pinned = pinned_digest(version);
    if pinned
        .zip(expected)
        .is_some_and(|(pin, expected)| !pin.eq_ignore_ascii_case(expected))
    {
        return None;
    }
    let (_, file) = verified_archive(cache, version, pinned.or(expected), None).ok()??;
    let mut zip = ZipArchive::new(file).ok()?;
    let manifest = archive_manifest(&mut zip).ok()?;
    if !manifest_matches(&manifest, version) {
        return None;
    }
    let dependencies = manifest
        .dependencies
        .iter()
        .map(|dep| {
            let dep = Version::parse(dep)?;
            Some(Dependency {
                namespace: dep.namespace,
                name: dep.name,
                version_number: dep.version,
                is_unavailable: false,
            })
        })
        .collect::<Option<_>>()?;
    Some(Metadata {
        version: version.clone(),
        size: 0,
        dependencies,
    })
}

pub(super) fn archive_manifest_identity(path: &Path) -> Option<Version> {
    let mut zip = ZipArchive::new(open_archive(path).ok()?).ok()?;
    let manifest = archive_manifest(&mut zip).ok()?;
    let version = Version {
        namespace: manifest.namespace?,
        name: manifest.name,
        version: manifest.version_number,
    };
    version.valid().then_some(version)
}

fn archive_digest(file: &mut File, task: Option<&TaskCtx>) -> Result<Option<String>, AppError> {
    if file.metadata().map_err(|_| IO)?.len() > MAX_DOWNLOAD {
        return Ok(None);
    }
    let mut hash = Sha256::new();
    let mut buffer = [0; 32 * 1024];
    let mut bytes = 0;
    loop {
        if let Some(task) = task {
            task.check_cancelled()?;
        }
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

#[cfg(test)]
fn extract(
    package: &Version,
    dependencies: &[String],
    archive: &Path,
    runtime: &Path,
    task: &TaskCtx,
    prototype: bool,
) -> Result<Vec<String>, AppError> {
    extract_file(
        package,
        dependencies,
        File::open(archive).map_err(|_| IO)?,
        runtime,
        task,
        prototype,
    )
}

fn archive_manifest(zip: &mut ZipArchive<File>) -> Result<Manifest, AppError> {
    if zip.len() > 1024 {
        return Err(BAD);
    }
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
    serde_json::from_slice(json).map_err(|_| BAD)
}

fn manifest_matches(manifest: &Manifest, package: &Version) -> bool {
    manifest
        .namespace
        .as_ref()
        .is_none_or(|namespace| namespace.eq_ignore_ascii_case(&package.namespace))
        && manifest.name.eq_ignore_ascii_case(&package.name)
        && manifest.version_number == package.version
}

fn extract_file(
    package: &Version,
    dependencies: &[String],
    archive: File,
    runtime: &Path,
    task: &TaskCtx,
    prototype: bool,
) -> Result<Vec<String>, AppError> {
    let mut zip = ZipArchive::new(archive).map_err(|_| BAD)?;
    let manifest = archive_manifest(&mut zip)?;
    let normalized = |deps: &[String]| {
        deps.iter()
            .map(|item| item.to_ascii_lowercase())
            .collect::<HashSet<_>>()
    };
    if !manifest_matches(&manifest, package)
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
    // The boombox reads from a fixed path outside the plugin directory.
    let music = BOOMBOX_MUSIC.trim_start_matches("BepInEx/");
    if inner
        .get(..music.len())
        .is_some_and(|dir| dir.eq_ignore_ascii_case(music))
        && audio_file(inner)
    {
        return Some(format!("{BOOMBOX_MUSIC}{}", &inner[music.len()..]));
    }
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

pub(super) const BOOMBOX_MUSIC: &str = "BepInEx/Custom Songs/Boombox Music/";

pub(super) fn audio_file(file: &str) -> bool {
    file.rsplit_once('.')
        .is_some_and(|(_, ext)| matches!(ext.to_ascii_lowercase().as_str(), "mp3" | "ogg" | "wav"))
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
    fn reuses_exact_archives_offline_and_fetches_again_after_corruption() {
        let temp = tempfile::tempdir().unwrap();
        let cache = library::package_cache(temp.path(), true).unwrap();
        let downloads = std::cell::Cell::new(0);
        let task = sample_task();
        for version in ["1.0.0", "2.0.0"] {
            let plan = PlanPackage {
                version: Version {
                    version: version.into(),
                    ..sample_version()
                },
                installed: false,
                enabled: true,
                size: 0,
                required_by: Default::default(),
                dependencies: Vec::new(),
            };
            let manifest =
                format!(r#"{{"name":"Sample","version_number":"{version}","dependencies":[]}}"#);
            let zip = sample_zip(manifest.as_bytes(), &["sample.dll"]);
            let bytes = fs::read(zip.path()).unwrap();
            let digest = hex::encode(Sha256::digest(&bytes));
            let fetch = |out: &mut File| {
                downloads.set(downloads.get() + 1);
                out.write_all(&bytes).unwrap();
                Ok(digest.clone())
            };
            let first = tempfile::tempdir_in(temp.path()).unwrap();
            stage_with_download(
                &plan,
                &cache,
                first.path(),
                &task,
                Some(&digest),
                false,
                fetch,
            )
            .unwrap();
            let second = tempfile::tempdir_in(temp.path()).unwrap();
            let (_, files) = stage_with_download(
                &plan,
                &cache,
                second.path(),
                &task,
                Some(&digest),
                false,
                |_| panic!("verified archives must work offline"),
            )
            .unwrap();
            assert_eq!(
                fs::read(second.path().join(&files[0])).unwrap(),
                b"sample data"
            );
            assert_eq!(
                cached_metadata(&cache, &plan.version, Some(&digest))
                    .unwrap()
                    .size,
                0
            );
            let path = cache.join(format!(
                "{}.zip",
                library::archive_key(&plan.version, &digest)
            ));
            if version == "1.0.0" {
                fs::write(&path, b"broken archive").unwrap();
                assert!(cached_metadata(&cache, &plan.version, Some(&digest)).is_none());
                let repaired = tempfile::tempdir_in(temp.path()).unwrap();
                stage_with_download(
                    &plan,
                    &cache,
                    repaired.path(),
                    &task,
                    Some(&digest),
                    false,
                    fetch,
                )
                .unwrap();
                assert_eq!(fs::read(path).unwrap(), bytes);
            }
        }
        assert_eq!(downloads.get(), 3);
        assert_eq!(library::archives(&cache).unwrap().len(), 2);
    }

    #[test]
    fn verifies_manifest_identity_and_places_synthetic_package_files() {
        let directory = tempfile::tempdir().unwrap();
        let manifest = b"\xef\xbb\xbf{\"namespace\":\"Fixture\",\"name\":\"Sample\",\"version_number\":\"1.0.0\",\"dependencies\":[]}";
        let archive = sample_zip(
            manifest,
            &[
                "plain.dll",
                r"BepInEx\Custom Songs\Boombox Music\曲目.MP3",
                "custom songs/boombox music/sample.ogg",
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
                "BepInEx/Custom Songs/Boombox Music/sample.ogg",
                "BepInEx/Custom Songs/Boombox Music/曲目.MP3",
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
