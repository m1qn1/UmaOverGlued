//! One frame → which dump veteran is in each visible cell.

use std::collections::HashMap;

use image::RgbImage;

use crate::align::{AlignParams, Ends, NewEnd, align, sub_score};
use crate::gray::Gray;
use crate::layout::{CELL_DY, COLUMNS, PANEL_TOP, Rect, ScreenLayout, cell_rect, pill_y};
use crate::ocr::{MIN_CONTRAST, Reading, read_pill};
use crate::registered::{Registered, read_registered};
use crate::screen::{ScreenInfo, SortOrder, detect_screen};
use crate::scroll::{Thumb, find_pill_rows, find_thumb, snap_scroll};
use crate::templates::Templates;

/// Why nothing should be drawn on a frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Problem {
    /// Not the veteran roster, or a dialog covers it.
    NotRoster,
    /// The list isn't sorted by Date Acquired.
    NotSortedByDate,
    /// "Filters: ON": the list is a subset.
    FiltersOn,
    /// No pill rows found (the list is moving, or empty).
    NoPillRows,
    /// Too few cells match the dump: re-dump needed.
    LowConfidence,
}

impl Problem {
    pub fn message(self) -> &'static str {
        match self {
            Self::NotRoster => "not the veteran list",
            Self::NotSortedByDate => "sort the list by Date Acquired",
            Self::FiltersOn => "turn the list's filters off",
            Self::NoPillRows => "can't find the list rows",
            Self::LowConfidence => "the cells don't match the dump: re-dump needed",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PillState {
    /// Read; see `Cell::reading`.
    Read,
    /// A pill is there, but too faint to read.
    Unreadable,
    /// No pill: past the end of the list.
    Empty,
    /// The pill is off screen or under the status bar (the row isn't fully visible): no
    /// veteran, so no box, until it scrolls into view.
    Hidden,
}

#[derive(Debug, Clone)]
pub struct Cell {
    pub col: usize,
    /// Row in the game's list, from the scroll estimate (exact for a current dump).
    pub row: i64,
    /// The visible part of the cell.
    pub rect: Rect,
    pub pill: PillState,
    pub reading: Option<Reading>,
    /// The dump veteran in this cell (index into the dump list passed in), or `None`.
    pub dump_index: Option<usize>,
    /// How well the pill fits that veteran's score (0 = reads as it).
    pub fit: Option<f32>,
}

impl Cell {
    /// Text the pill reads as, for labels.
    pub fn text(&self) -> Option<&str> {
        Some(self.reading.as_ref()?.decoded.as_ref()?.text.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Scroll {
    /// Scroll offset in px (0 = top). Exact modulo the row pitch; the whole part comes from
    /// the thumb, so it's off by whole rows when the dump's length is.
    pub offset: f32,
    pub thumb: Option<Thumb>,
    /// Pill-row match: score at the chosen phase and the best other phase.
    pub pill_score: f32,
    pub pill_runner_up: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Summary {
    /// Cells whose pill was read.
    pub read: usize,
    /// Read cells that fit their veteran well.
    pub good: usize,
    /// Cells with no dump veteran (acquired after the dump).
    pub inserted: usize,
    /// Dump veterans missing between visible cells (transferred since the dump).
    pub deleted: usize,
    /// Dump index of the first aligned cell.
    pub first_index: Option<usize>,
    /// Aligned list position minus the scrollbar's, in veterans (display order). Nonzero
    /// means veterans were added or removed above the visible rows since the dump. `None`
    /// without a scrollbar.
    pub shift: Option<i64>,
    /// The game's veteran count minus the dump's, from the status bar ("Registered N/M").
    /// `None` when the bar couldn't be read with confidence.
    pub count_diff: Option<i64>,
}

impl Summary {
    pub fn confidence(&self) -> f32 {
        if self.read == 0 {
            0.0
        } else {
            self.good as f32 / self.read as f32
        }
    }

    /// The dump doesn't match the game exactly (veterans added or removed since), as far
    /// as this frame shows.
    pub fn stale(&self) -> bool {
        self.inserted > 0
            || self.deleted > 0
            || self.shift.is_some_and(|s| s != 0)
            || self.count_diff.is_some_and(|d| d != 0)
    }
}

#[derive(Debug, Clone)]
pub struct FrameAnalysis {
    pub screen: Option<ScreenInfo>,
    pub problem: Option<Problem>,
    pub scroll: Option<Scroll>,
    /// The status bar's "Registered N/M", if read (confident or not; see
    /// [`Registered::confident`]).
    pub registered: Option<Registered>,
    pub cells: Vec<Cell>,
    pub summary: Option<Summary>,
}

impl FrameAnalysis {
    /// The game's veteran count, when the status bar was read with confidence.
    pub fn game_count(&self) -> Option<usize> {
        self.registered.filter(|r| r.confident()).map(|r| r.count)
    }
}

/// A fit below this is a confident match (true scores stay under ~1.3, other scores are
/// mostly above 1.5).
pub const GOOD_FIT: f32 = 1.0;
/// Fewer good cells than this share means the dump doesn't describe this list.
pub const MIN_CONFIDENCE: f32 = 0.6;
/// Below this contrast there is no pill at all.
const EMPTY_CONTRAST: f32 = 15.0;
/// A cell must show at least this many px to get a box.
const MIN_VISIBLE_H: i32 = 12;
/// Pills this close to the visible edges are cut off.
const PILL_MARGIN: i32 = 6;

/// Analyzes one 1280×720 frame. `scores` are the dump's rank scores in the game's
/// "Date Acquired, descending" order (`None` where the dump has none); cells refer to
/// veterans by index into it.
pub fn analyze_frame(img: &RgbImage, scores: &[Option<i64>], t: &Templates) -> FrameAnalysis {
    let gray = Gray::from_rgb(img);
    let mut out = FrameAnalysis {
        screen: None,
        problem: None,
        scroll: None,
        registered: None,
        cells: Vec::new(),
        summary: None,
    };
    let Some(screen) = detect_screen(&gray, t) else {
        out.problem = Some(Problem::NotRoster);
        return out;
    };
    out.screen = Some(screen);
    if screen.filters_on {
        out.problem = Some(Problem::FiltersOn);
        return out;
    }
    if !screen.sorted_by_date {
        out.problem = Some(Problem::NotSortedByDate);
        return out;
    }
    let layout = screen.kind.layout();
    out.registered = read_registered(&gray, screen.kind, &t.bar_glyphs);
    // The thumb's scale depends on the list's real length: the game's count when the bar
    // reads clearly, else the dump's (off when the dump is stale).
    let list_len = out.game_count().unwrap_or(scores.len());
    let readable = (PANEL_TOP + PILL_MARGIN, layout.status_bar_top - PILL_MARGIN);
    let rows = find_pill_rows(&gray, &t.pill, readable);
    if rows.score < 0.4 || rows.score - rows.runner_up < 0.15 {
        out.problem = Some(Problem::NoPillRows);
        return out;
    }
    let thumb = find_thumb(img, &layout);
    let near = thumb.map_or(0.0, |th| th.scroll(&layout, list_len));
    let offset = snap_scroll(rows.scroll_mod, near);
    out.scroll = Some(Scroll {
        offset,
        thumb,
        pill_score: rows.score,
        pill_runner_up: rows.runner_up,
    });

    out.cells = read_cells(&gray, &layout, offset, t);
    let game_count = out.game_count();
    let mut summary = assign(
        &mut out.cells,
        scores,
        screen.order,
        thumb.is_some(),
        game_count,
        t,
    );
    summary.count_diff = out.game_count().map(|n| n as i64 - scores.len() as i64);
    if summary.read < 3 || summary.confidence() < MIN_CONFIDENCE {
        out.problem = Some(Problem::LowConfidence);
    }
    out.summary = Some(summary);
    out
}

/// Every cell at least partly visible, in reading order, with its pill read where possible.
fn read_cells(gray: &Gray, layout: &ScreenLayout, offset: f32, t: &Templates) -> Vec<Cell> {
    let visible = layout.visible_y();
    let readable = (PANEL_TOP + PILL_MARGIN, layout.status_bar_top - PILL_MARGIN);
    let first = ((visible.0 - CELL_DY.1) as f32 - pill_y(0, offset)) / crate::layout::ROW_PITCH;
    let mut cells = Vec::new();
    let mut r = (first.floor() as i64).max(0);
    loop {
        let cy = pill_y(r, offset);
        let rect0 = cell_rect(0, cy);
        if rect0.y0 >= visible.1 {
            break;
        }
        for c in 0..COLUMNS {
            let Some(rect) = cell_rect(c, cy).clip_y(visible) else {
                continue;
            };
            if rect.height() < MIN_VISIBLE_H {
                continue;
            }
            let cyi = cy.round() as i32;
            let (pill, reading) = if cyi < readable.0 || cyi > readable.1 {
                (PillState::Hidden, None)
            } else {
                let reading = read_pill(gray, c, cyi, &t.glyphs);
                let state = if reading.ink.contrast < EMPTY_CONTRAST {
                    PillState::Empty
                } else if reading.ink.contrast < MIN_CONTRAST {
                    PillState::Unreadable
                } else {
                    PillState::Read
                };
                (state, (state == PillState::Read).then_some(reading))
            };
            cells.push(Cell {
                col: c,
                row: r,
                rect,
                pill,
                reading,
                dump_index: None,
                fit: None,
            });
        }
        r += 1;
    }
    cells
}

/// Aligns the cells with the dump and fills in `dump_index` and `fit`.
fn assign(
    cells: &mut [Cell],
    scores: &[Option<i64>],
    order: SortOrder,
    have_thumb: bool,
    game_count: Option<usize>,
    t: &Templates,
) -> Summary {
    let m = scores.len();
    // The dump in the order the game shows it.
    let to_dump = |j: usize| match order {
        SortOrder::Desc => j,
        SortOrder::Asc => m - 1 - j,
    };
    let shown: Vec<Option<i64>> = (0..m).map(|j| scores[to_dump(j)]).collect();

    // Cells that take part in the alignment: those with a pill we can see.
    let seq: Vec<usize> = (0..cells.len())
        .filter(|&i| matches!(cells[i].pill, PillState::Read | PillState::Unreadable))
        .collect();
    let mut unique: Vec<i64> = shown.iter().flatten().copied().collect();
    unique.sort_unstable();
    unique.dedup();
    let fits: Vec<HashMap<i64, f32>> = seq
        .iter()
        .map(|&i| match &cells[i].reading {
            Some(r) => unique
                .iter()
                .filter_map(|&s| Some((s, r.fit(&t.glyphs, s)?)))
                .collect(),
            None => HashMap::new(),
        })
        .collect();
    let is_read: Vec<bool> = seq.iter().map(|&i| cells[i].reading.is_some()).collect();
    let fit = |k: usize, j: usize| -> Option<f32> {
        is_read[k].then(|| {
            shown[j]
                .and_then(|s| fits[k].get(&s).copied())
                .unwrap_or(f32::MAX)
        })
    };
    let p = AlignParams::default();
    let prior = (have_thumb && !seq.is_empty()).then(|| {
        let c0 = &cells[seq[0]];
        (c0.row * COLUMNS as i64 + c0.col as i64) as f32
    });
    // Does the window show either end of the list? The top when the first cell is list
    // position 0 (the scroll offset's whole rows are exact there); the bottom when cells past
    // the end are empty, or the last cell is the game's last by its count.
    let pos = |c: &Cell| c.row * COLUMNS as i64 + c.col as i64;
    let ends = Ends {
        new_at: match order {
            SortOrder::Desc => NewEnd::Start,
            SortOrder::Asc => NewEnd::End,
        },
        list_start: seq.first().is_some_and(|&i| pos(&cells[i]) == 0),
        list_end: cells.iter().any(|c| c.pill == PillState::Empty)
            || seq
                .last()
                .zip(game_count)
                .is_some_and(|(&i, n)| pos(&cells[i]) + 1 == n as i64),
    };
    let a = align(
        seq.len(),
        m,
        |k, j| sub_score(fit(k, j), &p),
        prior,
        ends,
        &p,
    );

    let mut summary = Summary {
        read: 0,
        good: 0,
        inserted: a.inserted,
        deleted: a.deleted,
        first_index: a.map.iter().flatten().next().map(|&j| to_dump(j)),
        shift: None,
        count_diff: None,
    };
    // `pos`: each cell's position in the game's list, per the scrollbar (exact when the
    // thumb's scale uses the list's real length).
    for (k, &i) in seq.iter().enumerate() {
        if let Some(j) = a.map[k] {
            cells[i].dump_index = Some(to_dump(j));
            cells[i].fit = fit(k, j);
            if have_thumb && summary.shift.is_none() {
                summary.shift = Some(j as i64 - pos(&cells[i]));
            }
        }
        if cells[i].pill == PillState::Read {
            summary.read += 1;
            if cells[i].fit.is_some_and(|f| f < GOOD_FIT) {
                summary.good += 1;
            }
        }
    }
    summary
}
