use lcmm_catalog::Dependency;

use super::*;
use crate::local_import::LocalMod;
use crate::packages::PACKAGES;

fn package(name: &str, enabled: bool) -> Package {
    export_package(
        Version {
            namespace: "Fixture".into(),
            name: name.into(),
            version: "1.0.0".into(),
        },
        "a".repeat(64),
        true,
        enabled,
    )
}

fn lookup(request: &lcmm_catalog::PackageRef) -> Result<Metadata, AppError> {
    if request.name == "Unavailable" {
        return Err(AppError::CatalogNotFound);
    }
    let dependencies = if request.name == "Main" {
        vec![Dependency {
            namespace: "Fixture".into(),
            name: "Helper".into(),
            version_number: "1.0.0".into(),
            is_unavailable: false,
        }]
    } else {
        Vec::new()
    };
    Ok(Metadata {
        version: Version {
            namespace: request.namespace.clone(),
            name: request.name.clone(),
            version: request.version.clone().unwrap(),
        },
        dependencies,
        size: 1024,
    })
}

#[test]
fn exact_lock_keeps_disabled_packages_and_reports_missing_or_disabled_dependencies() {
    let mut manifest = Manifest::new(Some(Version::loader().version));
    manifest.packages = vec![package("Main", true), package("Helper", false)];
    let failure = prepare(manifest.clone(), lookup).err().unwrap();
    assert_eq!(failure.code, AppError::DependencyDisabled);
    assert_eq!(failure.package.as_deref(), Some("Fixture-Helper-1.0.0"));
    manifest.packages[0].enabled = false;
    let plan = prepare(manifest.clone(), lookup).unwrap();
    assert_eq!(plan.download_bytes, 3072);
    assert_eq!(
        plan.packages
            .iter()
            .filter(|package| !package.enabled)
            .count(),
        2
    );

    manifest.packages.pop();
    let failure = prepare(manifest.clone(), lookup).err().unwrap();
    assert_eq!(failure.code, AppError::DependencyMissing);
    assert_eq!(failure.package.as_deref(), Some("Fixture-Helper-1.0.0"));
    manifest.packages = vec![package("Unavailable", true)];
    let failure = prepare(manifest, lookup).err().unwrap();
    assert_eq!(failure.code, AppError::DependencyMissing);
    assert_eq!(
        failure.package.as_deref(),
        Some("Fixture-Unavailable-1.0.0")
    );
}

#[test]
fn rejects_unsafe_settings_and_can_import_an_empty_profile_offline() {
    let mut manifest = Manifest::new(Some(Version::loader().version));
    for name in [
        "../other.cfg",
        "BepInEx.cfg",
        "folder/settings.cfg",
        "settings.cfg:alt",
        "CON.cfg",
        "code.dll",
    ] {
        manifest.settings = vec![Setting {
            name: name.into(),
            text: "synthetic".into(),
        }];
        assert_eq!(
            prepare(manifest.clone(), |_| unreachable!())
                .err()
                .unwrap()
                .code,
            AppError::ShareInvalid
        );
    }
    let manifest = Manifest::new(None);
    let text = manifest.encode().unwrap();
    let decoded = Manifest::decode(std::str::from_utf8(&text).unwrap()).unwrap();
    let plan = prepare(decoded, |_| unreachable!()).unwrap();
    assert!(plan.packages.is_empty());
}

#[test]
fn verified_local_versions_without_exact_dependencies_stay_manual_on_export() {
    let loader = PACKAGES[0];
    let state = transaction::RuntimeState {
        packages: vec![InstalledPackage {
            version: loader.version(),
            sha256: loader.sha256.into(),
            files: Vec::new(),
            direct: false,
            enabled: true,
            declared_dependencies: Vec::new(),
        }],
        local_mods: SIGNATURES
            .iter()
            .filter_map(|signature| {
                let version = signature.version();
                matches!(
                    version.name.as_str(),
                    "GamblingMachineAtTheCompanyFork" | "Lategame_Upgrades"
                )
                .then(|| LocalMod {
                    name: "local name".into(),
                    files: vec!["BepInEx/plugins/fixture.dll".into()],
                    verified: Some(version),
                })
            })
            .collect(),
        ..Default::default()
    };
    let manifest = export_manifest(state).unwrap();
    assert_eq!(manifest.packages.len(), 1);
    assert_eq!(manifest.packages[0].name, "GamblingMachineAtTheCompanyFork");
    assert_eq!(manifest.manual_mods, ["Lategame_Upgrades"]);
}

#[test]
#[ignore = "rebuilds a locked profile in a second clean data directory with the real Thunderstore catalog"]
fn live_rebuilds_a_profile_in_a_clean_data_directory() {
    use crate::manage::ChangeKind;

    let source = tempfile::tempdir().unwrap();
    let target = tempfile::tempdir().unwrap();
    let source = Store::new(source.path().to_owned());
    let target = Store::new(target.path().to_owned());
    let source_catalog = Catalog::new(source.root.join("cache/catalog"));
    let target_catalog = Catalog::new(target.root.join("cache/catalog"));
    let task = || TaskCtx {
        id: Uuid::new_v4(),
        control: Default::default(),
        emit: Box::new(|_| {}),
    };
    let profile = source.create_profile("原始测试配置").unwrap();
    let version = PACKAGES[1].version();
    let package = version.clone().into();
    let detail = source_catalog.detail(&package, false).unwrap().data;
    let plan = source
        .preview_resolved(profile.id, detail, &source_catalog)
        .unwrap();
    source.apply_resolved(&plan, &task()).unwrap();
    let disable = source
        .preview_change(profile.id, &package, ChangeKind::Disable, &source_catalog)
        .unwrap();
    source.apply_change(&disable, &task()).unwrap();
    let config = source.runtime(profile.id).join("BepInEx/config");
    fs::create_dir_all(&config).unwrap();
    fs::write(config.join("fixture.cfg"), "synthetic setting").unwrap();
    let runtime = source.runtime(profile.id);
    let local_path = "BepInEx/plugins/Fixture/local.dat";
    let local_output = runtime.join(local_path);
    fs::create_dir_all(local_output.parent().unwrap()).unwrap();
    fs::write(local_output, "synthetic local mod").unwrap();
    let state = transaction::state(&runtime).unwrap();
    transaction::write_lock(
        &runtime,
        state.packages,
        vec![LocalMod {
            name: "Fixture local mod".into(),
            files: vec![local_path.into()],
            verified: None,
        }],
        Uuid::new_v4(),
    )
    .unwrap();

    let standard = source.export_shared(profile.id, &[]).unwrap();
    let standard = std::str::from_utf8(&standard).unwrap();
    assert!(!standard.contains("synthetic setting"));
    assert!(!standard.contains("原始测试配置"));
    assert!(!standard.contains("\"settings\""));
    assert!(
        source
            .preview_shared_export(profile.id)
            .unwrap()
            .settings
            .contains(&"fixture.cfg".into())
    );
    let shared = source
        .export_shared(profile.id, &["fixture.cfg".into()])
        .unwrap();
    let archive = tempfile::tempdir().unwrap();
    let path = archive.path().join("fixture.lcmm");
    source
        .export_shared_archive(profile.id, &["fixture.cfg".into()], &path)
        .unwrap();
    assert!(!target.root.join("cache").exists());
    let legacy = target
        .preview_shared_import(std::str::from_utf8(&shared).unwrap(), &target_catalog)
        .unwrap();
    assert_eq!(legacy.manifest.manual_mods, ["Fixture local mod"]);
    assert!(legacy.bundled.is_empty());
    let pending = target.preview_shared_file(&path, &target_catalog).unwrap();
    assert!(pending.manifest.manual_mods.is_empty());
    assert_eq!(pending.bundled, ["Fixture local mod"]);
    let new_id = Uuid::new_v4();
    let control = task();
    assert!(control.control.request_cancel());
    assert_eq!(
        target.import_shared(&pending, new_id, "重建测试配置", &control),
        Err(AppError::Cancelled)
    );
    assert!(target.list_profiles().unwrap().is_empty());
    target
        .import_shared(&pending, new_id, "重建测试配置", &task())
        .unwrap();
    assert!(target.profile(new_id).unwrap().installed);
    assert_eq!(
        fs::read_to_string(target.runtime(new_id).join(local_path)).unwrap(),
        "synthetic local mod"
    );
    let rebuilt = target
        .export_shared(new_id, &["fixture.cfg".into()])
        .unwrap();
    assert_eq!(shared, rebuilt);
    assert!(target.root.join("cache/packages").is_dir());
}
