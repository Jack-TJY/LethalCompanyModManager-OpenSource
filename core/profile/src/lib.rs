use lcmm_common::AppError;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Deserialize, Serialize)]
pub struct ProfileFile {
    schema: u32,
    id: Uuid,
    pub name: String,
}

impl ProfileFile {
    pub fn new(id: Uuid, name: &str) -> Result<Self, AppError> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 48 || name.chars().any(char::is_control) {
            return Err(AppError::InvalidProfileName);
        }
        Ok(Self {
            schema: 1,
            id,
            name: name.to_owned(),
        })
    }

    pub fn matches(&self, id: Uuid) -> bool {
        self.schema == 1 && self.id == id
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    pub id: Uuid,
    pub name: String,
    pub installed: bool,
}
