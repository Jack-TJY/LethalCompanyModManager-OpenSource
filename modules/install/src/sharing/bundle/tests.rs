use std::io::Cursor;

use super::*;

#[test]
fn selected_tracks_and_translation_survive_sharing_without_a_local_install() {
    let source = tempfile::tempdir().unwrap();
    let root = source.path();
    let selected = "BepInEx/Custom Songs/Boombox Music/测试.ogg";
    let private = "BepInEx/Custom Songs/Boombox Music/private.wav";
    let owned = "BepInEx/Custom Songs/Boombox Music/managed.mp3";
    let translator = "BepInEx/plugins/GameTranslator.dll";
    let boombox = "BepInEx/plugins/CustomBoomboxTracks.dll";
    let text = "BepInEx/config/translations/zh-Hans/Normal-Translate.cfg";
    let library = "BepInEx/core/XUnity.Common.dll";
    let audio = "BepInEx/core/NAudio.dll";
    for path in [
        selected, private, owned, translator, boombox, text, library, audio,
    ] {
        put(root, path, b"fixture");
    }
    put(
        root,
        "BepInEx/config/GameTranslator.cfg",
        b"Language = zh-Hans",
    );
    put(
        root,
        "BepInEx/config/boombox.cfg",
        b"Use Default Songs = false",
    );
    let state = transaction::RuntimeState {
        packages: vec![InstalledPackage {
            version: Version::loader(),
            sha256: "a".repeat(64),
            files: vec![owned.into()],
            direct: true,
            enabled: true,
            declared_dependencies: vec![],
        }],
        local_mods: vec![LocalMod {
            name: "Local mods".into(),
            files: vec![translator.into(), boombox.into()],
            verified: None,
        }],
        ..Default::default()
    };
    let choices = song_choices(root, &state, &mut Vec::new()).unwrap();
    assert_eq!(choices, [private, selected]);
    let (mut manifest, mut index) = describe(root, state).unwrap();
    assert_eq!(index.schema, 2);
    assert!(!index.paths().any(song));
    add_settings(
        root,
        &mut manifest,
        &["GameTranslator.cfg".into(), "boombox.cfg".into()],
    )
    .unwrap();
    index.extras.push(selected.into());
    index.schema = schema(&index.extras);
    let mut file = tempfile::NamedTempFile::new().unwrap();
    write_archive(root, &manifest, &index, "测试", file.as_file_mut()).unwrap();
    let (settings, snapshot) = read_archive(file.reopen().unwrap()).unwrap();
    assert_eq!(settings.settings, manifest.settings);
    assert_eq!(snapshot.index.schema, 3);
    let local = crate::local_import::scan(root, false).unwrap();
    assert!(
        snapshot
            .missing_files(&local, &manifest)
            .unwrap()
            .is_empty()
    );
    drop(source);
    let receiver = tempfile::tempdir().unwrap();
    let mods = snapshot.extract(receiver.path(), &task()).unwrap();
    for path in [translator, boombox, text, library, audio, selected] {
        assert_eq!(fs::read(receiver.path().join(path)).unwrap(), b"fixture");
    }
    assert!(!receiver.path().join(private).exists());
    assert!(!receiver.path().join(owned).exists());
    assert_eq!(mods[0].files, [translator, boombox]);
}

#[test]
fn legacy_shares_offer_only_missing_files_for_identical_plugins() {
    let game = tempfile::tempdir().unwrap();
    let root = game.path();
    let translator = "BepInEx/plugins/GameTranslator.dll";
    let boombox = "BepInEx/plugins/CustomBoomboxTracks.dll";
    let song = "BepInEx/Custom Songs/Boombox Music/测试.MP3";
    let audio = "BepInEx/core/NAudio.Core.dll";
    let library = "BepInEx/core/XUnity.Common.dll";
    let text = "BepInEx/config/translations/zh-Hans/Normal-Translate.cfg";
    let cfg = "BepInEx/config/GameTranslator.cfg";
    for path in [
        translator,
        boombox,
        song,
        audio,
        library,
        text,
        cfg,
        "BepInEx/core/Other.dll",
        "BepInEx/config/private.cfg",
        "BepInEx/Custom Songs/Boombox Music/notes.txt",
        "BepInEx/Custom Songs/Other/sound.mp3",
    ] {
        put(root, path, b"synthetic fixture");
    }
    let mut manifest = Manifest::new(Some(Version::loader().version));
    manifest.settings.push(Setting {
        name: "gametranslator.cfg".into(),
        text: "sender".into(),
    });
    let mut index = attachment(translator);
    index.mods[0].files.push(boombox.into());
    let archive = |index: &Index| {
        let mut file = tempfile::NamedTempFile::new().unwrap();
        write_archive(root, &manifest, index, "test", file.as_file_mut()).unwrap();
        read_archive(file.reopen().unwrap()).unwrap().1
    };
    let old = archive(&index);
    let local = crate::local_import::scan(root, false).unwrap();
    assert_eq!(
        old.missing_files(&local, &manifest).unwrap(),
        [song, text, audio, library]
    );

    index.schema = 2;
    index.extras = vec![library.into(), text.into(), audio.into()];
    let new = archive(&index);
    assert_eq!(new.missing_files(&local, &manifest).unwrap(), [song]);
    put(root, boombox, b"different version");
    let changed = crate::local_import::scan(root, false).unwrap();
    assert_eq!(
        old.missing_files(&changed, &manifest).unwrap(),
        [text, library]
    );
    assert!(new.missing_files(&changed, &manifest).unwrap().is_empty());
    put(root, translator, b"different translator");
    let changed = crate::local_import::scan(root, false).unwrap();
    assert!(old.missing_files(&changed, &manifest).unwrap().is_empty());
}

fn attachment(path: &str) -> Index {
    Index {
        schema: 1,
        mods: vec![Attachment {
            name: "Fixture".into(),
            files: vec![path.into()],
        }],
        recognized: Vec::new(),
        extras: Vec::new(),
    }
}

fn put(root: &Path, path: &str, bytes: &[u8]) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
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
    write_archive(
        source.path(),
        &manifest,
        &index,
        "周末配置",
        file.as_file_mut(),
    )
    .unwrap();
    let (imported, snapshot) = read_archive(file.reopen().unwrap()).unwrap();
    fs::write(file.path(), "replaced after preview").unwrap();
    assert_eq!(imported, manifest);
    assert_eq!(snapshot.profile_name.as_deref(), Some("周末配置"));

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
        extras: Vec::new(),
    };
    let runtime = tempfile::tempdir().unwrap();
    let mut file = tempfile::NamedTempFile::new().unwrap();
    write_archive(
        runtime.path(),
        &manifest,
        &index,
        "test",
        file.as_file_mut(),
    )
    .unwrap();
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

#[test]
fn export_uses_the_current_profile_name_and_import_keeps_an_override() {
    let data = tempfile::tempdir().unwrap();
    let store = Store::new(data.path().to_owned());
    let catalog = Catalog::new(data.path().join("catalog"));
    let profile = store.create_profile("原名").unwrap();
    store.rename_profile(profile.id, " test ").unwrap();
    assert_eq!(
        store.rename_profile(profile.id, "\n "),
        Err(AppError::InvalidProfileName)
    );
    assert_eq!(store.profile_name(profile.id).unwrap(), "test");
    let archive = data.path().join("改过文件名.lcmm");
    store
        .export_shared_archive(profile.id, &[], &archive)
        .unwrap();
    let plan = store.preview_shared_file(&archive, &catalog).unwrap();
    assert_eq!(
        serde_json::to_value(&plan).unwrap()["suggestedName"],
        "test"
    );
    let target = Uuid::new_v4();
    store
        .import_shared(&plan, target, "接收方名称", &task())
        .unwrap();
    assert_eq!(store.profile_name(target).unwrap(), "接收方名称");
    assert_eq!(store.profile_name(profile.id).unwrap(), "test");
}

#[test]
fn legacy_archives_and_invalid_name_comments_leave_the_default_to_the_caller() {
    let manifest = Manifest::new(None);
    let index = Index {
        schema: 1,
        mods: Vec::new(),
        recognized: Vec::new(),
        extras: Vec::new(),
    };
    for comment in ["", "Other ZIP comment", "LCMM profile name: not\nvalid"] {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        zip.set_comment(comment).unwrap();
        let options = SimpleFileOptions::default();
        zip.start_file(MANIFEST, options).unwrap();
        zip.write_all(&manifest.encode().unwrap()).unwrap();
        zip.start_file(INDEX, options).unwrap();
        zip.write_all(&serde_json::to_vec(&index).unwrap()).unwrap();
        let (imported, snapshot) =
            read_archive(zip.finish().unwrap().into_inner().as_slice()).unwrap();
        assert_eq!(imported, manifest);
        assert_eq!(snapshot.profile_name, None);
    }
}

#[test]
fn shares_added_libraries_and_translations_and_lists_what_stays_behind() {
    let source = tempfile::tempdir().unwrap();
    let root = source.path();
    let library = "BepInEx/core/XUnity.Common.dll";
    let text = "BepInEx/config/translations/zh-Hans/Normal-Translate.cfg";
    let font = "BepInEx/config/FontPatcher/zh/03 cn";
    let plugin = "BepInEx/plugins/GameTranslator.dll";
    for path in [library, text, font, plugin] {
        put(root, path, path.as_bytes());
    }
    put(root, "BepInEx/core/BepInEx.dll", b"loader");
    put(root, "BepInEx/core/Packaged.dll", b"package");
    put(
        root,
        "BepInEx/config/GameTranslator.cfg",
        b"Language = zh-Hans",
    );
    put(root, "BepInEx/config/private.cfg", b"private");
    put(root, "BepInEx/config/controls/keys.json", b"{}");
    put(root, "BepInEx/Custom Songs/Boombox Music/song.mp3", b"song");
    put(root, "BepInEx/cache/entry", b"cache");
    let loader = InstalledPackage {
        version: Version::loader(),
        sha256: "a".repeat(64),
        files: vec![
            "BepInEx/core/BepInEx.dll".into(),
            "BepInEx/core/packaged.DLL".into(),
        ],
        direct: true,
        enabled: true,
        declared_dependencies: Vec::new(),
    };
    let local = LocalMod {
        name: "GameTranslator.dll".into(),
        files: vec![plugin.into()],
        verified: None,
    };
    let state = transaction::RuntimeState {
        packages: vec![loader],
        local_mods: vec![local],
        ..Default::default()
    };

    let choices = song_choices(root, &state, &mut Vec::new()).unwrap();
    assert_eq!(choices, ["BepInEx/Custom Songs/Boombox Music/song.mp3"]);
    let (manifest, index) = describe(root, state).unwrap();
    assert_eq!(index.schema, 2);
    assert_eq!(index.extras, [library, text, font]);
    assert_eq!(
        index.translation_settings().collect::<Vec<_>>(),
        ["GameTranslator.cfg", "lekakid.lcfontpatcher.cfg"]
    );
    assert_eq!(left_out(root).unwrap(), ["BepInEx/config/controls"]);

    let mut file = tempfile::NamedTempFile::new().unwrap();
    write_archive(root, &manifest, &index, "汉化", file.as_file_mut()).unwrap();
    let (_, snapshot) = read_archive(file.reopen().unwrap()).unwrap();
    let destination = tempfile::tempdir().unwrap();
    // The recipient's packages may already have written these files.
    put(destination.path(), library, b"packaged library");
    put(destination.path(), text, b"packaged translation");
    let mods = snapshot.extract(destination.path(), &task()).unwrap();
    let read = |path: &str| fs::read(destination.path().join(path)).unwrap();
    assert_eq!(read(library), b"packaged library");
    for path in [text, font, plugin] {
        assert_eq!(read(path), path.as_bytes());
    }
    // A profile stays usable when its owner later removes a library or font.
    assert_eq!(mods.len(), 1);
    assert_eq!(mods[0].files, [plugin]);
}

#[test]
fn archives_without_extra_files_keep_the_schema_older_versions_read() {
    let json = serde_json::to_value(attachment("BepInEx/plugins/Mod.dll")).unwrap();
    assert_eq!(json["schema"], 1);
    assert!(json.get("extras").is_none());
}

#[test]
fn rejects_unsafe_extra_files() {
    let manifest = Manifest::new(Some(Version::loader().version));
    let with = |schema, extras: &[&str]| Index {
        schema,
        mods: Vec::new(),
        recognized: Vec::new(),
        extras: extras.iter().map(|&path| path.into()).collect(),
    };
    let library = "BepInEx/core/XUnity.Common.dll";
    assert!(with(2, &[library]).validate(&manifest).is_ok());
    let song = "BepInEx/Custom Songs/Boombox Music/track.mp3";
    assert!(with(3, &[library, song]).validate(&manifest).is_ok());
    assert_eq!(with(2, &[song]).validate(&manifest), Err(INVALID));
    assert_eq!(with(3, &[library]).validate(&manifest), Err(INVALID));
    for unsafe_song in [
        "BepInEx/Custom Songs/Boombox Music/track.dll",
        "BepInEx/Custom Songs/Boombox Music/../escape.mp3",
        "BepInEx/Custom Songs/Boombox Music/track.mp3:secret.wav",
        "BepInEx/Custom Songs/Other/track.mp3",
    ] {
        assert_eq!(
            with(3, &[song, unsafe_song]).validate(&manifest),
            Err(INVALID)
        );
    }
    assert_eq!(with(1, &[library]).validate(&manifest), Err(INVALID));
    assert_eq!(with(2, &[]).validate(&manifest), Err(INVALID));
    assert_eq!(
        with(2, &[library]).validate(&Manifest::new(None)),
        Err(INVALID)
    );
    for path in [
        "BepInEx/core/bepinex.PRELOADER.dll",
        "BepInEx/core/../plugins/Mod.dll",
        "BepInEx/config/private.cfg",
        "BepInEx/config/translations/../private.cfg",
        "BepInEx/Custom Songs/song.mp3",
        "BepInEx/plugins/Mod.dll",
    ] {
        assert_eq!(with(2, &[path]).validate(&manifest), Err(INVALID), "{path}");
    }
    let twice = with(2, &[library, "BepInEx/core/xunity.common.DLL"]);
    assert_eq!(twice.validate(&manifest), Err(INVALID));
}
