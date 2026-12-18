//! UmaOverGlued: draws a box over every veteran in the game's list that should be
//! transferred.
//!
//! Captures the game, waits for the veteran list to hold still, works out which dump
//! veteran is in each visible cell, and draws the boxes in an overlay over the game. The
//! boxes disappear as soon as the list moves, and come back once it's still again.
//!
//!   uma_over_glued --dump trained_chara_data.json --filters filters.json [--tt tt.json]

mod inputs;
mod overlay;

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use uma_platform::CaptureState;
use uma_platform::gamescope::GamescopeCapture;
use uma_platform::hotkeys::FKey;
use uma_vision::analyze::{FrameAnalysis, Problem, analyze_frame};
use uma_vision::gray::to_reference;
use uma_vision::layout::ROW_PITCH;
use uma_vision::motion::{PanelSignature, Step, StillDetector};
use uma_vision::scene::{DumpHealth, Mark, Scene, SceneOptions};
use uma_vision::screen::SortOrder;
use uma_vision::templates::Templates;

use inputs::{Loaded, Paths, Watcher};
use overlay::Overlay;

const USAGE: &str = "\
usage: uma_over_glued --dump DUMP [--filters FILE] [--targets FILE] [--tt FILE]
                      [--fps N] [--debug] [--hide-key KEY] [--debug-key KEY] [--no-hotkeys]
                      [--max-dump-age DAYS] [--no-overlay] [--record DIR] [--verbose]

  --dump          umadump export (trained_chara_data.json or data.json)
  --filters       UmaGluer filters (the umagluer.filters JSON); none = every veteran is red
  --targets       UmaGluer affinity targets (the umagluer.targets JSON)
  --tt            JSON array of trained_chara_id on the Team Trials team (gray boxes)
                  These four files are watched: a new dump or new filters apply right away.
  --fps           frames looked at per second (default 10)
  --debug         label every cell with its dump index and the score read from it
  --hide-key      hotkey that hides / shows everything the overlay draws (default F8)
  --debug-key     hotkey that turns the debug labels on / off (default F9)
                  Keys are F1-F12. The game doesn't receive them while UmaOverGlued runs.
  --no-hotkeys    grab no keys
  --max-dump-age  say \"re-dump\" once the dump file is this many days old (default 7, 0 = never)
  --no-overlay    only log what's on screen (phase 3 behaviour)
  --record        save every analyzed veteran-list frame here as a PNG (for offline checks with
                  `analyze run --debug`, or local/dump_N/frames/live/ for `cargo test`)
  --verbose       log every frame's motion score (share of changed panel blocks)";

/// The list must look the same for this many frames before it's analyzed.
const SETTLE_FRAMES: u32 = 2;
/// Wait between attempts to find the game.
pub const RETRY: Duration = Duration::from_secs(3);
const DAY: Duration = Duration::from_secs(86_400);

struct Args {
    paths: Paths,
    fps: f32,
    debug: bool,
    hide_key: Option<FKey>,
    debug_key: Option<FKey>,
    max_dump_age_days: u64,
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
        let mut hide_key = FKey::new(8);
        let mut debug_key = FKey::new(9);
        let mut hotkeys = true;
        let mut max_dump_age_days = 7;
        let mut overlay = true;
        let mut record = None;
        let mut verbose = false;
        let mut it = std::env::args().skip(1);
        while let Some(arg) = it.next() {
            let mut value = || {
                it.next()
                    .ok_or_else(|| format!("{arg} needs a value\n\n{USAGE}"))
            };
            let key = |v: String| {
                FKey::parse(&v)
                    .map(Some)
                    .ok_or_else(|| format!("{v}: hotkeys are F1-F12"))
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
                "--hide-key" => hide_key = key(value()?)?,
                "--debug-key" => debug_key = key(value()?)?,
                "--no-hotkeys" => hotkeys = false,
                "--max-dump-age" => {
                    max_dump_age_days = value()?
                        .parse()
                        .map_err(|_| "--max-dump-age takes a whole number of days")?
                }
                "--no-overlay" => overlay = false,
                "--record" => record = Some(PathBuf::from(value()?)),
                "--verbose" => verbose = true,
                "-h" | "--help" => return Err(USAGE.into()),
                _ => return Err(format!("unknown argument {arg}\n\n{USAGE}")),
            }
        }
        if hotkeys && hide_key == debug_key {
            return Err("--hide-key and --debug-key must differ".into());
        }
        if !hotkeys {
            (hide_key, debug_key) = (None, None);
        }
        Ok(Self {
            paths: Paths {
                dump: dump.ok_or_else(|| format!("--dump is required\n\n{USAGE}"))?,
                filters,
                targets,
                tt,
            },
            fps,
            debug,
            hide_key,
            debug_key,
            max_dump_age_days,
            overlay,
            record,
            verbose,
        })
    }
}

pub struct Log {
    start: Instant,
}

impl Log {
    pub fn line(&self, msg: impl AsRef<str>) {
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

/// The loaded inputs and what's been learned about the dump since it was loaded.
struct State {
    inputs: Loaded,
    health: DumpHealth,
}

impl State {
    fn new(inputs: Loaded, a: &Args, log: &Log) -> Self {
        for s in &inputs.skipped {
            log.line(format!("dump: skipped {s}"));
        }
        log.line(inputs.describe());
        if !inputs.any_active_filter {
            log.line("no active filters: every veteran is a transfer candidate");
        }
        let mut st = Self {
            health: DumpHealth::new(inputs.scores.len()),
            inputs,
        };
        st.check_age(a);
        if let Some(d) = st.health.old_days {
            log.line(format!("the dump is {d} days old: re-dump soon"));
        }
        st
    }

    /// Updates the "dump is old" warning (the dump ages while the app runs).
    fn check_age(&mut self, a: &Args) {
        self.health.old_days = self
            .inputs
            .dump_age()
            .map(|age| age.as_secs() / DAY.as_secs())
            .filter(|&d| a.max_dump_age_days > 0 && d >= a.max_dump_age_days);
    }
}

/// What the hotkeys control.
struct View {
    hidden: bool,
    debug: bool,
}

fn run(a: &Args) -> Result<(), String> {
    let log = Log {
        start: Instant::now(),
    };
    let mut state = State::new(Loaded::load(&a.paths)?, a, &log);
    let mut watcher = Watcher::new(&a.paths);
    if let Some(dir) = &a.record {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let templates = Templates::bundled();
    let mut view = View {
        hidden: false,
        debug: a.debug,
    };

    let tick = Duration::from_secs_f32(1.0 / a.fps);
    let mut capture: Option<GamescopeCapture> = None;
    let mut overlay = Overlay::new(a.hide_key.into_iter().chain(a.debug_key).collect());
    let mut last_error = String::new();
    let mut detector = StillDetector::new(SETTLE_FRAMES);
    let mut prev_sig: Option<PanelSignature> = None;
    let mut last_summary = String::new();
    // The analysis of the still list on screen, to redraw on a hotkey; `None` while moving.
    let mut on_screen: Option<FrameAnalysis> = None;
    let mut age_checked = Instant::now();
    let mut streaming = false;
    let mut next = Instant::now();
    loop {
        // Fixed-rate ticks; if analysis overran, start the next tick right away.
        let now = Instant::now();
        if next > now {
            std::thread::sleep(next - now);
        }
        next = next.max(now) + tick;

        if watcher.changed(&a.paths) {
            match Loaded::load(&a.paths) {
                Ok(inputs) => {
                    log.line("inputs changed: reloaded");
                    state = State::new(inputs, a, &log);
                    // Analyze the list on screen again with the new inputs.
                    detector.reset();
                    on_screen = None;
                    last_summary.clear();
                    overlay.clear(&log);
                }
                Err(e) => log.line(format!("inputs changed, keeping the old ones: {e}")),
            }
        }
        if age_checked.elapsed() >= Duration::from_secs(60) {
            age_checked = Instant::now();
            let before = state.health.old_days;
            state.check_age(a);
            if state.health.old_days != before
                && let Some(d) = state.health.old_days
            {
                log.line(format!("the dump is {d} days old: re-dump soon"));
            }
        }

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
                on_screen = None;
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
            let keys = overlay.tend(&log);
            for key in &keys {
                if Some(*key) == a.hide_key {
                    view.hidden = !view.hidden;
                    log.line(if view.hidden {
                        format!("overlay hidden ({key} shows it)")
                    } else {
                        "overlay shown".to_string()
                    });
                } else if Some(*key) == a.debug_key {
                    view.debug = !view.debug;
                    log.line(format!(
                        "debug labels {}",
                        if view.debug { "on" } else { "off" }
                    ));
                }
            }
            if !keys.is_empty() {
                present(&mut overlay, &log, on_screen.as_ref(), &state, &view);
            }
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
                on_screen = None;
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
                on_screen = None;
                overlay.clear(&log);
                log.line("moving (boxes hidden)");
                last_summary.clear();
            }
            Step::Wait | Step::Unchanged => {}
            Step::Analyze => {
                let t0 = Instant::now();
                let analysis = analyze_frame(&img, &state.inputs.scores, templates);
                let ms = t0.elapsed().as_millis();
                let summary = describe(&analysis, &state.inputs.marks, state.inputs.scores.len());
                // Same answer as before (e.g. an animation settled): don't repeat it.
                if summary != last_summary {
                    log.line(format!("{summary} [{ms} ms]"));
                    last_summary = summary;
                }
                if let Some(news) = state.health.observe(&analysis) {
                    log.line(news);
                }
                // The list may have started moving while this frame was analyzed: then
                // the boxes would land on the wrong cells. Leave it to the next tick.
                if moved_since(cap, frame.seq, &sig) {
                    on_screen = None;
                    overlay.clear(&log);
                } else {
                    on_screen = Some(analysis);
                    present(&mut overlay, &log, on_screen.as_ref(), &state, &view);
                }
                if let Some(dir) = &a.record
                    && on_screen.as_ref().is_some_and(is_dated_list)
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

/// Draws the scene for the still list on screen, or nothing (moving, or hidden by hotkey).
fn present(
    overlay: &mut Overlay,
    log: &Log,
    on_screen: Option<&FrameAnalysis>,
    state: &State,
    view: &View,
) {
    match on_screen {
        Some(a) if !view.hidden => {
            let opts = SceneOptions {
                debug: view.debug,
                live: true,
            };
            let scene = Scene::build(
                a,
                &state.inputs.marks,
                &state.inputs.scores,
                &state.health,
                opts,
            );
            overlay.show(log, scene);
        }
        _ => overlay.clear(log),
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
    if let Some(r) = &a.registered {
        parts.push(format!(
            "registered {}/{}{}",
            r.count,
            r.capacity,
            if r.confident() { "" } else { " (unsure)" }
        ));
    }
    if let Some(s) = &a.scroll {
        let row = s.offset / ROW_PITCH;
        let len = a.game_count().unwrap_or(dump_len);
        let thumb = s.thumb.map_or("no thumb".to_string(), |t| {
            format!("thumb S {:.0}", t.scroll(&screen.kind.layout(), len))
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
