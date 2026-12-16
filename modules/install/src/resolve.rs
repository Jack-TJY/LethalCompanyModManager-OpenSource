use std::collections::{BTreeMap, BTreeSet};

use lcmm_catalog::{Dependency, Detail, PackageRef};
use lcmm_common::AppError;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::transaction::{InstalledPackage, RuntimeState};

const MAX_PACKAGES: usize = 64;
pub(super) const LOADER_VERSION: &str = "5.4.2305";
const OLDER_LOADER: &str = "5.4.2100";

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(super) struct Version {
    pub namespace: String,
    pub name: String,
    pub version: String,
}

impl Version {
    pub(super) fn loader() -> Self {
        Self {
            namespace: "BepInEx".into(),
            name: "BepInExPack".into(),
            version: LOADER_VERSION.into(),
        }
    }

    pub(super) fn is_loader(&self) -> bool {
        self.namespace.eq_ignore_ascii_case("BepInEx")
            && self.name.eq_ignore_ascii_case("BepInExPack")
    }

    pub(super) fn key(&self) -> String {
        format!("{}/{}", self.namespace, self.name).to_ascii_lowercase()
    }

    pub(super) fn full_name(&self) -> String {
        format!("{}-{}-{}", self.namespace, self.name, self.version)
    }

    pub(super) fn parse(value: &str) -> Option<Self> {
        let (namespace, rest) = value.split_once('-')?;
        let (name, version) = rest.split_once('-')?;
        let value = Self {
            namespace: namespace.into(),
            name: name.into(),
            version: version.into(),
        };
        value.valid().then_some(value)
    }

    pub(super) fn resolved_dependency(&self) -> Self {
        if self.is_loader() && self.version == OLDER_LOADER {
            Version::loader()
        } else {
            self.clone()
        }
    }

    pub(super) fn satisfies(&self, required: &Self) -> bool {
        self.key() == required.key()
            && if self.is_loader() {
                self.version == required.version
            } else {
                version_number(&self.version)
                    .zip(version_number(&required.version))
                    .is_some_and(|(actual, minimum)| actual >= minimum)
            }
    }

    pub(super) fn valid(&self) -> bool {
        let identifier = |value: &str| {
            !value.is_empty()
                && value.len() <= 128
                && value
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        };
        identifier(&self.namespace)
            && identifier(&self.name)
            && version_number(&self.version).is_some()
    }
}

pub(super) fn version_number(value: &str) -> Option<[u32; 3]> {
    let mut parts = value.split('.');
    let mut version = [0; 3];
    for part in &mut version {
        let text = parts.next()?;
        if text.len() > 1 && text.starts_with('0')
            || !text.bytes().all(|byte| byte.is_ascii_digit())
        {
            return None;
        }
        *part = text.parse().ok()?;
    }
    parts.next().is_none().then_some(version)
}

impl From<Version> for PackageRef {
    fn from(value: Version) -> Self {
        Self {
            namespace: value.namespace,
            name: value.name,
            version: Some(value.version),
        }
    }
}

impl From<&Dependency> for Version {
    fn from(value: &Dependency) -> Self {
        Self {
            namespace: value.namespace.clone(),
            name: value.name.clone(),
            version: value.version_number.clone(),
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanError {
    #[serde(flatten)]
    pub code: AppError,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) package: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) required_by: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) selected_version: Option<String>,
}

impl From<AppError> for PlanError {
    fn from(code: AppError) -> Self {
        Self {
            code,
            package: None,
            required_by: None,
            selected_version: None,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct PlanPackage {
    #[serde(flatten)]
    pub version: Version,
    pub installed: bool,
    pub enabled: bool,
    pub size: u64,
    pub required_by: BTreeSet<String>,
    pub(super) dependencies: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedPlan {
    pub profile_id: Uuid,
    pub revision: Uuid,
    pub installed: bool,
    pub(super) packages: Vec<PlanPackage>,
    pub(super) root: Version,
    pub(super) download_bytes: u64,
    pub(super) loader_substitutions: BTreeSet<String>,
    #[serde(skip)]
    pub(super) baseline: Option<String>,
    #[serde(skip)]
    pub(super) library_digest: Option<String>,
}

#[derive(Clone)]
pub(super) struct Metadata {
    pub(super) version: Version,
    pub(super) size: u64,
    pub(super) dependencies: Vec<Dependency>,
}

impl From<Detail> for Metadata {
    fn from(detail: Detail) -> Self {
        Self {
            version: Version {
                namespace: detail.package.namespace,
                name: detail.package.name,
                version: detail.package.version.unwrap_or_default(),
            },
            size: detail.size,
            dependencies: detail.dependencies,
        }
    }
}

pub(super) fn plan(
    profile_id: Uuid,
    runtime: RuntimeState,
    root: Metadata,
    mut lookup: impl FnMut(&PackageRef) -> Result<Metadata, AppError>,
) -> Result<ResolvedPlan, PlanError> {
    let root_version = root.version.clone();
    let root_key = root_version.key();
    let direct = runtime
        .packages
        .iter()
        .any(|installed| installed.direct && installed.version.key() == root_key);
    // A later edge can require upgrading a package already visited in this pass.
    // Rebuild the graph so only the replacement's dependencies reach the plan.
    let mut upgrades = BTreeSet::new();
    let mut resolver = loop {
        let mut resolver = Resolver {
            lookup: &mut lookup,
            pinned: runtime
                .packages
                .iter()
                .filter(|package| !upgrades.contains(&package.version.key()))
                .map(|package| (package.version.key(), &package.version))
                .collect(),
            installed: runtime
                .packages
                .iter()
                .map(|item| (item.version.key(), item))
                .collect(),
            locked: false,
            selected: BTreeMap::new(),
            visiting: BTreeSet::new(),
            order: Vec::new(),
            loader_substitutions: BTreeSet::new(),
            dependency_errors: Vec::new(),
        };
        let result = resolver.visit(root_version.clone(), None, Some(&root));
        // An error below a reused version can disappear when a later requirement upgrades it.
        let upgrade = resolver.dependency_errors.iter().find_map(|error| {
            if error.code != AppError::DependencyConflict {
                return None;
            }
            let key = Version::parse(error.package.as_deref()?)?.key();
            (key != root_key && resolver.pinned.contains_key(&key)).then_some(key)
        });
        if let Some(key) = upgrade {
            upgrades.insert(key);
            continue;
        }
        result?;
        if !resolver.dependency_errors.is_empty() {
            return Err(resolver.dependency_errors.remove(0));
        }
        if !root_version.is_loader() {
            resolver.visit(Version::loader(), Some(&root_version), None)?;
        }
        break resolver;
    };
    let packages: Vec<_> = resolver
        .order
        .iter()
        .map(|key| resolver.selected.remove(key).expect("visited plan package"))
        .collect();
    if packages.iter().any(|package| {
        runtime.local_mods.iter().any(|item| {
            item.verified
                .as_ref()
                .is_some_and(|version| version.key() == package.version.key())
        })
    }) {
        return Err(AppError::PackageFileConflict.into());
    }
    let download_bytes = packages
        .iter()
        .filter(|package| !package.installed)
        .try_fold(0u64, |total, package| total.checked_add(package.size))
        .ok_or(AppError::DependencyLimit)?;
    Ok(ResolvedPlan {
        profile_id,
        revision: Uuid::new_v4(),
        installed: direct && packages.iter().all(|package| package.installed),
        packages,
        root: root_version,
        download_bytes,
        loader_substitutions: resolver.loader_substitutions,
        baseline: runtime.baseline,
        library_digest: None,
    })
}

struct Resolver<'a, F> {
    lookup: F,
    pinned: BTreeMap<String, &'a Version>,
    locked: bool,
    installed: BTreeMap<String, &'a InstalledPackage>,
    selected: BTreeMap<String, PlanPackage>,
    visiting: BTreeSet<String>,
    order: Vec<String>,
    loader_substitutions: BTreeSet<String>,
    dependency_errors: Vec<PlanError>,
}

pub(super) fn locked_packages(
    expected: &BTreeMap<String, (Version, bool)>,
    mut lookup: impl FnMut(&PackageRef) -> Result<Metadata, AppError>,
) -> Result<Vec<PlanPackage>, PlanError> {
    let mut resolver = Resolver {
        lookup: &mut lookup,
        pinned: expected
            .iter()
            .map(|(key, (version, _))| (key.clone(), version))
            .collect(),
        locked: true,
        installed: BTreeMap::new(),
        selected: BTreeMap::new(),
        visiting: BTreeSet::new(),
        order: Vec::new(),
        loader_substitutions: BTreeSet::new(),
        dependency_errors: Vec::new(),
    };
    for (version, _) in expected.values() {
        resolver.visit(version.clone(), None, None)?;
    }
    let mut result = Vec::new();
    for key in &resolver.order {
        let mut package = resolver
            .selected
            .remove(key)
            .ok_or(AppError::ShareInvalid)?;
        package.enabled = expected[key].1;
        if package.enabled {
            for dependency in &package.dependencies {
                let child = Version::parse(dependency)
                    .ok_or(AppError::CatalogInvalidResponse)?
                    .resolved_dependency();
                if !expected
                    .get(&child.key())
                    .is_some_and(|(_, enabled)| *enabled)
                {
                    return Err(PlanError {
                        code: AppError::DependencyDisabled,
                        package: Some(child.full_name()),
                        required_by: Some(package.version.full_name()),
                        selected_version: None,
                    });
                }
            }
        }
        result.push(package);
    }
    Ok(result)
}

impl<F: FnMut(&PackageRef) -> Result<Metadata, AppError>> Resolver<'_, F> {
    fn visit(
        &mut self,
        mut version: Version,
        parent: Option<&Version>,
        detail: Option<&Metadata>,
    ) -> Result<(), PlanError> {
        let package = version.full_name();
        let required_by = parent.map(Version::full_name);
        let failure = |code, selected_version| PlanError {
            code,
            package: Some(package.clone()),
            required_by: required_by.clone(),
            selected_version,
        };
        if !version.valid() {
            return Err(failure(AppError::CatalogInvalidResponse, None));
        }
        if version.is_loader() {
            if version.version == OLDER_LOADER && parent.is_some() {
                self.loader_substitutions.extend(required_by.clone());
                version = Version::loader();
            } else if version.version != LOADER_VERSION {
                return Err(failure(
                    AppError::PackageLoaderUnsupported,
                    Some(LOADER_VERSION.into()),
                ));
            }
        }
        let key = version.key();
        let minimum = parent.is_some() && !version.is_loader();
        let pinned = self.pinned.get(&key).copied();
        if self.locked && pinned.is_none() {
            return Err(failure(AppError::DependencyMissing, None));
        }
        if let Some(selected) = self.selected.get(&key).map(|p| &p.version).or(pinned) {
            if selected.version != version.version && !(minimum && selected.satisfies(&version)) {
                return Err(failure(
                    AppError::DependencyConflict,
                    Some(selected.version.clone()),
                ));
            }
            version = selected.clone();
        }
        if self.visiting.contains(&key) {
            return Err(failure(AppError::DependencyCycle, None));
        }
        if let Some(selected) = self.selected.get_mut(&key) {
            selected.required_by.extend(required_by);
            return Ok(());
        }
        let installed = self.installed.get(&key);
        if parent.is_some() && installed.is_some_and(|package| !package.enabled) {
            return Err(failure(AppError::DependencyDisabled, None));
        }
        if self.selected.len() >= MAX_PACKAGES {
            return Err(failure(AppError::DependencyLimit, None));
        }
        let mut request: PackageRef = version.clone().into();
        if minimum && pinned.is_none() {
            request.version = None;
        }
        let fetched;
        let detail = match detail {
            Some(detail) => detail,
            None => {
                fetched = (self.lookup)(&request).map_err(|code| {
                    let code = if code == AppError::CatalogNotFound {
                        AppError::DependencyMissing
                    } else {
                        code
                    };
                    failure(code, None)
                })?;
                &fetched
            }
        };
        let canonical = &detail.version;
        if !canonical.valid()
            || canonical.key() != key
            || request
                .version
                .as_ref()
                .is_some_and(|exact| exact != &canonical.version)
        {
            return Err(failure(AppError::CatalogInvalidResponse, None));
        }
        if minimum && !canonical.satisfies(&version) {
            return Err(failure(
                AppError::DependencyConflict,
                Some(canonical.version.clone()),
            ));
        }
        self.selected.insert(
            key.clone(),
            PlanPackage {
                version: canonical.clone(),
                installed: installed.is_some_and(|item| item.version.version == canonical.version),
                enabled: installed.is_none_or(|package| package.enabled),
                size: detail.size,
                required_by: required_by.into_iter().collect(),
                dependencies: detail
                    .dependencies
                    .iter()
                    .map(|dependency| Version::from(dependency).full_name())
                    .collect(),
            },
        );
        self.visiting.insert(key.clone());
        for dependency in &detail.dependencies {
            let child = Version::from(dependency);
            let result = if dependency.is_unavailable {
                Err(PlanError {
                    code: AppError::DependencyMissing,
                    package: Some(child.full_name()),
                    required_by: Some(canonical.full_name()),
                    selected_version: None,
                })
            } else {
                self.visit(child, Some(canonical), None)
            };
            if let Err(error) = result {
                if self.locked
                    || error.code == AppError::DependencyLimit
                    || !self.pinned.values().any(|version| !version.is_loader())
                {
                    return Err(error);
                }
                self.dependency_errors.push(error);
            }
        }
        self.visiting.remove(&key);
        self.order.push(key);
        Ok(())
    }
}
