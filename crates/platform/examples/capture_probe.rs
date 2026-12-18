//! Captures one frame of the game (or the fake game) and saves it, to check what the vision
//! code gets.
//!
//!   cargo run -p uma_platform --example capture_probe -- OUT.png [--frames N]
//!
//! With `--frames N` it waits for the N-th frame (later frames, after the window painted).

use std::time::{Duration, Instant};

use uma_platform::{Capture, CaptureState};

fn main() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let out = args
        .next()
        .ok_or("usage: capture_probe OUT.png [--frames N]")?;
    let mut want = 1u64;
    if args.next().as_deref() == Some("--frames") {
        want = args
            .next()
            .and_then(|n| n.parse().ok())
            .ok_or("--frames takes a number")?;
    }
    let cap = Capture::start(10.0)?;
    println!("{}", cap.describe());
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        if let CaptureState::Lost(why) = cap.state() {
            return Err(format!("capture lost: {why}"));
        }
        if let Some(f) = cap.latest().filter(|f| f.seq >= want) {
            f.image.save(&out).map_err(|e| format!("{out}: {e}"))?;
            println!(
                "frame {} ({}×{}) saved to {out}",
                f.seq,
                f.image.width(),
                f.image.height()
            );
            return Ok(());
        }
        if Instant::now() > end {
            return Err(format!("no frame #{want} in 20 s ({:?})", cap.state()));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}
