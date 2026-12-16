use std::{collections::VecDeque, ffi::OsStr, sync::Mutex};

use lcmm_catalog::{Catalog, PackageRef, parse_install_uri};
use lcmm_common::AppError;
use serde::Serialize;
use tauri::State;

use crate::prototype::blocking;

#[cfg(windows)]
mod association;

const LINK_ARGUMENT: &str = "--thunderstore-link";
const MAX_REQUESTS: usize = 16;

#[derive(Default)]
pub struct Activation(Mutex<VecDeque<Result<PackageRef, AppError>>>);

impl Activation {
    pub fn receive(&self, args: impl IntoIterator<Item = impl AsRef<OsStr>>) -> bool {
        let mut args = args.into_iter();
        if !args.next().is_some_and(|arg| arg.as_ref() == LINK_ARGUMENT) {
            return false;
        }
        let parsed = match (args.next(), args.next()) {
            (Some(uri), None) => uri
                .as_ref()
                .to_str()
                .ok_or(AppError::CatalogInvalidLink)
                .and_then(parse_install_uri),
            _ => Err(AppError::CatalogInvalidLink),
        };
        let Ok(mut pending) = self.0.lock() else {
            return false;
        };
        if pending.contains(&parsed) || pending.len() > MAX_REQUESTS {
            return false;
        }
        if pending.len() == MAX_REQUESTS {
            pending.push_back(Err(AppError::ProtocolQueueFull));
        } else {
            pending.push_back(parsed);
        }
        true
    }

    fn take(&self) -> Result<Option<PackageRef>, AppError> {
        self.0
            .lock()
            .map_err(|_| AppError::OperationFailed)?
            .pop_front()
            .transpose()
    }
}

#[tauri::command]
pub async fn protocol_take(
    activation: State<'_, Activation>,
    catalog: State<'_, std::sync::Arc<Catalog>>,
) -> Result<Option<PackageRef>, AppError> {
    let Some(package) = activation.take()? else {
        return Ok(None);
    };
    let catalog = catalog.inner().clone();
    blocking(move || {
        catalog
            .detail(&package, false)
            .map(|detail| Some(detail.data.package))
    })
    .await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProtocolStatus {
    state: &'static str,
    handler: Option<String>,
    can_disable: bool,
}

#[tauri::command]
pub async fn protocol_status() -> Result<ProtocolStatus, AppError> {
    #[cfg(windows)]
    {
        blocking(|| association::status(None).map_err(|_| AppError::OperationFailed)).await
    }
    #[cfg(not(windows))]
    Ok(ProtocolStatus {
        state: "unsupported",
        handler: None,
        can_disable: false,
    })
}

#[tauri::command]
pub async fn protocol_set_enabled(enabled: bool) -> Result<ProtocolStatus, AppError> {
    #[cfg(windows)]
    {
        blocking(move || association::status(Some(enabled)).map_err(|_| AppError::OperationFailed))
            .await
    }
    #[cfg(not(windows))]
    {
        let _ = enabled;
        protocol_status().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_single_explicit_uri_and_retains_it_until_the_ui_is_ready() {
        let activation = Activation::default();
        assert!(!activation.receive(["ordinary-start"]));
        let uri = "ror2mm://v1/install/thunderstore.io/Fixture/Example/1.2.3/";
        assert!(activation.receive([LINK_ARGUMENT, uri]));
        assert_eq!(
            activation.take().unwrap().unwrap().version.as_deref(),
            Some("1.2.3")
        );
        assert!(activation.receive([LINK_ARGUMENT, uri, "extra"]));
        assert!(matches!(
            activation.take(),
            Err(AppError::CatalogInvalidLink)
        ));
    }

    #[test]
    fn preserves_request_order_across_invalid_and_duplicate_activations() {
        let activation = Activation::default();
        let first = "ror2mm://v1/install/thunderstore.io/A/B/1.0.0/";
        let last = "ror2mm://v1/install/thunderstore.io/A/B/1.1.0/";
        assert!(activation.receive([LINK_ARGUMENT, first]));
        assert!(activation.receive([LINK_ARGUMENT, "invalid"]));
        assert!(!activation.receive([LINK_ARGUMENT, first]));
        assert!(activation.receive([LINK_ARGUMENT, last]));
        assert_eq!(
            activation.take(),
            Ok(Some(parse_install_uri(first).unwrap()))
        );
        assert_eq!(activation.take(), Err(AppError::CatalogInvalidLink));
        assert_eq!(
            activation.take(),
            Ok(Some(parse_install_uri(last).unwrap()))
        );
        assert_eq!(activation.take(), Ok(None));
    }

    #[test]
    fn bounds_a_burst_without_discarding_earlier_requests() {
        let activation = Activation::default();
        for index in 0..100 {
            let uri = format!("ror2mm://v1/install/thunderstore.io/A/B/1.0.{index}/");
            activation.receive([LINK_ARGUMENT, &uri]);
        }
        for index in 0..MAX_REQUESTS {
            assert_eq!(
                activation.take().unwrap().unwrap().version,
                Some(format!("1.0.{index}"))
            );
        }
        assert_eq!(activation.take(), Err(AppError::ProtocolQueueFull));
        assert_eq!(activation.take(), Ok(None));
    }

    #[test]
    #[ignore = "reads a versioned Thunderstore listing without opening the browser or game"]
    fn live_activation_previews_exact_version_without_installing() {
        let temp = tempfile::tempdir().unwrap();
        let catalog = Catalog::new(temp.path().join("catalog"));
        let store = lcmm_install::Store::new(temp.path().to_owned());
        let target = store.create_profile("Preview").unwrap();
        let activation = Activation::default();
        let uri = "ror2mm://v1/install/thunderstore.io/notnotnotswipez/MoreCompany/1.13.0/";
        assert!(activation.receive([LINK_ARGUMENT, uri]));
        let requested = activation.take().unwrap().unwrap();
        let confirmed = catalog.detail(&requested, false).unwrap().data.package;
        assert_eq!(requested, confirmed);
        let plan = store
            .preview_requested(target.id, &confirmed, &catalog)
            .unwrap();
        let preview = serde_json::to_value(plan).unwrap();
        assert_eq!(preview["root"]["version"], "1.13.0");
        assert!(
            preview["packages"]
                .as_array()
                .unwrap()
                .iter()
                .any(|p| p["name"] == "BepInExPack")
        );
        assert!(store.installed_mods(target.id).unwrap().is_empty());
    }
}
