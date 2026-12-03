//! Discover the Windows Steam installation of Lethal Company and start it in vanilla mode.

use std::{
    fs,
    path::{Component, Path, PathBuf},
    process::Command,
};

use serde::Serialize;
use steamlocate::{SteamDir, library::Library};

const APP_ID: u32 = 1_966_720;
const MANIFEST: &str = "appmanifest_1966720.acf";
const GAME_EXE: &str = "Lethal Company.exe";
const GAME_DATA: &str = "Lethal Company_Data";

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SteamGame {
    pub directory: PathBuf,
    pub build_id: Option<String>,
    pub vanilla_status: VanillaStatus,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum VanillaStatus {
    Ready,
    Doorstop3,
    Doorstop4,
    UnsupportedLoader,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(tag = "code", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SteamError {
    SteamNotFound,
    SteamLibraryUnreadable,
    GameNotFound,
    InvalidGameDirectory,
    GameNotInSteamLibrary,
    MultipleSteamInstallations,
    UnsupportedLoader,
    SteamLaunchFailed,
    OperationFailed,
}

/// Find the game automatically or validate the requested directory against Steam's libraries.
pub fn detect(requested_directory: Option<&Path>) -> Result<SteamGame, SteamError> {
    let steam = locate_steam()?;
    find_game(&steam, requested_directory)
}

/// Revalidate the selected installation and send a vanilla launch request to Steam.
pub fn launch_vanilla(directory: &Path) -> Result<(), SteamError> {
    let steam = locate_steam()?;
    let game = find_game(&steam, Some(directory))?;
    launch_command(&steam, &game)?
        .spawn()
        .map_err(|_| SteamError::SteamLaunchFailed)?;
    Ok(())
}

/// Ask Steam to start the game with an isolated BepInEx preloader.
pub fn launch_modded(directory: &Path, preloader: &Path) -> Result<(), SteamError> {
    let steam = locate_steam()?;
    let game = find_game(&steam, Some(directory))?;
    if game.vanilla_status != VanillaStatus::Doorstop4 {
        return Err(SteamError::UnsupportedLoader);
    }
    steam_command(&steam)
        .args(["--doorstop-enabled", "true", "--doorstop-target-assembly"])
        .arg(preloader.components().collect::<PathBuf>())
        .spawn()
        .map_err(|_| SteamError::SteamLaunchFailed)?;
    Ok(())
}

fn locate_steam() -> Result<SteamDir, SteamError> {
    let steam = SteamDir::locate().map_err(|_| SteamError::SteamNotFound)?;
    if !steam.path().is_absolute() || !steam.path().join("steam.exe").is_file() {
        return Err(SteamError::SteamNotFound);
    }
    Ok(steam)
}

fn find_game(
    steam: &SteamDir,
    requested_directory: Option<&Path>,
) -> Result<SteamGame, SteamError> {
    let requested_directory = requested_directory
        .map(|path| game_directory(path).ok_or(SteamError::InvalidGameDirectory))
        .transpose()?;

    let library_paths = steam.library_paths();
    let mut metadata_unreadable =
        library_paths.is_err() && steam.path().join("steamapps/libraryfolders.vdf").exists();
    let mut registered: Option<SteamGame> = None;

    for library in std::iter::once(steam.path().to_owned()).chain(library_paths.unwrap_or_default())
    {
        match inspect_library(&library) {
            Ok(Some(game)) => {
                if let Some(detected) = &registered {
                    if detected.directory != game.directory {
                        return Err(SteamError::MultipleSteamInstallations);
                    }
                } else {
                    registered = Some(game);
                }
            }
            Ok(None) => {}
            Err(_) => metadata_unreadable = true,
        }
    }

    if let Some(requested) = requested_directory {
        return registered.filter(|game| game.directory == requested).ok_or(
            if metadata_unreadable {
                SteamError::SteamLibraryUnreadable
            } else {
                SteamError::GameNotInSteamLibrary
            },
        );
    }

    registered.ok_or(if metadata_unreadable {
        SteamError::SteamLibraryUnreadable
    } else {
        SteamError::GameNotFound
    })
}

fn inspect_library(root: &Path) -> Result<Option<SteamGame>, SteamError> {
    if !root.is_absolute() || !root.join("steamapps").join(MANIFEST).is_file() {
        return Ok(None);
    }
    let unreadable = |_| SteamError::SteamLibraryUnreadable;
    let library = Library::from_dir(root).map_err(unreadable)?;
    let Some(app) = library.app(APP_ID).transpose().map_err(unreadable)? else {
        return Ok(None);
    };
    let mut components = Path::new(&app.install_dir).components();
    if app.app_id != APP_ID
        || !matches!(components.next(), Some(Component::Normal(_)))
        || components.next().is_some()
    {
        return Err(SteamError::SteamLibraryUnreadable);
    }

    Ok(
        game_directory(&library.resolve_app_dir(&app)).map(|directory| SteamGame {
            vanilla_status: vanilla_status(&directory),
            directory,
            build_id: app.build_id.map(|build_id| build_id.to_string()),
        }),
    )
}

fn game_directory(path: &Path) -> Option<PathBuf> {
    if !path.is_absolute() {
        return None;
    }
    let directory = dunce::canonicalize(path).ok()?;
    (directory.join(GAME_EXE).is_file() && directory.join(GAME_DATA).is_dir()).then_some(directory)
}

fn vanilla_status(directory: &Path) -> VanillaStatus {
    if ["version.dll", "winmm.dll"]
        .iter()
        .any(|name| directory.join(name).exists())
    {
        return VanillaStatus::UnsupportedLoader;
    }
    if !directory.join("winhttp.dll").exists() {
        return VanillaStatus::Ready;
    }

    let Ok(config) = fs::read_to_string(directory.join("doorstop_config.ini")) else {
        return VanillaStatus::UnsupportedLoader;
    };
    let has_section = |section| {
        config.lines().any(|line| {
            line.trim()
                .trim_start_matches('\u{feff}')
                .eq_ignore_ascii_case(section)
        })
    };

    let version = fs::read_to_string(directory.join(".doorstop_version"));
    match version.as_deref().map(|text| text.trim().split('.').next()) {
        Ok(Some("4")) if has_section("[General]") => VanillaStatus::Doorstop4,
        Ok(Some("3")) if has_section("[UnityDoorstop]") => VanillaStatus::Doorstop3,
        Err(error)
            if error.kind() == std::io::ErrorKind::NotFound && has_section("[UnityDoorstop]") =>
        {
            VanillaStatus::Doorstop3
        }
        _ => VanillaStatus::UnsupportedLoader,
    }
}

fn launch_command(steam: &SteamDir, game: &SteamGame) -> Result<Command, SteamError> {
    let mut command = steam_command(steam);
    let disable_flag = match game.vanilla_status {
        VanillaStatus::Ready => return Ok(command),
        VanillaStatus::Doorstop3 => "--doorstop-enable",
        VanillaStatus::Doorstop4 => "--doorstop-enabled",
        VanillaStatus::UnsupportedLoader => return Err(SteamError::UnsupportedLoader),
    };
    command.args([disable_flag, "false"]);
    Ok(command)
}

fn steam_command(steam: &SteamDir) -> Command {
    let mut command = Command::new(steam.path().join("steam.exe"));
    command
        .current_dir(steam.path())
        .args(["-applaunch", &APP_ID.to_string()]);
    command
}

/// Check the system process snapshot before changing deployment files.
#[cfg(windows)]
pub fn game_running() -> Result<bool, SteamError> {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, ERROR_NO_MORE_FILES, GetLastError, INVALID_HANDLE_VALUE},
        System::Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
            TH32CS_SNAPPROCESS,
        },
    };

    // The snapshot owns its handle and the enumeration writes only into this initialized buffer.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return Err(SteamError::OperationFailed);
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut next = Process32FirstW(snapshot, &mut entry);
        let mut running = false;
        while next != 0 {
            let name = entry
                .szExeFile
                .split(|&unit| unit == 0)
                .next()
                .unwrap_or(&[]);
            if String::from_utf16_lossy(name).eq_ignore_ascii_case(GAME_EXE) {
                running = true;
                break;
            }
            next = Process32NextW(snapshot, &mut entry);
        }
        let complete = running || GetLastError() == ERROR_NO_MORE_FILES;
        CloseHandle(snapshot);
        complete
            .then_some(running)
            .ok_or(SteamError::OperationFailed)
    }
}

#[cfg(not(windows))]
pub fn game_running() -> Result<bool, SteamError> {
    Err(SteamError::OperationFailed)
}

#[cfg(test)]
mod tests;
