//! UmaOverGlued: watches the game and says which dump veteran is in each visible cell.
//!
//! Phase 3 (live capture): captures the game, waits for the veteran list to hold still,
//! analyzes the frame and logs the scroll offset and the veterans on screen. The overlay
//! that draws the boxes is phase 4.
//!
//!   uma_over_glued --dump trained_chara_data.json [--fps 10] [--record DIR]

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use uma_core::{GameData, Veteran, read_umadump, sort_by_acquired};
use uma_platform::CaptureState;
use uma_platform::gamescope::GamescopeCapture;
use uma_vision::analyze::{FrameAnalysis, Problem, analyze_frame};
use uma_vision::gray::to_reference;
use uma_vision::layout::ROW_PITCH;
use uma_vision::motion::{PanelSignature, Step, StillDetector};
use uma_vision::screen::SortOrder;
use uma_vision::templates::Templates;

const USAGE: &str = "\
usage: uma_over_glued --dump DUMP [--fps N] [--record DIR] [--verbose]

  --dump    umadump export (trained_chara_data.json or data.json)
  --fps     frames looked at per second (default 10)
  --record  save every analyzed veteran-list frame here as a PNG (for offline checks with
            `analyze run --debug`, or local/dump_N/frames/live/ for `cargo test`)
  --verbose log every frame's motion score (share of changed panel blocks)";

/// The list must look the same for this many frames before it's analyzed.
const SETTLE_FRAMES: u32 = 2;
/// Wait between attempts to find the game.
const RETRY: Duration = Duration::from_secs(3);

struct Args {
    dump: PathBuf,
    fps: f32,
    record: Option<PathBuf>,
    verbose: bool,
}

impl Args {
    fn parse() -> Result<Self, String> {
        let mut dump = None;
        let mut fps = 10.0;
        let mut record = None;
        let mut verbose = false;
        let mut it = std::env::args().skip(1);
        while let Some(arg) = it.next() {
            let mut value = || {
                it.next()
                    .ok_or_else(|| format!("{arg} needs a value\n\n{USAGE}"))
            };
            match arg.as_str() {
                "--dump" => dump = Some(PathBuf::from(value()?)),
                "--fps" => {
                    fps = value()?
                        .parse::<f32>()
                        .ok()
                        .filter(|f| (0.5..=60.0).contains(f))
                        .ok_or("--fps takes a number from 0.5 to 60")?
                }
                "--record" => record = Some(PathBuf::from(value()?)),
                "--verbose" => verbose = true,
                "-h" | "--help" => return Err(USAGE.into()),
                _ => return Err(format!("unknown argument {arg}\n\n{USAGE}")),
            }
        }
        Ok(Self {
            dump: dump.ok_or_else(|| format!("--dump is required\n\n{USAGE}"))?,
            fps,
            record,
            verbose,
        })
    }
}

/// Veterans in the game's "Date Acquired, descending" order.
fn load_dump(p: &Path) -> Result<Vec<Veteran>, String> {
    let text = std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?;
    let json: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", p.display()))?;
    let parsed = read_umadump(&json, GameData::bundled()).map_err(|e| e.to_string())?;
    for s in &parsed.skipped {
        eprintln!("dump: skipped {s}");
    }
    let mut vets = parsed.veterans;
    sort_by_acquired(&mut vets);
    Ok(vets)
}

struct Log {
    start: Instant,
}

impl Log {
    fn line(&self, msg: impl AsRef<str>) {
        println!(
            "[{:8.3}s] {}",
            self.start.elapsed().as_secs_f32(),
            msg.as_ref()
        );
    }
}

fn main() -> ExitCode {
    match Args::parse().and_then(|a| run(&a)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn run(a: &Args) -> Result<(), String> {
    let vets = load_dump(&a.dump)?;
    let scores: Vec<Option<i64>> = vets.iter().map(|v| v.rank_score).collect();
    if let Some(dir) = &a.record {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let templates = Templates::bundled();
    let log = Log {
        start: Instant::now(),
    };
    log.line(format!("dump: {} veterans", vets.len()));

    let tick = Duration::from_secs_f32(1.0 / a.fps);
    let mut capture: Option<GamescopeCapture> = None;
    let mut last_error = String::new();
    let mut detector = StillDetector::new(SETTLE_FRAMES);
    let mut prev_sig: Option<PanelSignature> = None;
    let mut last_summary = String::new();
    let mut streaming = false;
    let mut next = Instant::now();
    loop {
        // Fixed-rate ticks; if analysis overran, start the next tick right away.
        let now = Instant::now();
        if next > now {
            std::thread::sleep(next - now);
        }
        next = next.max(now) + tick;

        let Some(cap) = &capture else {
            match GamescopeCapture::start(a.fps * 2.0) {
                Ok(c) => {
                    log.line("connected to gamescope's stream");
                    capture = Some(c);
                    last_error.clear();
                }
                Err(e) => {
                    if e != last_error {
                        log.line(format!("waiting for the game: {e}"));
                        last_error = e;
                    }
                    next = Instant::now() + RETRY;
                }
            }
            continue;
        };
        match cap.state() {
            CaptureState::Lost(why) => {
                log.line(format!("capture lost: {why}"));
                capture = None;
                detector.reset();
                streaming = false;
                last_summary.clear();
                continue;
            }
            CaptureState::Streaming { width, height } if !streaming => {
                log.line(format!("streaming {width}×{height}"));
                streaming = true;
            }
            _ => {}
        }
        let Some(frame) = cap.latest() else { continue };
        // gamescope only sends frames when the screen changes; the same frame again means
        // nothing moved, which the detector sees as an unchanged signature.
        let img = match to_reference(&frame.image) {
            Ok(i) => i,
            Err(e) => {
                if e != last_error {
                    log.line(format!("can't use the frame: {e}"));
                    last_error = e;
                }
                continue;
            }
        };
        let sig = PanelSignature::of(&img);
        if a.verbose {
            let d = prev_sig.as_ref().map_or(1.0, |p| p.diff(&sig));
            log.line(format!("frame {} motion {d:.4}", frame.seq));
        }
        prev_sig = a.verbose.then(|| sig.clone());

        match detector.step(sig) {
            Step::StartedMoving => {
                log.line("moving (boxes hidden)");
                last_summary.clear();
            }
            Step::Wait | Step::Unchanged => {}
            Step::Analyze => {
                let t0 = Instant::now();
                let analysis = analyze_frame(&img, &scores, templates);
                let ms = t0.elapsed().as_millis();
                let summary = describe(&analysis, vets.len());
                // Same answer as before (e.g. an animation settled): don't repeat it.
                if summary != last_summary {
                    log.line(format!("{summary} [{ms} ms]"));
                    last_summary = summary;
                }
                if let Some(dir) = &a.record
                    && is_dated_list(&analysis)
                {
                    let path = dir.join(format!("live_{:06}.png", log.start.elapsed().as_millis()));
                    if let Err(e) = img.save(&path) {
                        log.line(format!("record: {}: {e}", path.display()));
                    }
                }
            }
        }
    }
}

/// A roster sorted by Date Acquired with filters off: what the tests can check.
fn is_dated_list(a: &FrameAnalysis) -> bool {
    !matches!(
        a.problem,
        Some(Problem::NotRoster | Problem::NotSortedByDate | Problem::FiltersOn)
    )
}

/// One log line for an analyzed frame: where the list is and which veterans are on screen.
fn describe(a: &FrameAnalysis, dump_len: usize) -> String {
    let Some(screen) = &a.screen else {
        return format!("still: {}", Problem::NotRoster.message());
    };
    let mut parts = vec![format!(
        "still: {}{}",
        screen.kind.as_str(),
        if screen.order == SortOrder::Asc {
            " (ascending)"
        } else {
            ""
        }
    )];
    if let Some(s) = &a.scroll {
        let row = s.offset / ROW_PITCH;
        let thumb = s.thumb.map_or("no thumb".to_string(), |t| {
            format!("thumb S {:.0}", t.scroll(&screen.kind.layout(), dump_len))
        });
        parts.push(format!("S {:.1} (row {row:.2}; {thumb})", s.offset));
    }
    let shown: Vec<usize> = a.cells.iter().filter_map(|c| c.dump_index).collect();
    if let (Some(lo), Some(hi)) = (shown.iter().min(), shown.iter().max()) {
        parts.push(format!("veterans #{}–#{}", lo + 1, hi + 1));
    }
    if let Some(sum) = &a.summary {
        parts.push(format!("{}/{} pills match", sum.good, sum.read));
        if sum.stale() {
            parts.push("STALE DUMP".into());
        }
    }
    if let Some(p) = a.problem {
        parts.push(format!("NO BOXES: {}", p.message()));
    }
    parts.join(", ")
}
