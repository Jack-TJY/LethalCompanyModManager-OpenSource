use std::io::Read;

use sha2::{Digest, Sha256};

use super::*;

pub(super) mod form;

const MAX_EDITOR_BYTES: usize = 4 * 1024 * 1024;
const UNAVAILABLE: AppError = AppError::ModSettingUnavailable;

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModSetting {
    pub text: String,
    pub revision: String,
    pub read_only: bool,
}

impl Store {
    pub fn list_mod_settings(&self, id: Uuid) -> Result<Vec<String>, AppError> {
        let _lock = self.lock()?;
        let Some(directory) = self.mod_settings_directory(id)? else {
            return Ok(Vec::new());
        };
        let mut names = Vec::new();
        for item in fs::read_dir(directory).map_err(|_| DATA_ERROR)? {
            let item = item.map_err(|_| DATA_ERROR)?;
            let Ok(name) = item.file_name().into_string() else {
                continue;
            };
            if valid_setting(&name) && setting_metadata(&item.path()).is_ok() {
                names.push(name);
            }
        }
        names.sort();
        Ok(names)
    }

    pub fn read_mod_setting(&self, id: Uuid, name: &str) -> Result<ModSetting, AppError> {
        let _lock = self.lock()?;
        let path = self.mod_setting_path(id, name)?;
        read_text(&path)
    }

    pub fn save_mod_setting(
        &self,
        id: Uuid,
        name: &str,
        revision: &str,
        text: &str,
    ) -> Result<String, AppError> {
        self.save_setting(id, name, revision, text, deployment::ensure_stopped)
    }

    fn save_setting(
        &self,
        id: Uuid,
        name: &str,
        revision: &str,
        text: &str,
        ensure_stopped: impl Fn() -> Result<(), AppError>,
    ) -> Result<String, AppError> {
        let _lock = self.lock()?;
        ensure_stopped()?;
        let path = self.mod_setting_path(id, name)?;
        self.write_setting(id, name, revision, text, &path, ensure_stopped)
    }

    fn write_setting(
        &self,
        id: Uuid,
        name: &str,
        revision: &str,
        text: &str,
        path: &Path,
        ensure_stopped: impl Fn() -> Result<(), AppError>,
    ) -> Result<String, AppError> {
        let (original, permissions) = read_setting(path)?;
        confirm_revision(&original, &permissions, revision)?;
        validate_text(text)?;
        if extension_is(name, "json") {
            serde_json::from_str::<serde_json::Value>(
                text.strip_prefix('\u{feff}').unwrap_or(text),
            )
            .map_err(|_| AppError::ModSettingInvalidJson)?;
        }

        let mut staged = tempfile::NamedTempFile::new_in(path.parent().ok_or(UNAVAILABLE)?)
            .map_err(|_| DATA_ERROR)?;
        staged.write_all(text.as_bytes()).map_err(|_| DATA_ERROR)?;
        staged
            .as_file()
            .set_permissions(permissions)
            .map_err(|_| DATA_ERROR)?;
        staged.as_file().sync_all().map_err(|_| DATA_ERROR)?;

        ensure_stopped()?;
        let path = self.mod_setting_path(id, name)?;
        let (current, permissions) = read_setting(&path)?;
        confirm_revision(&current, &permissions, revision)?;
        staged.persist(&path).map_err(|_| DATA_ERROR)?;
        Ok(digest(text.as_bytes()))
    }

    fn mod_settings_directory(&self, id: Uuid) -> Result<Option<PathBuf>, AppError> {
        profile_delete::require_directory(&self.root.join("profiles"), AppError::ProfileNotFound)?;
        self.profile_file(id)?;
        let runtime = self.runtime(id);
        match fs::symlink_metadata(runtime.with_file_name(transaction::ROLLBACK)) {
            Ok(_) => return Err(AppError::InstallRecoveryPending),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(_) => return Err(DATA_ERROR),
        }
        config_directory(&runtime)
    }

    fn mod_setting_path(&self, id: Uuid, name: &str) -> Result<PathBuf, AppError> {
        if !valid_setting(name) {
            return Err(UNAVAILABLE);
        }
        Ok(self
            .mod_settings_directory(id)?
            .ok_or(UNAVAILABLE)?
            .join(name))
    }
}

pub(super) fn config_directory(runtime: &Path) -> Result<Option<PathBuf>, AppError> {
    let bep = runtime.join("BepInEx");
    let config = bep.join("config");
    for directory in [runtime, &bep, &config] {
        match fs::symlink_metadata(directory) {
            Ok(meta) if meta.is_dir() && !deployment::is_reparse(&meta) => {}
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
            _ => return Err(DATA_ERROR),
        }
    }
    Ok(Some(config))
}

pub(super) fn valid_setting(name: &str) -> bool {
    !name.contains('/')
        && packages::valid_name(name)
        && !name.eq_ignore_ascii_case("BepInEx.cfg")
        && (extension_is(name, "cfg") || extension_is(name, "json"))
}

fn extension_is(name: &str, expected: &str) -> bool {
    name.rsplit_once('.')
        .is_some_and(|(_, extension)| extension.eq_ignore_ascii_case(expected))
}

fn setting_metadata(path: &Path) -> Result<fs::Metadata, AppError> {
    let metadata = fs::symlink_metadata(path).map_err(|_| UNAVAILABLE)?;
    if !metadata.is_file() || deployment::is_reparse(&metadata) {
        return Err(UNAVAILABLE);
    }
    Ok(metadata)
}

fn read_setting(path: &Path) -> Result<(Vec<u8>, fs::Permissions), AppError> {
    read_regular(path, MAX_EDITOR_BYTES)
}

fn read_text(path: &Path) -> Result<ModSetting, AppError> {
    let (bytes, permissions) = read_setting(path)?;
    let revision = digest(&bytes);
    let text = String::from_utf8(bytes).map_err(|_| AppError::ModSettingInvalidText)?;
    validate_text(&text)?;
    Ok(ModSetting {
        text,
        revision,
        read_only: permissions.readonly(),
    })
}

fn read_regular(path: &Path, limit: usize) -> Result<(Vec<u8>, fs::Permissions), AppError> {
    setting_metadata(path)?;
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_FLAG_OPEN_REPARSE_POINT prevents following a replaced final component.
        options.custom_flags(0x0020_0000);
    }
    let file = options.open(path).map_err(|_| DATA_ERROR)?;
    let metadata = file.metadata().map_err(|_| DATA_ERROR)?;
    if !metadata.is_file() || deployment::is_reparse(&metadata) {
        return Err(UNAVAILABLE);
    }
    if metadata.len() > limit as u64 {
        return Err(AppError::ModSettingTooLarge);
    }
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| DATA_ERROR)?;
    if bytes.len() > limit {
        return Err(AppError::ModSettingTooLarge);
    }
    Ok((bytes, metadata.permissions()))
}

fn validate_text(text: &str) -> Result<(), AppError> {
    if text.len() > MAX_EDITOR_BYTES {
        return Err(AppError::ModSettingTooLarge);
    }
    if text.contains('\0') {
        return Err(AppError::ModSettingInvalidText);
    }
    Ok(())
}

fn confirm_revision(
    bytes: &[u8],
    permissions: &fs::Permissions,
    revision: &str,
) -> Result<(), AppError> {
    if digest(bytes) != revision {
        return Err(AppError::ModSettingChanged);
    }
    if permissions.readonly() {
        return Err(AppError::ModSettingReadOnly);
    }
    Ok(())
}

fn digest(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

#[cfg(test)]
mod tests;
