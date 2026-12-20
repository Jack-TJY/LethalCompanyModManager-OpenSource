//! Message framing and payloads from `docs/contracts/navigator-bridge.md`.

use std::io::{self, Read, Write};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

pub const PROTOCOL: u32 = 1;
pub const MAX_HEADER: usize = 16 * 1024;
pub const MAX_PAYLOAD: usize = 4 * 1024 * 1024;

#[derive(Debug)]
pub enum FrameError {
    /// The peer closed the connection or the socket failed.
    Io(io::ErrorKind),
    /// A length prefix was outside the protocol limits.
    TooLarge,
    /// The header was not a JSON object with a string `type`.
    Malformed,
}

impl From<io::Error> for FrameError {
    fn from(error: io::Error) -> Self {
        Self::Io(error.kind())
    }
}

#[derive(Debug)]
pub struct Message {
    pub kind: String,
    pub header: Map<String, Value>,
    pub payload: Vec<u8>,
}

pub fn write_message(writer: &mut impl Write, header: &Value, payload: &[u8]) -> io::Result<()> {
    let json = serde_json::to_vec(header).map_err(io::Error::other)?;
    if json.is_empty() || json.len() > MAX_HEADER || payload.len() > MAX_PAYLOAD {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "bridge message exceeds its limits",
        ));
    }
    let mut message = Vec::with_capacity(8 + json.len() + payload.len());
    message.extend_from_slice(&(json.len() as u32).to_le_bytes());
    message.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    message.extend_from_slice(&json);
    message.extend_from_slice(payload);
    writer.write_all(&message)?;
    writer.flush()
}

/// Reads one message. `Ok(None)` means the peer closed the connection between messages.
pub fn read_message(reader: &mut impl Read) -> Result<Option<Message>, FrameError> {
    let mut prefix = [0; 8];
    let mut filled = 0;
    while filled < prefix.len() {
        match reader.read(&mut prefix[filled..]) {
            Ok(0) if filled == 0 => return Ok(None),
            Ok(0) => return Err(FrameError::Io(io::ErrorKind::UnexpectedEof)),
            Ok(read) => filled += read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error.into()),
        }
    }
    let header_length = u32::from_le_bytes(prefix[..4].try_into().unwrap()) as usize;
    let payload_length = u32::from_le_bytes(prefix[4..].try_into().unwrap()) as usize;
    if header_length == 0 || header_length > MAX_HEADER || payload_length > MAX_PAYLOAD {
        return Err(FrameError::TooLarge);
    }
    let mut header = vec![0; header_length];
    reader.read_exact(&mut header)?;
    let mut payload = vec![0; payload_length];
    reader.read_exact(&mut payload)?;
    let Ok(Value::Object(header)) = serde_json::from_slice::<Value>(&header) else {
        return Err(FrameError::Malformed);
    };
    let Some(kind) = header
        .get("type")
        .and_then(Value::as_str)
        .map(str::to_owned)
    else {
        return Err(FrameError::Malformed);
    };
    Ok(Some(Message {
        kind,
        header,
        payload,
    }))
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HelloAck {
    pub protocol: u32,
    pub mod_version: String,
    pub game_version: Option<i64>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub phase: String,
    pub radar_target: Option<String>,
    pub screen_mode: String,
    pub run_in_background: bool,
    pub capture: Option<Capture>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Capture {
    pub width: u32,
    pub height: u32,
    pub max_fps: u32,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FrameMeta {
    pub seq: u64,
    pub width: u32,
    pub height: u32,
    pub format: String,
    pub captured_at_ms: i64,
}

pub fn decode<T: for<'de> Deserialize<'de>>(message: &Message) -> Option<T> {
    serde_json::from_value(Value::Object(message.header.clone())).ok()
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use serde_json::json;

    use super::*;

    fn raw(header: &[u8], payload: &[u8]) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&(header.len() as u32).to_le_bytes());
        bytes.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        bytes.extend_from_slice(header);
        bytes.extend_from_slice(payload);
        bytes
    }

    #[test]
    fn messages_round_trip_with_payload() {
        let mut buffer = Vec::new();
        write_message(
            &mut buffer,
            &json!({ "type": "map_frame", "seq": 3 }),
            b"jpeg",
        )
        .unwrap();
        let message = read_message(&mut Cursor::new(buffer)).unwrap().unwrap();
        assert_eq!(message.kind, "map_frame");
        assert_eq!(message.header["seq"], 3);
        assert_eq!(message.payload, b"jpeg");
    }

    #[test]
    fn clean_end_of_stream_is_not_an_error() {
        assert!(
            read_message(&mut Cursor::new(Vec::new()))
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn truncated_messages_fail() {
        let mut bytes = raw(br#"{"type":"status"}"#, b"");
        bytes.truncate(bytes.len() - 2);
        assert!(matches!(
            read_message(&mut Cursor::new(bytes)),
            Err(FrameError::Io(io::ErrorKind::UnexpectedEof))
        ));
        assert!(matches!(
            read_message(&mut Cursor::new(vec![1, 0, 0])),
            Err(FrameError::Io(io::ErrorKind::UnexpectedEof))
        ));
    }

    #[test]
    fn limits_are_checked_before_reading_bodies() {
        let mut oversized_header = Vec::new();
        oversized_header.extend_from_slice(&((MAX_HEADER + 1) as u32).to_le_bytes());
        oversized_header.extend_from_slice(&0u32.to_le_bytes());
        assert!(matches!(
            read_message(&mut Cursor::new(oversized_header)),
            Err(FrameError::TooLarge)
        ));
        let mut oversized_payload = Vec::new();
        oversized_payload.extend_from_slice(&2u32.to_le_bytes());
        oversized_payload.extend_from_slice(&((MAX_PAYLOAD + 1) as u32).to_le_bytes());
        assert!(matches!(
            read_message(&mut Cursor::new(oversized_payload)),
            Err(FrameError::TooLarge)
        ));
        assert!(matches!(
            read_message(&mut Cursor::new(raw(b"", b""))),
            Err(FrameError::TooLarge)
        ));
        assert!(
            write_message(
                &mut Vec::new(),
                &json!({ "type": "map_frame" }),
                &vec![0; MAX_PAYLOAD + 1]
            )
            .is_err()
        );
    }

    #[test]
    fn headers_must_be_objects_with_a_type() {
        for header in [&b"[1,2]"[..], b"{\"seq\":1}", b"{\"type\":7}", b"not json"] {
            assert!(matches!(
                read_message(&mut Cursor::new(raw(header, b""))),
                Err(FrameError::Malformed)
            ));
        }
    }

    #[test]
    fn status_decodes_from_the_contract_example() {
        let mut buffer = Vec::new();
        let header = json!({
            "type": "status",
            "phase": "landed",
            "radarTarget": null,
            "screenMode": "exclusive_fullscreen",
            "runInBackground": true,
            "capture": { "width": 512, "height": 512, "maxFps": 20 },
        });
        write_message(&mut buffer, &header, &[]).unwrap();
        let message = read_message(&mut Cursor::new(buffer)).unwrap().unwrap();
        let status: Status = decode(&message).unwrap();
        assert_eq!(status.screen_mode, "exclusive_fullscreen");
        assert_eq!(status.capture.unwrap().max_fps, 20);
    }
}
