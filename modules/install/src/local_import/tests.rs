use super::*;
use crate::packages::PACKAGES;

fn put(root: &Path, path: &str, bytes: &[u8]) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

#[test]
fn scans_only_supported_layout_and_distinguishes_declared_versions() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    assert!(scan(root, false).unwrap().items.is_empty());
    put(root, "BepInEx/plugins/Example/Example.dll", b"example");
    put(
        root,
        "BepInEx/plugins/Example/manifest.json",
        br#"{
      "name":"Example","version_number":"1.2.3",
      "dependencies":["BepInEx-BepInExPack-5.4.2100","Team-Missing-2.0.0"]
    }"#,
    );
    put(root, "BepInEx/patchers/Patch.dll", b"patch");
    put(root, "BepInEx/config/example.cfg", b"settings");
    put(root, "BepInEx/config/BepInEx.cfg", b"loader settings");
    put(root, "BepInEx/core/External.dll", b"core");
    put(root, "BepInEx/cache/entry", b"cache");

    let plan = scan(root, true).unwrap();
    assert!(plan.unsupported_loader);
    assert_eq!(plan.items.len(), 4);
    let example = plan
        .items
        .iter()
        .find(|item| item.item.name == "Example")
        .unwrap();
    assert_eq!(example.declared.as_ref().unwrap().version_number, "1.2.3");
    assert!(example.item.verified.is_none());
    assert_eq!(example.unresolved_dependencies, ["Team-Missing-2.0.0"]);
    assert!(!plan.fingerprints.contains_key("BepInEx/config/BepInEx.cfg"));
    assert!(!valid_import_file("BepInEx/plugins/../../settings.json"));
    assert!(!valid_import_file("BepInEx/plugins/unsafe.dll:stream"));
}

#[test]
fn scans_added_core_libraries_and_songs_and_lists_what_stays_behind() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    put(root, "BepInEx/plugins/GameTranslator.dll", b"plugin");
    put(root, "BepInEx/core/BepInEx.dll", b"loader");
    put(root, "BepInEx/core/0harmony.DLL", b"loader");
    put(root, "BepInEx/core/XUnity.Common.dll", b"library");
    put(root, "BepInEx/core/Bobbie-NAudio/NAudio.dll", b"library");
    put(
        root,
        "BepInEx/Custom Songs/Boombox Music/让风告诉你.mp3",
        b"song",
    );
    put(root, "BepInEx/cache/entry", b"cache");
    put(root, "BepInEx/lcmm/navigator-bridge.json", b"{}");
    put(root, "BepInEx/LogOutput.log", b"log");
    put(root, "BepInEx/LogOutput.log.1", b"log");
    put(root, "BepInEx/monomod/Patch.mm.dll", b"patch");
    put(root, "BepInEx/notes.txt", b"notes");

    let plan = scan(root, false).unwrap();
    let paths: Vec<_> = plan.items.iter().map(|item| item.path.as_str()).collect();
    assert_eq!(
        paths,
        [
            "BepInEx/Custom Songs/Boombox Music",
            "BepInEx/core/Bobbie-NAudio",
            "BepInEx/core/XUnity.Common.dll",
            "BepInEx/plugins/GameTranslator.dll",
        ]
    );
    assert!(plan.issues.is_empty());
    assert_eq!(
        plan.left_out.iter().map(String::as_str).collect::<Vec<_>>(),
        ["BepInEx/monomod", "BepInEx/notes.txt"]
    );
}

#[test]
fn repair_matches_plugin_bytes_across_layouts_and_respects_the_current_playlist() {
    let source = tempfile::tempdir().unwrap();
    let profile = tempfile::tempdir().unwrap();
    let plugin = "BepInEx/plugins/Author-Mod/CustomBoomboxTracks.dll";
    let translator = "BepInEx/plugins/GameTranslator.dll";
    let lib = "BepInEx/core/XUnity.Common.dll";
    let song = "BepInEx/Custom Songs/Boombox Music/test.mp3";
    let setting = "BepInEx/config/GameTranslator.cfg";
    put(
        source.path(),
        "BepInEx/plugins/CustomBoomboxTracks.dll",
        b"plugin",
    );
    for path in [translator, lib, song, setting] {
        put(source.path(), path, b"source");
    }
    put(profile.path(), translator, b"source");
    put(profile.path(), plugin, b"plugin");
    put(profile.path(), setting, b"preserve");
    let local = scan(source.path(), false).unwrap();
    let mut state = transaction::RuntimeState {
        baseline: Some("test".into()),
        local_mods: vec![LocalMod {
            name: "fixture".into(),
            files: vec![plugin.into(), translator.into()],
            verified: None,
        }],
        ..Default::default()
    };
    assert_eq!(
        support::missing(profile.path(), &local, &state).unwrap(),
        [song, lib]
    );
    put(
        profile.path(),
        "BepInEx/Custom Songs/Boombox Music/mine.wav",
        b"existing",
    );
    assert_eq!(
        support::missing(profile.path(), &local, &state).unwrap(),
        [song, lib]
    );
    put(profile.path(), song, b"existing version");
    assert_eq!(
        support::missing(profile.path(), &local, &state).unwrap(),
        [lib]
    );
    put(profile.path(), translator, b"other build");
    assert!(
        support::missing(profile.path(), &local, &state)
            .unwrap()
            .is_empty()
    );
    state.local_mods.clear();
    assert!(
        support::missing(profile.path(), &local, &state)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn share_supplement_keeps_existing_files_and_rechecks_the_preview() {
    let game = tempfile::tempdir().unwrap();
    let stage = tempfile::tempdir().unwrap();
    let config = "BepInEx/config/GameTranslator.cfg";
    let song = "BepInEx/Custom Songs/Boombox Music/test.mp3";
    put(game.path(), config, b"local");
    put(game.path(), song, b"fixture");
    put(stage.path(), config, b"shared");
    let plan = scan(game.path(), false).unwrap();
    let task = TaskCtx {
        id: Uuid::new_v4(),
        control: Default::default(),
        emit: Box::new(|_| {}),
    };
    let files = [config.into(), song.into()];
    plan.copy_missing_files(&files, stage.path(), &task)
        .unwrap();
    assert_eq!(fs::read(stage.path().join(config)).unwrap(), b"shared");
    assert_eq!(fs::read(stage.path().join(song)).unwrap(), b"fixture");

    let fresh = tempfile::tempdir().unwrap();
    put(game.path(), song, b"changed");
    assert_eq!(
        plan.copy_missing_files(&files, fresh.path(), &task),
        Err(AppError::LocalImportChanged)
    );
    assert!(task.control.request_cancel());
    assert_eq!(
        plan.copy_missing_files(&files, stage.path(), &task),
        Err(AppError::Cancelled)
    );
}

#[test]
fn copies_core_libraries_and_songs_without_recording_them() {
    let game = tempfile::tempdir().unwrap();
    let runtime = tempfile::tempdir().unwrap();
    let plugin = "BepInEx/plugins/GameTranslator.dll";
    let library = "BepInEx/core/XUnity.Common.dll";
    let loader = "BepInEx/core/NewLoaderFile.dll";
    let song = "BepInEx/Custom Songs/Boombox Music/让风告诉你.mp3";
    for path in [plugin, library, loader, song] {
        put(game.path(), path, path.as_bytes());
    }
    put(runtime.path(), loader, b"verified loader");
    let plan = scan(game.path(), false).unwrap();
    let items: Vec<_> = plan.items.iter().collect();
    assert_eq!(items.len(), 4);

    let task = TaskCtx {
        id: Uuid::new_v4(),
        control: Default::default(),
        emit: Box::new(|_| {}),
    };
    let recorded = copy_items(&plan, &items, &[loader.into()], runtime.path(), &task).unwrap();

    for path in [plugin, library, song] {
        assert_eq!(
            fs::read(runtime.path().join(path)).unwrap(),
            path.as_bytes()
        );
    }
    assert_eq!(
        fs::read(runtime.path().join(loader)).unwrap(),
        b"verified loader"
    );
    // Deleting a song later must not make the profile incomplete.
    let files: Vec<_> = recorded.iter().flat_map(|item| &item.files).collect();
    assert_eq!(files, [plugin]);
}

#[test]
fn a_library_in_both_core_and_plugins_is_not_a_duplicate_plugin() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    put(root, "BepInEx/core/NAudio.dll", b"library");
    put(root, "BepInEx/plugins/Example/NAudio.dll", b"library");
    let plan = scan(root, false).unwrap();
    assert_eq!(plan.items.len(), 2);
    assert!(plan.items.iter().all(|item| !item.duplicate_binary));
}

#[test]
fn identifies_duplicate_binaries_across_items_and_file_content_changes() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    put(root, "BepInEx/plugins/first/Shared.dll", b"shared");
    put(root, "BepInEx/plugins/second/Shared.dll", b"shared");
    let plan = scan(root, false).unwrap();
    assert!(plan.items.iter().all(|item| item.duplicate_binary));
    assert!(duplicate_binaries(plan.items.iter().take(1), &plan.fingerprints).is_empty());
    put(root, "BepInEx/plugins/second/Shared.dll", b"edited");
    let changed = scan(root, false).unwrap();
    assert_ne!(plan.fingerprints, changed.fingerprints);
    assert!(changed.items.iter().all(|item| !item.duplicate_binary));
}

#[test]
fn official_match_checks_every_payload_file_and_the_loader_section() {
    let signature = SIGNATURES
        .iter()
        .find(|item| {
            item.matches_identity(&Version {
                namespace: "Kaza".into(),
                name: "GamblingMachineAtTheCompanyFork".into(),
                version: "1.3.0".into(),
            })
        })
        .unwrap();
    let dll = "BepInEx/plugins/renamed/GamblersMod.dll";
    let bundle = "BepInEx/plugins/renamed/gamblingmachinebundle";
    let payload = |path: &str| {
        Ok(if path == dll {
            "0659996b6ca24d2b8c4b9e833f300e6ffabdc44f05358446464266a4ecd7610c"
        } else {
            "2157d74346cd708f8240ca569789f758cdbdc6dac2cdf68dbd131dde345fe3a9"
        }
        .to_owned())
    };
    assert_eq!(
        recognize([dll, bundle].into_iter(), payload)
            .unwrap()
            .unwrap()
            .version(),
        signature.version()
    );
    assert!(recognize([dll].into_iter(), payload).unwrap().is_none());
    assert!(
        recognize([dll, bundle].into_iter(), |_| Ok("changed".into()))
            .unwrap()
            .is_none()
    );
    assert!(
        recognize(
            [
                "BepInEx/patchers/renamed/GamblersMod.dll",
                "BepInEx/patchers/renamed/gamblingmachinebundle"
            ]
            .into_iter(),
            payload
        )
        .unwrap()
        .is_none()
    );
}

#[test]
#[ignore = "requires the local Steam library with the verified package layouts"]
fn live_recognizes_the_supplied_archives_and_known_dependencies() {
    let game = lcmm_steam::detect(None).unwrap();
    let preview = scan(&game.directory, false).unwrap();
    let found: BTreeSet<_> = preview
        .items
        .iter()
        .filter_map(|item| item.item.verified.as_ref())
        .map(Version::full_name)
        .collect();
    for signature in SIGNATURES {
        assert!(
            found.contains(&signature.version().full_name()),
            "missing {}",
            signature.version().full_name()
        );
    }
    let late_game = preview
        .items
        .iter()
        .find(|item| {
            item.item
                .verified
                .as_ref()
                .is_some_and(|version| version.name == "Lategame_Upgrades")
        })
        .unwrap();
    assert!(
        late_game
            .unresolved_dependencies
            .contains(&"Rune580-LethalCompany_InputUtils-0.7.7".into())
    );
}

#[test]
#[ignore = "requires real Steam game with the pinned manually installed MoreCompany and starts the game"]
fn live_import_starts_only_the_selected_manually_installed_plugin() {
    use std::{
        thread,
        time::{Duration, Instant},
    };

    let game = lcmm_steam::detect(None).unwrap();
    deployment::ensure_stopped().unwrap();
    let directory = tempfile::tempdir().unwrap();
    let store = Store::new(directory.path().to_owned());
    let plan = store.preview_local_import(&game.directory).unwrap();
    let choice = plan
        .items
        .iter()
        .find(|item| item.item.verified.as_ref() == Some(&PACKAGES[1].version()))
        .unwrap();
    let task = || TaskCtx {
        id: Uuid::new_v4(),
        control: Default::default(),
        emit: Box::new(|progress| println!("stage:{:?}", progress.stage)),
    };
    let id = Uuid::new_v4();
    let cancelled = task();
    assert!(cancelled.control.request_cancel());
    assert_eq!(
        store.apply_local_import(
            &plan,
            std::slice::from_ref(&choice.path),
            id,
            "真实导入",
            &cancelled
        ),
        Err(AppError::Cancelled)
    );
    assert!(store.list_profiles().unwrap().is_empty());
    store
        .apply_local_import(
            &plan,
            std::slice::from_ref(&choice.path),
            id,
            "真实导入",
            &task(),
        )
        .unwrap();
    assert!(store.profile(id).unwrap().installed);
    assert_eq!(
        store.snapshot(id).unwrap().local_mods[0].verified,
        Some(PACKAGES[1].version())
    );
    store.launch_modded(&game.directory, id, &task()).unwrap();
    let log = store.log(id).unwrap();
    assert!(log.more_company_loaded);
    assert_eq!(log.plugin_load_attempts, 1);
    assert_eq!(log.plugin_load_errors, 0);
    println!("imported-profile-loaded-one-plugin");
    let loaded_log = fs::read(store.runtime(id).join(LOG)).unwrap();
    let original_log = fs::read(game.directory.join(LOG)).ok();
    thread::sleep(Duration::from_secs(2));
    assert!(!store.create_profile("空配置").unwrap().installed);
    store.launch_vanilla(&game.directory).unwrap();
    let deadline = Instant::now() + Duration::from_secs(75);
    while !lcmm_steam::game_running().unwrap() {
        assert!(Instant::now() < deadline, "vanilla game did not start");
        thread::sleep(Duration::from_millis(350));
    }
    println!("vanilla-running");
    while lcmm_steam::game_running().unwrap() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(350));
    }
    assert!(!lcmm_steam::game_running().unwrap());
    assert_eq!(fs::read(store.runtime(id).join(LOG)).unwrap(), loaded_log);
    assert_eq!(fs::read(game.directory.join(LOG)).ok(), original_log);
    assert_eq!(
        store
            .preview_local_import(&game.directory)
            .unwrap()
            .fingerprints,
        plan.fingerprints
    );
}
