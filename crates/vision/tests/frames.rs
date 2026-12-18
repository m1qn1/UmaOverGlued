//! End-to-end check on the phase 0 screenshots (`local/dump_*/frames/`, private and
//! git-ignored; the tests skip without them).
//!
//! The expected veteran in each cell comes from the scrollbar alone: with the dump taken at
//! the same moment, the thumb gives the scroll offset to a few px, which fixes each visible
//! row's index in the list (rows are 88 px apart). That's independent of the score reading
//! and the alignment under test.
//!
//! The older-dump case is simulated from the same frames: the dump loses the newest veterans
//! (so the game shows veterans the dump doesn't have) and gains veterans the game doesn't
//! show (as if transferred since). With two or more `local/dump_*` sets it is also run for
//! real: each set's frames against every earlier set's dump, matching veterans by
//! `trained_chara_id`.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use image::RgbImage;
use uma_vision::analyze::{FrameAnalysis, MIN_CONFIDENCE, PillState, Problem, analyze_frame};
use uma_vision::calibrate::screen_kind_by_scrollbar;
use uma_vision::gray::Gray;
use uma_vision::layout::{COLUMNS, ROW_PITCH, ROW0_PILL_Y, pill_y};
use uma_vision::registered::{bar_ink, learn_bar, read_ink, read_registered};
use uma_vision::screen::SortOrder;
use uma_vision::scroll::find_thumb;
use uma_vision::templates::Templates;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

fn dump_dirs() -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(repo_root().join("local")) else {
        return Vec::new();
    };
    let mut dirs: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("dump_")
                && p.join("frames").is_dir()
                && p.join("dumps/trained_chara_data.json").is_file()
        })
        .collect();
    dirs.sort();
    if dirs.is_empty() {
        eprintln!("SKIPPED: no local/dump_*/frames (private data)");
    }
    dirs
}

/// Rank scores in Date Acquired descending order.
fn load_scores(dir: &Path) -> Vec<Option<i64>> {
    load_dump(dir).into_iter().map(|v| v.0).collect()
}

/// `(rank_score, trained_chara_id)` in Date Acquired descending order.
fn load_dump(dir: &Path) -> Vec<(Option<i64>, Option<i64>)> {
    let text = fs::read_to_string(dir.join("dumps/trained_chara_data.json")).unwrap();
    let json: serde_json::Value = serde_json::from_str(&text).unwrap();
    let mut vets = uma_core::read_umadump(&json, uma_core::GameData::bundled())
        .unwrap()
        .veterans;
    uma_core::sort_by_acquired(&mut vets);
    vets.iter()
        .map(|v| (v.rank_score, v.trained_chara_id))
        .collect()
}

fn frames(dir: &Path, sub: &str) -> Vec<(String, RgbImage)> {
    let Ok(entries) = fs::read_dir(dir.join("frames").join(sub)) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    paths
        .into_iter()
        .map(|p| {
            let name = format!("{sub}/{}", p.file_name().unwrap().to_string_lossy());
            (name, image::open(&p).unwrap().to_rgb8())
        })
        .collect()
}

/// Every frame showing a list sorted by Date Acquired.
fn list_frames(dir: &Path) -> Vec<(String, RgbImage)> {
    let mut out = Vec::new();
    for sub in [
        "veteran_list",
        "transfer",
        "transfer_selected",
        "live",
        "live_transfer",
    ] {
        out.extend(frames(dir, sub));
    }
    out.extend(
        frames(dir, "misc")
            .into_iter()
            .filter(|(n, _)| n.ends_with("/date_acquired_ascending.png")),
    );
    out
}

/// The current dump's index of the veteran in each cell, from the thumb (see the module
/// docs). `None` past the end of the list.
fn truth(img: &RgbImage, a: &FrameAnalysis, game_len: usize) -> Vec<Option<usize>> {
    let screen = a.screen.unwrap();
    let layout = screen.kind.layout();
    let thumb = find_thumb(img, &layout).expect("thumb");
    let s_thumb = thumb.scroll(&layout, game_len);
    let offset = a.scroll.unwrap().offset;
    a.cells
        .iter()
        .map(|c| {
            let cy = pill_y(c.row, offset);
            let r = ((cy - ROW0_PILL_Y + s_thumb) / ROW_PITCH).round() as i64;
            let i = r * COLUMNS as i64 + c.col as i64;
            if !(0..game_len as i64).contains(&i) {
                return None;
            }
            let i = i as usize;
            Some(match screen.order {
                SortOrder::Desc => i,
                SortOrder::Asc => game_len - 1 - i,
            })
        })
        .collect()
}

#[derive(Default)]
struct Tally {
    frames: usize,
    stale_frames: usize,
    cells: usize,
    assigned: usize,
    /// Frames rightly refused: too few of their pills are in the dump to trust a match.
    refused: usize,
    errors: Vec<String>,
}

impl Tally {
    fn finish(self, label: &str) -> Self {
        eprintln!(
            "{label}: {} frames ({} flagged stale, {} refused), {} cells ({} assigned), {} errors",
            self.frames,
            self.stale_frames,
            self.refused,
            self.cells,
            self.assigned,
            self.errors.len()
        );
        if !self.errors.is_empty() {
            let shown: Vec<_> = self.errors.iter().take(30).cloned().collect();
            panic!(
                "{label}: {} errors:\n{}",
                self.errors.len(),
                shown.join("\n")
            );
        }
        self
    }
}

/// Runs every list frame with `dump_scores` and checks each cell. `expect` maps the current
/// dump's index (from [`truth`]) to the index the cell should get in `dump_scores`.
fn check_lists(
    dir: &Path,
    game_len: usize,
    dump_scores: &[Option<i64>],
    expect: impl Fn(Option<usize>) -> Option<usize>,
) -> Tally {
    let mut tally = Tally::default();
    for (name, img) in list_frames(dir) {
        let a = analyze_frame(&img, dump_scores, Templates::bundled());
        tally.frames += 1;
        if a.problem == Some(Problem::LowConfidence) {
            // Refusing is right only when the dump can't describe this screen: fewer than
            // MIN_CONFIDENCE of the read pills are veterans it has.
            let wants = truth(&img, &a, game_len);
            let read: Vec<_> = a
                .cells
                .iter()
                .zip(wants)
                .filter(|(c, _)| c.pill == PillState::Read)
                .collect();
            let in_dump = read.iter().filter(|(_, w)| expect(*w).is_some()).count();
            if (in_dump as f32) < MIN_CONFIDENCE * read.len() as f32 {
                tally.refused += 1;
                if a.summary.unwrap().stale() {
                    tally.stale_frames += 1;
                }
            } else {
                tally.errors.push(format!(
                    "{name}: LowConfidence, but {in_dump} of {} read pills are in the dump",
                    read.len()
                ));
            }
            continue;
        }
        if let Some(p) = a.problem {
            tally.errors.push(format!("{name}: {p:?}"));
            continue;
        }
        if a.summary.unwrap().stale() {
            tally.stale_frames += 1;
        }
        for (cell, want) in a.cells.iter().zip(truth(&img, &a, game_len)) {
            let want = expect(want);
            tally.cells += 1;
            tally.assigned += usize::from(cell.dump_index.is_some());
            // A row that isn't fully visible (pill under the status bar) gets no veteran.
            let want = if cell.pill == PillState::Hidden {
                None
            } else {
                want
            };
            let ok = cell.dump_index == want;
            if !ok {
                tally.errors.push(format!(
                    "{name}: row {} col {} ({:?}, read {:?}): got {:?}, want {:?}",
                    cell.row,
                    cell.col,
                    cell.pill,
                    cell.text(),
                    cell.dump_index,
                    want
                ));
            }
        }
    }
    tally
}

#[test]
fn current_dump_every_cell() {
    for dir in dump_dirs() {
        let scores = load_scores(&dir);
        let tally = check_lists(&dir, scores.len(), &scores, |i| i)
            .finish(&format!("{} current dump", dir.display()));
        assert_eq!(tally.stale_frames, 0, "a current dump was flagged stale");
    }
}

#[test]
fn older_dump_every_cell() {
    const NEW_SINCE: usize = 7;
    // (position in the old dump, made-up score): veterans transferred since the old dump.
    const GONE: [(usize, i64); 4] = [(20, 13579), (21, 24680), (60, 9876), (100, 17171)];
    for dir in dump_dirs() {
        let scores = load_scores(&dir);
        assert!(GONE.iter().all(|g| !scores.contains(&Some(g.1))));
        // The old dump: without the newest veterans, plus the ones transferred since.
        let mut old: Vec<(Option<i64>, Option<usize>)> = (NEW_SINCE..scores.len())
            .map(|i| (scores[i], Some(i)))
            .collect();
        for (pos, score) in GONE {
            old.insert(pos, (Some(score), None));
        }
        let old_scores: Vec<Option<i64>> = old.iter().map(|o| o.0).collect();
        let old_index: HashMap<usize, usize> = old
            .iter()
            .enumerate()
            .filter_map(|(j, o)| Some((o.1?, j)))
            .collect();
        let tally = check_lists(&dir, scores.len(), &old_scores, |i| {
            i.and_then(|i| old_index.get(&i).copied())
        })
        .finish(&format!("{} older dump", dir.display()));
        assert!(
            tally.stale_frames > 0,
            "the older dump was never flagged stale"
        );
    }
}

#[test]
fn real_older_dump_every_cell() {
    let dirs = dump_dirs();
    if dirs.len() < 2 {
        eprintln!("SKIPPED: needs two local/dump_* sets (an older dump and newer frames)");
        return;
    }
    for (k, newer) in dirs.iter().enumerate() {
        let current = load_dump(newer);
        for older in &dirs[..k] {
            let old = load_dump(older);
            let old_scores: Vec<Option<i64>> = old.iter().map(|v| v.0).collect();
            let old_index: HashMap<i64, usize> = old
                .iter()
                .enumerate()
                .filter_map(|(j, v)| Some((v.1?, j)))
                .collect();
            let tally = check_lists(newer, current.len(), &old_scores, |i| {
                old_index.get(&current[i?].1?).copied()
            })
            .finish(&format!(
                "{} frames, {} dump",
                newer.display(),
                older.display()
            ));
            assert!(
                tally.stale_frames > 0,
                "the older dump was never flagged stale"
            );
        }
    }
}

#[test]
fn other_screens_draw_nothing() {
    let expected = [
        ("sort_controls", Problem::NotRoster),
        ("filter_controls", Problem::NotRoster),
        ("filters_on", Problem::FiltersOn),
        ("name", Problem::NotSortedByDate),
        ("Skills", Problem::NotSortedByDate),
        ("track", Problem::NotSortedByDate),
        ("fav_icons", Problem::NotSortedByDate),
        ("distance", Problem::NotSortedByDate),
        ("sparks", Problem::NotSortedByDate),
        ("sparks_ascending", Problem::NotSortedByDate),
    ];
    for dir in dump_dirs() {
        let scores = load_scores(&dir);
        for (name, img) in frames(&dir, "misc") {
            let Some((_, want)) = expected
                .iter()
                .find(|(e, _)| name.ends_with(&format!("/{e}.png")))
            else {
                continue;
            };
            let a = analyze_frame(&img, &scores, Templates::bundled());
            assert_eq!(a.problem, Some(*want), "{name}");
            assert!(a.cells.is_empty(), "{name}: cells without a usable screen");
        }
    }
}

/// The status bar's count ("Registered N/M") on every list frame: each `local/dump_N` set's
/// frames were taken with its dump, so the game's count is the dump's length.
#[test]
fn registered_count_every_frame() {
    let t = Templates::bundled();
    for dir in dump_dirs() {
        let len = load_scores(&dir).len();
        let mut margins = Vec::new();
        let mut errors = Vec::new();
        let mut capacities = std::collections::BTreeSet::new();
        for (name, img) in list_frames(&dir) {
            let kind = screen_kind_by_scrollbar(&img);
            match read_registered(&Gray::from_rgb(&img), kind, &t.bar_glyphs) {
                Some(r) if r.count == len && r.confident() => {
                    margins.push(r.margin);
                    capacities.insert(r.capacity);
                }
                other => errors.push(format!("{name}: {other:?}, want {len}")),
            }
        }
        let min = margins.iter().copied().fold(f32::INFINITY, f32::min);
        eprintln!(
            "{}: {} frames read as {len}, min margin {min:.2}, capacity {capacities:?}",
            dir.display(),
            margins.len()
        );
        assert!(errors.is_empty(), "{}", errors.join("\n"));
        assert_eq!(
            capacities.len(),
            1,
            "capacity read differently across frames"
        );
    }
}

/// The digits no calibration frame shows are synthesized from the pill glyphs (none are
/// now: the six sessions show all of 0–9). The same synthesis, applied to a digit the frames
/// *do* show (one at a time, as if unseen), must never misread a frame: a confident wrong
/// count would be harmful, an unsure one only falls back to the dump's length. (Measured on
/// 801 frames: never wrong; a synthesized 3 is unsure on 43, a synthesized 5 on 162, min
/// margin 1.69; every other digit always sure, min 4.04.)
/// Trained like calibration, on every set's status bars (each set's count is its dump's
/// length).
#[test]
fn registered_count_with_synthesized_digits() {
    let dirs = dump_dirs();
    if dirs.is_empty() {
        return;
    }
    let t = Templates::bundled();
    let bar = |img: &RgbImage| bar_ink(&Gray::from_rgb(img), screen_kind_by_scrollbar(img));
    let mut samples: Vec<(Gray, String)> = Vec::new();
    for dir in &dirs {
        let list = list_frames(dir);
        let kind = screen_kind_by_scrollbar(&list[0].1);
        let capacity = read_registered(&Gray::from_rgb(&list[0].1), kind, &t.bar_glyphs)
            .unwrap()
            .capacity;
        let text = format!("{}/{capacity}", load_scores(dir).len());
        samples.extend(
            list.iter()
                .filter_map(|(_, img)| Some((bar(img)?, text.clone()))),
        );
    }
    let mut seen: Vec<char> = samples
        .iter()
        .flat_map(|(_, text)| text.chars())
        .filter(char::is_ascii_digit)
        .collect();
    seen.sort();
    seen.dedup();
    let mut errors = Vec::new();
    for d in seen {
        let set = learn_bar(&samples, &t.glyphs, &[d]).unwrap();
        assert!(set.synthesized.contains(&d));
        let mut min = f32::INFINITY;
        let (mut n, mut unsure) = (0, 0);
        for dir in &dirs {
            let len = load_scores(dir).len();
            for (name, img) in list_frames(dir) {
                let Some(ink) = bar(&img) else {
                    errors.push(format!("{d} synthesized: {name}: no bar"));
                    continue;
                };
                match read_ink(&ink, &set.glyphs) {
                    Some(r) if r.count == len => {
                        min = min.min(r.margin);
                        unsure += usize::from(!r.confident());
                    }
                    other => errors.push(format!("{d} synthesized: {name}: {other:?}, want {len}")),
                }
                n += 1;
            }
        }
        eprintln!("'{d}' synthesized: {n} frames, {unsure} unsure, min margin {min:.2}");
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}
