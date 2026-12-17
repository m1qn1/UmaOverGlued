//! Where the list is scrolled to: the scrollbar thumb (coarse) and the pill rows (exact phase).

use image::RgbImage;

use crate::gray::Gray;
use crate::layout::{
    COLUMNS, PILL_W, ROW_PITCH, ROW0_PILL_Y, SCROLLBAR_X, ScreenLayout, THUMB_RGB, pill_x,
};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Thumb {
    /// First and last y of the thumb (inclusive).
    pub top: i32,
    pub bottom: i32,
}

impl Thumb {
    #[allow(clippy::len_without_is_empty)] // a thumb is never empty
    pub fn len(&self) -> i32 {
        self.bottom - self.top + 1
    }

    /// Scroll offset implied by the thumb for a list of `count` veterans. Uses the thumb's
    /// measured length, so it holds for any list length as long as `count` is right.
    pub fn scroll(&self, layout: &ScreenLayout, count: usize) -> f32 {
        let travel = (layout.track.1 - layout.track.0 - self.len()).max(1) as f32;
        (self.top - layout.track.0) as f32 * layout.max_scroll(count) / travel
    }
}

/// Finds the thumb: the longest run of thumb-coloured pixels in the scrollbar column.
pub fn find_thumb(img: &RgbImage, layout: &ScreenLayout) -> Option<Thumb> {
    let mut best: Option<Thumb> = None;
    let mut run_start = None;
    for y in layout.track.0..=layout.track.1 + 1 {
        let on = y <= layout.track.1 && {
            let p = img.get_pixel(SCROLLBAR_X as u32, y as u32);
            (0..3).all(|i| (p[i] as i32 - THUMB_RGB[i] as i32).abs() <= 12)
        };
        match (on, run_start) {
            (true, None) => run_start = Some(y),
            (false, Some(s)) => {
                let t = Thumb {
                    top: s,
                    bottom: y - 1,
                };
                if best.is_none_or(|b| t.len() > b.len()) {
                    best = Some(t);
                }
                run_start = None;
            }
            _ => {}
        }
    }
    best.filter(|t| t.len() >= 8)
}

/// Pill rows of one frame: `phase` is the pill centre of a row in `0..ROW_PITCH` offset from
/// `ROW0_PILL_Y`, so `S ≡ -phase (mod ROW_PITCH)`.
#[derive(Debug, Clone, PartialEq)]
pub struct PillRows {
    /// Scroll offset modulo the row pitch, in `0..ROW_PITCH`.
    pub scroll_mod: f32,
    /// Mean pill score at the chosen phase, and the best score at least 15 px away.
    pub score: f32,
    pub runner_up: f32,
}

/// Rows the pill template covers, around the pill centre.
pub const PILL_TPL_DY: i32 = -5;
pub const PILL_TPL_H: usize = 11;

/// Scores how pill-like the `PILL_W`×`PILL_TPL_H` patch centred at `cy` in column `c` is.
pub fn pill_score(gray: &Gray, tpl: &Gray, c: usize, cy: i32) -> f32 {
    gray.ncc(tpl, pill_x(c), cy + PILL_TPL_DY)
}

/// Finds the scroll phase from the pill rows between `y_lo` and `y_hi` (pill centres).
pub fn find_pill_rows(gray: &Gray, tpl: &Gray, (y_lo, y_hi): (i32, i32)) -> PillRows {
    debug_assert_eq!(tpl.w, PILL_W as usize);
    // Score every centre y once, summed over columns.
    let ys: Vec<f32> = (0..gray.h as i32)
        .map(|y| {
            if y < y_lo || y > y_hi {
                return f32::NAN;
            }
            (0..COLUMNS)
                .map(|c| pill_score(gray, tpl, c, y))
                .sum::<f32>()
                / COLUMNS as f32
        })
        .collect();
    let at = |y: f32| -> Option<f32> {
        let y = y.round() as i32;
        ys.get(usize::try_from(y).ok()?)
            .copied()
            .filter(|v| !v.is_nan())
    };
    // Phase in steps of 0.25 px; score = mean over the rows that are on screen.
    let steps = (ROW_PITCH * 4.0) as usize;
    let mut scored: Vec<(f32, f32)> = (0..steps)
        .map(|i| {
            let s_mod = i as f32 / 4.0;
            let mut sum = 0.0;
            let mut n = 0;
            for r in -1..12 {
                if let Some(v) = at(ROW0_PILL_Y + ROW_PITCH * r as f32 - s_mod) {
                    sum += v;
                    n += 1;
                }
            }
            (s_mod, if n == 0 { f32::MIN } else { sum / n as f32 })
        })
        .collect();
    scored.sort_by(|a, b| b.1.total_cmp(&a.1));
    let (scroll_mod, score) = scored[0];
    let runner_up = scored
        .iter()
        .find(|(s, _)| circular_dist(*s, scroll_mod) >= 15.0)
        .map_or(f32::MIN, |x| x.1);
    PillRows {
        scroll_mod,
        score,
        runner_up,
    }
}

fn circular_dist(a: f32, b: f32) -> f32 {
    let d = (a - b).rem_euclid(ROW_PITCH);
    d.min(ROW_PITCH - d)
}

/// The scroll offset closest to `near` that has the given phase.
pub fn snap_scroll(scroll_mod: f32, near: f32) -> f32 {
    let k = ((near - scroll_mod) / ROW_PITCH).round();
    scroll_mod + k * ROW_PITCH
}
