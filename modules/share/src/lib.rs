use std::collections::BTreeSet;

use lcmm_common::AppError;
use serde::{Deserialize, Serialize};

pub const MAX_FILE_BYTES: usize = 512 * 1024;
pub const MAX_SETTING_BYTES: usize = 32 * 1024;
const MAX_SETTINGS_BYTES: usize = 64 * 1024;
const MAX_PACKAGES: usize = 64;
const MAX_SETTINGS: usize = 64;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Manifest {
    format: String,
    schema: u32,
    game: String,
    pub loader: Option<String>,
    pub packages: Vec<Package>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub manual_mods: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub settings: Vec<Setting>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Package {
    pub namespace: String,
    pub name: String,
    pub version: String,
    pub sha256: String,
    pub direct: bool,
    pub enabled: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Setting {
    pub name: String,
    pub text: String,
}

impl Manifest {
    pub fn new(loader: Option<String>) -> Self {
        Self {
            format: "lcmm-profile".into(),
            schema: 1,
            game: "lethal-company".into(),
            loader,
            packages: Vec::new(),
            manual_mods: Vec::new(),
            settings: Vec::new(),
        }
    }

    pub fn decode(text: &str) -> Result<Self, AppError> {
        if text.len() > MAX_FILE_BYTES {
            return Err(AppError::ShareTooLarge);
        }
        let manifest: Self = serde_json::from_str(text.trim_start_matches('\u{feff}'))
            .map_err(|_| AppError::ShareInvalid)?;
        manifest.validate()?;
        Ok(manifest)
    }

    pub fn encode(&self) -> Result<Vec<u8>, AppError> {
        self.validate()?;
        let output = serde_json::to_vec_pretty(self).map_err(|_| AppError::ShareInvalid)?;
        if output.len() > MAX_FILE_BYTES {
            return Err(AppError::ShareTooLarge);
        }
        Ok(output)
    }

    fn validate(&self) -> Result<(), AppError> {
        if self.format != "lcmm-profile"
            || self.schema != 1
            || self.game != "lethal-company"
            || (self.loader.is_none()
                && !(self.packages.is_empty()
                    && self.settings.is_empty()
                    && self.manual_mods.is_empty()))
        {
            return Err(AppError::ShareInvalid);
        }
        if self.packages.len() >= MAX_PACKAGES
            || self.manual_mods.len() > MAX_PACKAGES
            || self.settings.len() > MAX_SETTINGS
            || self
                .settings
                .iter()
                .any(|setting| setting.text.len() > MAX_SETTING_BYTES)
            || self
                .settings
                .iter()
                .map(|setting| setting.text.len())
                .sum::<usize>()
                > MAX_SETTINGS_BYTES
        {
            return Err(AppError::ShareTooLarge);
        }
        let mut packages = BTreeSet::new();
        let mut settings = BTreeSet::new();
        if self.packages.iter().any(|package| {
            !packages.insert((
                package.namespace.to_ascii_lowercase(),
                package.name.to_ascii_lowercase(),
            ))
        }) || self
            .manual_mods
            .iter()
            .any(|name| name.is_empty() || name.len() > 256 || name.chars().any(char::is_control))
            || self.settings.iter().any(|setting| {
                setting.name.is_empty()
                    || !settings.insert(setting.name.to_lowercase())
                    || setting.text.contains('\0')
            })
        {
            return Err(AppError::ShareInvalid);
        }
        Ok(())
    }
}
