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
            && self.version.split('.').count() == 3
            && self.version.split('.').all(|value| {
                value.bytes().all(|byte| byte.is_ascii_digit())
                    && !(value.len() > 1 && value.starts_with('0'))
                    && value.parse::<u32>().is_ok()
            })
    }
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
}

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
    lookup: impl FnMut(&PackageRef) -> Result<Metadata, AppError>,
) -> Result<ResolvedPlan, PlanError> {
    let root_version = root.version.clone();
    let root_key = root_version.key();
    let direct = runtime
        .packages
        .iter()
        .any(|installed| installed.direct && installed.version.key() == root_key);
    let mut resolver = Resolver {
        lookup,
        installed: runtime
            .packages
            .iter()
            .map(|package| (package.version.key(), package))
            .collect(),
        selected: BTreeMap::new(),
        visiting: BTreeSet::new(),
        order: Vec::new(),
        loader_substitutions: BTreeSet::new(),
    };
    resolver.visit(root_version.clone(), None, Some(root))?;
    if !root_version.is_loader() {
        resolver.visit(Version::loader(), Some(&root_version), None)?;
    }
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
    })
}

struct Resolver<'a, F> {
    lookup: F,
    installed: BTreeMap<String, &'a InstalledPackage>,
    selected: BTreeMap<String, PlanPackage>,
    visiting: BTreeSet<String>,
    order: Vec<String>,
    loader_substitutions: BTreeSet<String>,
}

pub(super) fn locked_packages(
    expected: &BTreeMap<String, (Version, bool)>,
    mut lookup: impl FnMut(&PackageRef) -> Result<Metadata, AppError>,
) -> Result<Vec<PlanPackage>, PlanError> {
    let mut resolver = Resolver {
        lookup: |request: &PackageRef| {
            let key = format!("{}/{}", request.namespace, request.name).to_ascii_lowercase();
            let (version, _) = expected.get(&key).ok_or(AppError::DependencyMissing)?;
            if request.version.as_deref() != Some(version.version.as_str()) {
                return Err(AppError::DependencyConflict);
            }
            lookup(request)
        },
        installed: BTreeMap::new(),
        selected: BTreeMap::new(),
        visiting: BTreeSet::new(),
        order: Vec::new(),
        loader_substitutions: BTreeSet::new(),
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
        detail: Option<Metadata>,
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
        if let Some(selected) = self.selected.get(&key)
            && selected.version.version != version.version
        {
            return Err(failure(
                AppError::DependencyConflict,
                Some(selected.version.version.clone()),
            ));
        }
        if self.visiting.contains(&key) {
            return Err(failure(AppError::DependencyCycle, None));
        }
        if let Some(selected) = self.selected.get_mut(&key) {
            selected.required_by.extend(required_by);
            return Ok(());
        }
        let installed = self.installed.get(&key);
        if let Some(installed) = installed
            && installed.version.version != version.version
        {
            return Err(failure(
                AppError::DependencyConflict,
                Some(installed.version.version.clone()),
            ));
        }
        if parent.is_some() && installed.is_some_and(|package| !package.enabled) {
            return Err(failure(AppError::DependencyDisabled, None));
        }
        if self.selected.len() >= MAX_PACKAGES {
            return Err(failure(AppError::DependencyLimit, None));
        }
        let detail = match detail {
            Some(detail) => detail,
            None => (self.lookup)(&version.clone().into()).map_err(|code| {
                let code = if code == AppError::CatalogNotFound {
                    AppError::DependencyMissing
                } else {
                    code
                };
                failure(code, None)
            })?,
        };
        let canonical = detail.version;
        if !canonical.valid() || canonical.key() != key || canonical.version != version.version {
            return Err(failure(AppError::CatalogInvalidResponse, None));
        }
        self.selected.insert(
            key.clone(),
            PlanPackage {
                version: canonical.clone(),
                installed: installed.is_some(),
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
            if dependency.is_unavailable {
                return Err(PlanError {
                    code: AppError::DependencyMissing,
                    package: Some(child.full_name()),
                    required_by: Some(canonical.full_name()),
                    selected_version: None,
                });
            }
            self.visit(child, Some(&canonical), None)?;
        }
        self.visiting.remove(&key);
        self.order.push(key);
        Ok(())
    }
}
