use std::{ffi::OsStr, fs, path::Path};

use tempfile::tempdir;

use super::*;

fn install_game(root: &Path, folder: &str, build: &str) -> PathBuf {
    let steamapps = root.join("steamapps");
    let game = steamapps.join("common").join(folder);
    fs::create_dir_all(game.join(GAME_DATA)).unwrap();
    fs::write(game.join(GAME_EXE), []).unwrap();
    fs::write(
        steamapps.join(MANIFEST),
        format!(
            r#""AppState"
            {{
                "appid" "1966720"
                "installdir" "{folder}"
                "StateFlags" "4"
                "buildid" "{build}"
            }}"#
        ),
    )
    .unwrap();
    game
}

fn write_libraries(steam: &Path, libraries: &[&Path]) {
    let entries = libraries
        .iter()
        .enumerate()
        .map(|(index, library)| {
            let path = library.to_str().unwrap().replace('\\', "\\\\");
            format!(r#""{index}" {{ "path" "{path}" "apps" {{ }} }}"#)
        })
        .collect::<Vec<_>>()
        .join("\n");
    fs::create_dir_all(steam.join("steamapps")).unwrap();
    fs::write(
        steam.join("steamapps/libraryfolders.vdf"),
        format!(r#""libraryfolders" {{ {entries} }}"#),
    )
    .unwrap();
}

#[test]
fn finds_the_game_in_the_default_library_with_no_index() {
    let steam_root = tempdir().unwrap();
    let game = install_game(steam_root.path(), "Lethal Company", "14000001");
    let steam = SteamDir::from_dir(steam_root.path()).unwrap();

    let result = find_game(&steam, None).unwrap();

    assert_eq!(result.directory, dunce::canonicalize(game).unwrap());
    assert_eq!(result.build_id.as_deref(), Some("14000001"));
    assert_eq!(result.vanilla_status, VanillaStatus::Ready);
}

#[test]
fn finds_a_secondary_library_and_accepts_its_unicode_game_path() {
    let root = tempdir().unwrap();
    let steam_root = root.path().join("Steam");
    let secondary = root.path().join("游戏库");
    let game = install_game(&secondary, "致命公司", "14000002");
    let missing_library = root.path().join("已断开的库");
    let canonical_secondary = dunce::canonicalize(&secondary).unwrap();
    write_libraries(
        &steam_root,
        &[
            &steam_root,
            &missing_library,
            &secondary,
            &canonical_secondary,
        ],
    );
    let steam = SteamDir::from_dir(&steam_root).unwrap();

    assert_eq!(
        find_game(&steam, None).unwrap().directory,
        dunce::canonicalize(&game).unwrap()
    );
    let manual = find_game(&steam, Some(&game)).unwrap();
    assert_eq!(manual.build_id.as_deref(), Some("14000002"));
}

#[test]
fn distinguishes_an_incomplete_game_from_an_unregistered_copy() {
    let root = tempdir().unwrap();
    let steam_root = root.path().join("Steam");
    let incomplete = install_game(&steam_root, "Lethal Company", "14000003");
    fs::remove_file(incomplete.join(GAME_EXE)).unwrap();
    let copy = install_game(&root.path().join("Backup"), "Lethal Company", "14000003");
    let steam = SteamDir::from_dir(&steam_root).unwrap();

    assert_eq!(
        find_game(&steam, None).unwrap_err(),
        SteamError::GameNotFound
    );
    assert_eq!(
        find_game(&steam, Some(&incomplete)).unwrap_err(),
        SteamError::InvalidGameDirectory
    );
    assert_eq!(
        find_game(&steam, Some(&copy)).unwrap_err(),
        SteamError::GameNotInSteamLibrary
    );
}

#[test]
fn skips_a_broken_manifest_when_another_library_has_the_game() {
    let root = tempdir().unwrap();
    let steam_root = root.path().join("Steam");
    let secondary = root.path().join("Secondary");
    install_game(&steam_root, "Lethal Company", "14000004");
    fs::write(steam_root.join("steamapps").join(MANIFEST), "{").unwrap();
    install_game(&secondary, "Lethal Company", "14000005");
    write_libraries(&steam_root, &[&secondary]);
    let steam = SteamDir::from_dir(&steam_root).unwrap();

    assert_eq!(
        find_game(&steam, None).unwrap().build_id.as_deref(),
        Some("14000005")
    );
}

#[test]
fn refuses_to_guess_which_duplicate_installation_steam_would_start() {
    let root = tempdir().unwrap();
    let steam_root = root.path().join("Steam");
    let secondary = root.path().join("Secondary");
    let requested = install_game(&steam_root, "Lethal Company", "14000006");
    install_game(&secondary, "Lethal Company", "14000007");
    write_libraries(&steam_root, &[&secondary]);
    let steam = SteamDir::from_dir(&steam_root).unwrap();

    assert_eq!(
        find_game(&steam, Some(&requested)).unwrap_err(),
        SteamError::MultipleSteamInstallations
    );
}

#[test]
fn uses_the_matching_doorstop_disable_flag_without_editing_the_files() {
    let root = tempdir().unwrap();
    let game = install_game(root.path(), "Lethal Company", "14000008");
    let steam = SteamDir::from_dir(root.path()).unwrap();
    fs::write(game.join("winhttp.dll"), []).unwrap();
    let config = game.join("doorstop_config.ini");

    for (version, content, flag) in [
        (None, "[UnityDoorstop]\nenabled=true\n", "--doorstop-enable"),
        (
            Some("4.5.0"),
            "[General]\nenabled = true\n",
            "--doorstop-enabled",
        ),
    ] {
        if let Some(version) = version {
            fs::write(game.join(".doorstop_version"), version).unwrap();
        }
        fs::write(&config, content).unwrap();
        let installation = find_game(&steam, None).unwrap();
        let command = launch_command(&steam, &installation).unwrap();
        let args: Vec<_> = command.get_args().collect();

        assert_eq!(
            args,
            ["-applaunch", "1966720", flag, "false"].map(OsStr::new)
        );
        assert_eq!(fs::read_to_string(&config).unwrap(), content);
    }
}

#[test]
fn does_not_claim_vanilla_for_an_unrecognized_proxy() {
    let root = tempdir().unwrap();
    let game = install_game(root.path(), "Lethal Company", "14000009");
    let steam = SteamDir::from_dir(root.path()).unwrap();
    fs::write(game.join("winhttp.dll"), []).unwrap();
    let installation = find_game(&steam, None).unwrap();

    assert_eq!(
        installation.vanilla_status,
        VanillaStatus::UnsupportedLoader
    );
    assert_eq!(
        launch_command(&steam, &installation).unwrap_err(),
        SteamError::UnsupportedLoader
    );
}
