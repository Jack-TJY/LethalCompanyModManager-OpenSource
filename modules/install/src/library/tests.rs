use super::*;

fn task() -> TaskCtx {
    TaskCtx {
        id: Uuid::new_v4(),
        control: Default::default(),
        emit: Box::new(|_| {}),
    }
}

fn package(number: &str) -> Version {
    Version::parse(&format!("Fixture-Shared-{number}")).unwrap()
}

fn archive(cache: &Path, version: &Version, digest: &str, contents: &[u8]) -> String {
    let id = archive_key(version, digest);
    fs::write(cache.join(format!("{id}.zip")), contents).unwrap();
    id
}

fn lock_ref(store: &Store, id: Uuid, version: &Version, digest: &str) {
    let runtime = store.runtime(id);
    fs::create_dir_all(&runtime).unwrap();
    write_json(&runtime.join("lock.json"), &serde_json::json!({
        "schema": 4, "source": "thunderstore", "revision": "fixture",
        "packages": [ { "namespace": version.namespace, "name": version.name, "version": version.version, "sha256": digest, "enabled": false } ],
        "localMods": [ { "name": "Unverified", "files": ["BepInEx/plugins/local.dll"], "verified": null } ]
    })).unwrap();
}

#[test]
fn lists_legacy_and_current_archives_and_protects_current_references() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::new(temp.path().to_owned());
    let one = store.create_profile("First").unwrap().id;
    let two = store.create_profile("Second").unwrap().id;
    let cache = package_cache(&store.root, true).unwrap();
    let first = package("1.0.0");
    let second = package("2.0.0");
    let digest = "a".repeat(64);
    let first_id = archive(&cache, &first, &digest, b"legacy zip placeholder");
    let second_id = archive(&cache, &second, &digest, b"new zip placeholder");
    remember(&cache, &second, &digest).unwrap();
    lock_ref(&store, one, &first, &digest);
    lock_ref(&store, two, &first, &digest);
    let unidentified = archive(&cache, &package("3.0.0"), &digest, b"unknown legacy zip");
    fs::write(cache.join("foreign.zip"), b"outside library").unwrap();

    let library = store.list_shared_library().unwrap();
    assert!(library.can_remove);
    assert_eq!(library.unknown_archives, 1);
    assert_eq!(library.entries[0].version, second);
    assert!(library.entries[0].profiles.is_empty());
    assert_eq!(library.entries[1].version, first);
    assert_eq!(
        library.entries[1]
            .profiles
            .iter()
            .map(|profile| profile.id)
            .collect::<Vec<_>>(),
        [one, two]
    );
    assert_eq!(
        store.remove_shared_package(&first_id),
        Err(AppError::LibraryPackageInUse)
    );
    assert_eq!(
        store.remove_shared_package(&first_id.to_ascii_uppercase()),
        Err(AppError::LibraryPackageInUse)
    );
    assert_eq!(
        store.remove_shared_package(&unidentified),
        Err(AppError::LibraryPackageNotFound)
    );
    assert_eq!(
        store.remove_shared_package("../foreign"),
        Err(AppError::LibraryPackageNotFound)
    );
    let lease = store.lock().unwrap();
    assert_eq!(
        store.remove_shared_package(&second_id),
        Err(AppError::OperationBusy)
    );
    drop(lease);
    store.remove_shared_package(&second_id).unwrap();
    assert!(!cache.join(format!("{second_id}.zip")).exists());
    assert!(!cache.join(format!("{second_id}.json")).exists());
    assert!(cache.join("foreign.zip").is_file());
    assert!(cache.join(format!("{first_id}.zip")).is_file());
    assert!(store.runtime(two).join("lock.json").is_file());
}

#[test]
fn disables_cleanup_when_references_cannot_be_verified() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::new(temp.path().to_owned());
    let profile = store.create_profile("Fixture").unwrap().id;
    let cache = package_cache(&store.root, true).unwrap();
    let version = package("1.0.0");
    let digest = "b".repeat(64);
    let id = archive(&cache, &version, &digest, b"archive");
    remember(&cache, &version, &digest).unwrap();
    fs::create_dir_all(store.runtime(profile)).unwrap();
    fs::write(store.runtime(profile).join("lock.json"), b"damaged").unwrap();
    let library = store.list_shared_library().unwrap();
    assert!(!library.can_remove);
    assert_eq!(library.entries.len(), 1);
    assert_eq!(
        store.remove_shared_package(&id),
        Err(AppError::ProfileIncomplete)
    );
    assert!(cache.join(format!("{id}.zip")).is_file());
    lock_ref(&store, profile, &version, &digest);
    fs::create_dir(store.runtime(profile).with_file_name(transaction::ROLLBACK)).unwrap();
    assert_eq!(
        store.remove_shared_package(&id),
        Err(AppError::InstallRecoveryPending)
    );
}

#[test]
fn startup_trims_only_unreferenced_cache_and_leaves_foreign_files() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::new(temp.path().to_owned());
    let cache = package_cache(&store.root, true).unwrap();
    let one = store.create_profile("First").unwrap().id;
    let first = package("1.0.0");
    let second = package("2.0.0");
    let digest = "c".repeat(64);
    lock_ref(&store, one, &first, &digest);
    let held = archive(&cache, &first, &digest, b"cache retained");
    let unused = archive(&cache, &second, &digest, b"unused");
    remember(&cache, &second, &digest).unwrap();
    let unknown = archive(&cache, &package("3.0.0"), &digest, b"unidentified");
    let foreign_record = cache.join(format!("{unknown}.json"));
    fs::write(&foreign_record, b"not a library record").unwrap();
    remember(&cache, &package("3.0.0"), &digest).unwrap();
    fs::write(cache.join("foreign.zip"), b"foreign").unwrap();
    store.trim_to(0).unwrap();
    assert!(cache.join(format!("{held}.zip")).is_file());
    assert!(!cache.join(format!("{unused}.zip")).exists());
    assert!(cache.join(format!("{unknown}.zip")).is_file());
    assert_eq!(fs::read(foreign_record).unwrap(), b"not a library record");
    assert!(cache.join("foreign.zip").is_file());
}

#[test]
fn library_preview_rejects_mismatched_or_malformed_archive_ids_before_lookup() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::new(temp.path().to_owned());
    let id = store.create_profile("Fixture").unwrap().id;
    let catalog = Catalog::new(temp.path().join("unused"));
    let request = package("1.0.0").into();
    let other = archive_key(&package("1.1.0"), &"a".repeat(64));
    for invalid in ["../", &other] {
        let err = store
            .preview_library_install(id, &request, invalid, &catalog)
            .unwrap_err();
        assert_eq!(err.code, AppError::LibraryPackageNotFound);
    }
    assert!(!temp.path().join("unused").exists());
}

#[test]
#[ignore = "downloads two real packages to a temporary directory without launching Steam"]
fn live_library_install_into_empty_profile_without_catalog() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::new(temp.path().to_owned());
    let first = store.create_profile("First").unwrap().id;
    store.install(first, PREVIEW_REVISION, &task()).unwrap();
    let second = store.create_profile("Second").unwrap().id;
    let catalog = Catalog::new(temp.path().join("unused"));
    let package = packages::PACKAGES[1];
    let key = archive_key(&package.version(), package.sha256);
    let plan = store
        .preview_library_install(second, &package.version().into(), &key, &catalog)
        .unwrap();
    assert_eq!(plan.library_digest.as_deref(), Some(package.sha256));
    assert_eq!(plan.download_bytes, 0);
    let mut offline = task();
    offline.emit =
        Box::new(|event| assert!(!matches!(event.stage, lcmm_common::Stage::Downloading)));
    store.apply_resolved(&plan, &offline).unwrap();
    assert!(!temp.path().join("unused").exists());
    let library = store.list_shared_library().unwrap();
    assert_eq!(library.entries.len(), 2);
    assert!(
        library
            .entries
            .iter()
            .all(|entry| entry.profiles.len() == 2)
    );
    assert_eq!(
        store.remove_shared_package(&key),
        Err(AppError::LibraryPackageInUse)
    );
}

#[cfg(windows)]
#[test]
#[ignore = "installs real Thunderstore packages, shares an isolated profile and launches the Steam version"]
fn live_shared_library_rebuilds_and_launches_another_profile_after_deletion() {
    use lcmm_common::Stage;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    let steam = lcmm_steam::detect(None).unwrap();
    let temp = tempfile::tempdir().unwrap();
    let store = Store::new(temp.path().to_owned());
    let catalog = Catalog::new(temp.path().join("library-catalog"));
    let source = store.create_profile("共享模组源").unwrap().id;
    let detail = catalog
        .resolve_link(
            "https://thunderstore.io/c/lethal-company/p/notnotnotswipez/MoreCompany/v/1.14.0/",
            false,
        )
        .unwrap()
        .data;
    let plan = store.preview_resolved(source, detail, &catalog).unwrap();
    store.apply_resolved(&plan, &task()).unwrap();
    let source_cfg = store.runtime(source).join("BepInEx/config");
    fs::create_dir_all(&source_cfg).unwrap();
    fs::write(
        source_cfg.join("fixture.cfg"),
        "[General]\nValue = source\n",
    )
    .unwrap();
    let raw = String::from_utf8(store.export_shared(source, &[]).unwrap()).unwrap();
    let target = Uuid::new_v4();
    let new_catalog_path = temp.path().join("unused-catalog");
    let cache_only = Catalog::new(new_catalog_path.clone());
    let plan = store.preview_shared_import(&raw, &cache_only).unwrap();
    assert!(!new_catalog_path.exists());
    let downloads = Arc::new(AtomicUsize::new(0));
    let counter = downloads.clone();
    let mut reuse = task();
    reuse.emit = Box::new(move |progress| {
        if matches!(progress.stage, Stage::Downloading) {
            counter.fetch_add(1, Ordering::Relaxed);
        }
    });
    store
        .import_shared(&plan, target, "共享模组目标", &reuse)
        .unwrap();
    assert_eq!(downloads.load(Ordering::Relaxed), 0);
    assert!(
        !store
            .runtime(target)
            .join("BepInEx/config/fixture.cfg")
            .exists()
    );
    let library = store.list_shared_library().unwrap();
    let entry = library
        .entries
        .iter()
        .find(|entry| entry.version.name == "MoreCompany")
        .unwrap();
    assert_eq!(entry.profiles.len(), 2);
    assert_eq!(
        store.remove_shared_package(&entry.id),
        Err(AppError::LibraryPackageInUse)
    );
    store.delete_profile(source, &task()).unwrap();
    let library = store.list_shared_library().unwrap();
    let survivor = library
        .entries
        .iter()
        .find(|arch| arch.id == entry.id)
        .unwrap();
    assert_eq!(survivor.profiles.len(), 1);
    assert_eq!(survivor.profiles[0].id, target);
    let mut launch = task();
    launch.emit = Box::new(|progress| println!("Stage: {:?}", progress.stage));
    println!(
        "Starting Steam build {:?} with the remaining profile",
        steam.build_id
    );
    store
        .launch_modded(&steam.directory, target, &launch)
        .unwrap();
    assert!(store.log(target).unwrap().more_company_loaded);
    store.delete_profile(target, &task()).unwrap();
    store.remove_shared_package(&entry.id).unwrap();
}
