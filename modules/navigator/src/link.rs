//! Client side of the bridge: handshake, event stream and the reconnecting link thread.

use std::{
    io,
    net::{Ipv4Addr, Shutdown, SocketAddr, TcpStream},
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use serde::Serialize;
use serde_json::json;

use crate::{
    discovery::{Discovery, read_discovery},
    protocol::{self, FrameError, FrameMeta, HelloAck, PROTOCOL, Status},
};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
/// The bridge sends status about once per second, so five seconds of silence means it is gone.
const SILENCE_TIMEOUT: Duration = Duration::from_secs(5);
const BACKOFF: [Duration; 4] = [
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(4),
    Duration::from_secs(5),
];

#[derive(Debug)]
pub enum LinkError {
    /// The bridge is not reachable; usually the game is not running.
    Unreachable,
    /// The bridge refused the handshake with a contract error code.
    Rejected(String),
    /// The connection broke or went silent.
    Lost,
    /// The bridge sent something outside the contract.
    Protocol,
}

impl From<FrameError> for LinkError {
    fn from(error: FrameError) -> Self {
        match error {
            FrameError::Io(_) => Self::Lost,
            FrameError::TooLarge | FrameError::Malformed => Self::Protocol,
        }
    }
}

pub enum Event {
    Status(Status),
    Frame(FrameMeta, Vec<u8>),
}

pub struct Connection {
    stream: TcpStream,
    pub ack: HelloAck,
}

impl Connection {
    pub fn open(discovery: &Discovery, client_version: &str) -> Result<Self, LinkError> {
        let address = SocketAddr::from((Ipv4Addr::LOCALHOST, discovery.port));
        let mut stream = TcpStream::connect_timeout(&address, CONNECT_TIMEOUT)
            .map_err(|_| LinkError::Unreachable)?;
        let _ = stream.set_nodelay(true);
        stream
            .set_read_timeout(Some(SILENCE_TIMEOUT))
            .and_then(|()| stream.set_write_timeout(Some(SILENCE_TIMEOUT)))
            .map_err(|_| LinkError::Unreachable)?;
        let hello = json!({
            "type": "hello",
            "protocol": PROTOCOL,
            "token": discovery.token,
            "client": "lcmm",
            "clientVersion": client_version,
        });
        protocol::write_message(&mut stream, &hello, &[]).map_err(|_| LinkError::Lost)?;
        let reply = protocol::read_message(&mut stream)?.ok_or(LinkError::Lost)?;
        match reply.kind.as_str() {
            "hello_ack" => {
                let ack: HelloAck = protocol::decode(&reply).ok_or(LinkError::Protocol)?;
                if ack.protocol != PROTOCOL {
                    return Err(LinkError::Rejected("PROTOCOL_UNSUPPORTED".into()));
                }
                Ok(Self { stream, ack })
            }
            "error" => Err(LinkError::Rejected(error_code(&reply))),
            _ => Err(LinkError::Protocol),
        }
    }

    /// Blocks until the next status or frame. Unknown message types are skipped.
    pub fn next_event(&mut self) -> Result<Event, LinkError> {
        loop {
            let message = protocol::read_message(&mut self.stream)?.ok_or(LinkError::Lost)?;
            match message.kind.as_str() {
                "status" => {
                    return protocol::decode(&message)
                        .map(Event::Status)
                        .ok_or(LinkError::Protocol);
                }
                "map_frame" => {
                    let meta: FrameMeta = protocol::decode(&message).ok_or(LinkError::Protocol)?;
                    if meta.format != "jpeg" {
                        continue;
                    }
                    return Ok(Event::Frame(meta, message.payload));
                }
                _ => {}
            }
        }
    }

    fn try_clone(&self) -> io::Result<TcpStream> {
        self.stream.try_clone()
    }

    pub fn close(mut self) {
        let _ = protocol::write_message(&mut self.stream, &json!({ "type": "bye" }), &[]);
        let _ = self.stream.shutdown(Shutdown::Both);
    }
}

fn error_code(message: &protocol::Message) -> String {
    let code = message
        .header
        .get("code")
        .and_then(|code| code.as_str())
        .unwrap_or("UNKNOWN");
    // Codes are shown in the UI; keep them short and plain.
    code.chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
        .take(48)
        .collect()
}

/// What the radar window shows about the link.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum LinkState {
    /// No bridge yet: the game is not running, or it was started without the companion plugin.
    WaitingForGame,
    Connecting,
    #[serde(rename_all = "camelCase")]
    Connected {
        mod_version: String,
        game_version: Option<i64>,
    },
    Rejected {
        code: String,
    },
    /// The discovery file is not a plain, valid file; nothing is connected.
    DiscoveryInvalid,
    Lost,
}

pub enum Update {
    State(LinkState),
    Status(Status),
    Frame(FrameMeta, Vec<u8>),
}

/// A background thread that keeps the radar connected to one profile's bridge until stopped.
pub struct Link {
    stop: Arc<AtomicBool>,
    socket: Arc<Mutex<Option<TcpStream>>>,
    thread: Option<JoinHandle<()>>,
}

impl Link {
    pub fn spawn(
        runtime: PathBuf,
        client_version: String,
        sink: impl FnMut(Update) + Send + 'static,
    ) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let socket = Arc::new(Mutex::new(None));
        let worker = Worker {
            runtime,
            client_version,
            stop: stop.clone(),
            socket: socket.clone(),
            last: None,
        };
        let thread = thread::Builder::new()
            .name("navigator-link".into())
            .spawn(move || worker.run(sink))
            .ok();
        Self {
            stop,
            socket,
            thread,
        }
    }

    /// Stops the thread promptly, even while it waits on the socket.
    pub fn stop(mut self) {
        self.halt();
    }

    fn halt(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Ok(slot) = self.socket.lock()
            && let Some(stream) = slot.as_ref()
        {
            let _ = stream.shutdown(Shutdown::Both);
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.halt();
    }
}

struct Worker {
    runtime: PathBuf,
    client_version: String,
    stop: Arc<AtomicBool>,
    socket: Arc<Mutex<Option<TcpStream>>>,
    last: Option<LinkState>,
}

impl Worker {
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    fn state(&mut self, sink: &mut impl FnMut(Update), state: LinkState) {
        if self.last.as_ref() != Some(&state) {
            self.last = Some(state.clone());
            sink(Update::State(state));
        }
    }

    fn run(mut self, mut sink: impl FnMut(Update)) {
        let mut attempt: usize = 0;
        while !self.stopped() {
            match self.session(&mut sink) {
                Ok(()) => attempt = 0,
                Err(state) => {
                    self.state(&mut sink, state);
                    attempt += 1;
                }
            }
            let step = attempt.saturating_sub(1).min(BACKOFF.len() - 1);
            self.sleep(BACKOFF[step]);
        }
    }

    /// One discovery-connect-stream cycle. `Ok` means a session ran and then ended.
    fn session(&mut self, sink: &mut impl FnMut(Update)) -> Result<(), LinkState> {
        let discovery = match read_discovery(&self.runtime) {
            Ok(Some(discovery)) => discovery,
            Ok(None) => return Err(LinkState::WaitingForGame),
            Err(_) => return Err(LinkState::DiscoveryInvalid),
        };
        if discovery.protocol != PROTOCOL {
            return Err(LinkState::Rejected {
                code: "PROTOCOL_UNSUPPORTED".into(),
            });
        }
        // While retrying after a refusal or a stale file, keep showing that state instead of
        // flickering through "connecting" on every attempt.
        if !matches!(
            self.last,
            Some(
                LinkState::Rejected { .. }
                    | LinkState::WaitingForGame
                    | LinkState::DiscoveryInvalid
            )
        ) {
            self.state(sink, LinkState::Connecting);
        }
        let mut connection = match Connection::open(&discovery, &self.client_version) {
            Ok(connection) => connection,
            // A stale discovery file from a game that has exited.
            Err(LinkError::Unreachable | LinkError::Lost) => return Err(LinkState::WaitingForGame),
            Err(LinkError::Rejected(code)) => return Err(LinkState::Rejected { code }),
            Err(LinkError::Protocol) => {
                return Err(LinkState::Rejected {
                    code: "PROTOCOL_ERROR".into(),
                });
            }
        };
        if let (Ok(clone), Ok(mut slot)) = (connection.try_clone(), self.socket.lock()) {
            *slot = Some(clone);
        }
        if self.stopped() {
            connection.close();
            return Ok(());
        }
        self.state(
            sink,
            LinkState::Connected {
                mod_version: connection.ack.mod_version.clone(),
                game_version: connection.ack.game_version,
            },
        );
        let result = loop {
            match connection.next_event() {
                Ok(Event::Status(status)) => sink(Update::Status(status)),
                Ok(Event::Frame(meta, jpeg)) => sink(Update::Frame(meta, jpeg)),
                Err(_) if self.stopped() => break Ok(()),
                Err(LinkError::Protocol) => {
                    break Err(LinkState::Rejected {
                        code: "PROTOCOL_ERROR".into(),
                    });
                }
                Err(_) => break Err(LinkState::Lost),
            }
        };
        if let Ok(mut slot) = self.socket.lock() {
            *slot = None;
        }
        connection.close();
        result
    }

    fn sleep(&self, duration: Duration) {
        let until = Instant::now() + duration;
        while !self.stopped() && Instant::now() < until {
            thread::sleep(Duration::from_millis(50));
        }
    }
}
