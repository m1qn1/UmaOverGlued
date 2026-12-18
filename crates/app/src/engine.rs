//! The overlay's work loop, on its own thread: capture the game, wait for the veteran list
//! to hold still, work out which dump veteran is in each visible cell, and draw the boxes.
//! The boxes disappear as soon as the list moves, and come back once it's still again.
//!
//! The control window talks to it with [`Command`]s and reads its [`Status`].

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

use image::RgbImage;
use uma_platform::{Capture, CaptureState, FKey};
use uma_vision::analyze::{FrameAnalysis, Problem, analyze_frame};
use uma_vision::gray::to_reference;
use uma_vision::layout::ROW_PITCH;
use uma_vision::motion::{PanelSignature, Step, StillDetector};
use uma_vision::scene::{DumpHealth, Mark, Scene, SceneOptions};
use uma_vision::screen::SortOrder;
use uma_vision::templates::Templates;

use crate::inputs::{Inputs, Loaded, VetRow, Watcher};
use crate::log::Log;
use crate::overlay::Overlay;

/// The list must look the same for this many frames before it's analyzed.
const SETTLE_FRAMES: u32 = 2;
/// Wait between attempts to find the game.
pub const RETRY: Duration = Duration::from_secs(3);
const DAY: Duration = Duration::from_secs(86_400);

pub enum Command {
    Inputs(Inputs),
    Keys {
        hide: Option<FKey>,
        debug: Option<FKey>,
    },
    Hidden(bool),
    Debug(bool),
    MaxDumpAge(u64),
    /// Save the frame on screen as a PNG (for bug reports).
    SaveFrame,
    Quit,
}

/// Fixed for the engine's life.
#[derive(Clone)]
pub struct Options {
    pub fps: f32,
    /// Save every analyzed veteran-list frame here (for offline checks).
    pub record: Option<PathBuf>,
    /// Log every frame's motion score.
    pub verbose: bool,
    /// Where `SaveFrame` puts frames.
    pub frames_dir: PathBuf,
}

/// The engine's settings that the control window can change.
#[derive(Clone)]
pub struct Config {
    pub inputs: Inputs,
    pub hide_key: Option<FKey>,
    pub debug_key: Option<FKey>,
    pub debug: bool,
    pub max_dump_age_days: u64,
}

/// The loaded dump, for the control window.
pub struct DumpInfo {
    pub rows: Vec<VetRow>,
    pub skipped: Vec<String>,
    pub written: Option<SystemTime>,
    pub transfer: usize,
    pub team_trials: usize,
}

/// What's on screen, from the last still frame.
#[derive(Clone)]
pub struct OnScreen {
    /// "Veteran list", "Transfer"; `None` off the roster.
    pub screen: Option<String>,
    pub problem: Option<Problem>,
    /// Dump indices of the first and last veteran on screen.
    pub range: Option<(usize, usize)>,
    /// Pills that fit their veteran well, of those read.
    pub good: usize,
    pub read: usize,
    pub red: usize,
    pub gray: usize,
}

#[derive(Clone, Default)]
pub struct Status {
    /// Capturing the game (else waiting for it).
    pub capturing: bool,
    /// "capturing 1280×720 (…)", "waiting for the game: …".
    pub game: String,
    pub overlay: String,
    pub on_screen: Option<OnScreen>,
    pub health: Option<DumpHealth>,
    pub dump: Option<Arc<DumpInfo>>,
    /// Why there's no dump.
    pub dump_error: Option<String>,
    /// The view, which the hotkeys change too.
    pub hidden: bool,
    pub debug: bool,
}

pub struct Handle {
    pub tx: Sender<Command>,
    pub status: Arc<Mutex<Status>>,
    thread: Option<JoinHandle<()>>,
}

impl Handle {
    pub fn send(&self, c: Command) {
        let _ = self.tx.send(c);
    }

    pub fn status(&self) -> Status {
        self.status.lock().unwrap().clone()
    }

    /// Stops the engine (clears the overlay) and waits for it.
    pub fn stop(&mut self) {
        self.send(Command::Quit);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Starts the engine on its own thread.
pub fn spawn(
    config: Config,
    opts: Options,
    log: Arc<Log>,
    notify: impl Fn() + Send + 'static,
) -> Handle {
    let (tx, rx) = channel();
    let status = Arc::new(Mutex::new(Status::default()));
    let thread_status = status.clone();
    let thread = std::thread::Builder::new()
        .name("engine".into())
        .spawn(move || Engine::new(config, opts, log, thread_status, Box::new(notify)).run(&rx))
        .expect("engine thread");
    Handle {
        tx,
        status,
        thread: Some(thread),
    }
}

/// Runs the engine on this thread until the channel closes (headless mode).
pub fn run_here(config: Config, opts: Options, log: Arc<Log>, rx: &Receiver<Command>) {
    let status = Arc::new(Mutex::new(Status::default()));
    Engine::new(config, opts, log, status, Box::new(|| {})).run(rx);
}

/// The loaded inputs and what's been learned about the dump since it was loaded.
struct State {
    inputs: Loaded,
    health: DumpHealth,
}

struct Engine {
    config: Config,
    opts: Options,
    log: Arc<Log>,
    status: Arc<Mutex<Status>>,
    notify: Box<dyn Fn() + Send>,
    state: Option<State>,
    watcher: Watcher,
    templates: &'static Templates,
    capture: Option<Capture>,
    overlay: Overlay,
    hidden: bool,
    detector: StillDetector,
    prev_sig: Option<PanelSignature>,
    last_summary: String,
    last_error: String,
    /// The analysis of the still list on screen, to redraw on a hotkey; `None` while moving.
    on_screen: Option<FrameAnalysis>,
    age_checked: Instant,
    streaming: bool,
}

impl Engine {
    fn new(
        config: Config,
        opts: Options,
        log: Arc<Log>,
        status: Arc<Mutex<Status>>,
        notify: Box<dyn Fn() + Send>,
    ) -> Self {
        let keys = config
            .hide_key
            .into_iter()
            .chain(config.debug_key)
            .collect();
        let mut e = Self {
            watcher: Watcher::new(config.inputs.dump.as_ref()),
            config,
            opts,
            log,
            status,
            notify,
            state: None,
            templates: Templates::bundled(),
            capture: None,
            overlay: Overlay::new(keys),
            hidden: false,
            detector: StillDetector::new(SETTLE_FRAMES),
            prev_sig: None,
            last_summary: String::new(),
            last_error: String::new(),
            on_screen: None,
            age_checked: Instant::now(),
            streaming: false,
        };
        e.load();
        e.publish(|s| {
            s.game = "waiting for the game".into();
        });
        e
    }

    fn run(mut self, rx: &Receiver<Command>) {
        if let Some(dir) = &self.opts.record
            && let Err(e) = std::fs::create_dir_all(dir)
        {
            self.log.line(format!("record: {}: {e}", dir.display()));
        }
        let tick = Duration::from_secs_f32(1.0 / self.opts.fps);
        let mut next = Instant::now();
        loop {
            // Fixed-rate ticks; commands are handled as they come in between.
            let now = Instant::now();
            if next > now {
                match rx.recv_timeout(next - now) {
                    Ok(Command::Quit) | Err(RecvTimeoutError::Disconnected) => break,
                    Ok(c) => {
                        self.command(c);
                        continue;
                    }
                    Err(RecvTimeoutError::Timeout) => {}
                }
            }
            // If analysis overran, start the next tick right away.
            next = next.max(now) + tick;
            if let Some(wait) = self.tick() {
                next = Instant::now() + wait;
            }
        }
        self.overlay.clear(&self.log);
        self.overlay.close();
    }

    /// Sets the shared status and wakes the control window.
    fn publish(&self, f: impl FnOnce(&mut Status)) {
        {
            let mut s = self.status.lock().unwrap();
            f(&mut s);
            s.hidden = self.hidden;
            s.debug = self.config.debug;
            s.health = self.state.as_ref().map(|st| st.health.clone());
        }
        (self.notify)();
    }

    /// (Re)loads the inputs; on failure keeps the old ones (if any).
    fn load(&mut self) {
        match Loaded::load(&self.config.inputs) {
            Ok(inputs) => {
                for s in &inputs.skipped {
                    self.log.line(format!("dump: skipped {s}"));
                }
                self.log.line(inputs.describe());
                if !inputs.any_active_filter {
                    self.log
                        .line("no active filters: every veteran is a transfer candidate");
                }
                let info = Arc::new(DumpInfo {
                    rows: inputs.rows.clone(),
                    skipped: inputs.skipped.clone(),
                    written: inputs.dump_written,
                    transfer: inputs.count(Mark::Transfer),
                    team_trials: inputs.count(Mark::TeamTrials),
                });
                self.state = Some(State {
                    health: DumpHealth::new(inputs.scores.len()),
                    inputs,
                });
                self.check_age(true);
                self.publish(|s| {
                    s.dump = Some(info);
                    s.dump_error = None;
                });
            }
            Err(e) => {
                if self.config.inputs.dump.is_some() {
                    self.log.line(format!("can't load the dump: {e}"));
                }
                let keep = self.state.is_some();
                self.publish(|s| {
                    s.dump_error = Some(if keep {
                        format!("{e} (still using the dump loaded before)")
                    } else {
                        e
                    });
                });
            }
        }
        // Analyze the list on screen again with the new inputs.
        self.detector.reset();
        self.on_screen = None;
        self.last_summary.clear();
        self.overlay.clear(&self.log);
    }

    /// Updates the "dump is old" warning (the dump ages while the app runs).
    fn check_age(&mut self, log_always: bool) {
        let max = self.config.max_dump_age_days;
        let Some(st) = &mut self.state else { return };
        let before = st.health.old_days;
        st.health.old_days = st
            .inputs
            .dump_age()
            .map(|age| age.as_secs() / DAY.as_secs())
            .filter(|&d| max > 0 && d >= max);
        if (log_always || st.health.old_days != before)
            && let Some(d) = st.health.old_days
        {
            self.log
                .line(format!("the dump is {d} days old: re-dump soon"));
        }
    }

    fn command(&mut self, c: Command) {
        match c {
            Command::Inputs(i) => {
                if i != self.config.inputs {
                    let dump_changed = i.dump != self.config.inputs.dump;
                    self.config.inputs = i;
                    if dump_changed {
                        self.watcher = Watcher::new(self.config.inputs.dump.as_ref());
                    }
                    self.log.line("inputs changed: reloaded");
                    self.load();
                }
            }
            Command::Keys { hide, debug } => {
                if (hide, debug) != (self.config.hide_key, self.config.debug_key) {
                    self.config.hide_key = hide;
                    self.config.debug_key = debug;
                    self.overlay
                        .set_keys(hide.into_iter().chain(debug).collect(), &self.log);
                }
            }
            Command::Hidden(h) => {
                self.hidden = h;
                self.present();
            }
            Command::Debug(d) => {
                self.config.debug = d;
                self.present();
            }
            Command::MaxDumpAge(days) => {
                self.config.max_dump_age_days = days;
                self.check_age(true);
                self.present();
            }
            Command::SaveFrame => self.save_frame(),
            Command::Quit => {}
        }
        self.publish(|_| {});
    }

    fn save_frame(&self) {
        let Some(frame) = self.capture.as_ref().and_then(Capture::latest) else {
            self.log.line("save frame: no frame from the game yet");
            return;
        };
        let dir = &self.opts.frames_dir;
        let name = format!(
            "frame_{}.png",
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs())
        );
        let path = dir.join(name);
        let result = std::fs::create_dir_all(dir)
            .map_err(|e| e.to_string())
            .and_then(|()| frame.image.save(&path).map_err(|e| e.to_string()));
        match result {
            Ok(()) => self
                .log
                .line(format!("saved the frame on screen: {}", path.display())),
            Err(e) => self
                .log
                .line(format!("save frame: {}: {e}", path.display())),
        }
    }

    /// One tick: returns a longer wait when there's nothing to do for a while.
    fn tick(&mut self) -> Option<Duration> {
        if self.watcher.changed(self.config.inputs.dump.as_ref()) {
            self.log.line("the dump file changed: reloading");
            self.load();
        }
        if self.age_checked.elapsed() >= Duration::from_secs(60) {
            self.age_checked = Instant::now();
            self.check_age(false);
        }
        if self.state.is_none() {
            // Nothing to draw without a dump.
            if self.capture.take().is_some() {
                self.lose_capture();
            }
            return Some(Duration::from_millis(500));
        }

        let Some(cap) = &self.capture else {
            match Capture::start(self.opts.fps * 2.0) {
                Ok(c) => {
                    self.log.line(format!("capturing: {}", c.describe()));
                    let game = format!("found the game ({})", c.describe());
                    self.capture = Some(c);
                    self.last_error.clear();
                    self.publish(|s| {
                        s.capturing = true;
                        s.game = game;
                    });
                    return None;
                }
                Err(e) => {
                    if e != self.last_error {
                        self.log.line(format!("waiting for the game: {e}"));
                        self.publish(|s| {
                            s.capturing = false;
                            s.game = format!("waiting for the game: {e}");
                        });
                        self.last_error = e;
                    }
                    return Some(RETRY);
                }
            }
        };
        match cap.state() {
            CaptureState::Lost(why) => {
                self.log.line(format!("capture lost: {why}"));
                self.capture = None;
                self.lose_capture();
                self.publish(|s| {
                    s.capturing = false;
                    s.game = format!("waiting for the game ({why})");
                });
                return None;
            }
            CaptureState::Streaming { width, height } if !self.streaming => {
                self.log.line(format!("streaming {width}×{height}"));
                self.streaming = true;
                let game = format!("capturing {width}×{height} ({})", cap.describe());
                self.publish(|s| s.game = game);
            }
            _ => {}
        }

        let keys = self.overlay.tend(&self.log);
        let overlay_state = self.overlay.describe();
        if self.status.lock().unwrap().overlay != overlay_state {
            self.publish(|s| s.overlay = overlay_state);
        }
        for key in &keys {
            if Some(*key) == self.config.hide_key {
                self.hidden = !self.hidden;
                self.log.line(if self.hidden {
                    format!("overlay hidden ({key} shows it)")
                } else {
                    "overlay shown".to_string()
                });
            } else if Some(*key) == self.config.debug_key {
                self.config.debug = !self.config.debug;
                self.log.line(format!(
                    "debug labels {}",
                    if self.config.debug { "on" } else { "off" }
                ));
            }
        }
        if !keys.is_empty() {
            self.present();
            self.publish(|_| {});
        }

        let cap = self.capture.as_ref().expect("capture checked above");
        let frame = cap.latest()?;
        // A source may send the same picture again; the detector sees an unchanged
        // signature then.
        let img = match to_reference(&frame.image) {
            Ok(i) => i,
            Err(e) => {
                if e != self.last_error {
                    self.log.line(format!("can't use the frame: {e}"));
                    self.last_error = e;
                }
                self.on_screen = None;
                self.overlay.clear(&self.log);
                return None;
            }
        };
        let sig = PanelSignature::of(&img);
        if self.opts.verbose {
            let d = self.prev_sig.as_ref().map_or(1.0, |p| p.diff(&sig));
            self.log.line(format!("frame {} motion {d:.4}", frame.seq));
        }
        self.prev_sig = self.opts.verbose.then(|| sig.clone());

        match self.detector.step(sig.clone()) {
            Step::StartedMoving => {
                self.on_screen = None;
                self.overlay.clear(&self.log);
                self.log.line("moving (boxes hidden)");
                self.last_summary.clear();
            }
            Step::Wait | Step::Unchanged => {}
            Step::Analyze => self.analyze(&img, frame.seq, &sig),
        }
        None
    }

    fn lose_capture(&mut self) {
        self.overlay.close();
        self.detector.reset();
        self.on_screen = None;
        self.streaming = false;
        self.last_summary.clear();
        self.publish(|s| {
            s.on_screen = None;
            s.overlay = String::new();
        });
    }

    fn analyze(&mut self, img: &RgbImage, seq: u64, sig: &PanelSignature) {
        let st = self.state.as_mut().expect("state checked in tick");
        let t0 = Instant::now();
        let analysis = analyze_frame(img, &st.inputs.scores, self.templates);
        let ms = t0.elapsed().as_millis();
        let summary = describe(&analysis, &st.inputs.marks, st.inputs.scores.len());
        // Same answer as before (e.g. an animation settled): don't repeat it.
        if summary != self.last_summary {
            self.log.line(format!("{summary} [{ms} ms]"));
            self.last_summary = summary;
        }
        if let Some(news) = st.health.observe(&analysis) {
            self.log.line(news);
        }
        let shown = on_screen(&analysis, &st.inputs.marks);
        // The list may have started moving while this frame was analyzed: then the boxes
        // would land on the wrong cells. Leave it to the next tick.
        if self.moved_since(seq, sig) {
            self.on_screen = None;
            self.overlay.clear(&self.log);
        } else {
            self.on_screen = Some(analysis);
            self.present();
        }
        if let Some(dir) = &self.opts.record
            && self.on_screen.as_ref().is_some_and(is_dated_list)
        {
            let path = dir.join(format!(
                "live_{:06}.png",
                self.log.start.elapsed().as_millis()
            ));
            if let Err(e) = img.save(&path) {
                self.log.line(format!("record: {}: {e}", path.display()));
            }
        }
        self.publish(|s| s.on_screen = Some(shown));
    }

    /// Whether a frame newer than `seq` shows a different list panel than `sig`.
    fn moved_since(&self, seq: u64, sig: &PanelSignature) -> bool {
        let Some(newer) = self
            .capture
            .as_ref()
            .and_then(Capture::latest)
            .filter(|f| f.seq != seq)
        else {
            return false;
        };
        to_reference(&newer.image).map_or(true, |img| PanelSignature::of(&img).differs(sig))
    }

    /// Draws the scene for the still list on screen, or nothing (moving, or hidden).
    fn present(&mut self) {
        let (Some(a), Some(st)) = (&self.on_screen, &self.state) else {
            return self.overlay.clear(&self.log);
        };
        if self.hidden {
            return self.overlay.clear(&self.log);
        }
        let opts = SceneOptions {
            debug: self.config.debug,
            live: true,
        };
        let scene = Scene::build(a, &st.inputs.marks, &st.inputs.scores, &st.health, opts);
        self.overlay.show(&self.log, scene);
    }
}

fn on_screen(a: &FrameAnalysis, marks: &[Option<Mark>]) -> OnScreen {
    let shown: Vec<usize> = a.cells.iter().filter_map(|c| c.dump_index).collect();
    let count = |m: Mark| {
        shown
            .iter()
            .filter(|&&i| marks.get(i).copied().flatten() == Some(m))
            .count()
    };
    let boxes = a.problem.is_none();
    OnScreen {
        screen: a.screen.as_ref().map(|s| {
            let name = match s.kind.as_str() {
                "transfer" => "Transfer screen",
                _ => "Veteran list",
            };
            match s.order {
                SortOrder::Asc => format!("{name} (ascending)"),
                _ => name.to_string(),
            }
        }),
        problem: a.problem,
        range: shown
            .iter()
            .min()
            .zip(shown.iter().max())
            .map(|(a, b)| (*a, *b)),
        good: a.summary.as_ref().map_or(0, |s| s.good),
        read: a.summary.as_ref().map_or(0, |s| s.read),
        red: if boxes { count(Mark::Transfer) } else { 0 },
        gray: if boxes { count(Mark::TeamTrials) } else { 0 },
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
