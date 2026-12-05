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
        version: package.version.clone().unwrap_or_else(|| "1.0.0".into()),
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
fn mixed_minimums_share_one_version_in_either_order() {
    for minimums in [["1.9.0", "1.12.0"], ["1.12.0", "1.9.0"]] {
        for installed in [None, Some("1.9.0"), Some("1.13.0")] {
            let mut runtime = RuntimeState::default();
            if let Some(number) = installed {
                runtime.packages.push(transaction::InstalledPackage {
                    version: version("Shared", number),
                    direct: true,
                    enabled: true,
                    sha256: String::new(),
                    declared_dependencies: vec![],
                    files: vec![],
                });
            }
            let root = metadata(
                version("Root", "1.0.0"),
                vec![version("First", "1.0.0"), version("Second", "1.0.0")],
            );
            let plan = resolve::plan(Uuid::new_v4(), runtime, root, |request| {
                let mut selected = lookup(request);
                let children = match request.name.as_str() {
                    "First" => vec![version("Shared", minimums[0])],
                    "Second" => vec![version("Shared", minimums[1])],
                    "Shared" => {
                        selected.version =
                            request.version.clone().unwrap_or_else(|| "1.12.0".into());
                        vec![version("Leaf", "1.0.0")]
                    }
                    _ => vec![],
                };
                Ok(metadata(selected, children))
            })
            .unwrap();
            let shared: Vec<_> = plan
                .packages
                .iter()
                .filter(|package| package.version.name == "Shared")
                .collect();
            assert_eq!(shared.len(), 1);
            let reused = installed == Some("1.13.0");
            assert_eq!(shared[0].installed, reused);
            assert_eq!(
                shared[0].version.version,
                if reused { "1.13.0" } else { "1.12.0" }
            );
            assert_eq!(shared[0].required_by.len(), 2);
            assert!(
                plan.packages
                    .iter()
                    .any(|package| package.version.name == "Leaf")
            );
        }
    }
}

#[test]
fn reconsiders_missing_children_when_another_branch_requires_a_newer_version() {
    for required_by in [
        vec!["First", "Second"],
        vec!["Second", "First"],
        vec!["First"],
    ] {
        let installed = |name, dependencies| transaction::InstalledPackage {
            version: version(name, "1.0.0"),
            direct: false,
            enabled: true,
            sha256: String::new(),
            declared_dependencies: dependencies,
            files: vec![],
        };
        let runtime = RuntimeState {
            packages: vec![
                installed("Shared", vec!["Fixture-Retired-1.0.0".into()]),
                installed("Retired", vec![]),
            ],
            ..Default::default()
        };
        let root = metadata(
            version("Root", "1.0.0"),
            required_by
                .iter()
                .map(|name| version(name, "1.0.0"))
                .collect(),
        );
        let result = resolve::plan(Uuid::new_v4(), runtime, root, |request| {
            let mut selected = lookup(request);
            let children = match request.name.as_str() {
                "First" => vec![version("Shared", "1.0.0")],
                "Second" => vec![version("Shared", "2.0.0")],
                "Shared" if request.version.is_some() => vec![version("Retired", "1.0.0")],
                "Shared" => {
                    selected.version = "2.0.0".into();
                    vec![]
                }
                "Retired" => return Err(AppError::CatalogNotFound),
                _ => vec![],
            };
            Ok(metadata(selected, children))
        });
        if required_by.len() == 1 {
            let error = result.unwrap_err();
            assert_eq!(error.code, AppError::DependencyMissing);
            assert_eq!(error.package.as_deref(), Some("Fixture-Retired-1.0.0"));
            assert_eq!(error.required_by.as_deref(), Some("Fixture-Shared-1.0.0"));
        } else {
            let plan = result.unwrap();
            let shared = plan
                .packages
                .iter()
                .find(|item| item.version.name == "Shared")
                .unwrap();
            assert_eq!(shared.version.version, "2.0.0");
            assert_eq!(shared.required_by.len(), 2);
            assert!(
                !plan
                    .packages
                    .iter()
                    .any(|item| item.version.name == "Retired")
            );
        }
    }
}

#[test]
fn locked_profile_uses_the_exact_version_when_it_meets_the_minimum() {
    for (number, compatible) in [("1.12.0", true), ("1.8.0", false)] {
        let root = version("A", "2.0.0");
        let shared = version("Shared", number);
        let expected = [(root.key(), (root, true)), (shared.key(), (shared, true))].into();
        let result = resolve::locked_packages(&expected, |request| {
            let selected = lookup(request);
            let children = if selected.name == "A" {
                vec![version("Shared", "1.9.0")]
            } else {
                assert_eq!(request.version.as_deref(), Some(number));
                vec![]
            };
            Ok(metadata(selected, children))
        });
        if compatible {
            assert_eq!(result.unwrap()[0].version.version, number);
        } else {
            assert_eq!(result.unwrap_err().code, AppError::DependencyConflict);
        }
    }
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
#[ignore = "downloads the real Lategame Upgrades package and its dependencies"]
fn live_installs_lategame_upgrades() {
    let data = tempfile::tempdir().unwrap();
    let store = Store::new(data.path().to_owned());
    let catalog = Catalog::new(data.path().join("cache/catalog"));
    let profile = store.create_profile("Lategame Upgrades").unwrap();
    let plan = live_plan(
        &store,
        &catalog,
        profile.id,
        "https://thunderstore.io/c/lethal-company/p/malco/Lategame_Upgrades/v/3.14.3/",
    );
    for name in ["CSync", "Interactive_Terminal_API"] {
        assert!(
            plan.packages
                .iter()
                .any(|package| package.version.name == name)
        );
    }
    store.apply_resolved(&plan, &task()).unwrap();
    let runtime = store.runtime(profile.id);
    let state = transaction::state(&runtime).unwrap();
    let root = state
        .packages
        .iter()
        .find(|item| item.version == plan.root)
        .unwrap();
    assert_eq!(root.declared_dependencies.len(), 6);
    assert!(
        root.files
            .iter()
            .any(|file| file.ends_with("MoreShipUpgrades.dll") && runtime.join(file).is_file())
    );
}

#[test]
#[ignore = "downloads the translation pack and its dependencies into a temporary profile"]
fn live_installs_chinese_localized_translation() {
    let data = tempfile::tempdir().unwrap();
    let store = Store::new(data.path().to_owned());
    let catalog = Catalog::new(data.path().join("cache/catalog"));
    let profile = store.create_profile("Translation").unwrap();
    let plan = live_plan(
        &store,
        &catalog,
        profile.id,
        "https://thunderstore.io/c/lethal-company/p/CoolLKK_Group/Chinese_Localized_Translation/v/0.1.2/",
    );
    store.apply_resolved(&plan, &task()).unwrap();
    let runtime = store.runtime(profile.id);
    for language in ["zh-Hans", "zh-Hant"] {
        assert!(
            runtime
                .join(format!(
                    "BepInEx/config/translations/{language}/Normal-Translate.cfg"
                ))
                .is_file()
        );
    }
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
    for dependency in [
        "MonoDetour-MonoDetour-0.6.3",
        "MonoDetour-MonoDetour_BepInEx_5-0.6.3",
    ] {
        let minimum = Version::parse(dependency).unwrap();
        assert!(
            plan.packages
                .iter()
                .any(|package| package.version.satisfies(&minimum))
        );
    }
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
#[ignore = "downloads real Thunderstore packages into temporary profiles"]
fn live_installs_and_reuses_large_package() {
    let link = "https://thunderstore.io/c/lethal-company/p/FlipMods/TooManyEmotes/v/2.3.17/";
    let data = tempfile::tempdir().unwrap();
    let store = Store::new(data.path().to_owned());
    let catalog = Catalog::new(data.path().join("cache/catalog"));
    for name in ["Fresh install", "Cached install"] {
        let profile = store.create_profile(name).unwrap();
        let plan = live_plan(&store, &catalog, profile.id, link);
        let mut context = task();
        if name == "Cached install" {
            context.emit = Box::new(|progress| {
                assert!(!matches!(progress.stage, Stage::Downloading));
            });
        }
        store.apply_resolved(&plan, &context).unwrap();
        let runtime = store.runtime(profile.id);
        let state = transaction::state(&runtime).unwrap();
        assert!(state.packages.iter().any(|package| {
            package.version.full_name() == "FlipMods-TooManyEmotes-2.3.17"
                && package.direct
                && package.files.iter().any(|file| {
                    file.ends_with("/TooManyEmotes.dll") && runtime.join(file).is_file()
                })
        }));
    }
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
