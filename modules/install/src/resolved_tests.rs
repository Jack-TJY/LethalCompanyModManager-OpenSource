use std::{
    collections::BTreeSet,
    fs,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

use lcmm_catalog::{Catalog, Dependency, PackageRef};
use lcmm_common::{AppError, Stage, TaskCtx};
use uuid::Uuid;

use crate::{
    Store,
    resolve::{self, Metadata, ResolvedPlan, Version},
    transaction::{self, RuntimeState},
};

const LIVE_ROOT: &str = "https://thunderstore.io/c/lethal-company/p/Evaisa/LethalLib/v/1.2.0/";

fn version(name: &str, number: &str) -> Version {
    Version {
        namespace: "Fixture".into(),
        name: name.into(),
        version: number.into(),
    }
}

fn dependency(version: Version) -> Dependency {
    Dependency {
        namespace: version.namespace,
        name: version.name,
        version_number: version.version,
        is_unavailable: false,
    }
}

fn metadata(version: Version, dependencies: Vec<Version>) -> Metadata {
    Metadata {
        version,
        size: 10,
        dependencies: dependencies.into_iter().map(dependency).collect(),
    }
}

fn lookup(package: &PackageRef) -> Version {
    Version {
        namespace: package.namespace.clone(),
        name: package.name.clone(),
        version: package.version.clone().unwrap(),
    }
}

#[test]
fn deduplicates_transitive_dependencies_and_records_each_requester() {
    let one = |name| version(name, "1.0.0");
    let root = metadata(one("Root"), vec![one("First"), one("Second")]);
    let mut requests = Vec::new();
    let plan = resolve::plan(Uuid::new_v4(), RuntimeState::default(), root, |package| {
        requests.push(package.name.clone());
        let dependencies = match package.name.as_str() {
            "First" | "Second" => vec![one("Shared")],
            "Shared" => vec![Version {
                version: "5.4.2100".into(),
                ..Version::loader()
            }],
            _ => vec![],
        };
        Ok(metadata(lookup(package), dependencies))
    })
    .unwrap();
    assert_eq!(requests, ["First", "Shared", "BepInExPack", "Second"]);
    assert_eq!(
        plan.packages
            .iter()
            .map(|package| package.version.name.as_str())
            .collect::<Vec<_>>(),
        ["BepInExPack", "Shared", "First", "Second", "Root"]
    );
    assert_eq!(
        plan.packages[1].required_by,
        BTreeSet::from(["Fixture-First-1.0.0".into(), "Fixture-Second-1.0.0".into()])
    );
    assert_eq!(
        plan.loader_substitutions,
        BTreeSet::from(["Fixture-Shared-1.0.0".into()])
    );
    assert_eq!(plan.download_bytes, 50);
}

#[test]
fn reports_missing_dependencies_cycles_and_version_conflicts() {
    for (expected, child) in [
        (AppError::DependencyMissing, None),
        (AppError::DependencyCycle, Some(version("Root", "1.0.0"))),
        (
            AppError::DependencyConflict,
            Some(version("Middle", "2.0.0")),
        ),
    ] {
        let root = metadata(version("Root", "1.0.0"), vec![version("Middle", "1.0.0")]);
        let error = resolve::plan(Uuid::new_v4(), RuntimeState::default(), root, |package| {
            let child = child.clone().ok_or(AppError::CatalogNotFound)?;
            Ok(metadata(lookup(package), vec![child]))
        })
        .unwrap_err();
        assert_eq!(error.code, expected);
        let json = serde_json::to_value(error).unwrap();
        assert_eq!(
            json["code"],
            serde_json::to_value(expected).unwrap()["code"]
        );
        assert!(json["package"].is_string());
        assert!(json["requiredBy"].is_string());
    }
}

fn task() -> TaskCtx {
    TaskCtx {
        id: Uuid::new_v4(),
        control: Arc::default(),
        emit: Box::new(|_| {}),
    }
}

fn live_plan(store: &Store, catalog: &Catalog, id: Uuid, link: &str) -> ResolvedPlan {
    let root = catalog.resolve_link(link, false).unwrap().data;
    store.preview_resolved(id, root, catalog).unwrap()
}

#[test]
#[ignore = "downloads real Thunderstore packages into a temporary profile"]
fn live_transitive_install_and_recovery() {
    let data = tempfile::tempdir().unwrap();
    let store = Store::new(data.path().to_owned());
    let catalog = Catalog::new(data.path().join("cache/catalog"));
    let profile = store.create_profile("LethalLib").unwrap();
    let plan = live_plan(&store, &catalog, profile.id, LIVE_ROOT);
    let resolved: BTreeSet<_> = plan
        .packages
        .iter()
        .map(|package| package.version.full_name())
        .collect();
    assert!(resolved.contains("MonoDetour-MonoDetour-0.6.3"));
    assert!(resolved.contains("MonoDetour-MonoDetour_BepInEx_5-0.6.3"));
    assert_eq!(plan.packages.len(), resolved.len());
    store.apply_resolved(&plan, &task()).unwrap();
    assert!(store.profile(profile.id).unwrap().installed);
    assert_eq!(
        store.apply_resolved(&plan, &task()),
        Err(AppError::InstallPlanChanged)
    );

    let runtime = store.runtime(profile.id);
    let previous = runtime.with_file_name(".runtime-rollback");
    let original_lock = fs::read(runtime.join("lock.json")).unwrap();
    fs::rename(&runtime, &previous).unwrap();
    store.recover_startup().unwrap();
    assert_eq!(fs::read(runtime.join("lock.json")).unwrap(), original_lock);
    assert!(!previous.exists());

    let user_file = runtime.join("BepInEx/config/user.cfg");
    fs::write(&user_file, "keep this").unwrap();
    let more_company = live_plan(
        &store,
        &catalog,
        profile.id,
        "https://thunderstore.io/c/lethal-company/p/notnotnotswipez/MoreCompany/v/1.14.0/",
    );
    assert_eq!(
        more_company
            .packages
            .iter()
            .filter(|package| !package.installed)
            .count(),
        1
    );
    store.apply_resolved(&more_company, &task()).unwrap();
    assert_eq!(fs::read_to_string(&user_file).unwrap(), "keep this");
    assert_eq!(
        transaction::state(&runtime).unwrap().packages.len(),
        resolved.len() + 1
    );

    let second = store.create_profile("缓存复用").unwrap();
    let plan = live_plan(&store, &catalog, second.id, LIVE_ROOT);
    let mut context = task();
    let download_events = Arc::new(AtomicUsize::new(0));
    let seen = download_events.clone();
    context.emit = Box::new(move |progress| {
        if matches!(progress.stage, Stage::Downloading) {
            seen.fetch_add(1, Ordering::Relaxed);
        }
    });
    store.apply_resolved(&plan, &context).unwrap();
    assert_eq!(download_events.load(Ordering::Relaxed), 0);
    assert!(store.profile(second.id).unwrap().installed);
}

#[test]
#[ignore = "starts the real Windows Steam game and waits for it to exit"]
fn live_steam_launches_transitive_profile() {
    let game = lcmm_steam::detect(None).unwrap();
    println!(
        "Steam build: {:?}; bootstrap: {:?}",
        game.build_id, game.vanilla_status
    );
    let data = tempfile::tempdir().unwrap();
    let store = Store::new(data.path().to_owned());
    let catalog = Catalog::new(data.path().join("cache/catalog"));
    let profile = store.create_profile("Windows Steam").unwrap();
    let plan = live_plan(&store, &catalog, profile.id, LIVE_ROOT);
    store.apply_resolved(&plan, &task()).unwrap();
    let mut launch = task();
    launch.emit = Box::new(|progress| println!("Launch stage: {:?}", progress.stage));
    let result = store.launch_modded(&game.directory, profile.id, &launch);
    let log = store.log(profile.id).unwrap();
    println!(
        "BepInEx startup: {:?}; plugin attempts: {}; plugin errors: {}",
        log.lines, log.plugin_load_attempts, log.plugin_load_errors
    );
    result.unwrap();
    assert!(log.chainloader_started);
    assert!(log.plugin_load_attempts > 0);
}
