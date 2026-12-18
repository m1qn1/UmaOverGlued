//! Reads the rank score ("21,868") from a cell's pill.
//!
//! Digits are about 5×7 px, dark on a light pill (white, or translucent gray on "Selected"
//! cells). The pill becomes an ink map (0 = pill, 1 = darkest stroke), so one set of glyph
//! templates works on both.
//!
//! Reading is a small dynamic program: the ink is explained left to right as blank columns
//! and glyphs (digits and the comma) placed edge to edge, minimizing the squared error. That
//! copes with touching glyphs and with the text moving by a row with the sub-pixel scroll
//! position (each of `V_OFFSETS` vertical placements is tried). The same program, forced to a
//! given string, says how well a pill fits a known score ([`Reading::fit`]); alignment uses
//! that.

use crate::gray::Gray;
use crate::layout::{PILL_W, pill_x};

/// Ink rows around the pill centre: the whole pill.
pub const INK_DY: (i32, i32) = (-5, 5);
pub const INK_H: usize = (INK_DY.1 - INK_DY.0 + 1) as usize;
/// Template height: a row above the digits, 7 digit rows, the comma's tail.
pub const TPL_H: usize = 9;
/// Vertical placements of the templates inside the ink map.
pub const V_OFFSETS: usize = INK_H - TPL_H + 1;
/// Text area inside the pill (x from the pill's left edge, inclusive).
pub const TEXT_X: (usize, usize) = (6, 59);
/// Glyphs the templates cover, in this order.
pub const CHARS: &str = "0123456789,";

/// The ink of one pill: `PILL_W`×`INK_H`, 0..1.
#[derive(Debug, Clone)]
pub struct PillInk {
    pub ink: Gray,
    /// Luminance gap between pill and strokes; small means unreadable (or no pill here).
    pub contrast: f32,
}

/// Minimum pill/stroke contrast (luminance) to try reading.
pub const MIN_CONTRAST: f32 = 40.0;

pub fn pill_ink(gray: &Gray, c: usize, cy: i32) -> PillInk {
    let crop = gray.crop(pill_x(c), cy + INK_DY.0, PILL_W as usize, INK_H);
    let mut text: Vec<f32> = Vec::new();
    for y in 0..INK_H {
        for x in TEXT_X.0..=TEXT_X.1 {
            text.push(crop.data[y * crop.w + x]);
        }
    }
    text.sort_by(f32::total_cmp);
    let bg = text[text.len() * 8 / 10];
    let dark = text[text.len() / 100];
    let contrast = bg - dark;
    let mut ink = Gray::new(PILL_W as usize, INK_H);
    if contrast > 1.0 {
        for y in 0..INK_H {
            for x in TEXT_X.0..=TEXT_X.1 {
                let v = crop.data[y * crop.w + x];
                ink.set(x, y, ((bg - v) / contrast).clamp(0.0, 1.0));
            }
        }
    }
    PillInk { ink, contrast }
}

/// One glyph template: `w`×`TPL_H` mean ink.
#[derive(Debug, Clone, PartialEq)]
pub struct Glyph {
    pub ch: char,
    pub img: Gray,
}

/// Templates for `CHARS`, learned by calibration from frames with known scores.
#[derive(Debug, Clone, PartialEq)]
pub struct GlyphSet {
    pub glyphs: Vec<Glyph>,
}

impl GlyphSet {
    /// Height of the glyphs (all the same).
    pub fn height(&self) -> usize {
        self.glyphs.first().map_or(0, |g| g.img.h)
    }

    pub(crate) fn index(&self, ch: char) -> Option<usize> {
        self.glyphs.iter().position(|g| g.ch == ch)
    }

    /// Packs the glyphs side by side, each preceded by a one-column marker (255 in the top
    /// row) so widths survive a round trip through a PNG.
    pub fn to_sheet(&self) -> Gray {
        let w: usize = self.glyphs.iter().map(|g| g.img.w + 1).sum();
        let mut sheet = Gray::new(w, self.height());
        let mut x = 0;
        for g in &self.glyphs {
            sheet.set(x, 0, 255.0);
            x += 1;
            for gy in 0..g.img.h {
                for gx in 0..g.img.w {
                    sheet.set(x + gx, gy, g.img.data[gy * g.img.w + gx] * 254.0);
                }
            }
            x += g.img.w;
        }
        sheet
    }

    /// The pill glyphs (`CHARS`, `TPL_H` tall) from a sheet made by [`Self::to_sheet`].
    pub fn from_sheet(sheet: &Gray) -> Result<Self, String> {
        Self::from_sheet_of(sheet, CHARS, TPL_H)
    }

    /// Glyphs for `chars`, `h` px tall, from a sheet made by [`Self::to_sheet`].
    pub fn from_sheet_of(sheet: &Gray, chars: &str, h: usize) -> Result<Self, String> {
        if sheet.h != h {
            return Err(format!("glyph sheet is {} px tall, expected {h}", sheet.h));
        }
        let starts: Vec<usize> = (0..sheet.w).filter(|&x| sheet.data[x] >= 254.5).collect();
        if starts.len() != chars.chars().count() {
            return Err(format!(
                "glyph sheet has {} glyphs, expected {}",
                starts.len(),
                chars.chars().count()
            ));
        }
        let glyphs = chars
            .chars()
            .zip(&starts)
            .enumerate()
            .map(|(i, (ch, &s))| {
                let end = starts.get(i + 1).copied().unwrap_or(sheet.w);
                let mut img = sheet.crop(s as i32 + 1, 0, end - s - 1, h);
                for v in &mut img.data {
                    *v /= 254.0;
                }
                Glyph { ch, img }
            })
            .collect();
        Ok(Self { glyphs })
    }
}

/// Squared ink of column `x`, rows `v..v + h`.
fn column_energy(ink: &Gray, v: usize, h: usize, x: usize) -> f32 {
    (v..v + h).map(|y| ink.data[y * ink.w + x].powi(2)).sum()
}

/// Squared error of glyph `g` with its left edge at `x`.
fn glyph_cost(ink: &Gray, v: usize, g: &Gray, x: usize) -> f32 {
    let mut sum = 0.0;
    for gy in 0..g.h {
        let row = (v + gy) * ink.w;
        for gx in 0..g.w {
            let d = ink.data[row + x + gx] - g.data[gy * g.w + gx];
            sum += d * d;
        }
    }
    sum
}

/// A placed glyph.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    pub ch: char,
    /// Left edge in the ink map.
    pub x: usize,
    pub v: usize,
}

/// A reading: text (with commas) and its cost.
#[derive(Debug, Clone, PartialEq)]
pub struct Decoded {
    pub text: String,
    pub cost: f32,
    pub placements: Vec<Placement>,
}

impl Decoded {
    /// The number, if the text is a well-formed score ("21,868").
    pub fn value(&self) -> Option<i64> {
        let digits: String = self.text.chars().filter(|c| *c != ',').collect();
        let v: i64 = digits.parse().ok()?;
        (format_score(v) == self.text).then_some(v)
    }
}

/// Score shapes the free reading allows: 1,000 to 999,999.
const FORMATS: [&str; 3] = ["#,###", "##,###", "###,###"];

/// Free reading: the best well-formed score.
pub fn decode(ink: &Gray, set: &GlyphSet) -> Decoded {
    let digits: Vec<usize> = (0..10)
        .filter_map(|d| set.index((b'0' + d) as char))
        .collect();
    let comma = set.index(',').into_iter().collect::<Vec<_>>();
    FORMATS
        .iter()
        .flat_map(|f| {
            let slots: Vec<Vec<usize>> = f
                .chars()
                .map(|c| {
                    if c == ',' {
                        comma.clone()
                    } else {
                        digits.clone()
                    }
                })
                .collect();
            (0..V_OFFSETS).map(move |v| decode_direct(ink, set, v, TEXT_X, &slots))
        })
        .min_by(|a, b| a.cost.total_cmp(&b.cost))
        .unwrap()
}

/// Reading the ink as exactly `text` (e.g. "21,868"); `None` if a glyph is missing.
pub fn forced(ink: &Gray, set: &GlyphSet, text: &str) -> Option<Decoded> {
    let slots: Vec<Vec<usize>> = text
        .chars()
        .map(|c| set.index(c).map(|i| vec![i]))
        .collect::<Option<_>>()?;
    (0..V_OFFSETS)
        .map(|v| decode_direct(ink, set, v, TEXT_X, &slots))
        .min_by(|a, b| a.cost.total_cmp(&b.cost))
}

/// Glyph and blank costs of one ink map at one vertical offset, computed once, for running
/// the dynamic program many times on the same ink (one run per candidate text).
pub(crate) struct CostTable {
    v: usize,
    text_x: (usize, usize),
    /// `blank[i]`: energy of column `text_x.0 + i`.
    blank: Vec<f32>,
    /// `glyph[g][i]`: cost of glyph `g` with its left edge at `text_x.0 + i` (where it fits).
    glyph: Vec<Vec<f32>>,
}

impl CostTable {
    pub(crate) fn new(ink: &Gray, set: &GlyphSet, v: usize, text_x: (usize, usize)) -> Self {
        let h = set.height();
        let cols = text_x.1 - text_x.0 + 1;
        Self {
            v,
            text_x,
            blank: (0..cols)
                .map(|i| column_energy(ink, v, h, text_x.0 + i))
                .collect(),
            glyph: set
                .glyphs
                .iter()
                .map(|g| {
                    (0..cols)
                        .map(|i| {
                            if i + g.img.w <= cols {
                                glyph_cost(ink, v, &g.img, text_x.0 + i)
                            } else {
                                f32::INFINITY
                            }
                        })
                        .collect()
                })
                .collect(),
        }
    }

    /// Every vertical placement of `set`'s glyphs in `ink`.
    pub(crate) fn all(ink: &Gray, set: &GlyphSet, text_x: (usize, usize)) -> Vec<Self> {
        (0..=ink.h - set.height())
            .map(|v| Self::new(ink, set, v, text_x))
            .collect()
    }

    /// The best reading where glyph `k` is one of `slots[k]` (indices into `set`).
    pub(crate) fn decode(&self, set: &GlyphSet, slots: &[Vec<usize>]) -> Decoded {
        let x0 = self.text_x.0;
        decode_at(
            set,
            self.v,
            self.text_x,
            slots,
            |x| self.blank[x - x0],
            |g, x| self.glyph[g][x - x0],
        )
    }
}

/// The dynamic program at vertical offset `v`, computing costs as it goes (cheapest for a
/// single run).
fn decode_direct(
    ink: &Gray,
    set: &GlyphSet,
    v: usize,
    text_x: (usize, usize),
    slots: &[Vec<usize>],
) -> Decoded {
    let h = set.height();
    decode_at(
        set,
        v,
        text_x,
        slots,
        |x| column_energy(ink, v, h, x),
        |g, x| glyph_cost(ink, v, &set.glyphs[g].img, x),
    )
}

/// The dynamic program over columns `text_x` (inclusive): glyph `k` is one of `slots[k]`,
/// with blank columns anywhere between (state = glyphs placed so far). `blank(x)` is the
/// cost of leaving column `x` blank, `glyph(g, x)` of glyph `g` with its left edge at `x`.
fn decode_at(
    set: &GlyphSet,
    v: usize,
    text_x: (usize, usize),
    slots: &[Vec<usize>],
    blank: impl Fn(usize) -> f32,
    glyph: impl Fn(usize, usize) -> f32,
) -> Decoded {
    const INF: f32 = f32::INFINITY;
    const BLANK: usize = usize::MAX;
    let x0 = text_x.0;
    let n = text_x.1 - text_x.0 + 2; // positions x0..=text_x.1 + 1
    let states = slots.len() + 1;
    // cost[k][i]: best cost of explaining columns x0..x0+i with k glyphs placed.
    let mut cost = vec![vec![INF; n]; states];
    // back[k][i]: (previous k, previous i, glyph index or BLANK).
    let mut back = vec![vec![(0usize, 0usize, BLANK); n]; states];
    cost[0][0] = 0.0;
    for i in 1..n {
        let x = x0 + i;
        let blank = blank(x - 1);
        for k in 0..states {
            let mut best = (cost[k][i - 1] + blank, (k, i - 1, BLANK));
            let mut consider = |pk: usize, g: usize| {
                let w = set.glyphs[g].img.w;
                if i < w || cost[pk][i - w] == INF {
                    return;
                }
                let c = cost[pk][i - w] + glyph(g, x - w);
                if c < best.0 {
                    best = (c, (pk, i - w, g));
                }
            };
            if k > 0 {
                slots[k - 1].iter().for_each(|&g| consider(k - 1, g));
            }
            cost[k][i] = best.0;
            back[k][i] = best.1;
        }
    }
    let (mut k, mut i) = (states - 1, n - 1);
    let total = cost[k][i];
    let mut placements = Vec::new();
    while i > 0 {
        let (pk, pi, g) = back[k][i];
        if g != BLANK {
            placements.push(Placement {
                ch: set.glyphs[g].ch,
                x: x0 + pi,
                v,
            });
        }
        k = pk;
        i = pi;
    }
    placements.reverse();
    Decoded {
        text: placements.iter().map(|p| p.ch).collect(),
        cost: total,
        placements,
    }
}

/// What a pill reads as, plus what's needed to score it against candidates.
#[derive(Debug, Clone)]
pub struct Reading {
    pub ink: PillInk,
    /// `None` when the pill has too little contrast to read.
    pub decoded: Option<Decoded>,
}

impl Reading {
    pub fn value(&self) -> Option<i64> {
        self.decoded.as_ref()?.value()
    }

    /// How much worse the pill fits `value` than the free reading: 0 = it reads as `value`.
    /// In squared-ink units; `None` if unreadable.
    pub fn fit(&self, set: &GlyphSet, value: i64) -> Option<f32> {
        let free = self.decoded.as_ref()?;
        let f = forced(&self.ink.ink, set, &format_score(value))?;
        Some((f.cost - free.cost).max(0.0))
    }
}

pub fn read_pill(gray: &Gray, c: usize, cy: i32, set: &GlyphSet) -> Reading {
    let ink = pill_ink(gray, c, cy);
    let decoded = (ink.contrast >= MIN_CONTRAST).then(|| decode(&ink.ink, set));
    Reading { ink, decoded }
}

/// The score as the game prints it ("21,868").
pub fn format_score(value: i64) -> String {
    let s = value.to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// Learns glyph templates from pills whose text is known.
///
/// Bootstraps from the cleanly separated pills, then refines a few times on all of them by
/// forced alignment with the current templates and re-averaging.
pub fn learn(samples: &[(PillInk, String)]) -> GlyphSet {
    let mut set = bootstrap(samples);
    for _ in 0..4 {
        set = reestimate(samples, &set);
    }
    set
}

const BOOT_W: usize = 7;
/// A column belongs to a glyph when its ink sum is above this (bootstrap only).
const BOOT_COLUMN_ON: f32 = 0.45;

/// First templates, from the pills whose glyphs are separated by blank columns (most of
/// them): each run of inked columns is one character of the known text.
fn bootstrap(samples: &[(PillInk, String)]) -> GlyphSet {
    let mut sums: Vec<(Gray, f32)> = CHARS
        .chars()
        .map(|_| (Gray::new(BOOT_W, TPL_H), 0.0))
        .collect();
    for (ink, text) in samples {
        let ink = &ink.ink;
        let col = |x: usize| (0..INK_H).map(|y| ink.data[y * ink.w + x]).sum::<f32>();
        let mut runs = Vec::new();
        let mut start = None;
        for x in 0..=ink.w {
            let on = x < ink.w && col(x) > BOOT_COLUMN_ON;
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
            continue;
        }
        // Vertical offset from the ink centroid: digits are centred on template row 4.
        let (mut my, mut m) = (0.0, 0.0);
        for y in 0..INK_H {
            for x in 0..ink.w {
                my += ink.data[y * ink.w + x] * y as f32;
                m += ink.data[y * ink.w + x];
            }
        }
        if m <= 0.0 {
            continue;
        }
        let v = (my / m - 4.0).round().clamp(0.0, (V_OFFSETS - 1) as f32) as usize;
        for (ch, &(x0, x1)) in text.chars().zip(&runs) {
            let mass: f32 = (x0..x1).map(col).sum();
            let centre = (x0..x1).map(|x| x as f32 * col(x)).sum::<f32>() / mass;
            let left = (centre - (BOOT_W as f32 - 1.0) / 2.0).round() as i32;
            let (sum, n) = &mut sums[CHARS.find(ch).unwrap()];
            for gy in 0..TPL_H {
                for gx in 0..BOOT_W {
                    let x = left + gx as i32;
                    if x >= x0 as i32 && x < x1 as i32 {
                        sum.data[gy * BOOT_W + gx] += ink.at(x, (v + gy) as i32);
                    }
                }
            }
            *n += 1.0;
        }
    }
    finish(sums, |_| None)
}

fn reestimate(samples: &[(PillInk, String)], set: &GlyphSet) -> GlyphSet {
    // Accumulate a column of context on each side so the trim can re-centre the glyph.
    let mut sums: Vec<(Gray, f32)> = set
        .glyphs
        .iter()
        .map(|g| (Gray::new(g.img.w + 2, TPL_H), 0.0))
        .collect();
    for (ink, text) in samples {
        let Some(d) = forced(&ink.ink, set, text) else {
            continue;
        };
        for p in &d.placements {
            let (sum, n) = &mut sums[set.index(p.ch).unwrap()];
            for gy in 0..TPL_H {
                for gx in 0..sum.w {
                    sum.data[gy * sum.w + gx] +=
                        ink.ink.at(p.x as i32 + gx as i32 - 1, (p.v + gy) as i32);
                }
            }
            *n += 1.0;
        }
    }
    let widths: Vec<usize> = set.glyphs.iter().map(|g| g.img.w).collect();
    finish(sums, |ch| Some(widths[CHARS.find(ch).unwrap()]))
}

/// Averages, then trims each glyph to `width(ch)` columns around its ink mass. With no
/// width, keeps the columns holding at least a sixth of the heaviest column's ink.
fn finish(sums: Vec<(Gray, f32)>, width: impl Fn(char) -> Option<usize>) -> GlyphSet {
    let glyphs = CHARS
        .chars()
        .zip(sums)
        .map(|(ch, (mut sum, n))| {
            if n > 0.0 {
                for v in &mut sum.data {
                    *v /= n;
                }
            }
            let col: Vec<f32> = (0..sum.w)
                .map(|x| (0..TPL_H).map(|y| sum.data[y * sum.w + x]).sum())
                .collect();
            let max = col.iter().copied().fold(0.0, f32::max);
            let w = width(ch)
                .unwrap_or_else(|| col.iter().filter(|&&c| c >= max / 4.0).count().max(2))
                .min(sum.w);
            let left = (0..=sum.w - w)
                .max_by(|&a, &b| {
                    let sa: f32 = col[a..a + w].iter().sum();
                    let sb: f32 = col[b..b + w].iter().sum();
                    sa.total_cmp(&sb)
                })
                .unwrap();
            Glyph {
                ch,
                img: sum.crop(left as i32, 0, w, TPL_H),
            }
        })
        .collect();
    GlyphSet { glyphs }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_scores_like_the_game() {
        assert_eq!(format_score(21868), "21,868");
        assert_eq!(format_score(8803), "8,803");
        assert_eq!(format_score(123456), "123,456");
        assert_eq!(format_score(999), "999");
    }
}
