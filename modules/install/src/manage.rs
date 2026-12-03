use std::collections::BTreeSet;

use lcmm_catalog::{Catalog, PackageRef, Source};
use lcmm_common::{AppError, Stage, TaskCtx};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    ProfileFile, Store, deployment,
    resolve::{self, Metadata, PlanError, ResolvedPlan, Version},
    transaction::{self, InstalledPackage, RuntimeState},
};

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeKind {
    Enable,
    Disable,
    Remove,
    Update,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledMod {
    #[serde(flatten)]
    version: Version,
    enabled: bool,
    direct: bool,
    loader: bool,
    local: bool,
    local_path: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateOptions {
    installed_version: String,
    versions: Vec<String>,
    stale: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangePlan {
    pub profile_id: Uuid,
    pub revision: Uuid,
    kind: ChangeKind,
    target: Version,
    next_version: Option<String>,
    affected: BTreeSet<String>,
    blockers: BTreeSet<String>,
    install: Option<ResolvedPlan>,
    #[serde(skip)]
    baseline: Option<String>,
}

impl Store {
    pub fn duplicate_profile(
        &self,
        source: Uuid,
        destination: Uuid,
        name: &str,
        task: &TaskCtx,
    ) -> Result<(), AppError> {
        let file = ProfileFile::new(destination, name)?;
        let _lock = self.lock()?;
        deployment::ensure_stopped()?;
        self.profile_file(source)?;
        let runtime = self.runtime(source);
        transaction::recover(&runtime)?;
        let state = transaction::state(&runtime)?;
        self.clean_staging()?;
        let stage = self.stage_profile(&file)?;
        if state.baseline.is_some() {
            let copied = stage.path().join("runtime");
            let omitted = BTreeSet::from([crate::LOG.to_ascii_lowercase()]);
            transaction::copy_runtime(&runtime, &copied, task, &omitted, false)?;
            transaction::state(&copied)?;
        }
        deployment::ensure_stopped()?;
        task.begin_commit(Stage::Publishing)?;
        self.publish_profile(stage, destination)
    }

    pub fn installed_mods(&self, profile_id: Uuid) -> Result<Vec<InstalledMod>, AppError> {
        let state = self.snapshot(profile_id)?;
        let mut packages = state.packages;
        packages.sort_unstable_by_key(|package| package.version.key());
        let mut result: Vec<_> = packages
            .into_iter()
            .map(|package| InstalledMod {
                loader: package.version.is_loader(),
                version: package.version,
                enabled: package.enabled,
                direct: package.direct,
                local: false,
                local_path: None,
            })
            .collect();
        result.extend(
            state
                .local_mods
                .into_iter()
                .filter(|item| {
                    item.files
                        .iter()
                        .any(|file| !file.starts_with("BepInEx/config/"))
                })
                .map(|item| InstalledMod {
                    version: item.verified.unwrap_or(Version {
                        namespace: "本地模组".into(),
                        name: item.name,
                        version: String::new(),
                    }),
                    loader: false,
                    enabled: true,
                    direct: true,
                    local: true,
                    local_path: item.files.into_iter().next(),
                }),
        );
        Ok(result)
    }

    pub fn check_updates(
        &self,
        profile_id: Uuid,
        package: &PackageRef,
        local_path: Option<&str>,
        catalog: &Catalog,
    ) -> Result<UpdateOptions, AppError> {
        let snapshot = self.snapshot(profile_id)?;
        let package = update_check_version(&snapshot, package, local_path)?;
        let current = version_number(&package.version).ok_or(AppError::PackageInvalid)?;
        let (versions, stale) = if package.is_loader() {
            (Vec::new(), false)
        } else {
            let result = catalog.versions(&package.clone().into(), true)?;
            let versions = result
                .data
                .into_iter()
                .filter(|item| version_number(item).is_some_and(|version| version > current))
                .collect();
            (versions, matches!(result.source, Source::StaleCache))
        };
        Ok(UpdateOptions {
            installed_version: package.version.clone(),
            versions,
            stale,
        })
    }

    pub fn preview_change(
        &self,
        profile_id: Uuid,
        package: &PackageRef,
        kind: ChangeKind,
        catalog: &Catalog,
    ) -> Result<ChangePlan, PlanError> {
        let snapshot = self.snapshot(profile_id)?;
        build_change(profile_id, snapshot, package, kind, |package| {
            catalog
                .detail(package, false)
                .map(|entry| entry.data.into())
        })
    }

    pub fn apply_change(&self, plan: &ChangePlan, task: &TaskCtx) -> Result<(), AppError> {
        let _lock = self.lock()?;
        self.profile_file(plan.profile_id)?;
        let runtime = self.runtime(plan.profile_id);
        transaction::recover(&runtime)?;
        let existing = transaction::state(&runtime)?;
        if plan.baseline != existing.baseline || existing.baseline.is_none() {
            return Err(AppError::InstallPlanChanged);
        }
        if !plan.blockers.is_empty() {
            return Err(AppError::PackageChangeBlocked);
        }
        deployment::ensure_stopped()?;
        self.clean_staging()?;
        if let Some(install) = &plan.install {
            return transaction::apply(&self.root, &runtime, install, Some(&plan.target), task);
        }
        let enabled = match plan.kind {
            ChangeKind::Enable => Some(true),
            ChangeKind::Disable => Some(false),
            ChangeKind::Remove => None,
            ChangeKind::Update => return Err(AppError::InstallPlanChanged),
        };
        transaction::edit(
            &self.root,
            &runtime,
            existing,
            &plan.target,
            enabled,
            plan.revision,
            task,
        )
    }

    pub(super) fn snapshot(&self, id: Uuid) -> Result<RuntimeState, AppError> {
        // Reading is stable across independent manager processes while a runtime is being published.
        let _lock = self.lock()?;
        self.profile_file(id)?;
        let runtime = self.runtime(id);
        transaction::recover(&runtime)?;
        let mut state = transaction::state(&runtime)?;
        crate::local_import::recognize_existing(&runtime, &mut state.local_mods);
        Ok(state)
    }
}

fn update_check_version<'a>(
    snapshot: &'a RuntimeState,
    package: &PackageRef,
    local_path: Option<&str>,
) -> Result<&'a Version, AppError> {
    let Some(path) = local_path else {
        return Ok(&find(snapshot, package)?.version);
    };
    snapshot
        .local_mods
        .iter()
        .find(|item| item.files.first().is_some_and(|file| file == path))
        .and_then(|item| item.verified.as_ref())
        .filter(|version| matches_package(version, package))
        .ok_or(AppError::PackageNotInstalled)
}

fn matches_package(version: &Version, package: &PackageRef) -> bool {
    version.namespace.eq_ignore_ascii_case(&package.namespace)
        && version.name.eq_ignore_ascii_case(&package.name)
}

fn find<'a>(
    snapshot: &'a RuntimeState,
    package: &PackageRef,
) -> Result<&'a InstalledPackage, AppError> {
    snapshot
        .packages
        .iter()
        .find(|item| matches_package(&item.version, package))
        .ok_or(AppError::PackageNotInstalled)
}

fn build_change(
    profile_id: Uuid,
    mut snapshot: RuntimeState,
    request: &PackageRef,
    kind: ChangeKind,
    mut lookup: impl FnMut(&PackageRef) -> Result<Metadata, AppError>,
) -> Result<ChangePlan, PlanError> {
    let target = find(&snapshot, request)?;
    if target.version.is_loader() {
        return Err(AppError::PackageLoaderUnsupported.into());
    }
    let target_version = target.version.clone();
    let (affected, blockers) = match kind {
        ChangeKind::Enable if !target.enabled => prerequisites(&snapshot, target)?,
        ChangeKind::Disable if target.enabled => {
            let dependants = dependants(&snapshot, target, true)?;
            (dependants.clone(), dependants)
        }
        ChangeKind::Remove | ChangeKind::Update => {
            let dependants = dependants(&snapshot, target, false)?;
            (dependants.clone(), dependants)
        }
        _ => return Err(AppError::InstallPlanChanged.into()),
    };
    let baseline = snapshot.baseline.clone();
    let mut plan = ChangePlan {
        profile_id,
        revision: Uuid::new_v4(),
        kind,
        target: target_version.clone(),
        next_version: None,
        affected,
        blockers,
        install: None,
        baseline,
    };
    if kind == ChangeKind::Update {
        let requested = request
            .version
            .as_ref()
            .ok_or(AppError::PackageUpdateInvalid)?;
        let current = version_number(&target_version.version).ok_or(AppError::PackageInvalid)?;
        if version_number(requested).is_none_or(|new| new <= current) {
            return Err(AppError::PackageUpdateInvalid.into());
        }
        plan.next_version = Some(requested.clone());
        if plan.blockers.is_empty() {
            let version = Version {
                version: requested.clone(),
                ..target_version
            };
            let metadata = lookup(&version.clone().into())?;
            if metadata.version.key() != version.key()
                || metadata.version.version != version.version
            {
                return Err(AppError::CatalogInvalidResponse.into());
            }
            snapshot
                .packages
                .retain(|package| package.version.key() != version.key());
            plan.install = Some(resolve::plan(profile_id, snapshot, metadata, lookup)?);
        }
    }
    Ok(plan)
}

fn dependencies(package: &InstalledPackage) -> Result<Vec<Version>, AppError> {
    package
        .declared_dependencies
        .iter()
        .map(|item| {
            Version::parse(item)
                .map(|version| version.resolved_dependency())
                .ok_or(AppError::ProfileIncomplete)
        })
        .collect()
}

fn dependants(
    snapshot: &RuntimeState,
    target: &InstalledPackage,
    only_enabled: bool,
) -> Result<BTreeSet<String>, AppError> {
    let graph = snapshot
        .packages
        .iter()
        .filter(|package| !only_enabled || package.enabled)
        .map(|package| Ok((package, dependencies(package)?)))
        .collect::<Result<Vec<_>, AppError>>()?;
    let mut pending = vec![target.version.clone()];
    let mut visited = BTreeSet::from([target.version.key()]);
    let mut affected = BTreeSet::new();
    while let Some(required) = pending.pop() {
        for (package, dependencies) in &graph {
            if dependencies
                .iter()
                .any(|item| same_version(item, &required))
                && visited.insert(package.version.key())
            {
                affected.insert(package.version.full_name());
                pending.push(package.version.clone());
            }
        }
    }
    Ok(affected)
}

fn prerequisites(
    snapshot: &RuntimeState,
    target: &InstalledPackage,
) -> Result<(BTreeSet<String>, BTreeSet<String>), AppError> {
    let mut pending = dependencies(target)?;
    let mut affected = BTreeSet::new();
    let mut blocked = BTreeSet::new();
    while let Some(required) = pending.pop() {
        let name = required.full_name();
        if affected.insert(name.clone()) {
            match snapshot
                .packages
                .iter()
                .find(|item| same_version(&item.version, &required))
            {
                Some(package) if package.enabled => pending.extend(dependencies(package)?),
                _ => {
                    blocked.insert(name);
                }
            }
        }
    }
    Ok((affected, blocked))
}

fn same_version(left: &Version, right: &Version) -> bool {
    left.version == right.version && left.key() == right.key()
}

fn version_number(value: &str) -> Option<[u32; 3]> {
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
