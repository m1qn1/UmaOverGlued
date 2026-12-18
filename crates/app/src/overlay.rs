//! The overlay window and its hotkeys, opened once the game's stream is up and reopened if
//! they fail.

use std::time::Instant;

use uma_platform::hotkeys::{FKey, Hotkeys};
use uma_platform::overlay::GamescopeOverlay;
use uma_vision::scene::{OverlayCanvas, Scene};

use crate::{Log, RETRY};

pub struct Overlay {
    window: Option<GamescopeOverlay>,
    /// Grabbed on the overlay's display when it opens.
    hotkeys: Option<Hotkeys>,
    keys: Vec<FKey>,
    /// When to try opening the window again after a failure.
    retry_at: Instant,
    last_error: String,
    /// The scene on the window now, to skip redrawing the same thing.
    shown: Option<Scene>,
}

impl Overlay {
    /// `keys`: hotkeys to grab (none = no hotkeys).
    pub fn new(keys: Vec<FKey>) -> Self {
        Self {
            window: None,
            hotkeys: None,
            keys,
            retry_at: Instant::now(),
            last_error: String::new(),
            shown: None,
        }
    }

    /// Opens the window if it isn't open (at most every `RETRY`), handles its events, and
    /// returns the hotkeys pressed since the last call.
    pub fn tend(&mut self, log: &Log) -> Vec<FKey> {
        if self.window.is_none() && Instant::now() >= self.retry_at {
            match GamescopeOverlay::open() {
                Ok(w) => {
                    let (width, height) = w.size();
                    log.line(format!("overlay on {} ({width}×{height})", w.display()));
                    if !self.keys.is_empty() {
                        match Hotkeys::open(w.display(), &self.keys) {
                            Ok(h) => {
                                let names: Vec<String> =
                                    self.keys.iter().map(|k| k.to_string()).collect();
                                log.line(format!("hotkeys: {}", names.join(", ")));
                                self.hotkeys = Some(h);
                            }
                            // The overlay still works without them.
                            Err(e) => log.line(format!("no hotkeys: {e}")),
                        }
                    }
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
        match self.hotkeys.as_mut().map(Hotkeys::poll) {
            Some(Ok(keys)) => keys,
            Some(Err(e)) => {
                log.line(format!("hotkeys lost: {e}"));
                self.hotkeys = None;
                Vec::new()
            }
            None => Vec::new(),
        }
    }

    fn fail(&mut self, log: &Log, e: String) {
        if e != self.last_error {
            log.line(&e);
            self.last_error = e;
        }
        self.window = None;
        self.hotkeys = None;
        self.shown = None;
        self.retry_at = Instant::now() + RETRY;
    }

    pub fn clear(&mut self, log: &Log) {
        self.shown = None;
        if let Some(w) = &mut self.window
            && let Err(e) = w.clear()
        {
            self.fail(log, e);
        }
    }

    pub fn show(&mut self, log: &Log, scene: Scene) {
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
    pub fn close(&mut self) {
        self.window = None;
        self.hotkeys = None;
        self.shown = None;
        self.retry_at = Instant::now();
    }
}
