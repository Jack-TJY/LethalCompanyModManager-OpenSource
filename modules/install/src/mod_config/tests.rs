use std::cell::Cell;

use super::*;

fn fixture(store: &Store, profile: &str) -> (Uuid, PathBuf) {
    let id = store.create_profile(profile).unwrap().id;
    let config = store.runtime(id).join("BepInEx/config");
    fs::create_dir_all(&config).unwrap();
    (id, config)
}

#[test]
fn edits_only_the_selected_profile() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::new(temp.path().to_owned());
    let (left, first) = fixture(&store, "one");
    let (right, second) = fixture(&store, "two");
    let name = "fixture.cfg";
    fs::write(first.join(name), "value = left\r\n").unwrap();
    fs::write(second.join(name), "value = right\r\n").unwrap();
    fs::write(first.join("BePiNeX.CFG"), "loader option").unwrap();
    fs::write(first.join("log.txt"), "outside supported formats").unwrap();
    fs::create_dir(first.join("nested.cfg")).unwrap();

    assert_eq!(store.list_mod_settings(left).unwrap(), [name]);
    assert_eq!(
        store.read_mod_setting(left, "BepInEx.cfg"),
        Err(UNAVAILABLE)
    );
    assert_eq!(
        store.read_mod_setting(left, "nested/other.cfg"),
        Err(UNAVAILABLE)
    );
    assert_eq!(
        store.read_mod_setting(left, "..\\other.cfg"),
        Err(UNAVAILABLE)
    );
    assert_eq!(
        store.read_mod_setting(left, "fixture.cfg:stream.cfg"),
        Err(UNAVAILABLE)
    );
    let old = store.read_mod_setting(left, name).unwrap();
    let revision = store
        .save_setting(left, name, &old.revision, "value = edited\r\n", || Ok(()))
        .unwrap();
    assert_eq!(
        store.read_mod_setting(left, name).unwrap().revision,
        revision
    );
    assert_eq!(
        fs::read_to_string(first.join(name)).unwrap(),
        "value = edited\r\n"
    );
    assert_eq!(
        store.read_mod_setting(right, name).unwrap().text,
        "value = right\r\n"
    );
}

#[test]
fn rejects_invalid_json_and_non_utf8_and_accepts_unicode_bom() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::new(temp.path().to_owned());
    let (id, config) = fixture(&store, "json");
    let name = "example.JSON";
    let original = "\u{feff}{\"old\":true}\r\n";
    fs::write(config.join(name), original).unwrap();
    fs::write(config.join("non-utf8.cfg"), [255]).unwrap();
    let setting = store.read_mod_setting(id, name).unwrap();
    assert_eq!(
        store.read_mod_setting(id, "non-utf8.cfg"),
        Err(AppError::ModSettingInvalidText)
    );
    assert_eq!(
        store.save_setting(id, name, &setting.revision, "{,}", || Ok(())),
        Err(AppError::ModSettingInvalidJson)
    );
    assert_eq!(fs::read_to_string(config.join(name)).unwrap(), original);
    let replacement = "\u{feff}{\"语言\":\"中文\"}\r\n";
    store
        .save_setting(id, name, &setting.revision, replacement, || Ok(()))
        .unwrap();
    assert_eq!(fs::read_to_string(config.join(name)).unwrap(), replacement);
}

#[test]
fn refuses_busy_read_only_and_externally_changed_files() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::new(temp.path().to_owned());
    let (id, config) = fixture(&store, "guards");
    let name = "settings.cfg";
    let path = config.join(name);
    fs::write(&path, "original").unwrap();
    let setting = store.read_mod_setting(id, name).unwrap();

    let lock = store.lock().unwrap();
    assert_eq!(
        store.save_setting(id, name, &setting.revision, "draft", || Ok(())),
        Err(AppError::OperationBusy)
    );
    drop(lock);
    assert_eq!(
        store.save_setting(id, name, &setting.revision, "draft", || Err(
            AppError::GameAlreadyRunning
        )),
        Err(AppError::GameAlreadyRunning)
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), "original");

    let original_permissions = fs::metadata(&path).unwrap().permissions();
    let mut read_only = original_permissions.clone();
    read_only.set_readonly(true);
    fs::set_permissions(&path, read_only).unwrap();
    assert!(store.read_mod_setting(id, name).unwrap().read_only);
    assert_eq!(
        store.save_setting(id, name, &setting.revision, "draft", || Ok(())),
        Err(AppError::ModSettingReadOnly)
    );
    fs::set_permissions(&path, original_permissions).unwrap();

    let stopped_checks = Cell::new(0);
    let save = store.save_setting(id, name, &setting.revision, "draft", || {
        stopped_checks.set(stopped_checks.get() + 1);
        if stopped_checks.get() == 2 {
            fs::write(&path, "external change").unwrap();
        }
        Ok(())
    });
    assert_eq!(save, Err(AppError::ModSettingChanged));
    assert_eq!(fs::read_to_string(&path).unwrap(), "external change");
    assert_eq!(fs::read_dir(config).unwrap().count(), 1);
}

#[cfg(windows)]
#[test]
fn cleans_staging_and_preserves_settings_when_windows_refuses_replacement() {
    use std::os::windows::fs::OpenOptionsExt;

    let temp = tempfile::tempdir().unwrap();
    let store = Store::new(temp.path().to_owned());
    let (id, config) = fixture(&store, "locked");
    let name = "settings.cfg";
    let path = config.join(name);
    fs::write(&path, "original").unwrap();
    let setting = store.read_mod_setting(id, name).unwrap();
    let _handle = OpenOptions::new()
        .read(true)
        .share_mode(0x0003)
        .open(&path)
        .unwrap();
    assert_eq!(
        store.save_setting(id, name, &setting.revision, "draft", || Ok(())),
        Err(DATA_ERROR)
    );
    assert_eq!(fs::read_to_string(path).unwrap(), "original");
    assert_eq!(fs::read_dir(config).unwrap().count(), 1);
}

#[cfg(any(windows, unix))]
#[test]
fn refuses_linked_files_and_configuration_directories() {
    #[cfg(unix)]
    use std::os::unix::fs::symlink as symlink_file;
    #[cfg(windows)]
    use std::os::windows::fs::symlink_file;

    let temp = tempfile::tempdir().unwrap();
    let store = Store::new(temp.path().to_owned());
    let (id, config) = fixture(&store, "isolated");
    let external = tempfile::tempdir().unwrap();
    let external_file = external.path().join("settings.cfg");
    fs::write(&external_file, "outside").unwrap();
    if let Err(error) = symlink_file(&external_file, config.join("linked.cfg")) {
        if cfg!(windows) && error.raw_os_error() == Some(1314) {
            return;
        }
        panic!("failed to set up a symlink: {error}");
    }
    assert!(store.list_mod_settings(id).unwrap().is_empty());
    assert_eq!(store.read_mod_setting(id, "linked.cfg"), Err(UNAVAILABLE));
    assert_eq!(
        store.save_setting(id, "linked.cfg", &digest(b"outside"), "draft", || Ok(())),
        Err(UNAVAILABLE)
    );
    fs::remove_file(config.join("linked.cfg")).unwrap();
    fs::remove_dir(&config).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(external.path(), &config).unwrap();
    #[cfg(unix)]
    symlink_file(external.path(), &config).unwrap();
    assert_eq!(store.list_mod_settings(id), Err(DATA_ERROR));
    assert_eq!(fs::read_to_string(external_file).unwrap(), "outside");
}

#[cfg(windows)]
#[test]
#[ignore = "installs MoreCompany in a temporary profile and launches the Windows Steam game"]
fn live_steam_reads_edited_more_company_setting() {
    let game = lcmm_steam::detect(None).unwrap();
    let temp = tempfile::tempdir().unwrap();
    let store = Store::new(temp.path().to_owned());
    let catalog = Catalog::new(temp.path().join("cache/catalog"));
    let id = store.create_profile("模组设置实机测试").unwrap().id;
    let detail = catalog
        .resolve_link(
            "https://thunderstore.io/c/lethal-company/p/notnotnotswipez/MoreCompany/v/1.14.0/",
            false,
        )
        .unwrap()
        .data;
    let plan = store.preview_resolved(id, detail, &catalog).unwrap();
    let task = TaskCtx {
        id: Uuid::new_v4(),
        control: Default::default(),
        emit: Box::new(|progress| println!("Stage: {:?}", progress.stage)),
    };
    store.apply_resolved(&plan, &task).unwrap();

    let name = "me.swipez.melonloader.morecompany.cfg";
    let config = store.runtime(id).join("BepInEx/config").join(name);
    fs::create_dir_all(config.parent().unwrap()).unwrap();
    fs::write(&config, "[Cosmetics]\nDefault Cosmetics = true\n").unwrap();
    let opened = store.read_mod_setting(id, name).unwrap();
    let edited = "[Cosmetics]\nDefault Cosmetics = false\n";
    store
        .save_mod_setting(id, name, &opened.revision, edited)
        .unwrap();
    let preview = serde_json::to_value(store.preview_shared_export(id).unwrap()).unwrap();
    assert!(
        preview["settings"]
            .as_array()
            .unwrap()
            .contains(&serde_json::json!(name))
    );
    let default = String::from_utf8(store.export_shared(id, &[]).unwrap()).unwrap();
    assert!(!default.contains("Default Cosmetics"));
    let included = String::from_utf8(store.export_shared(id, &[name.into()]).unwrap()).unwrap();
    assert!(included.contains("Default Cosmetics = false"));

    println!(
        "Starting Steam build {:?} with MoreCompany 1.14.0",
        game.build_id
    );
    let launch = TaskCtx {
        id: Uuid::new_v4(),
        control: Default::default(),
        emit: task.emit,
    };
    store.launch_modded(&game.directory, id, &launch).unwrap();
    let log = fs::read_to_string(store.runtime(id).join(LOG)).unwrap();
    assert!(log.contains("Loaded MoreCompany FULLY"));
    assert!(!log.contains("Loading DEFAULT COSMETICS"));
    let consumed = fs::read_to_string(config).unwrap();
    assert!(consumed.contains("Default Cosmetics = false"));
    assert!(consumed.contains("Player Count"));
    println!("MoreCompany read the edited config and skipped loading default cosmetics.");
}
