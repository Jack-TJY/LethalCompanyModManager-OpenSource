use std::path::PathBuf;

use lcmm_install::LaunchError;
use lcmm_steam::SteamGame;
use tauri::State;

use crate::{portable::SettingsFile, prototype::blocking};

#[tauri::command]
pub async fn game_detect(
    settings: State<'_, SettingsFile>,
    directory: Option<PathBuf>,
) -> Result<SteamGame, LaunchError> {
    let settings = settings.inner().clone();
    blocking(move || {
        if let Some(directory) = directory {
            let game = lcmm_steam::detect(Some(&directory)).map_err(LaunchError::Steam)?;
            settings.remember_game_directory(game.directory.clone())?;
            return Ok(game);
        }
        if let Some(directory) = settings.game_directory()?
            && let Ok(game) = lcmm_steam::detect(Some(&directory))
        {
            return Ok(game);
        }
        lcmm_steam::detect(None).map_err(LaunchError::Steam)
    })
    .await
}
