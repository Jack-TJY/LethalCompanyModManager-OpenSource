use std::{fs, path::Path};

use super::*;

const MORE_COMPANY: &str =
    "https://thunderstore.io/c/lethal-company/p/notnotnotswipez/MoreCompany/";

fn fixture(name: &str, required: &[&str], enabled: bool) -> InstalledPackage {
    serde_json::from_value(serde_json::json!({
        "namespace": "Fixture", "name": name, "version": "1.0.0",
        "sha256": "fixture", "direct": true, "enabled": enabled,
        "declaredDependencies": required, "files": [],
    }))
    .unwrap()
}

fn request(namespace: &str, name: &str, version: Option<&str>) -> PackageRef {
    PackageRef {
        namespace: namespace.into(),
        name: name.into(),
        version: version.map(str::to_owned),
    }
}

fn task() -> TaskCtx {
    TaskCtx {
        id: Uuid::new_v4(),
        control: Default::default(),
        emit: Box::new(|_| {}),
    }
}

#[test]
fn checks_the_verified_local_version_even_if_the_same_package_is_managed() {
    let local = "BepInEx/plugins/Manual/Shared.dll";
    let unknown = "BepInEx/plugins/Unknown.dll";
    let snapshot = RuntimeState {
        packages: vec![fixture("Shared", &[], true)],
        local_mods: vec![
            crate::local_import::LocalMod {
                name: "Shared".into(),
                files: vec![local.into()],
                verified: Version::parse("Fixture-Shared-2.0.0"),
            },
            crate::local_import::LocalMod {
                name: "Shared".into(),
                files: vec![unknown.into()],
                verified: None,
            },
        ],
        ..Default::default()
    };
    let package = request("Fixture", "Shared", None);
    let managed = update_check_version(&snapshot, &package, None).unwrap();
    assert_eq!(managed.version, "1.0.0");
    let imported = update_check_version(&snapshot, &package, Some(local)).unwrap();
    assert_eq!(imported.version, "2.0.0");
    assert_eq!(
        update_check_version(&snapshot, &package, Some(unknown)),
        Err(AppError::PackageNotInstalled)
    );
    let mismatched = request("Other", "Shared", None);
    assert_eq!(
        update_check_version(&snapshot, &mismatched, Some(local)),
        Err(AppError::PackageNotInstalled)
    );
}

#[test]
fn identifies_transitive_dependants_before_uninstall_or_update() {
    let snapshot = || RuntimeState {
        packages: vec![
            fixture("Shared", &[], true),
            fixture("First", &["Fixture-Shared-0.9.0"], true),
            fixture("Second", &["Fixture-First-1.0.0"], true),
            fixture("Third", &["Fixture-Shared-0.9.0"], false),
        ],
        ..Default::default()
    };
    for kind in [ChangeKind::Remove, ChangeKind::Update, ChangeKind::Disable] {
        let plan = build_change(
            Uuid::new_v4(),
            snapshot(),
            &request("Fixture", "Shared", Some("2.0.0")),
            kind,
            |_| panic!("dependency blockers must be shown without a network request"),
        )
        .unwrap();
        assert!(plan.affected.contains("Fixture-First-1.0.0"));
        assert!(plan.affected.contains("Fixture-Second-1.0.0"));
        assert_eq!(
            plan.affected.contains("Fixture-Third-1.0.0"),
            kind != ChangeKind::Disable
        );
        assert_eq!(plan.blockers, plan.affected);
    }
}

#[test]
fn enabling_requires_each_dependency_to_be_enabled() {
    let snapshot = RuntimeState {
        packages: vec![
            fixture("Root", &["Fixture-Lib-0.9.0"], false),
            fixture("Lib", &["Fixture-Common-1.0.0"], true),
            fixture("Common", &[], false),
        ],
        ..Default::default()
    };
    let plan = build_change(
        Uuid::new_v4(),
        snapshot,
        &request("Fixture", "Root", None),
        ChangeKind::Enable,
        |_| panic!("enabling an installed mod is local"),
    )
    .unwrap();
    assert_eq!(
        plan.blockers,
        BTreeSet::from(["Fixture-Common-1.0.0".into()])
    );
    assert!(plan.affected.contains("Fixture-Lib-1.0.0"));
    assert_eq!(plan.affected.len(), 2);
}

fn install_more_company(store: &Store, catalog: &Catalog, version: &str) -> Uuid {
    let profile = store.create_profile("MoreCompany").unwrap();
    let link = format!("{MORE_COMPANY}v/{version}/");
    let metadata = catalog.resolve_link(&link, false).unwrap().data;
    let plan = store
        .preview_resolved(profile.id, metadata, catalog)
        .unwrap();
    store.apply_resolved(&plan, &task()).unwrap();
    profile.id
}

fn package_version(store: &Store, profile: Uuid) -> String {
    let snapshot = store.snapshot(profile).unwrap();
    find(&snapshot, &request("notnotnotswipez", "MoreCompany", None))
        .unwrap()
        .version
        .version
        .clone()
}

fn plugin_path(runtime: &Path) -> std::path::PathBuf {
    runtime.join("BepInEx/plugins/notnotnotswipez-MoreCompany/MoreCompany.dll")
}

#[test]
#[ignore = "uses the live Thunderstore versions and archives"]
fn live_update_preserves_other_profiles_and_failed_update_retains_config() {
    let data = tempfile::tempdir().unwrap();
    let store = Store::new(data.path().to_owned());
    let catalog = Catalog::new(data.path().join("cache/catalog"));
    let source = install_more_company(&store, &catalog, "1.13.0");
    let settings = "BepInEx/config/user_fixture.cfg";
    fs::write(store.runtime(source).join(settings), b"source settings").unwrap();
    let copy = Uuid::new_v4();
    store
        .duplicate_profile(source, copy, "复制配置", &task())
        .unwrap();
    assert_eq!(
        fs::read(store.runtime(copy).join(settings)).unwrap(),
        b"source settings"
    );
    assert_eq!(
        store.duplicate_profile(source, copy, "重复复制", &task()),
        Err(AppError::ProfileAlreadyExists)
    );
    fs::write(store.runtime(copy).join(settings), b"copied settings").unwrap();
    let untouched_file = store.runtime(copy).join("BepInEx/plugins/user_fixture.txt");
    fs::write(&untouched_file, b"owned by user").unwrap();
    let package = request("notnotnotswipez", "MoreCompany", Some("1.14.0"));
    let updates = store.check_updates(copy, &package, None, &catalog).unwrap();
    assert_eq!(updates.installed_version, "1.13.0");
    assert!(updates.versions.contains(&"1.14.0".to_owned()));
    let disable = store
        .preview_change(copy, &package, ChangeKind::Disable, &catalog)
        .unwrap();
    store.apply_change(&disable, &task()).unwrap();
    assert!(!plugin_path(&store.runtime(copy)).exists());
    let update = store
        .preview_change(copy, &package, ChangeKind::Update, &catalog)
        .unwrap();
    let lock = store.runtime(copy).join("lock.json");
    let before = fs::read(&lock).unwrap();
    let cache = data.path().join("cache/packages");
    let cache_backup = data.path().join("cache/packages_backup");
    fs::rename(&cache, &cache_backup).unwrap();
    fs::write(&cache, b"simulated storage failure").unwrap();
    assert_eq!(
        store.apply_change(&update, &task()),
        Err(AppError::DataUnavailable)
    );
    assert_eq!(fs::read(&lock).unwrap(), before);
    assert_eq!(
        fs::read(store.runtime(copy).join(settings)).unwrap(),
        b"copied settings"
    );
    assert_eq!(package_version(&store, copy), "1.13.0");
    assert!(
        !find(&store.snapshot(copy).unwrap(), &package)
            .unwrap()
            .enabled
    );
    fs::remove_file(&cache).unwrap();
    fs::rename(cache_backup, cache).unwrap();

    store.apply_change(&update, &task()).unwrap();
    assert_eq!(package_version(&store, source), "1.13.0");
    assert_eq!(package_version(&store, copy), "1.14.0");
    assert_eq!(
        fs::read(store.runtime(source).join(settings)).unwrap(),
        b"source settings"
    );
    assert_eq!(
        fs::read(store.runtime(copy).join(settings)).unwrap(),
        b"copied settings"
    );
    assert_eq!(
        store.apply_change(&update, &task()),
        Err(AppError::InstallPlanChanged)
    );
    assert!(
        !find(&store.snapshot(copy).unwrap(), &package)
            .unwrap()
            .enabled
    );
    assert!(!plugin_path(&store.runtime(copy)).exists());
    assert!(plugin_path(&store.runtime(source)).is_file());
    let enable = store
        .preview_change(copy, &package, ChangeKind::Enable, &catalog)
        .unwrap();
    store.apply_change(&enable, &task()).unwrap();
    assert!(plugin_path(&store.runtime(copy)).is_file());
    let remove = store
        .preview_change(copy, &package, ChangeKind::Remove, &catalog)
        .unwrap();
    store.apply_change(&remove, &task()).unwrap();
    assert!(!plugin_path(&store.runtime(copy)).exists());
    assert!(
        store
            .installed_mods(copy)
            .unwrap()
            .iter()
            .all(|item| item.loader)
    );
    assert_eq!(fs::read(untouched_file).unwrap(), b"owned by user");
    assert_eq!(
        fs::read(store.runtime(copy).join(settings)).unwrap(),
        b"copied settings"
    );
    assert_eq!(package_version(&store, source), "1.13.0");
}

#[test]
#[ignore = "launches the Windows Steam game for two isolated profiles"]
fn live_steam_switches_enabled_and_disabled_profiles() {
    let game = lcmm_steam::detect(None).unwrap();
    println!(
        "Steam build: {:?}; bootstrap: {:?}",
        game.build_id, game.vanilla_status
    );
    let data = tempfile::tempdir().unwrap();
    let store = Store::new(data.path().to_owned());
    let catalog = Catalog::new(data.path().join("cache/catalog"));
    let source = install_more_company(&store, &catalog, "1.14.0");
    let copy = Uuid::new_v4();
    store
        .duplicate_profile(source, copy, "停用版", &task())
        .unwrap();
    let package = request("notnotnotswipez", "MoreCompany", None);
    let disable = store
        .preview_change(copy, &package, ChangeKind::Disable, &catalog)
        .unwrap();
    store.apply_change(&disable, &task()).unwrap();
    for (id, enabled) in [(source, true), (copy, false)] {
        println!("Starting profile with MoreCompany enabled: {enabled}");
        let mut launch = task();
        launch.emit = Box::new(|progress| println!("Launch stage: {:?}", progress.stage));
        store.launch_modded(&game.directory, id, &launch).unwrap();
        let log = store.log(id).unwrap();
        println!(
            "Chainloader: {}; plugin attempts: {}; errors: {}; MoreCompany loaded: {}",
            log.chainloader_started,
            log.plugin_load_attempts,
            log.plugin_load_errors,
            log.more_company_loaded
        );
        assert!(log.chainloader_started);
        assert_eq!(log.more_company_loaded, enabled);
        assert_eq!(log.plugin_load_attempts, usize::from(enabled));
        assert_eq!(log.plugin_load_errors, 0);
    }
}
