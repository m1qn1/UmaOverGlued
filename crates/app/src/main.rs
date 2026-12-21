//! UmaOverGlued: draws a box over every veteran in the game's list that should be
//! transferred.
//!
//! Opens the control window (import the umadump, make or import the filters there) and runs the
//! overlay in the background. Everything is set up in the window; the flags below are for
//! development.

// No console window on Windows release builds: the log is in the control window and a file.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod engine;
mod filter_editor;
mod gui;
mod inputs;
mod log;
mod overlay;
mod settings;
mod theme;

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use eframe::egui;

use engine::{Config, Options};
use inputs::Inputs;
use log::Log;
use settings::{Dirs, Settings};

const USAGE: &str = "\
usage: uma_over_glued [--dump FILE] [--settings FILE] [--headless] [--fps N]
                      [--record DIR] [--verbose] [--smoke]

Everything is set up in the control window. For development:
  --dump      import this umadump export at start
  --settings  use this settings file instead of the standard one
  --headless  no control window: run the overlay with the saved settings, log to stdout
  --fps       frames looked at per second (default 10)
  --record    save every analyzed veteran-list frame here as a PNG (for offline checks with
              `analyze run --debug`, or local/dump_N/frames/live/ for `cargo test`)
  --verbose   log every frame's motion score (share of changed panel blocks)
  --smoke     open the window, draw a few frames and quit (checks the build starts)
  --fake-game (Windows) also open a window that passes for the game and shows these PNGs
              (a file or a folder; right arrow / space: next, left: previous)";

const ICON: &[u8] = include_bytes!("../../../packaging/icon.png");

/// "0.1.0" or "0.1.0 (build 12)" for CI builds.
pub fn version() -> String {
    match option_env!("UOG_BUILD") {
        Some(b) if !b.is_empty() => format!("v{} (build {b})", env!("CARGO_PKG_VERSION")),
        _ => format!("v{}", env!("CARGO_PKG_VERSION")),
    }
}

struct Args {
    dump: Option<PathBuf>,
    settings: Option<PathBuf>,
    headless: bool,
    fps: f32,
    record: Option<PathBuf>,
    verbose: bool,
    smoke: bool,
    fake_game: Option<PathBuf>,
}

impl Args {
    fn parse() -> Result<Self, String> {
        let mut a = Self {
            dump: None,
            settings: None,
            headless: false,
            fps: 10.0,
            record: None,
            verbose: false,
            smoke: false,
            fake_game: None,
        };
        let mut it = std::env::args().skip(1);
        while let Some(arg) = it.next() {
            let mut value = || {
                it.next()
                    .ok_or_else(|| format!("{arg} needs a value\n\n{USAGE}"))
            };
            match arg.as_str() {
                "--dump" => a.dump = Some(PathBuf::from(value()?)),
                "--settings" => a.settings = Some(PathBuf::from(value()?)),
                "--headless" => a.headless = true,
                "--fps" => {
                    a.fps = value()?
                        .parse::<f32>()
                        .ok()
                        .filter(|f| (0.5..=60.0).contains(f))
                        .ok_or("--fps takes a number from 0.5 to 60")?
                }
                "--record" => a.record = Some(PathBuf::from(value()?)),
                "--verbose" => a.verbose = true,
                "--smoke" => a.smoke = true,
                "--fake-game" => a.fake_game = Some(PathBuf::from(value()?)),
                "-h" | "--help" => return Err(USAGE.into()),
                // A file dropped on the executable (Windows) or passed by a launcher.
                other if !other.starts_with('-') && a.dump.is_none() => {
                    a.dump = Some(PathBuf::from(other))
                }
                _ => return Err(format!("unknown argument {arg}\n\n{USAGE}")),
            }
        }
        Ok(a)
    }
}

fn main() -> ExitCode {
    match Args::parse().and_then(run) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn run(a: Args) -> Result<(), String> {
    let mut dirs = Dirs::standard();
    if let Some(p) = &a.settings {
        dirs.settings = p.clone();
    }
    let log = Arc::new(Log::new(Some(dirs.data.join("uma_over_glued.log"))));
    log.line(format!("UmaOverGlued {}", version()));
    let (mut settings, problem) = Settings::load(&dirs.settings);
    if let Some(p) = problem {
        log.line(format!("settings: {p}"));
    }
    if let Some(d) = &a.dump {
        settings.dump = Some(std::path::absolute(d).unwrap_or_else(|_| d.clone()));
        if let Err(e) = settings.save(&dirs.settings) {
            log.line(format!("can't save the settings: {e}"));
        }
    }
    log.line(format!("settings: {}", dirs.settings.display()));
    let (hide_key, debug_key) = settings.keys();
    let config = Config {
        inputs: Inputs::of(&settings),
        hide_key,
        debug_key,
        debug: settings.debug_labels,
        max_dump_age_days: settings.max_dump_age_days,
    };
    let opts = Options {
        fps: a.fps,
        record: a.record.clone(),
        verbose: a.verbose,
        frames_dir: dirs.data.join("frames"),
    };

    // In this process, so it can be captured under Wine too (its PrintWindow can't reach
    // another process's window).
    let _fake_game = match &a.fake_game {
        Some(p) => Some(fake_game::open(p, &log)?),
        None => None,
    };

    if a.headless {
        let (_tx, rx) = std::sync::mpsc::channel();
        engine::run_here(config, opts, log, &rx);
        return Ok(());
    }

    // Windows: Direct3D (wgpu) first, which also runs without a GPU driver (WARP); OpenGL
    // (glow) needs a real driver there. Linux: OpenGL.
    #[cfg(windows)]
    let renderers = [eframe::Renderer::Wgpu, eframe::Renderer::Glow];
    #[cfg(not(windows))]
    let renderers = [eframe::Renderer::Glow];
    let mut last = String::new();
    for renderer in renderers {
        match open_window(renderer, &a, &config, &opts, &settings, &dirs, &log) {
            Ok(()) => return Ok(()),
            Err(e) => {
                log.line(format!("can't open the window with {renderer}: {e}"));
                last = e;
            }
        }
    }
    Err(format!("can't open the control window: {last}"))
}

fn open_window(
    renderer: eframe::Renderer,
    a: &Args,
    config: &Config,
    opts: &Options,
    settings: &Settings,
    dirs: &Dirs,
    log: &Arc<Log>,
) -> Result<(), String> {
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("UmaOverGlued")
        .with_app_id("umaoverglued")
        // Not resizable: the window grows by itself until the Setup tab fits (see
        // `Gui::fit_window`); this is about the size with a umadump imported.
        .with_inner_size([gui::WIDTH, 1000.0])
        .with_resizable(false)
        .with_maximize_button(false)
        .with_drag_and_drop(true);
    if let Ok(icon) = eframe::icon_data::from_png_bytes(ICON) {
        viewport = viewport.with_icon(icon);
    }
    let native = eframe::NativeOptions {
        viewport,
        renderer,
        ..Default::default()
    };
    let (config, opts, settings, dirs, log) = (
        config.clone(),
        opts.clone(),
        settings.clone(),
        dirs.clone(),
        log.clone(),
    );
    let smoke = a.smoke;
    eframe::run_native(
        "UmaOverGlued",
        native,
        Box::new(move |cc| {
            log.line(format!("window open ({renderer})"));
            let ctx = cc.egui_ctx.clone();
            let repaint = ctx.clone();
            log.on_line(move || repaint.request_repaint());
            let notify_ctx = ctx.clone();
            let handle = engine::spawn(config, opts, log.clone(), move || {
                notify_ctx.request_repaint()
            });
            let mut gui = gui::Gui::new(&ctx, settings, dirs, handle, log);
            if smoke {
                gui.smoke_test();
            }
            Ok(Box::new(gui))
        }),
    )
    .map_err(|e| e.to_string())
}

#[cfg(windows)]
mod fake_game {
    use std::path::Path;

    use uma_platform::win::fake_game::FakeGame;

    use crate::log::Log;

    pub fn open(p: &Path, log: &Log) -> Result<FakeGame, String> {
        let files: Vec<std::path::PathBuf> = if p.is_dir() {
            let mut f: Vec<_> = std::fs::read_dir(p)
                .map_err(|e| format!("{}: {e}", p.display()))?
                .flatten()
                .map(|e| e.path())
                .filter(|f| f.extension().is_some_and(|x| x.eq_ignore_ascii_case("png")))
                .collect();
            f.sort();
            f
        } else {
            vec![p.to_path_buf()]
        };
        let images = files
            .iter()
            .map(|f| {
                image::open(f)
                    .map(|i| i.to_rgba8())
                    .map_err(|e| format!("{}: {e}", f.display()))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let size = images
            .first()
            .ok_or("--fake-game: no PNG files")?
            .dimensions();
        let game = FakeGame::open(images, size)?;
        log.line(format!(
            "fake game: {} frame(s) from {}",
            game.len(),
            p.display()
        ));
        Ok(game)
    }
}

#[cfg(not(windows))]
mod fake_game {
    use std::path::Path;

    use crate::log::Log;

    pub fn open(_: &Path, _: &Log) -> Result<(), String> {
        Err("--fake-game is for the Windows build".into())
    }
}
