use std::io::Cursor;

use super::*;

fn attachment(path: &str) -> Index {
    Index {
        schema: 1,
        mods: vec![Attachment {
            name: "Fixture".into(),
            files: vec![path.into()],
        }],
        recognized: Vec::new(),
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
fn archive_preserves_layout_and_fails_without_overwriting_existing_files() {
    let source = tempfile::tempdir().unwrap();
    let destination = tempfile::tempdir().unwrap();
    let relative = "BepInEx/patchers/Fixture/asset.bin";
    let bytes = b"synthetic binary\0fixture";
    fs::create_dir_all(source.path().join(relative).parent().unwrap()).unwrap();
    fs::write(source.path().join(relative), bytes).unwrap();
    let manifest = Manifest::new(Some(Version::loader().version));
    let index = attachment(relative);
    let mut file = tempfile::NamedTempFile::new().unwrap();
    write_archive(source.path(), &manifest, &index, file.as_file_mut()).unwrap();
    let (imported, snapshot) = read_archive(file.reopen().unwrap()).unwrap();
    fs::write(file.path(), "replaced after preview").unwrap();
    assert_eq!(imported, manifest);

    let cancelled = task();
    assert!(cancelled.control.request_cancel());
    assert!(matches!(
        snapshot.extract(destination.path(), &cancelled),
        Err(AppError::Cancelled)
    ));
    assert!(!destination.path().join(relative).exists());
    let mods = snapshot.extract(destination.path(), &task()).unwrap();
    assert_eq!(mods[0].files, [relative]);
    assert_eq!(fs::read(destination.path().join(relative)).unwrap(), bytes);
    assert_eq!(
        snapshot.extract(destination.path(), &task()),
        Err(AppError::PackageFileConflict)
    );
    assert_eq!(fs::read(destination.path().join(relative)).unwrap(), bytes);
}

#[test]
fn rejects_unsafe_duplicate_missing_and_undeclared_payloads() {
    let manifest = Manifest::new(Some(Version::loader().version));
    for name in [
        "BepInEx/plugins/../plugin.dll",
        "BepInEx/plugins/nul.dll",
        "BepInEx/config/private.cfg",
        "BepInEx/plugins/plugin.dll:stream",
        "BepInEx/core/plugin.dll",
    ] {
        assert_eq!(attachment(name).validate(&manifest), Err(INVALID));
    }
    let mut index = attachment("BepInEx/plugins/Mod.dll");
    index.mods[0].files.push("BepInEx/plugins/mod.DLL".into());
    assert_eq!(index.validate(&manifest), Err(INVALID));

    let index = attachment("BepInEx/plugins/Mod.dll");
    for payload in [None, Some("local/BepInEx/plugins/undeclared.dll")] {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default();
        zip.start_file(MANIFEST, options).unwrap();
        zip.write_all(&manifest.encode().unwrap()).unwrap();
        zip.start_file(INDEX, options).unwrap();
        zip.write_all(&serde_json::to_vec(&index).unwrap()).unwrap();
        if let Some(path) = payload {
            zip.start_file(path, options).unwrap();
            zip.write_all(b"synthetic").unwrap();
        }
        assert!(matches!(
            read_archive(zip.finish().unwrap().into_inner().as_slice()),
            Err(INVALID)
        ));
    }
}

#[test]
fn uses_verified_zip_dependencies_when_catalog_omits_them() {
    let signature = SIGNATURES
        .iter()
        .find(|item| item.version().name == "Lategame_Upgrades")
        .unwrap();
    let version = signature.version();
    let mut manifest = Manifest::new(Some(Version::loader().version));
    manifest.packages.push(export_package(
        version.clone(),
        signature.archive_sha256.into(),
        true,
        true,
    ));
    let index = Index {
        schema: 1,
        mods: Vec::new(),
        recognized: vec![version.full_name()],
    };
    let runtime = tempfile::tempdir().unwrap();
    let mut file = tempfile::NamedTempFile::new().unwrap();
    write_archive(runtime.path(), &manifest, &index, file.as_file_mut()).unwrap();
    let (manifest, bundle) = read_archive(file.reopen().unwrap()).unwrap();
    let plan = prepare_bundle(manifest, Some(bundle), |request| {
        Ok(Metadata {
            version: Version {
                namespace: request.namespace.clone(),
                name: request.name.clone(),
                version: request.version.clone().unwrap(),
            },
            dependencies: Vec::new(),
            size: 10,
        })
    })
    .unwrap();
    assert_eq!(plan.packages.len(), 2);
    assert_eq!(plan.packages[1].version, version);
    assert_eq!(plan.packages[1].dependencies, signature.dependencies);
    assert_eq!(
        plan.dependency_warnings.len(),
        signature.dependencies.len() - 1
    );
}
