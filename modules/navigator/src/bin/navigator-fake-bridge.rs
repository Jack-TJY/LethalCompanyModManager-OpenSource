//! Dev tool: serves synthetic radar frames for a profile so the Navigator Radar window
//! can be tried without the game.
//!
//! cargo run -p lcmm-navigator --bin navigator-fake-bridge -- <profile runtime folder> [--fps N] [--exclusive] [--seconds N]

use std::{env, path::PathBuf, process::ExitCode, thread, time::Duration};

use lcmm_navigator::fake::{FakeBridge, FakeOptions};

fn main() -> ExitCode {
    let mut args = env::args().skip(1);
    let Some(runtime) = args.next().map(PathBuf::from) else {
        eprintln!(
            "usage: navigator-fake-bridge <profile runtime folder> [--fps N] [--exclusive] [--seconds N]"
        );
        return ExitCode::FAILURE;
    };
    let mut options = FakeOptions::default();
    let mut seconds = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--fps" => options.fps = args.next().and_then(|v| v.parse().ok()).unwrap_or(20),
            "--seconds" => seconds = args.next().and_then(|v| v.parse::<u64>().ok()),
            "--exclusive" => options.status.screen_mode = "exclusive_fullscreen".into(),
            other => {
                eprintln!("unknown argument: {other}");
                return ExitCode::FAILURE;
            }
        }
    }
    let bridge = match FakeBridge::start(&runtime, options) {
        Ok(bridge) => bridge,
        Err(error) => {
            eprintln!("could not start the fake bridge: {error}");
            return ExitCode::FAILURE;
        }
    };
    println!("Fake navigator bridge is serving. Open the Navigator Radar for this profile.");
    match seconds {
        Some(seconds) => {
            thread::sleep(Duration::from_secs(seconds));
            bridge.stop();
        }
        None => loop {
            thread::sleep(Duration::from_secs(3600));
        },
    }
    ExitCode::SUCCESS
}
