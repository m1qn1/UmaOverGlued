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

mod font;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use image::RgbImage;
use uma_core::{
    Filter, GameData, TargetContext, Veteran, is_hidden, parse_filters, parse_targets,
    read_umadump, sort_by_acquired,
};
use uma_vision::analyze::{FrameAnalysis, PillState, analyze_frame};
use uma_vision::calibrate::{ListFrame, UiFrames, calibrate};
use uma_vision::gray::{Gray, to_reference};
use uma_vision::layout::{REF_H, REF_W, Rect};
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

fn read_text(p: &Path) -> Result<String, String> {
    std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))
}

/// Veterans in the game's "Date Acquired, descending" order.
fn load_dump(p: &Path) -> Result<Vec<Veteran>, String> {
    let json: serde_json::Value =
        serde_json::from_str(&read_text(p)?).map_err(|e| format!("{}: {e}", p.display()))?;
    let parsed = read_umadump(&json, GameData::bundled()).map_err(|e| e.to_string())?;
    for s in &parsed.skipped {
        eprintln!("dump: skipped {s}");
    }
    let mut vets = parsed.veterans;
    sort_by_acquired(&mut vets);
    Ok(vets)
}

/// PNG files given directly or inside the given directories, in name order per directory.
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mark {
    /// Passes no active filter: transfer candidate.
    Transfer,
    /// On the Team Trials team: keep, whatever the filters say.
    TeamTrials,
}

const RED: [u8; 3] = [230, 30, 40];
const GRAY: [u8; 3] = [90, 90, 100];

fn run(a: &Args) -> Result<(), String> {
    let vets = load_dump(dump_arg(a)?)?;
    let filters: Vec<Filter> = match &a.filters {
        Some(p) => parse_filters(&read_text(p)?),
        None => Vec::new(),
    };
    let targets = match &a.targets {
        Some(p) => parse_targets(&read_text(p)?),
        None => Vec::new(),
    };
    let tt: HashSet<i64> = match &a.tt {
        Some(p) => serde_json::from_str::<Vec<i64>>(&read_text(p)?)
            .map_err(|e| {
                format!(
                    "{}: expected a JSON array of trained_chara_id: {e}",
                    p.display()
                )
            })?
            .into_iter()
            .collect(),
        None => HashSet::new(),
    };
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
    let marks: Vec<Option<Mark>> = vets
        .iter()
        .map(|v| {
            if v.trained_chara_id.is_some_and(|id| tt.contains(&id)) {
                Some(Mark::TeamTrials)
            } else if !is_hidden(v, &filters, &ctx) {
                Some(Mark::Transfer)
            } else {
                None
            }
        })
        .collect();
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
        annotate(&mut img, &analysis, &marks, &vets, a.debug);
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

fn fill(img: &mut RgbImage, r: &Rect, color: [u8; 3], alpha: f32) {
    for y in r.y0..r.y1 {
        for x in r.x0..r.x1 {
            font::put(img, x, y, color, alpha);
        }
    }
}

fn outline(img: &mut RgbImage, r: &Rect, color: [u8; 3], width: i32) {
    for y in r.y0..r.y1 {
        for x in r.x0..r.x1 {
            let edge =
                x < r.x0 + width || x >= r.x1 - width || y < r.y0 + width || y >= r.y1 - width;
            if edge {
                font::put(img, x, y, color, 1.0);
            }
        }
    }
}

fn annotate(
    img: &mut RgbImage,
    a: &FrameAnalysis,
    marks: &[Option<Mark>],
    vets: &[Veteran],
    debug: bool,
) {
    if a.problem.is_none() {
        for cell in &a.cells {
            let Some(mark) = cell.dump_index.and_then(|i| marks[i]) else {
                continue;
            };
            let color = match mark {
                Mark::Transfer => RED,
                Mark::TeamTrials => GRAY,
            };
            // Inset by a pixel so neighbouring boxes stay apart.
            let r = Rect {
                x0: cell.rect.x0 + 1,
                y0: cell.rect.y0 + 1,
                x1: cell.rect.x1 - 1,
                y1: cell.rect.y1 - 1,
            };
            fill(img, &r, color, 0.4);
            outline(img, &r, color, 2);
        }
    }
    let banner = match (a.problem, &a.summary) {
        (Some(p), _) => Some((p.message().to_uppercase(), RED)),
        (None, Some(s)) if s.stale() => {
            Some(("DUMP IS STALE: RE-DUMP SOON".to_string(), [255, 200, 0]))
        }
        _ => None,
    };
    if let Some((text, color)) = banner {
        font::draw_label(img, 175, 36, &text, color, 2);
    }
    if !debug {
        return;
    }
    if let Some(s) = &a.scroll {
        let line = format!(
            "S {:.1} PILLS {:.2}/{:.2}{}",
            s.offset,
            s.pill_score,
            s.pill_runner_up,
            s.thumb
                .map_or(String::new(), |t| format!(" THUMB {}+{}", t.top, t.len()))
        );
        font::draw_label(img, 640, 700, &line, [255, 255, 255], 2);
    }
    for cell in &a.cells {
        let (label, color) = match (cell.dump_index, cell.pill) {
            (_, PillState::Empty) => ("EMPTY".to_string(), [160, 160, 160]),
            (_, PillState::Hidden) => ("HID".to_string(), [160, 160, 160]),
            (None, _) => (
                format!("NEW? {}", cell.text().unwrap_or("?")),
                [255, 200, 0],
            ),
            (Some(i), state) => {
                let want = vets[i]
                    .rank_score
                    .map_or("?".into(), uma_vision::ocr::format_score);
                let read = match state {
                    PillState::Read if cell.text() == Some(want.as_str()) => "=".to_string(),
                    PillState::Read => cell.text().unwrap_or("?").to_string(),
                    _ => "?".to_string(),
                };
                let good = cell.fit.is_some_and(|f| f < uma_vision::analyze::GOOD_FIT);
                let color = if good { [120, 255, 120] } else { [255, 140, 0] };
                (format!("#{} {want} {read}", i + 1), color)
            }
        };
        outline(img, &cell.rect, color, 1);
        font::draw_label(img, cell.rect.x0 + 2, cell.rect.y0 + 2, &label, color, 1);
    }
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
