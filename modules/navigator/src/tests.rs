use std::{
    sync::mpsc::{Receiver, channel},
    time::{Duration, Instant},
};

use crate::{
    Link, LinkState, Update,
    fake::{FakeBridge, FakeOptions},
};

fn link(runtime: &std::path::Path) -> (Link, Receiver<Update>) {
    let (sender, receiver) = channel();
    let link = Link::spawn(runtime.to_path_buf(), "test".into(), move |update| {
        let _ = sender.send(update);
    });
    (link, receiver)
}

/// Waits for the first update that `pick` accepts, skipping the rest.
fn wait_for<T>(
    updates: &Receiver<Update>,
    within: Duration,
    mut pick: impl FnMut(Update) -> Option<T>,
) -> T {
    let deadline = Instant::now() + within;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let update = updates
            .recv_timeout(left)
            .expect("expected update did not arrive");
        if let Some(value) = pick(update) {
            return value;
        }
    }
}

fn state(update: Update) -> Option<LinkState> {
    match update {
        Update::State(state) => Some(state),
        _ => None,
    }
}

#[test]
fn streams_status_and_frames_from_the_bridge() {
    let runtime = tempfile::tempdir().unwrap();
    let bridge = FakeBridge::start(runtime.path(), FakeOptions::default()).unwrap();
    let (link, updates) = link(runtime.path());
    let connected = wait_for(&updates, Duration::from_secs(5), |update| {
        state(update).filter(|state| matches!(state, LinkState::Connected { .. }))
    });
    assert_eq!(
        connected,
        LinkState::Connected {
            mod_version: "fake".into(),
            game_version: Some(73),
        }
    );
    let status = wait_for(&updates, Duration::from_secs(5), |update| match update {
        Update::Status(status) => Some(status),
        _ => None,
    });
    assert_eq!(status.radar_target.as_deref(), Some("Navigator test"));
    let mut sequences = Vec::new();
    while sequences.len() < 3 {
        let (meta, jpeg) = wait_for(&updates, Duration::from_secs(5), |update| match update {
            Update::Frame(meta, jpeg) => Some((meta, jpeg)),
            _ => None,
        });
        assert_eq!(&jpeg[..2], &[0xFF, 0xD8], "frames are JPEG");
        sequences.push(meta.seq);
    }
    assert!(sequences.windows(2).all(|pair| pair[0] < pair[1]));
    let started = Instant::now();
    link.stop();
    assert!(started.elapsed() < Duration::from_secs(1), "stop is prompt");
    bridge.stop();
}

#[test]
fn waits_for_the_game_then_connects_when_it_starts() {
    let runtime = tempfile::tempdir().unwrap();
    let (link, updates) = link(runtime.path());
    assert_eq!(
        wait_for(&updates, Duration::from_secs(2), state),
        LinkState::WaitingForGame
    );
    let bridge = FakeBridge::start(runtime.path(), FakeOptions::default()).unwrap();
    wait_for(&updates, Duration::from_secs(5), |update| {
        state(update).filter(|state| matches!(state, LinkState::Connected { .. }))
    });
    link.stop();
    bridge.stop();
}

#[test]
fn reports_lost_and_reconnects_after_the_game_restarts() {
    let runtime = tempfile::tempdir().unwrap();
    let bridge = FakeBridge::start(runtime.path(), FakeOptions::default()).unwrap();
    let (link, updates) = link(runtime.path());
    wait_for(&updates, Duration::from_secs(5), |update| {
        state(update).filter(|state| matches!(state, LinkState::Connected { .. }))
    });
    bridge.stop();
    wait_for(&updates, Duration::from_secs(5), |update| {
        state(update).filter(|state| *state == LinkState::Lost)
    });
    wait_for(&updates, Duration::from_secs(5), |update| {
        state(update).filter(|state| *state == LinkState::WaitingForGame)
    });
    let bridge = FakeBridge::start(runtime.path(), FakeOptions::default()).unwrap();
    wait_for(&updates, Duration::from_secs(8), |update| {
        state(update).filter(|state| matches!(state, LinkState::Connected { .. }))
    });
    link.stop();
    bridge.stop();
}

#[test]
fn surfaces_token_and_protocol_refusals() {
    for (options, expected) in [
        (
            FakeOptions {
                advertised_token: Some("0".repeat(64)),
                ..FakeOptions::default()
            },
            "TOKEN_REJECTED",
        ),
        (
            FakeOptions {
                reject: Some("PROTOCOL_UNSUPPORTED".into()),
                ..FakeOptions::default()
            },
            "PROTOCOL_UNSUPPORTED",
        ),
        (
            FakeOptions {
                reject: Some("BUSY".into()),
                ..FakeOptions::default()
            },
            "BUSY",
        ),
    ] {
        let runtime = tempfile::tempdir().unwrap();
        let bridge = FakeBridge::start(runtime.path(), options).unwrap();
        let (link, updates) = link(runtime.path());
        let rejected = wait_for(&updates, Duration::from_secs(5), |update| {
            state(update).filter(|state| matches!(state, LinkState::Rejected { .. }))
        });
        assert_eq!(
            rejected,
            LinkState::Rejected {
                code: expected.into()
            }
        );
        link.stop();
        bridge.stop();
    }
}

#[test]
fn stale_discovery_files_mean_waiting_not_failure() {
    let runtime = tempfile::tempdir().unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    crate::discovery::write_discovery(
        runtime.path(),
        &crate::Discovery {
            protocol: 1,
            port,
            token: "a".repeat(64),
            pid: 1,
        },
    )
    .unwrap();
    let (link, updates) = link(runtime.path());
    wait_for(&updates, Duration::from_secs(5), |update| {
        state(update).filter(|state| *state == LinkState::WaitingForGame)
    });
    link.stop();
}
