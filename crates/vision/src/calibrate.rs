//! Builds [`Templates`] from game frames and a dump taken at the same moment.
//!
//! With a current dump the scrollbar and the pill rows give each cell's list index directly,
//! so every visible pill is a labelled sample of the score font.

use image::RgbImage;

use crate::gray::Gray;
use crate::layout::{
    COLUMNS, PANEL_TOP, PILL_W, SCROLLBAR_X, ScreenKind, THUMB_RGB, TRACK_RGB, pill_x, pill_y,
};
use crate::ocr::{GlyphSet, MIN_CONTRAST, PillInk, format_score, learn, pill_ink};
use crate::registered::{bar_ink, learn_bar};
use crate::scroll::{PILL_TPL_DY, PILL_TPL_H, find_pill_rows, find_thumb, snap_scroll};
use crate::templates::{
    FILTERS_RECT, ORDER_RECT, SORT_LABEL_RECT, TITLE_RECT, TRANSFER_BAR_DY, Templates,
};

/// Frames for the UI templates, each showing the roster's status bar.
pub struct UiFrames<'a> {
    /// Sorted by Date Acquired, descending, filters off.
    pub date_desc: &'a RgbImage,
    /// Sorted ascending.
    pub ascending: &'a RgbImage,
    /// "Filters: ON".
    pub filters_on: &'a RgbImage,
}

/// Tells the two roster screens apart without templates: the scrollbar track reaches
/// y 560 on the veteran list only.
pub fn screen_kind_by_scrollbar(img: &RgbImage) -> ScreenKind {
    let p = img.get_pixel(SCROLLBAR_X as u32, 560);
    let near = |c: [u8; 3]| (0..3).all(|i| (p[i] as i32 - c[i] as i32).abs() <= 12);
    if near(TRACK_RGB) || near(THUMB_RGB) {
        ScreenKind::VeteranList
    } else {
        ScreenKind::Transfer
    }
}

fn cut(img: &RgbImage, (x, y, w, h): (i32, i32, usize, usize), bar: bool) -> Gray {
    let dy = if bar && screen_kind_by_scrollbar(img) == ScreenKind::Transfer {
        TRANSFER_BAR_DY
    } else {
        0
    };
    Gray::from_rgb(img).crop(x, y + dy, w, h)
}

/// Frames from another session, used only for the status-bar glyphs: the bar reads
/// `<count>/<capacity>` on all of them. A session whose count shows digits the main one
/// doesn't (say 145 next to 148) teaches those digits instead of synthesizing them.
pub struct BarSession<'a> {
    pub count: usize,
    pub frames: Vec<&'a RgbImage>,
}

/// A list frame for the pill and glyph templates.
pub struct ListFrame<'a> {
    pub name: String,
    pub img: &'a RgbImage,
}

#[derive(Debug, Clone, Default)]
pub struct CalibrationReport {
    pub frames_used: usize,
    pub frames_skipped: Vec<String>,
    pub pills: usize,
    /// Status bars the bar glyphs were learned from.
    pub bars: usize,
    /// Bar glyphs no frame showed, made from the pill glyphs.
    pub synthesized: Vec<char>,
}

/// `scores` in Date Acquired descending order. `top` is a veteran-list frame scrolled to the
/// very top (it seeds the pill template); `frames` are list frames sorted descending.
/// `capacity` is the roster size the status bar shows after the count ("148/260");
/// `bar_sessions` add status bars with other counts.
pub fn calibrate(
    ui: &UiFrames,
    top: &RgbImage,
    frames: &[ListFrame],
    scores: &[i64],
    capacity: usize,
    bar_sessions: &[BarSession],
) -> Result<(Templates, CalibrationReport), String> {
    let mut report = CalibrationReport::default();
    // Seed: the pills of the top frame, where row r is at pill_y(r, 0).
    let seed = mean_pill(&[(Gray::from_rgb(top), 0.0, ScreenKind::VeteranList)]);

    // Every frame's scroll offset from the seed template and the thumb.
    let mut located = Vec::new();
    for f in frames {
        let kind = screen_kind_by_scrollbar(f.img);
        let layout = kind.layout();
        let gray = Gray::from_rgb(f.img);
        let Some(thumb) = find_thumb(f.img, &layout) else {
            report
                .frames_skipped
                .push(format!("{}: no scrollbar thumb", f.name));
            continue;
        };
        let rows = find_pill_rows(&gray, &seed, (PANEL_TOP + 6, layout.status_bar_top - 6));
        let near = thumb.scroll(&layout, scores.len());
        let s = snap_scroll(rows.scroll_mod, near);
        if (s - near).abs() > 12.0 || rows.score - rows.runner_up < 0.2 {
            report.frames_skipped.push(format!(
                "{}: unsure of the scroll position (thumb {near:.1}, pills {s:.1})",
                f.name
            ));
            continue;
        }
        located.push((gray, s, kind));
    }
    report.frames_used = located.len();
    if located.is_empty() {
        return Err("no usable list frames".into());
    }
    let pill = mean_pill(&located);

    let mut samples: Vec<(PillInk, String)> = Vec::new();
    for (gray, s, kind) in &located {
        let layout = kind.layout();
        for r in 0..scores.len().div_ceil(COLUMNS) as i64 {
            let cy = pill_y(r, *s).round() as i32;
            if cy < PANEL_TOP + 6 || cy > layout.status_bar_top - 6 {
                continue;
            }
            for c in 0..COLUMNS {
                let Some(&score) = scores.get(r as usize * COLUMNS + c) else {
                    continue;
                };
                let ink = pill_ink(gray, c, cy);
                if ink.contrast >= MIN_CONTRAST {
                    samples.push((ink, format_score(score)));
                }
            }
        }
    }
    report.pills = samples.len();
    let glyphs: GlyphSet = learn(&samples);

    // The status bar reads "<dump length>/<capacity>" on every frame of the session.
    let bar_text = format!("{}/{capacity}", scores.len());
    let mut bars: Vec<_> = located
        .iter()
        .filter_map(|(gray, _, kind)| Some((bar_ink(gray, *kind)?, bar_text.clone())))
        .collect();
    for session in bar_sessions {
        let text = format!("{}/{capacity}", session.count);
        bars.extend(session.frames.iter().filter_map(|img| {
            let kind = screen_kind_by_scrollbar(img);
            Some((bar_ink(&Gray::from_rgb(img), kind)?, text.clone()))
        }));
    }
    report.bars = bars.len();
    let bar = learn_bar(&bars, &glyphs, &[])?;
    report.synthesized = bar.synthesized;

    let templates = Templates {
        pill,
        glyphs,
        bar_glyphs: bar.glyphs,
        title: cut(ui.date_desc, TITLE_RECT, false),
        sort_date: cut(ui.date_desc, SORT_LABEL_RECT, true),
        order_desc: cut(ui.date_desc, ORDER_RECT, true),
        order_asc: cut(ui.ascending, ORDER_RECT, true),
        filters_off: cut(ui.date_desc, FILTERS_RECT, true),
        filters_on: cut(ui.filters_on, FILTERS_RECT, true),
    };
    Ok((templates, report))
}

/// Mean pill patch over every fully visible pill of the given frames.
fn mean_pill(frames: &[(Gray, f32, ScreenKind)]) -> Gray {
    let mut sum = Gray::new(PILL_W as usize, PILL_TPL_H);
    let mut n = 0.0f32;
    for (gray, s, kind) in frames {
        let bottom = kind.layout().status_bar_top - 6;
        for r in 0..40 {
            let cy = pill_y(r, *s).round() as i32;
            if cy < PANEL_TOP + 6 || cy > bottom {
                continue;
            }
            for c in 0..COLUMNS {
                let crop = gray.crop(pill_x(c), cy + PILL_TPL_DY, PILL_W as usize, PILL_TPL_H);
                for (o, v) in sum.data.iter_mut().zip(&crop.data) {
                    *o += v;
                }
                n += 1.0;
            }
        }
    }
    for v in &mut sum.data {
        *v /= n.max(1.0);
    }
    sum
}
