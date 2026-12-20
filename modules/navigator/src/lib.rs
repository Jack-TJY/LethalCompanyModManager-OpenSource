//! Navigator Radar (M2-09): client for the companion plugin's bridge.
//! The wire format is specified in `docs/contracts/navigator-bridge.md`.

pub mod discovery;
pub mod fake;
pub mod link;
pub mod protocol;

pub use discovery::{DISCOVERY_FILE, Discovery, read_discovery};
pub use link::{Link, LinkState, Update};
pub use protocol::{Capture, FrameMeta, Status};

#[cfg(test)]
mod tests;
