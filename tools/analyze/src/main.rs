//! Offline vision: game screenshots + umadump (+ UmaGluer filters) → annotated screenshots.
//!
//!   analyze run --dump trained_chara_data.json [--filters filters.json] [--targets t.json]
//!               [--tt tt.json] [--templates DIR] [--out DIR] [--debug] FRAME|DIR...
//!   analyze calibrate --dump trained_chara_data.json --top FRAME --asc FRAME
//!               --filters-on FRAME [--out data/vision] FRAME|DIR...
//!   analyze crop --out DIR SCREENSHOT|DIR...
//!
//! Frames are the game's client area (1280×720, or another 16:9 size, which is scaled).
//! `crop` cuts it out of window screenshots that include the border and title bar.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use image::RgbImage;
use uma_core::inputs::{load_filters, load_targets, load_tt};
use uma_core::{GameData, TargetContext, Veteran};
use uma_vision::analyze::{FrameAnalysis, analyze_frame};
use uma_vision::calibrate::{ListFrame, UiFrames, calibrate};
use uma_vision::gray::{Gray, to_reference};
use uma_vision::layout::{REF_H, REF_W};
use uma_vision::scene::{Mark, Scene, SceneOptions, marks};
use uma_vision::screen::SortOrder;
use uma_vision::templates::{TITLE_RECT, Templates};

const USAGE: &str = "\
usage:
  analyze run --dump DUMP [--filters FILE] [--targets FILE] [--tt FILE] [--templates DIR]
              [--out DIR] [--debug] FRAME|DIR...
  analyze calibrate --dump DUMP --top FRAME --asc FRAME --filters-on FRAME [--out DIR]
              FRAME|DIR...
  analyze crop --out DIR SCREENSHOT|DIR...

  DUMP      umadump export (trained_chara_data.json or data.json)
  --filters UmaGluer filters (the umagluer.filters JSON); none = every veteran is red
  --targets UmaGluer affinity targets (the umagluer.targets JSON)
  --tt      JSON array of trained_chara_id on the Team Trials team (gray boxes)
  --out     run: where annotated PNGs go (default analyze-out)
            calibrate: where templates go (default data/vision)
            crop: where the 1280×720 client areas go (required)
  --debug   label every cell with its dump index and the score read from it";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("run") => Args::parse(&args[1..]).and_then(|a| run(&a)),
        Some("calibrate") => Args::parse(&args[1..]).and_then(|a| run_calibrate(&a)),
        Some("crop") => Args::parse(&args[1..]).and_then(|a| run_crop(&a)),
        _ => Err(USAGE.to_string()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

#[derive(Default)]
struct Args {
    dump: Option<PathBuf>,
    filters: Option<PathBuf>,
    targets: Option<PathBuf>,
    tt: Option<PathBuf>,
    templates: Option<PathBuf>,
    out: Option<PathBuf>,
    top: Option<PathBuf>,
    asc: Option<PathBuf>,
    filters_on: Option<PathBuf>,
    debug: bool,
    inputs: Vec<PathBuf>,
}

impl Args {
    fn parse(args: &[String]) -> Result<Args, String> {
        let mut a = Args::default();
        let mut it = args.iter();
        while let Some(arg) = it.next() {
            let mut value = || {
                it.next()
                    .map(PathBuf::from)
                    .ok_or_else(|| format!("{arg} needs a value\n\n{USAGE}"))
            };
            match arg.as_str() {
                "--dump" => a.dump = Some(value()?),
                "--filters" => a.filters = Some(value()?),
                "--targets" => a.targets = Some(value()?),
                "--tt" => a.tt = Some(value()?),
                "--templates" => a.templates = Some(value()?),
                "--out" => a.out = Some(value()?),
                "--top" => a.top = Some(value()?),
                "--asc" => a.asc = Some(value()?),
                "--filters-on" => a.filters_on = Some(value()?),
                "--debug" => a.debug = true,
                "-h" | "--help" => return Err(USAGE.to_string()),
                s if s.starts_with("--") => return Err(format!("unknown option {s}\n\n{USAGE}")),
                _ => a.inputs.push(PathBuf::from(arg)),
            }
        }
        Ok(a)
    }
}

fn dump_arg(a: &Args) -> Result<&Path, String> {
    a.dump
        .as_deref()
        .ok_or_else(|| format!("--dump is required\n\n{USAGE}"))
}

/// Veterans in the game's "Date Acquired, descending" order.
fn load_dump(p: &Path) -> Result<Vec<Veteran>, String> {
    let dump = uma_core::inputs::load_dump(p)?;
    for s in &dump.skipped {
        eprintln!("dump: skipped {s}");
    }
    Ok(dump.veterans)
}

fn frame_paths(inputs: &[PathBuf]) -> Result<Vec<PathBuf>, String> {
    let mut out = Vec::new();
    for p in inputs {
        if p.is_dir() {
            let mut files: Vec<PathBuf> = std::fs::read_dir(p)
                .map_err(|e| format!("{}: {e}", p.display()))?
                .flatten()
                .map(|e| e.path())
                .filter(|f| f.extension().is_some_and(|x| x.eq_ignore_ascii_case("png")))
                .collect();
            files.sort();
            out.extend(files);
        } else {
            out.push(p.clone());
        }
    }
    if out.is_empty() {
        return Err(format!("no frames given\n\n{USAGE}"));
    }
    Ok(out)
}

fn load_frame(p: &Path) -> Result<RgbImage, String> {
    let img = image::open(p).map_err(|e| format!("{}: {e}", p.display()))?;
    to_reference(&img.to_rgba8()).map_err(|e| format!("{}: {e}", p.display()))
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
}

fn run(a: &Args) -> Result<(), String> {
    let vets = load_dump(dump_arg(a)?)?;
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
    if !filters.iter().any(|f| f.active) {
        eprintln!("warning: no active filters, so every veteran is a transfer candidate");
    }
    let templates = match &a.templates {
        Some(dir) => Templates::load(dir)?,
        None => Templates::bundled().clone(),
    };
    let ctx = TargetContext {
        data: GameData::bundled(),
        targets: &targets,
    };
    let marks = marks(&vets, &filters, &ctx, &tt);
    let scores: Vec<Option<i64>> = vets.iter().map(|v| v.rank_score).collect();
    eprintln!(
        "dump: {} veterans, {} transfer candidates, {} on the TT team",
        vets.len(),
        marks.iter().filter(|m| **m == Some(Mark::Transfer)).count(),
        marks
            .iter()
            .filter(|m| **m == Some(Mark::TeamTrials))
            .count(),
    );

    let out_dir = a
        .out
        .clone()
        .unwrap_or_else(|| PathBuf::from("analyze-out"));
    std::fs::create_dir_all(&out_dir).map_err(|e| format!("{}: {e}", out_dir.display()))?;
    for path in frame_paths(&a.inputs)? {
        let name = file_name(&path);
        let mut img = match load_frame(&path) {
            Ok(i) => i,
            Err(e) => {
                println!("{name}: skipped: {e}");
                continue;
            }
        };
        let analysis = analyze_frame(&img, &scores, &templates);
        println!("{name}: {}", describe(&analysis, &marks));
        let opts = SceneOptions {
            debug: a.debug,
            live: false,
        };
        Scene::build(&analysis, &marks, &scores, opts).paint(&mut img);
        let out = out_dir.join(&name);
        img.save(&out)
            .map_err(|e| format!("{}: {e}", out.display()))?;
    }
    eprintln!("annotated frames in {}", out_dir.display());
    Ok(())
}

/// One line per frame for the terminal.
fn describe(a: &FrameAnalysis, marks: &[Option<Mark>]) -> String {
    let mut parts = Vec::new();
    if let Some(s) = &a.screen {
        parts.push(format!(
            "{}{}",
            s.kind.as_str(),
            if s.order == SortOrder::Asc {
                " (ascending)"
            } else {
                ""
            }
        ));
    }
    if let Some(p) = a.problem {
        parts.push(format!("NO BOXES: {}", p.message()));
    }
    if let Some(s) = &a.scroll {
        parts.push(format!("scroll {:.1}", s.offset));
    }
    if let Some(sum) = &a.summary {
        let first = sum
            .first_index
            .map_or("-".into(), |i| format!("#{}", i + 1));
        parts.push(format!(
            "first {first}, {}/{} pills match (conf {:.2})",
            sum.good,
            sum.read,
            sum.confidence()
        ));
        if sum.stale() {
            let mut why = Vec::new();
            if sum.inserted > 0 {
                why.push(format!("{} cells not in the dump", sum.inserted));
            }
            if sum.deleted > 0 {
                why.push(format!("{} dump veterans missing", sum.deleted));
            }
            if let Some(s) = sum.shift.filter(|s| *s != 0) {
                why.push(format!("list shifted by {s} vs the scrollbar"));
            }
            parts.push(format!("STALE DUMP: {}", why.join(", ")));
        }
        if a.problem.is_none() {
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
    parts.join("; ")
}

fn run_calibrate(a: &Args) -> Result<(), String> {
    let need = |p: &Option<PathBuf>, flag: &str| {
        p.clone()
            .ok_or_else(|| format!("calibrate needs {flag}\n\n{USAGE}"))
    };
    let (top, asc, on) = (
        load_frame(&need(&a.top, "--top")?)?,
        load_frame(&need(&a.asc, "--asc")?)?,
        load_frame(&need(&a.filters_on, "--filters-on")?)?,
    );
    let vets = load_dump(dump_arg(a)?)?;
    let scores: Vec<i64> = vets
        .iter()
        .map(|v| v.rank_score.ok_or("a dump veteran has no rank_score"))
        .collect::<Result<_, _>>()?;
    let paths = frame_paths(&a.inputs)?;
    let imgs: Vec<(String, RgbImage)> = paths
        .iter()
        .map(|p| Ok((file_name(p), load_frame(p)?)))
        .collect::<Result<_, String>>()?;
    let frames: Vec<ListFrame> = imgs
        .iter()
        .map(|(name, img)| ListFrame {
            name: name.clone(),
            img,
        })
        .collect();
    let ui = UiFrames {
        date_desc: &top,
        ascending: &asc,
        filters_on: &on,
    };
    let (templates, report) = calibrate(&ui, &top, &frames, &scores)?;
    for s in &report.frames_skipped {
        eprintln!("skipped {s}");
    }
    let out = a
        .out
        .clone()
        .unwrap_or_else(|| PathBuf::from("data/vision"));
    templates.save(&out)?;
    eprintln!(
        "learned from {} pills in {} frames; templates in {}",
        report.pills,
        report.frames_used,
        out.display()
    );
    Ok(())
}

/// Finds the 1280×720 client area in a window screenshot: where the "Veteran Roster" title
/// matches best. Returns (score, x, y).
fn find_client_area(gray: &Gray, t: &Templates) -> Option<(f32, i32, i32)> {
    let (w, h) = (gray.w as i32, gray.h as i32);
    let (rw, rh) = (REF_W as i32, REF_H as i32);
    if w < rw || h < rh {
        return None;
    }
    let (tx, ty) = (TITLE_RECT.0, TITLE_RECT.1);
    let (score, x, y) = gray.best_ncc(&t.title, (tx, tx + w - rw), (ty, ty + h - rh));
    Some((score, x - tx, y - ty))
}

fn run_crop(a: &Args) -> Result<(), String> {
    let out_dir = a
        .out
        .clone()
        .ok_or_else(|| format!("crop needs --out\n\n{USAGE}"))?;
    std::fs::create_dir_all(&out_dir).map_err(|e| format!("{}: {e}", out_dir.display()))?;
    let t = Templates::bundled();
    let mut failed = 0;
    for path in frame_paths(&a.inputs)? {
        let name = file_name(&path);
        let img = image::open(&path)
            .map_err(|e| format!("{}: {e}", path.display()))?
            .to_rgb8();
        match find_client_area(&Gray::from_rgb(&img), t) {
            Some((score, x, y)) if score >= 0.8 => {
                let crop =
                    image::imageops::crop_imm(&img, x as u32, y as u32, REF_W, REF_H).to_image();
                let out = out_dir.join(&name);
                crop.save(&out)
                    .map_err(|e| format!("{}: {e}", out.display()))?;
                println!("{name}: client area at ({x}, {y}), title match {score:.2}");
            }
            found => {
                failed += 1;
                println!(
                    "{name}: SKIPPED, no veteran-roster title found{}",
                    found.map_or(String::new(), |(s, _, _)| format!(" (best match {s:.2})"))
                );
            }
        }
    }
    if failed > 0 {
        return Err(format!("{failed} screenshots not cropped"));
    }
    Ok(())
}
