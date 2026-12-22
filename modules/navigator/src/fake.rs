//! A stand-in for the companion plugin, serving synthetic radar frames.
//! Used by tests and by the `navigator-fake-bridge` dev binary; never shipped to players.

use std::{
    io,
    net::{Ipv4Addr, Shutdown, TcpListener, TcpStream},
    path::{Path, PathBuf},
    process,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use serde_json::json;

use crate::{
    discovery::{Discovery, discovery_path, write_discovery},
    protocol::{self, PROTOCOL, Status},
};

/// Synthetic frames from `tests/fixtures/navigator/`.
pub const FRAMES: [&[u8]; 8] = [
    include_bytes!("../../../tests/fixtures/navigator/frame-0.jpg"),
    include_bytes!("../../../tests/fixtures/navigator/frame-1.jpg"),
    include_bytes!("../../../tests/fixtures/navigator/frame-2.jpg"),
    include_bytes!("../../../tests/fixtures/navigator/frame-3.jpg"),
    include_bytes!("../../../tests/fixtures/navigator/frame-4.jpg"),
    include_bytes!("../../../tests/fixtures/navigator/frame-5.jpg"),
    include_bytes!("../../../tests/fixtures/navigator/frame-6.jpg"),
    include_bytes!("../../../tests/fixtures/navigator/frame-7.jpg"),
];
const FRAME_SIZE: u32 = 320;

#[derive(Clone)]
pub struct FakeOptions {
    pub fps: u32,
    /// Advertise this token instead of the real one, to exercise `TOKEN_REJECTED`.
    pub advertised_token: Option<String>,
    /// Answer every handshake with this error code.
    pub reject: Option<String>,
    pub status: Status,
}

impl Default for FakeOptions {
    fn default() -> Self {
        Self {
            fps: 20,
            advertised_token: None,
            reject: None,
            status: Status {
                phase: "landed".into(),
                radar_target: Some("Navigator test".into()),
                screen_mode: "fullscreen_window".into(),
                run_in_background: true,
                capture: Some(protocol::Capture {
                    width: FRAME_SIZE,
                    height: FRAME_SIZE,
                    max_fps: 20,
                }),
            },
        }
    }
}

pub struct FakeBridge {
    runtime: PathBuf,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl FakeBridge {
    pub fn start(runtime: &Path, options: FakeOptions) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let token = token();
        write_discovery(
            runtime,
            &Discovery {
                protocol: PROTOCOL,
                port,
                token: options.advertised_token.clone().unwrap_or(token.clone()),
                pid: process::id(),
            },
        )?;
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let thread = thread::spawn(move || {
            while !flag.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => serve(stream, &token, &options, &flag),
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(20));
                    }
                    Err(_) => return,
                }
            }
        });
        Ok(Self {
            runtime: runtime.to_path_buf(),
            stop,
            thread: Some(thread),
        })
    }

    /// Stops serving and removes the discovery file, like the plugin does when the game exits.
    pub fn stop(mut self) {
        self.halt();
    }

    fn halt(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
            let _ = std::fs::remove_file(discovery_path(&self.runtime));
        }
    }
}

impl Drop for FakeBridge {
    fn drop(&mut self) {
        self.halt();
    }
}

fn token() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|time| time.as_nanos())
        .unwrap_or_default();
    format!("{nanos:032x}{:032x}", nanos ^ u128::from(process::id()))
}

fn serve(mut stream: TcpStream, token: &str, options: &FakeOptions, stop: &AtomicBool) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let Ok(Some(hello)) = protocol::read_message(&mut stream) else {
        return;
    };
    let token_ok = hello.header.get("token").and_then(|value| value.as_str()) == Some(token);
    let protocol_ok = hello
        .header
        .get("protocol")
        .and_then(|value| value.as_u64())
        == Some(u64::from(PROTOCOL));
    let refusal = options.reject.clone().or_else(|| {
        (!protocol_ok)
            .then(|| "PROTOCOL_UNSUPPORTED".to_owned())
            .or_else(|| (!token_ok).then(|| "TOKEN_REJECTED".to_owned()))
    });
    if hello.kind != "hello" || refusal.is_some() {
        let code = refusal.unwrap_or_else(|| "HANDSHAKE_TIMEOUT".into());
        let _ =
            protocol::write_message(&mut stream, &json!({ "type": "error", "code": code }), &[]);
        return;
    }
    let ack = json!({ "type": "hello_ack", "protocol": PROTOCOL, "modVersion": "fake", "gameVersion": 73 });
    if protocol::write_message(&mut stream, &ack, &[]).is_err() {
        return;
    }
    let closed = Arc::new(AtomicBool::new(false));
    if let Ok(mut reader) = stream.try_clone() {
        let closed = closed.clone();
        let _ = reader.set_read_timeout(None);
        thread::spawn(move || {
            while let Ok(Some(message)) = protocol::read_message(&mut reader) {
                if message.kind == "bye" {
                    break;
                }
            }
            closed.store(true, Ordering::Relaxed);
        });
    }
    let mut status = json!(options.status);
    status["type"] = json!("status");
    let interval = Duration::from_secs_f64(1.0 / f64::from(options.fps.clamp(1, 60)));
    let mut next_status = Instant::now();
    let mut sequence = 0u64;
    while !stop.load(Ordering::Relaxed) && !closed.load(Ordering::Relaxed) {
        if Instant::now() >= next_status {
            next_status += Duration::from_secs(1);
            if protocol::write_message(&mut stream, &status, &[]).is_err() {
                break;
            }
        }
        sequence += 1;
        let header = json!({
            "type": "map_frame",
            "seq": sequence,
            "width": FRAME_SIZE,
            "height": FRAME_SIZE,
            "format": "jpeg",
            "capturedAtMs": SystemTime::now().duration_since(UNIX_EPOCH).map(|time| time.as_millis() as i64).unwrap_or_default(),
        });
        let frame = FRAMES[(sequence % FRAMES.len() as u64) as usize];
        if protocol::write_message(&mut stream, &header, frame).is_err() {
            break;
        }
        thread::sleep(interval);
    }
    let _ = stream.shutdown(Shutdown::Both);
}
