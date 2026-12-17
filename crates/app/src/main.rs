//! UmaOverGlued: draws a box over every veteran in the game's list that should be
//! transferred.
//!
//! Captures the game, waits for the veteran list to hold still, works out which dump
//! veteran is in each visible cell, and draws the boxes in an overlay over the game. The
//! boxes disappear as soon as the list moves, and come back once it's still again.
//!
//!   uma_over_glued --dump trained_chara_data.json --filters filters.json [--tt tt.json]

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use uma_core::inputs::{load_dump, load_filters, load_targets, load_tt};
use uma_core::{GameData, TargetContext};
use uma_platform::CaptureState;
use uma_platform::gamescope::GamescopeCapture;
use uma_platform::overlay::GamescopeOverlay;
use uma_vision::analyze::{FrameAnalysis, Problem, analyze_frame};
use uma_vision::gray::to_reference;
use uma_vision::layout::ROW_PITCH;
use uma_vision::motion::{PanelSignature, Step, StillDetector};
use uma_vision::scene::{Mark, OverlayCanvas, Scene, SceneOptions, marks};
use uma_vision::screen::SortOrder;
use uma_vision::templates::Templates;

const USAGE: &str = "\
usage: uma_over_glued --dump DUMP [--filters FILE] [--targets FILE] [--tt FILE]
                      [--fps N] [--debug] [--no-overlay] [--record DIR] [--verbose]

  --dump       umadump export (trained_chara_data.json or data.json)
  --filters    UmaGluer filters (the umagluer.filters JSON); none = every veteran is red
  --targets    UmaGluer affinity targets (the umagluer.targets JSON)
  --tt         JSON array of trained_chara_id on the Team Trials team (gray boxes)
  --fps        frames looked at per second (default 10)
  --debug      label every cell with its dump index and the score read from it
  --no-overlay only log what's on screen (phase 3 behaviour)
  --record     save every analyzed veteran-list frame here as a PNG (for offline checks with
               `analyze run --debug`, or local/dump_N/frames/live/ for `cargo test`)
  --verbose    log every frame's motion score (share of changed panel blocks)";

/// The list must look the same for this many frames before it's analyzed.
const SETTLE_FRAMES: u32 = 2;
/// Wait between attempts to find the game.
const RETRY: Duration = Duration::from_secs(3);

struct Args {
    dump: PathBuf,
    filters: Option<PathBuf>,
    targets: Option<PathBuf>,
    tt: Option<PathBuf>,
    fps: f32,
    debug: bool,
    overlay: bool,
    record: Option<PathBuf>,
    verbose: bool,
}

impl Args {
    fn parse() -> Result<Self, String> {
        let mut dump = None;
        let mut filters = None;
        let mut targets = None;
        let mut tt = None;
        let mut fps = 10.0;
        let mut debug = false;
        let mut overlay = true;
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
                "--filters" => filters = Some(PathBuf::from(value()?)),
                "--targets" => targets = Some(PathBuf::from(value()?)),
                "--tt" => tt = Some(PathBuf::from(value()?)),
                "--fps" => {
                    fps = value()?
                        .parse::<f32>()
                        .ok()
                        .filter(|f| (0.5..=60.0).contains(f))
                        .ok_or("--fps takes a number from 0.5 to 60")?
                }
                "--debug" => debug = true,
                "--no-overlay" => overlay = false,
                "--record" => record = Some(PathBuf::from(value()?)),
                "--verbose" => verbose = true,
                "-h" | "--help" => return Err(USAGE.into()),
                _ => return Err(format!("unknown argument {arg}\n\n{USAGE}")),
            }
        }
        Ok(Self {
            dump: dump.ok_or_else(|| format!("--dump is required\n\n{USAGE}"))?,
            filters,
            targets,
            tt,
            fps,
            debug,
            overlay,
            record,
            verbose,
        })
    }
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

/// The overlay window, opened once the game's stream is up and reopened if it fails.
struct Overlay {
    window: Option<GamescopeOverlay>,
    /// When to try opening it again after a failure.
    retry_at: Instant,
    last_error: String,
    /// The scene on the window now, to skip redrawing the same thing.
    shown: Option<Scene>,
}

impl Overlay {
    fn new() -> Self {
        Self {
            window: None,
            retry_at: Instant::now(),
            last_error: String::new(),
            shown: None,
        }
    }

    /// Opens the window if it isn't open (at most every `RETRY`) and handles its events.
    fn tend(&mut self, log: &Log) {
        if self.window.is_none() && Instant::now() >= self.retry_at {
            match GamescopeOverlay::open() {
                Ok(w) => {
                    let (width, height) = w.size();
                    log.line(format!("overlay on {} ({width}×{height})", w.display()));
                    self.window = Some(w);
                    self.last_error.clear();
                }
                Err(e) => self.fail(log, format!("can't open the overlay: {e}")),
            }
        }
        if let Some(w) = &mut self.window
            && let Err(e) = w.poll()
        {
            self.fail(log, e);
        }
    }

    fn fail(&mut self, log: &Log, e: String) {
        if e != self.last_error {
            log.line(&e);
            self.last_error = e;
        }
        self.window = None;
        self.shown = None;
        self.retry_at = Instant::now() + RETRY;
    }

    fn clear(&mut self, log: &Log) {
        self.shown = None;
        if let Some(w) = &mut self.window
            && let Err(e) = w.clear()
        {
            self.fail(log, e);
        }
    }

    fn show(&mut self, log: &Log, scene: Scene) {
        if scene.is_empty() {
            return self.clear(log);
        }
        let Some(w) = &mut self.window else { return };
        if self.shown.as_ref() == Some(&scene) && w.is_shown() {
            return;
        }
        let (width, height) = w.size();
        if let Err(e) = w.show(OverlayCanvas::render(&scene, width, height)) {
            return self.fail(log, e);
        }
        self.shown = Some(scene);
    }

    /// Drops the window (the game went away).
    fn close(&mut self) {
        self.window = None;
        self.shown = None;
        self.retry_at = Instant::now();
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
    let dump = load_dump(&a.dump)?;
    for s in &dump.skipped {
        eprintln!("dump: skipped {s}");
    }
    let vets = dump.veterans;
    let filters = a
        .filters
        .as_deref()
        .map(load_filters)
        .transpose()?
        .unwrap_or_default();
    let targets = a
        .targets
        .as_deref()
        .map(load_targets)
        .transpose()?
        .unwrap_or_default();
    let tt =
        a.tt.as_deref()
            .map(load_tt)
            .transpose()?
            .unwrap_or_default();
    let ctx = TargetContext {
        data: GameData::bundled(),
        targets: &targets,
    };
    let marks = marks(&vets, &filters, &ctx, &tt);
    let scores: Vec<Option<i64>> = vets.iter().map(|v| v.rank_score).collect();
    if let Some(dir) = &a.record {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let templates = Templates::bundled();
    let log = Log {
        start: Instant::now(),
    };
    log.line(format!(
        "dump: {} veterans, {} transfer candidates, {} on the TT team",
        vets.len(),
        marks.iter().filter(|m| **m == Some(Mark::Transfer)).count(),
        marks
            .iter()
            .filter(|m| **m == Some(Mark::TeamTrials))
            .count(),
    ));
    if !filters.iter().any(|f| f.active) {
        log.line("no active filters: every veteran is a transfer candidate");
    }
    let opts = SceneOptions {
        debug: a.debug,
        live: true,
    };

    let tick = Duration::from_secs_f32(1.0 / a.fps);
    let mut capture: Option<GamescopeCapture> = None;
    let mut overlay = Overlay::new();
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
                overlay.close();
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
        if a.overlay {
            overlay.tend(&log);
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
                overlay.clear(&log);
                continue;
            }
        };
        let sig = PanelSignature::of(&img);
        if a.verbose {
            let d = prev_sig.as_ref().map_or(1.0, |p| p.diff(&sig));
            log.line(format!("frame {} motion {d:.4}", frame.seq));
        }
        prev_sig = a.verbose.then(|| sig.clone());

        match detector.step(sig.clone()) {
            Step::StartedMoving => {
                overlay.clear(&log);
                log.line("moving (boxes hidden)");
                last_summary.clear();
            }
            Step::Wait | Step::Unchanged => {}
            Step::Analyze => {
                let t0 = Instant::now();
                let analysis = analyze_frame(&img, &scores, templates);
                let ms = t0.elapsed().as_millis();
                let summary = describe(&analysis, &marks, vets.len());
                // Same answer as before (e.g. an animation settled): don't repeat it.
                if summary != last_summary {
                    log.line(format!("{summary} [{ms} ms]"));
                    last_summary = summary;
                }
                // The list may have started moving while this frame was analyzed: then
                // the boxes would land on the wrong cells. Leave it to the next tick.
                if moved_since(cap, frame.seq, &sig) {
                    overlay.clear(&log);
                } else {
                    overlay.show(&log, Scene::build(&analysis, &marks, &scores, opts));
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

/// Whether a frame newer than `seq` shows a different list panel than `sig`.
fn moved_since(cap: &GamescopeCapture, seq: u64, sig: &PanelSignature) -> bool {
    let Some(newer) = cap.latest().filter(|f| f.seq != seq) else {
        return false;
    };
    to_reference(&newer.image).map_or(true, |img| PanelSignature::of(&img).differs(sig))
}

/// A roster sorted by Date Acquired with filters off: what the tests can check.
fn is_dated_list(a: &FrameAnalysis) -> bool {
    !matches!(
        a.problem,
        Some(Problem::NotRoster | Problem::NotSortedByDate | Problem::FiltersOn)
    )
}

/// One log line for an analyzed frame: where the list is and which veterans are on screen.
fn describe(a: &FrameAnalysis, marks: &[Option<Mark>], dump_len: usize) -> String {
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
    match a.problem {
        Some(p) => parts.push(format!("NO BOXES: {}", p.message())),
        None => {
            let count = |m: Mark| {
                a.cells
                    .iter()
                    .filter(|c| c.dump_index.and_then(|i| marks[i]) == Some(m))
                    .count()
            };
            parts.push(format!(
                "{} red, {} gray",
                count(Mark::Transfer),
                count(Mark::TeamTrials)
            ));
        }
    }
    parts.join(", ")
}
