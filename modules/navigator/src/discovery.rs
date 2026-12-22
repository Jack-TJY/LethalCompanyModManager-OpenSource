//! The file the companion plugin writes so the manager can find its bridge.

use std::{
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

/// Relative to the BepInEx root, which is a profile's `runtime/` folder.
pub const DISCOVERY_FILE: &str = "BepInEx/lcmm/navigator-bridge.json";
const MAX_SIZE: u64 = 4 * 1024;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Discovery {
    pub protocol: u32,
    pub port: u16,
    pub token: String,
    pub pid: u32,
}

#[derive(Debug, Eq, PartialEq)]
pub enum DiscoveryError {
    /// The file exists but is not a plain file within the size limit.
    Unsafe,
    /// The file could not be read or does not match the contract.
    Invalid,
}

pub fn discovery_path(runtime: &Path) -> PathBuf {
    runtime.join(DISCOVERY_FILE)
}

/// `Ok(None)` while the game has not started the bridge yet.
pub fn read_discovery(runtime: &Path) -> Result<Option<Discovery>, DiscoveryError> {
    let path = discovery_path(runtime);
    let metadata = match fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(DiscoveryError::Invalid),
    };
    if !metadata.is_file() || is_reparse(&metadata) || metadata.len() > MAX_SIZE {
        return Err(DiscoveryError::Unsafe);
    }
    let mut text = String::new();
    match fs::File::open(&path) {
        Ok(file) => file
            .take(MAX_SIZE + 1)
            .read_to_string(&mut text)
            .map_err(|_| DiscoveryError::Invalid)?,
        // The game removes the file on exit; treat a race with that as "not running".
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(DiscoveryError::Invalid),
    };
    let discovery: Discovery = serde_json::from_str(&text).map_err(|_| DiscoveryError::Invalid)?;
    let token_ok = discovery.token.len() == 64
        && discovery
            .token
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte));
    if discovery.port == 0 || !token_ok {
        return Err(DiscoveryError::Invalid);
    }
    Ok(Some(discovery))
}

#[cfg(windows)]
fn is_reparse(metadata: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

#[cfg(not(windows))]
fn is_reparse(metadata: &fs::Metadata) -> bool {
    metadata.file_type().is_symlink()
}

/// Test and fake-bridge helper: writes a discovery file the same way the plugin does.
pub fn write_discovery(runtime: &Path, discovery: &Discovery) -> io::Result<()> {
    let path = discovery_path(runtime);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let temporary = path.with_extension("json.tmp");
    fs::write(
        &temporary,
        serde_json::to_vec(discovery).map_err(io::Error::other)?,
    )?;
    fs::rename(temporary, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Discovery {
        Discovery {
            protocol: 1,
            port: 50123,
            token: "ab".repeat(32),
            pid: 42,
        }
    }

    #[test]
    fn missing_file_means_the_game_is_not_running() {
        let runtime = tempfile::tempdir().unwrap();
        assert_eq!(read_discovery(runtime.path()), Ok(None));
    }

    #[test]
    fn valid_files_round_trip() {
        let runtime = tempfile::tempdir().unwrap();
        write_discovery(runtime.path(), &sample()).unwrap();
        assert_eq!(read_discovery(runtime.path()), Ok(Some(sample())));
    }

    #[test]
    fn invalid_tokens_and_ports_are_rejected() {
        let runtime = tempfile::tempdir().unwrap();
        for discovery in [
            Discovery {
                token: "AB".repeat(32),
                ..sample()
            },
            Discovery {
                token: "ab".repeat(31),
                ..sample()
            },
            Discovery {
                port: 0,
                ..sample()
            },
        ] {
            write_discovery(runtime.path(), &discovery).unwrap();
            assert_eq!(read_discovery(runtime.path()), Err(DiscoveryError::Invalid));
        }
        fs::write(discovery_path(runtime.path()), b"{not json").unwrap();
        assert_eq!(read_discovery(runtime.path()), Err(DiscoveryError::Invalid));
    }

    #[test]
    fn oversized_files_and_directories_are_unsafe() {
        let runtime = tempfile::tempdir().unwrap();
        let path = discovery_path(runtime.path());
        fs::create_dir_all(&path).unwrap();
        assert_eq!(read_discovery(runtime.path()), Err(DiscoveryError::Unsafe));
        fs::remove_dir(&path).unwrap();
        fs::write(&path, vec![b' '; 5000]).unwrap();
        assert_eq!(read_discovery(runtime.path()), Err(DiscoveryError::Unsafe));
    }
}
