//! Reads "Registered 148/260" from the roster's status bar: how many veterans the game has,
//! whatever the dump says.
//!
//! The count fixes the scrollbar's scale when the dump is out of date (the thumb's travel
//! depends on the real list length), and a count that differs from the dump's length proves
//! the dump is stale even when the visible rows happen to match.
//!
//! The text is white on the bar's translucent dark backing, at a fixed place (the bar doesn't
//! scroll), in a larger cut of the pill font. It is read like a pill: an ink map explained
//! left to right by glyphs and blank columns ([`crate::ocr`]), the count forced to each
//! candidate to measure how sure the reading is.
//!
//! Glyphs come from calibration frames with a known count. Digits those frames don't show
//! are synthesized from the pill glyphs, scaled to the bar's size ([`learn_bar`]).

use std::collections::BTreeMap;

use crate::gray::Gray;
use crate::layout::ScreenKind;
use crate::ocr::{CostTable, Decoded, Glyph, GlyphSet};
use crate::templates::TRANSFER_BAR_DY;

/// Glyphs the bar templates cover, in this order.
pub const BAR_CHARS: &str = "0123456789/";
/// The ink map, in veteran-list coordinates (the transfer screen's bar is `TRANSFER_BAR_DY`
/// higher): from just left of the count to the end of the bar's dark backing (x 288), past a
/// 3-digit capacity ("148/260" ends at x 285).
pub const BAR_INK_RECT: (i32, i32, usize, usize) = (236, 552, 52, 15);
/// Template height: the 9 digit rows and 2 rows of margin each side.
pub const BAR_TPL_H: usize = 13;
/// Where calibration cuts the templates from the ink map (the middle vertical placement).
const LEARN_V: usize = 1;
/// The text's brightest pixels must be this far above the bar's backing to read it.
const MIN_CONTRAST: f32 = 80.0;
/// A reading is trusted when every other count fits worse by at least this (squared ink).
/// Measured on 801 frames from six sessions (`tests/frames.rs`): ≥ 5.0 with learned
/// glyphs (all of 0–9 and "/"); with any digit synthesized instead (one at a time) never a
/// wrong count, but a synthesized 3 or 5 leaves some readings under this (min 1.69). An
/// unsure reading falls back to the dump's length, so a synthesized digit (on a roster
/// whose frames lack one) may read as unsure, never as wrong.
pub const MIN_MARGIN: f32 = 2.0;

/// What the status bar says.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Registered {
    /// Veterans in the game's list.
    pub count: usize,
    /// The roster's capacity.
    pub capacity: usize,
    /// How much worse the best other count fits (0 = a tie).
    pub margin: f32,
}

impl Registered {
    pub fn confident(&self) -> bool {
        self.margin >= MIN_MARGIN
    }
}

/// The bar text's ink (0 = backing, 1 = white), or `None` if there's no bright text there.
pub fn bar_ink(gray: &Gray, kind: ScreenKind) -> Option<Gray> {
    let (x, y, w, h) = BAR_INK_RECT;
    let dy = match kind {
        ScreenKind::VeteranList => 0,
        ScreenKind::Transfer => TRANSFER_BAR_DY,
    };
    let mut crop = gray.crop(x, y + dy, w, h);
    let mut sorted = crop.data.clone();
    sorted.sort_by(f32::total_cmp);
    let bg = sorted[sorted.len() / 2];
    let bright = sorted[sorted.len() * 99 / 100];
    if bright - bg < MIN_CONTRAST {
        return None;
    }
    for v in &mut crop.data {
        *v = ((*v - bg) / (255.0 - bg).max(1.0)).clamp(0.0, 1.0);
    }
    Some(crop)
}

/// Reads the bar of a roster frame. `None` when there's no text or it isn't "N/M".
pub fn read_registered(gray: &Gray, kind: ScreenKind, set: &GlyphSet) -> Option<Registered> {
    read_ink(&bar_ink(gray, kind)?, set)
}

/// Reads an ink map from [`bar_ink`].
pub fn read_ink(ink: &Gray, set: &GlyphSet) -> Option<Registered> {
    let tables = CostTable::all(ink, set, (0, ink.w - 1));
    let digits: Vec<usize> = (b'0'..=b'9').filter_map(|d| set.index(d as char)).collect();
    let slash = set.index('/')?;
    // Best reading with the count's glyphs given per slot; the capacity is 2 or 3 free digits.
    let run = |count: &[Vec<usize>]| -> Decoded {
        (2..=3)
            .flat_map(|cap_len| {
                let mut slots = count.to_vec();
                slots.push(vec![slash]);
                slots.extend(std::iter::repeat_n(digits.clone(), cap_len));
                tables
                    .iter()
                    .map(|t| t.decode(set, &slots))
                    .collect::<Vec<_>>()
            })
            .min_by(|a, b| a.cost.total_cmp(&b.cost))
            .unwrap()
    };
    let forced = |text: &str| -> Option<f32> {
        let slots: Vec<Vec<usize>> = text
            .chars()
            .map(|c| set.index(c).map(|i| vec![i]))
            .collect::<Option<_>>()?;
        Some(run(&slots).cost)
    };
    let best = (1..=3)
        .map(|n| run(&vec![digits.clone(); n]))
        .min_by(|a, b| a.cost.total_cmp(&b.cost))?;
    let (count, capacity) = best.text.split_once('/')?;
    let margin = neighbours(count)
        .iter()
        .filter_map(|alt| forced(alt))
        .map(|c| c - best.cost)
        .fold(f32::INFINITY, f32::min);
    Some(Registered {
        count: count.parse().ok()?,
        capacity: capacity.parse().ok()?,
        margin: margin.max(0.0),
    })
}

/// Counts one edit away from `count` (a digit changed, added or dropped), up to 3 digits and
/// without leading zeros: the readings a misread would most likely give instead.
fn neighbours(count: &str) -> Vec<String> {
    let digits: Vec<char> = count.chars().collect();
    let mut out = Vec::new();
    for i in 0..digits.len() {
        for d in '0'..='9' {
            if d != digits[i] {
                let mut s = digits.clone();
                s[i] = d;
                out.push(s.into_iter().collect());
            }
        }
        let mut s = digits.clone();
        s.remove(i);
        out.push(s.into_iter().collect());
    }
    if digits.len() < 3 {
        for i in 0..=digits.len() {
            for d in '0'..='9' {
                let mut s = digits.clone();
                s.insert(i, d);
                out.push(s.into_iter().collect());
            }
        }
    }
    out.retain(|s: &String| !s.is_empty() && !(s.len() > 1 && s.starts_with('0')));
    out.sort();
    out.dedup();
    out
}

/// Bar glyphs learned by [`learn_bar`].
#[derive(Debug, Clone)]
pub struct BarLearning {
    pub glyphs: GlyphSet,
    /// Characters no sample showed, made from the pill glyphs.
    pub synthesized: Vec<char>,
}

/// A column belongs to a glyph when its mean ink sum is above this (the gaps between glyphs
/// keep some anti-aliasing: 0.2–0.35).
const COLUMN_ON: f32 = 0.5;

/// Learns the bar glyphs from ink maps ([`bar_ink`]) whose text is known ("148/260").
///
/// The text doesn't move, so each distinct text's maps are averaged first, which removes
/// what shows through the bar. Its glyphs are separated by blank columns; each run of inked
/// columns is one character. Digits no text shows, and those in `exclude` (to test the
/// synthesis), are the `pill` glyphs scaled to the learned glyphs' size.
pub fn learn_bar(
    samples: &[(Gray, String)],
    pill: &GlyphSet,
    exclude: &[char],
) -> Result<BarLearning, String> {
    let (w, h) = (BAR_INK_RECT.2, BAR_INK_RECT.3);
    let mut by_text: BTreeMap<&str, (Gray, f32)> = BTreeMap::new();
    for (ink, text) in samples {
        if (ink.w, ink.h) != (w, h) {
            return Err(format!("bar ink is {}×{}, expected {w}×{h}", ink.w, ink.h));
        }
        let (sum, n) = by_text
            .entry(text.as_str())
            .or_insert_with(|| (Gray::new(w, h), 0.0));
        for (s, v) in sum.data.iter_mut().zip(&ink.data) {
            *s += v;
        }
        *n += 1.0;
    }
    // Every cut of each character: char → [glyph image].
    let mut cuts: BTreeMap<char, Vec<Gray>> = BTreeMap::new();
    for (text, (mut sum, n)) in by_text {
        for v in &mut sum.data {
            *v /= n;
        }
        let col = |x: usize| (0..h).map(|y| sum.data[y * w + x]).sum::<f32>();
        let mut runs = Vec::new();
        let mut start = None;
        for x in 0..=w {
            let on = x < w && col(x) > COLUMN_ON;
            match (on, start) {
                (true, None) => start = Some(x),
                (false, Some(s)) => {
                    runs.push((s, x));
                    start = None;
                }
                _ => {}
            }
        }
        if runs.len() != text.chars().count() {
            return Err(format!(
                "bar text {text:?}: found {} glyphs, expected {}",
                runs.len(),
                text.chars().count()
            ));
        }
        for (ch, (x0, x1)) in text.chars().zip(runs) {
            if exclude.contains(&ch) {
                continue;
            }
            cuts.entry(ch).or_default().push(sum.crop(
                x0 as i32,
                LEARN_V as i32,
                x1 - x0,
                BAR_TPL_H,
            ));
        }
    }
    let seen: BTreeMap<char, Gray> = cuts
        .into_iter()
        .map(|(ch, imgs)| (ch, mean_of_common_width(&imgs)))
        .collect();
    if !seen.contains_key(&'/') {
        return Err("no sample shows the '/'".into());
    }
    let scale = Scale::fit(pill, &seen)?;
    let mut synthesized = Vec::new();
    let glyphs = BAR_CHARS
        .chars()
        .map(|ch| {
            let img = match seen.get(&ch) {
                Some(img) => img.clone(),
                None => {
                    synthesized.push(ch);
                    let p = pill
                        .index(ch)
                        .ok_or_else(|| format!("no pill glyph for {ch:?} to synthesize from"))?;
                    scale.apply(&pill.glyphs[p].img)
                }
            };
            Ok(Glyph { ch, img })
        })
        .collect::<Result<_, String>>()?;
    Ok(BarLearning {
        glyphs: GlyphSet { glyphs },
        synthesized,
    })
}

/// The mean of the cuts with the most common width (the widest among ties).
fn mean_of_common_width(imgs: &[Gray]) -> Gray {
    let mut counts: BTreeMap<usize, usize> = BTreeMap::new();
    for i in imgs {
        *counts.entry(i.w).or_default() += 1;
    }
    let w = counts
        .iter()
        .max_by_key(|&(w, n)| (*n, *w))
        .map(|(w, _)| *w)
        .unwrap();
    let same: Vec<&Gray> = imgs.iter().filter(|i| i.w == w).collect();
    let mut out = Gray::new(w, BAR_TPL_H);
    for i in &same {
        for (o, v) in out.data.iter_mut().zip(&i.data) {
            *o += v / same.len() as f32;
        }
    }
    out
}

/// How pill glyphs map onto bar glyphs: a horizontal scale and a vertical stretch between the
/// digits' ink extents, then a tone curve `min(1, gain·ink^gamma)` (upscaling blurs the
/// strokes), all fitted on the digits both sets have.
#[derive(Debug, Clone, Copy)]
struct Scale {
    sx: f32,
    /// Pill rows (top, bottom) of digit ink, and the bar rows they map to (pixel centres).
    pill_y: (f32, f32),
    bar_y: (f32, f32),
    gain: f32,
    gamma: f32,
}

impl Scale {
    fn fit(pill: &GlyphSet, seen: &BTreeMap<char, Gray>) -> Result<Self, String> {
        let pairs: Vec<(&Gray, &Gray)> = seen
            .iter()
            .filter(|(ch, _)| ch.is_ascii_digit())
            .filter_map(|(ch, bar)| Some((&pill.glyphs[pill.index(*ch)?].img, bar)))
            .collect();
        if pairs.is_empty() {
            return Err("no digit seen on the bar to scale the pill glyphs by".into());
        }
        let n = pairs.len() as f32;
        let sx = pairs
            .iter()
            .map(|(p, b)| b.w as f32 / p.w as f32)
            .sum::<f32>()
            / n;
        let mean_extent = |imgs: Vec<&Gray>| {
            imgs.into_iter().map(ink_rows).fold((0.0, 0.0), |a, e| {
                (a.0 + e.0 as f32 / n, a.1 + e.1 as f32 / n)
            })
        };
        let mut scale = Self {
            sx,
            pill_y: mean_extent(pairs.iter().map(|p| p.0).collect()),
            bar_y: mean_extent(pairs.iter().map(|p| p.1).collect()),
            gain: 1.0,
            gamma: 1.0,
        };
        // Tone curve: least squared error over the shared digits, on a grid (deterministic).
        let shapes: Vec<(Gray, &Gray)> = pairs.iter().map(|(p, b)| (scale.shape(p), *b)).collect();
        let err = |gain: f32, gamma: f32| -> f32 {
            shapes
                .iter()
                .map(|(s, b)| {
                    // The best whole-pixel horizontal placement, as the reading allows.
                    (-1..=1)
                        .map(|dx| {
                            let mut e = 0.0;
                            for y in 0..BAR_TPL_H {
                                for x in 0..b.w.max(s.w) as i32 {
                                    let v = s.at(x - dx, y as i32);
                                    let t = (gain * v.powf(gamma)).min(1.0);
                                    e += (t - b.at(x, y as i32)).powi(2);
                                }
                            }
                            e
                        })
                        .fold(f32::INFINITY, f32::min)
                })
                .sum()
        };
        let mut best = (err(1.0, 1.0), 1.0, 1.0);
        for gi in 0..=30 {
            for ci in 0..=16 {
                let (gain, gamma) = (0.8 + 0.05 * gi as f32, 0.6 + 0.05 * ci as f32);
                let e = err(gain, gamma);
                if e < best.0 {
                    best = (e, gain, gamma);
                }
            }
        }
        (scale.gain, scale.gamma) = (best.1, best.2);
        Ok(scale)
    }

    /// The pill glyph `g` resampled to the bar's size, toned like the bar's glyphs.
    fn apply(&self, g: &Gray) -> Gray {
        let mut out = self.shape(g);
        for v in &mut out.data {
            *v = (self.gain * v.powf(self.gamma)).min(1.0);
        }
        out
    }

    /// The pill glyph `g` resampled (bilinear) to the bar's size.
    fn shape(&self, g: &Gray) -> Gray {
        let w = ((g.w as f32 * self.sx).round() as usize).max(1);
        let sy = (self.pill_y.1 - self.pill_y.0) / (self.bar_y.1 - self.bar_y.0);
        let mut out = Gray::new(w, BAR_TPL_H);
        for y in 0..BAR_TPL_H {
            let py = self.pill_y.0 + (y as f32 - self.bar_y.0) * sy;
            for x in 0..w {
                let px = (x as f32 + 0.5) / self.sx - 0.5;
                out.set(x, y, bilinear(g, px, py));
            }
        }
        out
    }
}

/// First and last row whose ink sum is at least a third of the heaviest row's.
fn ink_rows(g: &Gray) -> (usize, usize) {
    let rows: Vec<f32> = (0..g.h)
        .map(|y| (0..g.w).map(|x| g.data[y * g.w + x]).sum())
        .collect();
    let max = rows.iter().copied().fold(0.0, f32::max);
    let on: Vec<usize> = (0..g.h).filter(|&y| rows[y] >= max / 3.0).collect();
    (on[0], *on.last().unwrap())
}

fn bilinear(g: &Gray, x: f32, y: f32) -> f32 {
    let (x0, y0) = (x.floor(), y.floor());
    let (tx, ty) = (x - x0, y - y0);
    let (x0, y0) = (x0 as i32, y0 as i32);
    g.at(x0, y0) * (1.0 - tx) * (1.0 - ty)
        + g.at(x0 + 1, y0) * tx * (1.0 - ty)
        + g.at(x0, y0 + 1) * (1.0 - tx) * ty
        + g.at(x0 + 1, y0 + 1) * tx * ty
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neighbours_are_one_edit_away() {
        let n = neighbours("148");
        assert!(n.contains(&"147".to_string()));
        assert!(n.contains(&"48".to_string()));
        assert!(n.contains(&"18".to_string()));
        assert!(!n.contains(&"148".to_string()));
        assert!(!n.contains(&"1048".to_string()), "4 digits");
        let n = neighbours("9");
        assert!(n.contains(&"19".to_string()) && n.contains(&"90".to_string()));
        assert!(!n.contains(&"09".to_string()), "leading zero");
        assert!(!n.contains(&String::new()));
    }
}
