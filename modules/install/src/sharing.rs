use std::collections::{BTreeMap, BTreeSet};

use lcmm_common::Stage;
use lcmm_share::{Manifest, Package, Setting};

use super::*;
use crate::{
    local_import::LocalMod,
    local_signatures::SIGNATURES,
    mod_config::{config_directory, valid_setting},
    resolve::{Metadata, PlanPackage, Version},
    transaction::InstalledPackage,
};

mod bundle;
#[cfg(test)]
mod tests;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedExport {
    manifest: Manifest,
    settings: Vec<String>,
    bundled: Vec<String>,
    dependency_warnings: Vec<String>,
    extras: Vec<String>,
    /// Settings to select by default, because the extras need them.
    preselected: Vec<String>,
    songs: Vec<String>,
    has_translator: bool,
    has_boombox: bool,
    left_out: Vec<String>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedImportPlan {
    pub revision: Uuid,
    suggested_name: Option<String>,
    manifest: Manifest,
    download_bytes: u64,
    bundled: Vec<String>,
    dependency_warnings: Vec<String>,
    extras: Vec<String>,
    has_translator: bool,
    has_boombox: bool,
    local_files: Vec<String>,
    #[serde(skip)]
    local_source: Option<LocalImportPlan>,
    #[serde(skip)]
    packages: Vec<PlanPackage>,
    #[serde(skip)]
    bundle: Option<bundle::Snapshot>,
}

impl Store {
    pub fn preview_shared_export(&self, id: Uuid) -> Result<SharedExport, AppError> {
        let _lock = self.lock()?;
        let runtime = self.shared_runtime(id)?;
        let state = read_state(&runtime)?;
        let mut left_out = Vec::new();
        let songs = bundle::song_choices(&runtime, &state, &mut left_out)?;
        let (manifest, index) = bundle::describe(&runtime, state)?;
        if manifest.loader.is_some() {
            left_out.extend(bundle::left_out(&runtime)?);
            left_out.sort();
        }
        let dependency_warnings = dependency_warnings(&manifest, &index.recognized);
        let settings: Vec<_> = settings(&runtime)?.into_keys().collect();
        Ok(SharedExport {
            preselected: index
                .translation_settings()
                .filter_map(|name| {
                    settings
                        .iter()
                        .find(|item| item.eq_ignore_ascii_case(name))
                        .cloned()
                })
                .collect(),
            songs,
            has_translator: index.has_translator(),
            has_boombox: index.has_boombox(),
            left_out,
            bundled: index.names(),
            extras: index.extras,
            manifest,
            settings,
            dependency_warnings,
        })
    }

    pub fn export_shared(&self, id: Uuid, selected: &[String]) -> Result<Vec<u8>, AppError> {
        let _lock = self.lock()?;
        let runtime = self.shared_runtime(id)?;
        let mut manifest = read_manifest(&runtime)?;
        add_settings(&runtime, &mut manifest, selected)?;
        manifest.encode()
    }

    fn shared_runtime(&self, id: Uuid) -> Result<PathBuf, AppError> {
        self.profile_file(id)?;
        let runtime = self.runtime(id);
        transaction::recover(&runtime)?;
        Ok(runtime)
    }

    pub fn preview_shared_import(
        &self,
        text: &str,
        catalog: &Catalog,
    ) -> Result<SharedImportPlan, PlanError> {
        self.prepare_cached_import(Manifest::decode(text)?, None, catalog)
    }

    fn prepare_cached_import(
        &self,
        manifest: Manifest,
        bundle: Option<bundle::Snapshot>,
        catalog: &Catalog,
    ) -> Result<SharedImportPlan, PlanError> {
        let digests: BTreeMap<_, _> = manifest
            .packages
            .iter()
            .map(|entry| (shared_version(entry).key(), entry.sha256.clone()))
            .collect();
        prepare_bundle(manifest, bundle, |package| {
            let key = format!("{}/{}", package.namespace, package.name).to_ascii_lowercase();
            if let Some(metadata) =
                self.cached_package_metadata(package, digests.get(&key).map(String::as_str))
            {
                return Ok(metadata);
            }
            catalog.detail(package, true).map(|entry| entry.data.into())
        })
    }

    pub fn import_shared(
        &self,
        plan: &SharedImportPlan,
        id: Uuid,
        name: &str,
        task: &TaskCtx,
    ) -> Result<(), AppError> {
        let file = ProfileFile::new(id, name)?;
        let _lock = self.lock()?;
        deployment::ensure_stopped()?;
        task.check_cancelled()?;
        self.clean_staging()?;
        let stage = self.stage_profile(&file)?;
        if plan.manifest.loader.is_some() {
            let runtime = stage.path().join("runtime");
            fs::create_dir(&runtime).map_err(|_| DATA_ERROR)?;
            let cache = crate::library::package_cache(&self.root, true)?;
            let client = packages::client()?;
            let receipts: BTreeMap<_, _> = plan
                .manifest
                .packages
                .iter()
                .map(|entry| (shared_version(entry).key(), entry))
                .collect();
            let mut installed = Vec::new();
            for package in &plan.packages {
                let receipt = receipts.get(&package.version.key());
                let (sha256, files) = packages::stage_package_checked(
                    &client,
                    package,
                    &cache,
                    &runtime,
                    task,
                    receipt.map(|entry| entry.sha256.as_str()),
                )?;
                let mut entry = InstalledPackage {
                    version: package.version.clone(),
                    sha256,
                    files,
                    direct: receipt.is_some_and(|entry| entry.direct),
                    enabled: true,
                    declared_dependencies: package.dependencies.clone(),
                };
                if !package.enabled {
                    transaction::relocate(&runtime, &mut entry, false, task)?;
                }
                installed.push(entry);
            }
            if !plan.manifest.settings.is_empty() {
                let config = runtime.join("BepInEx/config");
                fs::create_dir_all(&config).map_err(|_| DATA_ERROR)?;
                for setting in &plan.manifest.settings {
                    task.check_cancelled()?;
                    let mut output =
                        tempfile::NamedTempFile::new_in(&config).map_err(|_| DATA_ERROR)?;
                    output
                        .write_all(setting.text.as_bytes())
                        .map_err(|_| DATA_ERROR)?;
                    output.as_file().sync_all().map_err(|_| DATA_ERROR)?;
                    output
                        .persist(config.join(&setting.name))
                        .map_err(|_| DATA_ERROR)?;
                }
            }
            let local_mods = match &plan.bundle {
                Some(bundle) => bundle.extract(&runtime, task)?,
                None => Vec::new(),
            };
            if let Some(source) = &plan.local_source {
                source.copy_missing(&plan.local_files, &runtime, task)?;
            }
            transaction::write_lock(&runtime, installed, local_mods, plan.revision)?;
        }
        deployment::ensure_stopped()?;
        task.begin_commit(Stage::Publishing)?;
        self.publish_profile(stage, id)
    }
}

fn read_manifest(runtime: &Path) -> Result<Manifest, AppError> {
    let state = read_state(runtime)?;
    export_manifest(state)
}

fn read_state(runtime: &Path) -> Result<transaction::RuntimeState, AppError> {
    let mut state = transaction::state(runtime)?;
    crate::local_import::recognize_existing(runtime, &mut state.local_mods);
    Ok(state)
}

fn add_settings(
    runtime: &Path,
    manifest: &mut Manifest,
    selected: &[String],
) -> Result<(), AppError> {
    if !selected.is_empty() {
        let mut available = settings(runtime)?;
        for name in selected {
            manifest.settings.push(Setting {
                name: name.clone(),
                text: available.remove(name).ok_or(AppError::ShareInvalid)?,
            });
        }
    }
    Ok(())
}

fn export_manifest(state: transaction::RuntimeState) -> Result<Manifest, AppError> {
    let mut manifest = Manifest::new(
        state
            .packages
            .iter()
            .find(|entry| entry.version.is_loader())
            .map(|entry| entry.version.version.clone()),
    );
    let installed: Vec<_> = state
        .packages
        .iter()
        .filter(|item| item.enabled)
        .map(|item| &item.version)
        .collect();
    let installed_keys: BTreeSet<_> = state
        .packages
        .iter()
        .map(|item| item.version.key())
        .collect();
    let candidates: BTreeMap<_, _> = state
        .local_mods
        .iter()
        .filter_map(|item| item.verified.as_ref())
        .filter(|version| !installed_keys.contains(&version.key()))
        .filter_map(|version| {
            SIGNATURES
                .iter()
                .find(|signature| signature.matches_identity(version))
                .map(|signature| (version.full_name(), signature))
        })
        .collect();
    let mut rebuildable: BTreeSet<_> = candidates.keys().cloned().collect();
    loop {
        let missing: Vec<_> = rebuildable
            .iter()
            .filter(|name| {
                candidates[*name].dependencies.iter().any(|required| {
                    Version::parse(required).is_none_or(|version| {
                        let required = version.resolved_dependency();
                        !installed.iter().any(|item| item.satisfies(&required))
                            && !rebuildable
                                .iter()
                                .any(|name| candidates[name].version().satisfies(&required))
                    })
                })
            })
            .cloned()
            .collect();
        if missing.is_empty() {
            break;
        }
        for name in missing {
            rebuildable.remove(&name);
        }
    }
    let mut known = BTreeSet::new();
    for entry in state
        .packages
        .into_iter()
        .filter(|item| !item.version.is_loader())
    {
        known.insert(entry.version.key());
        manifest.packages.push(export_package(
            entry.version,
            entry.sha256,
            entry.direct,
            entry.enabled,
        ));
    }
    for local in state.local_mods.into_iter().filter(|item| {
        item.files
            .iter()
            .any(|path| !path.starts_with("BepInEx/config/"))
    }) {
        if let Some(version) = local.verified.as_ref()
            && rebuildable.contains(&version.full_name())
            && let Some(pinned) = candidates.get(&version.full_name())
            && known.insert(version.key())
        {
            manifest.packages.push(export_package(
                version.clone(),
                pinned.archive_sha256.to_owned(),
                true,
                true,
            ));
        } else {
            // The source display name may be supplied by a third-party manifest.
            // Keep this entry anonymous if it looks like a local path.
            manifest.manual_mods.push(display_name(&local));
        }
    }
    manifest
        .packages
        .sort_by_key(|item| shared_version(item).key());
    manifest.manual_mods.sort();
    manifest.encode()?;
    Ok(manifest)
}

fn display_name(local: &LocalMod) -> String {
    let name = local
        .verified
        .as_ref()
        .map_or(local.name.as_str(), |v| &v.name)
        .trim();
    if !valid_display_name(name) {
        "未识别的本地模组".into()
    } else {
        name.to_owned()
    }
}

fn valid_display_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 256
        && !name.contains(['/', '\\', ':'])
        && !name.chars().any(char::is_control)
}

fn export_package(version: Version, sha256: String, direct: bool, enabled: bool) -> Package {
    Package {
        namespace: version.namespace,
        name: version.name,
        version: version.version,
        sha256,
        direct,
        enabled,
    }
}

fn shared_version(entry: &Package) -> Version {
    Version {
        namespace: entry.namespace.clone(),
        name: entry.name.clone(),
        version: entry.version.clone(),
    }
}

#[cfg(test)]
fn prepare(
    manifest: Manifest,
    lookup: impl FnMut(&lcmm_catalog::PackageRef) -> Result<Metadata, AppError>,
) -> Result<SharedImportPlan, PlanError> {
    prepare_bundle(manifest, None, lookup)
}

fn prepare_bundle(
    manifest: Manifest,
    bundle: Option<bundle::Snapshot>,
    mut lookup: impl FnMut(&lcmm_catalog::PackageRef) -> Result<Metadata, AppError>,
) -> Result<SharedImportPlan, PlanError> {
    if manifest
        .settings
        .iter()
        .any(|setting| !valid_setting(&setting.name))
    {
        return Err(AppError::ShareInvalid.into());
    }
    let mut versions = BTreeMap::new();
    if let Some(loader) = &manifest.loader {
        let pinned = Version::loader();
        if *loader != pinned.version {
            return Err(AppError::PackageLoaderUnsupported.into());
        }
        versions.insert(pinned.key(), (pinned, true));
    }
    for entry in &manifest.packages {
        let version = shared_version(entry);
        if !version.valid() || version.is_loader() || !packages::valid_digest(&entry.sha256) {
            return Err(AppError::ShareInvalid.into());
        }
        versions.insert(version.key(), (version, entry.enabled));
    }
    let recognized = bundle
        .as_ref()
        .map_or(&[][..], |item| item.index.recognized.as_slice());
    let mut packages = resolve::locked_packages(&versions, |request| {
        let mut item = lookup(request)?;
        if let Some(signature) = recognized_signature(recognized, &item.version) {
            // The catalog can omit dependencies that are still present in the pinned ZIP.
            // Resolve the ones present in the original profile and validate the full list at extraction.
            item.dependencies = signature
                .dependencies
                .iter()
                .filter_map(|entry| {
                    let declared = Version::parse(entry)?;
                    let required = declared.resolved_dependency();
                    let (selected, enabled) = versions.get(&required.key())?;
                    (*enabled && selected.satisfies(&required)).then_some(
                        lcmm_catalog::Dependency {
                            namespace: declared.namespace,
                            name: declared.name,
                            version_number: declared.version,
                            is_unavailable: false,
                        },
                    )
                })
                .collect();
        }
        Ok(item)
    })?;
    for item in &mut packages {
        if let Some(signature) = recognized_signature(recognized, &item.version) {
            item.dependencies = signature
                .dependencies
                .iter()
                .map(|dependency| (*dependency).to_owned())
                .collect();
        }
    }
    let download_bytes = packages
        .iter()
        .try_fold(0u64, |total, item| total.checked_add(item.size))
        .ok_or(AppError::ShareTooLarge)?;
    Ok(SharedImportPlan {
        revision: Uuid::new_v4(),
        has_translator: bundle
            .as_ref()
            .is_some_and(|item| item.index.has_translator()),
        has_boombox: bundle.as_ref().is_some_and(|item| item.index.has_boombox()),
        local_files: Vec::new(),
        local_source: None,
        suggested_name: bundle.as_ref().and_then(|item| item.profile_name.clone()),
        bundled: bundle
            .as_ref()
            .map_or_else(Vec::new, |item| item.index.names()),
        extras: bundle
            .as_ref()
            .map_or_else(Vec::new, |item| item.index.extras.clone()),
        dependency_warnings: dependency_warnings(&manifest, recognized),
        manifest,
        download_bytes,
        packages,
        bundle,
    })
}

fn recognized_signature(
    recognized: &[String],
    version: &Version,
) -> Option<&'static crate::local_signatures::Signature> {
    if !recognized.contains(&version.full_name()) {
        return None;
    }
    SIGNATURES
        .iter()
        .find(|entry| entry.matches_identity(version))
}

fn dependency_warnings(manifest: &Manifest, recognized: &[String]) -> Vec<String> {
    let mut enabled: Vec<_> = manifest
        .packages
        .iter()
        .filter(|item| item.enabled)
        .map(shared_version)
        .collect();
    if manifest.loader.is_some() {
        enabled.push(Version::loader());
    }
    SIGNATURES
        .iter()
        .filter(|item| recognized.contains(&item.version().full_name()))
        .flat_map(|item| {
            item.dependencies.iter().filter_map(|dependency| {
                let version = Version::parse(dependency)?.resolved_dependency();
                (!enabled.iter().any(|item| item.satisfies(&version)))
                    .then(|| format!("{} → {}", item.version().full_name(), version.full_name()))
            })
        })
        .collect()
}

fn settings(runtime: &Path) -> Result<BTreeMap<String, String>, AppError> {
    let Some(config) = config_directory(runtime)? else {
        return Ok(BTreeMap::new());
    };
    let mut result = BTreeMap::new();
    for item in fs::read_dir(config).map_err(|_| DATA_ERROR)?.take(256) {
        let item = item.map_err(|_| DATA_ERROR)?;
        let Some(name) = item
            .file_name()
            .to_str()
            .filter(|name| valid_setting(name))
            .map(str::to_owned)
        else {
            continue;
        };
        let meta = fs::symlink_metadata(item.path()).map_err(|_| DATA_ERROR)?;
        if !meta.is_file()
            || deployment::is_reparse(&meta)
            || meta.len() > lcmm_share::MAX_SETTING_BYTES as u64
        {
            continue;
        }
        let mut text = String::new();
        if std::io::Read::read_to_string(
            &mut std::io::Read::take(
                File::open(item.path()).map_err(|_| DATA_ERROR)?,
                lcmm_share::MAX_SETTING_BYTES as u64 + 1,
            ),
            &mut text,
        )
        .is_ok()
            && !text.contains('\0')
            && text.len() <= lcmm_share::MAX_SETTING_BYTES
        {
            result.insert(name, text);
        }
    }
    Ok(result)
}
