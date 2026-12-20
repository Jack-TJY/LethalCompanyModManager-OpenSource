//! Dev tool: connects to a profile's bridge (real plugin or fake) and prints what arrives.
//! Useful for checking the companion plugin in-game without the radar window.
//!
//! cargo run -p lcmm-navigator --bin navigator-probe -- <profile runtime folder> [--seconds N]

use std::{
    env,
    path::PathBuf,
    process::ExitCode,
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

use lcmm_navigator::{Link, Update};

fn main() -> ExitCode {
    let mut args = env::args().skip(1);
    let Some(runtime) = args.next().map(PathBuf::from) else {
        eprintln!("usage: navigator-probe <profile runtime folder> [--seconds N]");
        return ExitCode::FAILURE;
    };
    let seconds = match (args.next().as_deref(), args.next()) {
        (Some("--seconds"), Some(value)) => value.parse().unwrap_or(10),
        _ => 10,
    };
    let frames = Arc::new(Mutex::new((0u64, 0usize, None::<Instant>)));
    let counter = frames.clone();
    let link = Link::spawn(runtime, "probe".into(), move |update| match update {
        Update::State(state) => println!("state  {}", serde_json::to_string(&state).unwrap()),
        Update::Status(status) => {
            println!("status {}", serde_json::to_string(&status).unwrap())
        }
        Update::Frame(meta, jpeg) => {
            let mut counter = counter.lock().unwrap();
            counter.0 += 1;
            counter.1 = jpeg.len();
            counter.2.get_or_insert_with(Instant::now);
            if counter.0 == 1 {
                println!(
                    "frame  first: seq {} {}x{} {} bytes",
                    meta.seq,
                    meta.width,
                    meta.height,
                    jpeg.len()
                );
            }
        }
    });
    thread::sleep(Duration::from_secs(seconds));
    link.stop();
    let (count, last_size, first) = *frames.lock().unwrap();
    let rate = first
        .map(|first| count as f64 / first.elapsed().as_secs_f64().max(0.001))
        .unwrap_or(0.0);
    println!("frames {count} received, {rate:.1}/s, last {last_size} bytes");
    ExitCode::SUCCESS
}
