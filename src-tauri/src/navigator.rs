//! Navigator Radar window and its link to the companion plugin (M2-09).

use std::{path::PathBuf, sync::Mutex};

use lcmm_common::AppError;
use lcmm_install::BridgeState;
use lcmm_navigator::{Link, Update};
use serde::Serialize;
use serde_json::json;
use tauri::{
    AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindowBuilder, WindowEvent,
    ipc::{Channel, InvokeResponseBody},
};
use uuid::Uuid;

use crate::prototype::Prototype;

pub const LABEL: &str = "navigator-radar";

/// The companion plugin built by scripts/build-navigator-bridge.ps1; empty if it was not built.
static BRIDGE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/navigator-bridge.dll"));

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BridgeStatus {
    Installed,
    Missing,
    Outdated,
    ProfileIncomplete,
    /// This manager build does not contain the plugin, and the profile has none.
    Unavailable,
}

/// The radar must keep drawing while the game has focus. Tauri's throttling switch is not
/// implemented for WebView2, so the radar gets its own WebView2 environment with Chromium's
/// background, renderer and occlusion throttling turned off. The first flag keeps WebView2's
/// defaults that `additional_browser_args` would otherwise replace.
const BROWSER_ARGS: &str = "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection \
    --disable-background-timer-throttling --disable-renderer-backgrounding \
    --disable-backgrounding-occluded-windows";

pub struct Radar {
    webview_data: PathBuf,
    link: Mutex<Option<Link>>,
}

impl Radar {
    pub fn new(webview_data: PathBuf) -> Self {
        Self {
            webview_data,
            link: Mutex::new(None),
        }
    }

    fn replace(&self, link: Option<Link>) {
        let previous = match self.link.lock() {
            Ok(mut slot) => std::mem::replace(&mut *slot, link),
            Err(_) => return,
        };
        // Joining happens outside the lock; it returns promptly because stop shuts the socket.
        if let Some(previous) = previous {
            previous.stop();
        }
    }
}

/// Whether the selected profile has the companion plugin the radar needs.
#[tauri::command]
pub async fn navigator_bridge_status(
    prototype: State<'_, Prototype>,
    profile_id: Uuid,
) -> Result<BridgeStatus, AppError> {
    let state = prototype.navigator_bridge_state(profile_id, BRIDGE)?;
    Ok(match (state, BRIDGE.is_empty()) {
        (BridgeState::ProfileIncomplete, _) => BridgeStatus::ProfileIncomplete,
        (BridgeState::Installed, _) => BridgeStatus::Installed,
        // Without a bundled build there is nothing to compare against or update to.
        (BridgeState::Outdated, true) => BridgeStatus::Installed,
        (BridgeState::Missing, true) => BridgeStatus::Unavailable,
        (BridgeState::Outdated, false) => BridgeStatus::Outdated,
        (BridgeState::Missing, false) => BridgeStatus::Missing,
    })
}

/// Installs or updates the companion plugin in the profile, after the user agreed to it.
#[tauri::command]
pub async fn navigator_bridge_install(
    prototype: State<'_, Prototype>,
    profile_id: Uuid,
) -> Result<(), AppError> {
    prototype.install_navigator_bridge(profile_id, BRIDGE)
}

#[tauri::command]
pub async fn navigator_open(
    app: AppHandle,
    prototype: State<'_, Prototype>,
    radar: State<'_, Radar>,
    profile_id: Uuid,
) -> Result<(), AppError> {
    prototype.profile_runtime(profile_id)?;
    if let Some(window) = app.get_webview_window(LABEL) {
        let _ = window.emit_to(LABEL, "navigator-profile", profile_id);
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
        return Ok(());
    }
    let url = WebviewUrl::App(format!("index.html?view=radar&profile={profile_id}").into());
    let window = WebviewWindowBuilder::new(&app, LABEL, url)
        .title("领航员雷达")
        .inner_size(720.0, 760.0)
        .min_inner_size(320.0, 360.0)
        .data_directory(radar.webview_data.clone())
        .additional_browser_args(BROWSER_ARGS)
        .build()
        .map_err(|_| AppError::OperationFailed)?;
    let handle = app.clone();
    window.on_window_event(move |event| {
        if matches!(event, WindowEvent::Destroyed) {
            handle.state::<Radar>().replace(None);
        }
    });
    Ok(())
}

/// Starts (or restarts) the link for a profile. Updates arrive on `channel` as binary messages:
/// a little-endian u32 JSON length, the JSON, then the JPEG bytes for frames.
#[tauri::command]
pub async fn navigator_connect(
    app: AppHandle,
    prototype: State<'_, Prototype>,
    radar: State<'_, Radar>,
    profile_id: Uuid,
    channel: Channel<InvokeResponseBody>,
) -> Result<(), AppError> {
    let runtime = prototype.profile_runtime(profile_id)?;
    let version = app.package_info().version.to_string();
    radar.replace(None);
    let link = Link::spawn(runtime, version, move |update| {
        let _ = channel.send(InvokeResponseBody::Raw(encode(update)));
    });
    radar.replace(Some(link));
    Ok(())
}

#[tauri::command]
pub async fn navigator_disconnect(radar: State<'_, Radar>) -> Result<(), AppError> {
    radar.replace(None);
    Ok(())
}

fn encode(update: Update) -> Vec<u8> {
    let (header, payload) = match update {
        Update::State(state) => (json!({ "kind": "state", "link": state }), Vec::new()),
        Update::Status(status) => (json!({ "kind": "status", "status": status }), Vec::new()),
        Update::Frame(meta, jpeg) => (json!({ "kind": "frame", "frame": meta }), jpeg),
    };
    let header = serde_json::to_vec(&header).unwrap_or_default();
    let mut message = Vec::with_capacity(4 + header.len() + payload.len());
    message.extend_from_slice(&(header.len() as u32).to_le_bytes());
    message.extend_from_slice(&header);
    message.extend_from_slice(&payload);
    message
}

#[cfg(test)]
mod tests {
    use lcmm_navigator::{FrameMeta, LinkState};

    use super::*;

    fn split(message: &[u8]) -> (serde_json::Value, &[u8]) {
        let length = u32::from_le_bytes(message[..4].try_into().unwrap()) as usize;
        (
            serde_json::from_slice(&message[4..4 + length]).unwrap(),
            &message[4 + length..],
        )
    }

    #[test]
    fn updates_encode_as_length_prefixed_json_and_payload() {
        let message = encode(Update::State(LinkState::Rejected {
            code: "BUSY".into(),
        }));
        let (header, payload) = split(&message);
        assert_eq!(
            header,
            json!({ "kind": "state", "link": { "state": "rejected", "code": "BUSY" } })
        );
        assert!(payload.is_empty());
        let meta = FrameMeta {
            seq: 9,
            width: 2,
            height: 3,
            format: "jpeg".into(),
            captured_at_ms: 1,
        };
        let message = encode(Update::Frame(meta, vec![0xFF, 0xD8]));
        let (header, payload) = split(&message);
        assert_eq!(header["kind"], "frame");
        assert_eq!(header["frame"]["seq"], 9);
        assert_eq!(header["frame"]["capturedAtMs"], 1);
        assert_eq!(payload, [0xFF, 0xD8]);
    }
}
