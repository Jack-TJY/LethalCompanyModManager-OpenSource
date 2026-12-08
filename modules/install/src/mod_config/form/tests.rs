use crate::local_import::LocalMod;

use super::*;

const PLUGINS: &[u8] = include_bytes!("fixtures/plugin.dll");
const RUNTIME_PLUGIN: &[u8] = include_bytes!("fixtures/runtime-plugin.dll");
const DLL: &str = "BepInEx/plugins/Fixture/fixture.dll";
const FIRST: &str = "fixture.first.cfg";
const SECOND: &str = "fixture.second.cfg";
const SAMPLE: &str = concat!(
    "\u{feff}## Plugin GUID: fixture.first\r\n",
    "[General]\r\n",
    "## Lobby size\r\n# Setting type: Int32\r\n# Default value: 8\r\n",
    "# Acceptable value range: From 4 to 24\r\nPlayers  =  8   \r\n",
    "\r\n# Setting type: Boolean\r\n# Default value: true\r\nCosmetics = true\r\n",
    "\r\n# Setting type: Style\n# Default value: Classic\n",
    "# Acceptable values: Classic, Modern\nTheme = Classic\n",
    "\r# Setting type: String\r# Default value:\rNote = α=β\r",
    "\r\n# Setting type: String\r\nDuplicate = one\r\nDuplicate = two\r\n",
    "# Setting type: UInt64\r\nCounter = 18446744073709551615\r\n",
    "# Setting type: Unknown\r\nCustom = preserve this\r\n",
);

fn key(value: &str) -> FieldKey {
    FieldKey {
        section: "General".into(),
        key: value.into(),
    }
}

fn edit(field: &str, value: &str) -> FieldEdit {
    FieldEdit {
        id: key(field),
        value: value.into(),
    }
}

fn managed(name: &str, files: &[&str], enabled: bool) -> InstalledPackage {
    InstalledPackage {
        version: Version::parse(&format!("Fixture-{name}-1.0.0")).unwrap(),
        sha256: "0".repeat(64),
        direct: true,
        enabled,
        declared_dependencies: Vec::new(),
        files: files.iter().map(|value| value.to_string()).collect(),
    }
}

#[test]
fn matches_attributes_and_declared_configs_across_packages_and_manual_imports() {
    let plugins = metadata::plugins(PLUGINS).unwrap();
    assert_eq!(plugins.guids, ["fixture.first", "fixture.second"]);
    assert!(!plugins.uses_config);
    assert!(metadata::plugins(&PLUGINS[..512]).is_none());
    assert!(metadata::plugins(b"fixture.first").is_none());

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let first = managed("One", &[DLL, "BepInEx/config/owned.json"], false);
    let stored = root.join(transaction::storage_path(&first, DLL));
    fs::create_dir_all(stored.parent().unwrap()).unwrap();
    fs::write(stored, PLUGINS).unwrap();
    let mut state = RuntimeState {
        packages: vec![
            first,
            managed("Two", &["BepInEx/config/unrelated.cfg"], true),
        ],
        ..Default::default()
    };
    let index = FormIndex::new(root, &state);
    assert_eq!(index.owner_of(FIRST, SAMPLE), Some(0));
    assert_eq!(index.owner_of(SECOND, "[Fixture]\n"), Some(0));
    assert_eq!(index.owner_of("distinct.cfg", SAMPLE), Some(0));
    assert_eq!(index.owner_of("owned.json", "{}"), Some(0));
    assert_eq!(index.owner_of("unrelated.cfg", SAMPLE), None);
    assert_eq!(index.owner_of(SECOND, SAMPLE), None);
    assert_eq!(index.owner_of("fixture.unclaimed.cfg", "[Fixture]\n"), None);
    assert_eq!(
        index.owner_of(
            FIRST,
            "## Plugin GUID: fixture.first\n## Plugin GUID: fixture.first\n"
        ),
        None
    );

    let manual = "BepInEx/plugins/Manual/fixture.dll";
    fs::create_dir_all(root.join(manual).parent().unwrap()).unwrap();
    fs::write(root.join(manual), PLUGINS).unwrap();
    state.local_mods.push(LocalMod {
        name: "Manual".into(),
        files: vec![manual.into()],
        verified: None,
    });
    state.local_mods.push(LocalMod {
        name: "Standalone settings".into(),
        files: vec![format!("BepInEx/config/{FIRST}")],
        verified: None,
    });
    let duplicate = FormIndex::new(root, &state);
    assert_eq!(duplicate.owner_of(FIRST, SAMPLE), None);
    assert_eq!(duplicate.owner_of(SECOND, "[Fixture]\n"), None);

    state.packages.remove(0);
    let (imported, version) = find_target(
        &state,
        &ModTarget {
            namespace: "本地模组".into(),
            name: "Manual".into(),
            version: String::new(),
            local_path: Some(manual.into()),
        },
    )
    .unwrap();
    assert_eq!(
        FormIndex::new(root, &state).owner_of(FIRST, SAMPLE),
        Some(imported)
    );
    assert!(version.is_none());
}

#[test]
fn scan_requires_editable_fields_or_evidence_of_runtime_config() {
    let temp = tempfile::tempdir().unwrap();
    let runtime = temp.path();
    let directory = runtime.join("BepInEx/config");
    let with_config = "BepInEx/plugins/Runtime/runtime.dll";
    for (path, bytes) in [(DLL, PLUGINS), (with_config, RUNTIME_PLUGIN)] {
        let path = runtime.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
    let state = RuntimeState {
        packages: vec![
            managed("WithoutConfig", &[DLL], true),
            managed("MayGenerate", &[with_config], true),
        ],
        ..Default::default()
    };
    let index = FormIndex::new(runtime, &state);
    assert_eq!(
        index.availability(None).unwrap(),
        BTreeMap::from([(1, SettingAvailability::MayGenerate)])
    );

    fs::create_dir_all(&directory).unwrap();
    fs::write(
        directory.join("fixture.runtime.cfg"),
        "[General]\nUntyped = something\n",
    )
    .unwrap();
    assert!(index.availability(Some(&directory)).unwrap().is_empty());

    fs::write(directory.join("fixture.runtime.cfg"), [0xff]).unwrap();
    assert!(index.availability(Some(&directory)).unwrap().is_empty());

    fs::write(
        directory.join("fixture.runtime.cfg"),
        "[General]\n# Setting type: Boolean\nEnabled = true\n",
    )
    .unwrap();
    assert_eq!(
        index.availability(Some(&directory)).unwrap(),
        BTreeMap::from([(1, SettingAvailability::Editable)])
    );

    fs::write(directory.join(FIRST), SAMPLE).unwrap();
    assert_eq!(
        index.availability(Some(&directory)).unwrap(),
        BTreeMap::from([
            (0, SettingAvailability::Editable),
            (1, SettingAvailability::Editable)
        ])
    );
}

#[test]
fn applies_only_known_valid_fields_and_preserves_the_original_format() {
    let fields = cfg::fields(SAMPLE);
    let keys: Vec<_> = fields.iter().map(|field| field.id.key.as_str()).collect();
    assert_eq!(keys, ["Players", "Cosmetics", "Theme", "Note", "Counter"]);
    assert_eq!(fields[0].description, "Lobby size");
    assert_eq!(fields[0].min.as_deref(), Some("4"));
    assert_eq!(fields[0].max.as_deref(), Some("24"));
    assert_eq!(fields[3].value, "α=β");
    let mut edited = SAMPLE.to_owned();
    assert_eq!(
        apply_fields(
            &mut edited,
            &fields,
            &[edit("Cosmetics", "false"), edit("Players", "25")]
        ),
        Err(INVALID_VALUE)
    );
    assert_eq!(
        apply_fields(&mut edited, &fields, &[edit("Theme", "future")]),
        Err(INVALID_VALUE)
    );
    assert_eq!(
        apply_fields(
            &mut edited,
            &fields,
            &[edit("Counter", "18446744073709551616")]
        ),
        Err(INVALID_VALUE)
    );
    assert_eq!(
        apply_fields(&mut edited, &fields, &[edit("Note", "line\nOther = new")]),
        Err(INVALID_VALUE)
    );
    assert_eq!(edited, SAMPLE);
    assert!(
        apply_fields(
            &mut edited,
            &fields,
            &[
                edit("Players", "12"),
                edit("Theme", "Modern"),
                edit("Note", "下一项")
            ]
        )
        .unwrap()
    );
    assert_eq!(
        edited,
        SAMPLE
            .replace("Players  =  8", "Players  =  12")
            .replace("Theme = Classic", "Theme = Modern")
            .replace("Note = α=β", "Note = 下一项")
    );
}

#[cfg(windows)]
#[test]
#[ignore = "downloads MoreCompany and launches the real Windows Steam game twice"]
fn live_steam_forms_and_exchanges_more_company_settings() {
    let game = lcmm_steam::detect(None).unwrap();
    let temp = tempfile::tempdir().unwrap();
    let store = Store::new(temp.path().to_owned());
    let catalog = Catalog::new(temp.path().join("cache/catalog"));
    let first = store.create_profile("设置源").unwrap().id;
    let second = Uuid::new_v4();
    let make_target = || ModTarget {
        namespace: "notnotnotswipez".into(),
        name: "MoreCompany".into(),
        version: "1.14.0".into(),
        local_path: None,
    };
    let task = || TaskCtx {
        id: Uuid::new_v4(),
        control: Default::default(),
        emit: Box::new(|progress| println!("Stage: {:?}", progress.stage)),
    };
    let detail = catalog
        .resolve_link(
            "https://thunderstore.io/c/lethal-company/p/notnotnotswipez/MoreCompany/v/1.14.0/",
            false,
        )
        .unwrap()
        .data;
    let plan = store.preview_resolved(first, detail, &catalog).unwrap();
    store.apply_resolved(&plan, &task()).unwrap();
    let pending = store.mod_form(first, &make_target()).unwrap();
    assert!(pending.files.is_empty());
    assert!(pending.may_generate);
    let mod_key = "package:notnotnotswipez/morecompany";
    assert_eq!(
        store.scan_mod_settings(first).unwrap().get(mod_key),
        Some(&SettingAvailability::MayGenerate)
    );

    println!(
        "Starting Steam build {:?} to generate MoreCompany settings",
        game.build_id
    );
    store
        .launch_modded(&game.directory, first, &task())
        .unwrap();
    assert_eq!(
        store.scan_mod_settings(first).unwrap().get(mod_key),
        Some(&SettingAvailability::Editable)
    );
    let file = "me.swipez.melonloader.morecompany.cfg";
    let source = store.mod_form(first, &make_target()).unwrap();
    let source = source.files.iter().find(|item| item.name == file).unwrap();
    let switch = source
        .fields
        .iter()
        .find(|field| field.id.key == "Default Cosmetics")
        .unwrap();
    let count = source
        .fields
        .iter()
        .find(|field| field.id.key == "Player Count")
        .unwrap();
    assert_eq!(switch.kind, cfg::FieldKind::Boolean);
    assert_eq!(switch.value, "true");
    assert_eq!(count.kind, cfg::FieldKind::Integer);
    assert!(count.min.is_some() && count.max.is_some());
    let form_target = |revision: &str| FormTarget {
        item: make_target(),
        file: file.into(),
        revision: revision.into(),
    };
    store
        .duplicate_profile(first, second, "设置目标", &task())
        .unwrap();
    let source = store
        .save_mod_form(
            first,
            &form_target(&source.revision),
            &[FieldEdit {
                id: switch.id.clone(),
                value: "false".into(),
            }],
        )
        .unwrap();
    let bytes = store
        .make_mod_preset(
            first,
            &form_target(&source.revision),
            std::slice::from_ref(&switch.id),
        )
        .unwrap();
    let receiver = store.mod_form(second, &make_target()).unwrap();
    let receiver = receiver
        .files
        .iter()
        .find(|item| item.name == file)
        .unwrap();
    let receiver = form_target(&receiver.revision);

    let mut invalid: Preset = serde_json::from_slice(&bytes).unwrap();
    invalid.package.version = "1.0.0".into();
    assert!(matches!(
        store.preview_mod_preset_bytes(second, &receiver, &serde_json::to_vec(&invalid).unwrap()),
        Err(PRESET_MISMATCH)
    ));
    invalid.package = make_target_version();
    invalid.package.name = "WrongMod".into();
    assert!(matches!(
        store.preview_mod_preset_bytes(second, &receiver, &serde_json::to_vec(&invalid).unwrap()),
        Err(PRESET_MISMATCH)
    ));
    invalid.package = make_target_version();
    invalid.fields.push(PresetField {
        id: count.id.clone(),
        type_name: count.type_name.clone(),
        value: "0".into(),
    });
    invalid.fields.push(PresetField {
        id: key("No such setting"),
        type_name: "Int32".into(),
        value: "1".into(),
    });
    let preview = store
        .preview_mod_preset_bytes(second, &receiver, &serde_json::to_vec(&invalid).unwrap())
        .unwrap();
    assert_eq!(preview[0].current.as_deref(), Some("true"));
    assert_eq!(preview[0].issue, None);
    assert_eq!(preview[1].issue, Some(PresetIssue::InvalidValue));
    assert_eq!(preview[2].issue, Some(PresetIssue::Missing));
    let selected = preview
        .into_iter()
        .filter(|entry| entry.issue.is_none())
        .map(|entry| FieldEdit {
            id: entry.id,
            value: entry.value,
        })
        .collect::<Vec<_>>();
    store.save_mod_form(second, &receiver, &selected).unwrap();
    assert!(matches!(
        store.save_mod_form(second, &receiver, &selected),
        Err(AppError::ModSettingChanged)
    ));

    println!("Starting Steam with the imported values");
    store
        .launch_modded(&game.directory, second, &task())
        .unwrap();
    let log = fs::read_to_string(store.runtime(second).join(LOG)).unwrap();
    assert!(log.contains("Loaded MoreCompany FULLY"));
    assert!(!log.contains("Loading DEFAULT COSMETICS"));
    let saved = store.read_mod_setting(second, file).unwrap();
    assert!(saved.text.contains("Default Cosmetics = false"));
    println!("MoreCompany used the settings saved by the form and exchanged between profiles.");
}

#[cfg(windows)]
fn make_target_version() -> Version {
    Version::parse("notnotnotswipez-MoreCompany-1.14.0").unwrap()
}
