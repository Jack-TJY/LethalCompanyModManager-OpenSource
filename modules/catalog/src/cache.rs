use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use lcmm_common::AppError;
use serde::{Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};

pub(crate) const MAX_BYTES: usize = 512 * 1024;
const MAX_ENTRIES: usize = 48;
const FRESH_SECONDS: u64 = 600;

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Source {
    Network,
    Cache,
    StaleCache,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogValue<T> {
    pub data: T,
    pub source: Source,
    pub fetched_at: u64,
}

impl<T> CatalogValue<T> {
    pub(crate) fn map<U>(self, transform: impl FnOnce(T) -> U) -> CatalogValue<U> {
        CatalogValue {
            data: transform(self.data),
            source: self.source,
            fetched_at: self.fetched_at,
        }
    }
}

#[derive(Clone)]
pub(crate) struct Cache {
    directory: PathBuf,
    extension: &'static str,
}

impl Cache {
    pub(crate) fn new(root: PathBuf) -> Self {
        Self {
            directory: root.join("v1"),
            extension: ".json",
        }
    }

    pub(crate) fn images(directory: PathBuf) -> Self {
        Self {
            directory,
            extension: ".image",
        }
    }

    pub(crate) fn get<T: DeserializeOwned>(
        &self,
        key: &str,
        refresh: bool,
        fetch: impl FnOnce() -> Result<Vec<u8>, AppError>,
    ) -> Result<CatalogValue<T>, AppError> {
        self.get_decoded(key, refresh, fetch, |bytes| {
            serde_json::from_slice(bytes).map_err(|_| AppError::CatalogInvalidResponse)
        })
    }

    pub(crate) fn get_decoded<T>(
        &self,
        key: &str,
        refresh: bool,
        fetch: impl FnOnce() -> Result<Vec<u8>, AppError>,
        decode: impl Fn(&[u8]) -> Result<T, AppError>,
    ) -> Result<CatalogValue<T>, AppError> {
        let path = self.directory.join(format!(
            "{}{}",
            hex::encode(Sha256::digest(key)),
            self.extension
        ));
        let cached = match read(&path, &decode) {
            Some(entry) if !refresh && now().saturating_sub(entry.fetched_at) < FRESH_SECONDS => {
                return Ok(entry);
            }
            other => other,
        };

        match fetch().and_then(|bytes| decode_bounded(&bytes, &decode).map(|data| (data, bytes))) {
            Ok((data, bytes)) => {
                self.write(&path, &bytes);
                Ok(CatalogValue {
                    data,
                    source: Source::Network,
                    fetched_at: now(),
                })
            }
            Err(
                error @ (AppError::CatalogUnavailable
                | AppError::CatalogBusy
                | AppError::CatalogInvalidResponse),
            ) => cached
                .map(|entry| CatalogValue {
                    source: Source::StaleCache,
                    ..entry
                })
                .ok_or(error),
            Err(error) => Err(error),
        }
    }

    fn write(&self, path: &Path, bytes: &[u8]) {
        if fs::create_dir_all(&self.directory).is_err() {
            return;
        }
        if let Ok(mut pending) = tempfile::Builder::new()
            .prefix("pending-")
            .tempfile_in(&self.directory)
            && pending.write_all(bytes).is_ok()
            && pending.persist(path).is_ok()
        {
            self.prune();
        }
    }

    fn prune(&self) {
        let Ok(entries) = fs::read_dir(&self.directory) else {
            return;
        };
        let mut entries: Vec<_> = entries
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name();
                let key = name.to_str()?.strip_suffix(self.extension)?;
                if key.len() != 64 || !key.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                    return None;
                }
                let metadata = entry.metadata().ok()?;
                metadata
                    .is_file()
                    .then(|| (metadata.modified().unwrap_or(UNIX_EPOCH), entry.path()))
            })
            .collect();
        let excess = entries.len().saturating_sub(MAX_ENTRIES);
        if excess > 0 {
            entries.sort_unstable();
            for (_, path) in entries.into_iter().take(excess) {
                let _ = fs::remove_file(path);
            }
        }
    }
}

fn read<T>(path: &Path, decode: &impl Fn(&[u8]) -> Result<T, AppError>) -> Option<CatalogValue<T>> {
    let file = File::open(path).ok()?;
    let fetched_at = epoch(file.metadata().ok()?.modified().ok()?);
    let mut bytes = Vec::new();
    file.take((MAX_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .ok()?;
    Some(CatalogValue {
        data: decode_bounded(&bytes, decode).ok()?,
        source: Source::Cache,
        fetched_at,
    })
}

fn decode_bounded<T>(
    bytes: &[u8],
    decode: &impl Fn(&[u8]) -> Result<T, AppError>,
) -> Result<T, AppError> {
    if bytes.len() > MAX_BYTES {
        return Err(AppError::CatalogInvalidResponse);
    }
    decode(bytes)
}

fn now() -> u64 {
    epoch(SystemTime::now())
}
fn epoch(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caches_visited_entries_and_falls_back_when_refresh_fails() {
        let directory = tempfile::tempdir().unwrap();
        let cache = Cache::new(directory.path().to_owned());
        let first = cache
            .get::<Vec<String>>("page-1", false, || Ok(br#"["result"]"#.to_vec()))
            .unwrap();
        assert!(matches!(first.source, Source::Network));
        let reused = cache
            .get::<Vec<String>>("page-1", false, || panic!("fresh cache should not fetch"))
            .unwrap();
        assert!(matches!(reused.source, Source::Cache));
        for error in [
            AppError::CatalogUnavailable,
            AppError::CatalogBusy,
            AppError::CatalogInvalidResponse,
        ] {
            let fallback = cache
                .get::<Vec<String>>("page-1", true, || Err(error))
                .unwrap();
            assert!(matches!(fallback.source, Source::StaleCache));
            assert_eq!(fallback.data, first.data);
        }
        assert!(matches!(
            cache.get::<Vec<String>>("page-1", true, || Err(AppError::CatalogNotFound)),
            Err(AppError::CatalogNotFound)
        ));
        assert!(matches!(
            cache.get::<Vec<String>>("unknown", false, || Err(AppError::CatalogUnavailable)),
            Err(AppError::CatalogUnavailable)
        ));
    }

    #[test]
    fn cache_keeps_a_bounded_number_of_entries() {
        let directory = tempfile::tempdir().unwrap();
        let cache = Cache::new(directory.path().to_owned());
        for index in 0..MAX_ENTRIES + 4 {
            cache
                .get::<Vec<String>>(&index.to_string(), false, || Ok(b"[]".to_vec()))
                .unwrap();
        }
        assert_eq!(fs::read_dir(cache.directory).unwrap().count(), MAX_ENTRIES);
    }
}
