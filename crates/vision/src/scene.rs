//! What to draw for an analyzed frame: a box on each veteran to transfer (red) or on the Team
//! Trials team (gray), a status chip saying how many visible pills match the dump, a banner
//! when the boxes can't be trusted or the dump is stale or old, and in debug mode a label on
//! every cell.
//!
//! Shapes are in the 1280×720 reference space. `Scene::paint` draws them on any `Canvas`:
//! a screenshot (the `analyze` CLI) or the live overlay's transparent buffer
//! (`OverlayCanvas`), so both show exactly the same thing.

use std::collections::HashSet;

use image::{RgbImage, RgbaImage};
use uma_core::{Filter, TargetContext, Veteran, is_hidden};

use crate::analyze::{FrameAnalysis, GOOD_FIT, PillState, Problem, Summary};
use crate::font::{self, label_width};
use crate::layout::{REF_H, REF_W, Rect};
use crate::ocr::format_score;

/// Why a veteran gets a box.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    /// Passes no active filter.
    Transfer,
    /// On the user's Team Trials team (overrides the filters, as in UmaGluer's grid).
    TeamTrials,
}

/// The box rule for each veteran, in the order given. `tt` holds `trained_chara_id`s.
pub fn marks(
    vets: &[Veteran],
    filters: &[Filter],
    ctx: &TargetContext,
    tt: &HashSet<i64>,
) -> Vec<Option<Mark>> {
    vets.iter()
        .map(|v| {
            if v.trained_chara_id.is_some_and(|id| tt.contains(&id)) {
                Some(Mark::TeamTrials)
            } else if !is_hidden(v, filters, ctx) {
                Some(Mark::Transfer)
            } else {
                None
            }
        })
        .collect()
}

pub const RED: [u8; 3] = [230, 30, 40];
pub const GRAY: [u8; 3] = [90, 90, 100];
const YELLOW: [u8; 3] = [255, 200, 0];
const GREEN: [u8; 3] = [120, 255, 120];
const WHITE: [u8; 3] = [255, 255, 255];
/// Where the status line (chip, then banner) goes: just above the list panel, left of the
/// veteran list's "Batch Favorite" button (x 515).
const BANNER_AT: (i32, i32) = (175, 36);
/// Gap between the chip and the banner.
const CHIP_GAP: i32 = 6;

/// What's known about the dump beyond a single frame. The app keeps one across frames; for
/// a lone screenshot, [`DumpHealth::new`] knows nothing more than the frame.
#[derive(Debug, Clone, PartialEq)]
pub struct DumpHealth {
    /// Veterans in the dump.
    pub dump_len: usize,
    /// Some frame showed the dump doesn't match the game. Stays set until a new dump is
    /// loaded (a new `DumpHealth`): a frame that happens to match doesn't make the dump
    /// current again.
    pub stale: bool,
    /// The game's count from the last status bar read with confidence.
    pub game_count: Option<usize>,
    /// The dump's age in days, set when it's past the warning age.
    pub old_days: Option<u64>,
}

impl DumpHealth {
    pub fn new(dump_len: usize) -> Self {
        Self {
            dump_len,
            stale: false,
            game_count: None,
            old_days: None,
        }
    }

    /// Takes in what a frame shows. Returns a description when the dump turned out stale, or
    /// the game's count changed, for the log.
    pub fn observe(&mut self, a: &FrameAnalysis) -> Option<String> {
        let mut news = None;
        if let Some(n) = a.game_count()
            && self.game_count != Some(n)
        {
            self.game_count = Some(n);
            if n != self.dump_len {
                news = Some(format!(
                    "the game has {n} veterans, the dump {} ({:+})",
                    self.dump_len,
                    n as i64 - self.dump_len as i64
                ));
            }
        }
        if a.problem.is_none()
            && let Some(sum) = &a.summary
            && sum.stale()
            && !self.stale
        {
            self.stale = true;
            let why = stale_reasons(sum).join(", ");
            news = Some(match news {
                Some(n) => format!("dump is stale: {n}; {why}"),
                None => format!("dump is stale: {why}"),
            });
        }
        news
    }

    /// The banner when the boxes are fine but the dump should be redone.
    fn banner(&self, frame: &Summary) -> Option<String> {
        if self.stale || frame.stale() {
            let game = frame
                .count_diff
                .map(|d| (self.dump_len as i64 + d) as usize)
                .or(self.game_count)
                .filter(|&g| g != self.dump_len);
            return Some(match game {
                Some(g) => format!("RE-DUMP: GAME {g}, DUMP {}", self.dump_len),
                None => "RE-DUMP: DUMP IS STALE".to_string(),
            });
        }
        self.old_days
            .map(|d| format!("RE-DUMP: DUMP IS {d} DAYS OLD"))
    }
}

/// Why a frame's summary says the dump is stale, for logs.
pub fn stale_reasons(sum: &Summary) -> Vec<String> {
    let mut why = Vec::new();
    if let Some(d) = sum.count_diff.filter(|d| *d != 0) {
        why.push(format!("{d:+} veterans by the status bar"));
    }
    if sum.inserted > 0 {
        why.push(format!("{} cells not in the dump", sum.inserted));
    }
    if sum.deleted > 0 {
        why.push(format!("{} dump veterans missing", sum.deleted));
    }
    if let Some(s) = sum.shift.filter(|s| *s != 0) {
        why.push(format!("list shifted by {s} vs the scrollbar"));
    }
    why
}

#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    Fill {
        rect: Rect,
        color: [u8; 3],
        alpha: f32,
    },
    Outline {
        rect: Rect,
        color: [u8; 3],
        width: i32,
    },
    /// Text on a dark backing box, top-left at (x, y).
    Label {
        x: i32,
        y: i32,
        text: String,
        color: [u8; 3],
        scale: u32,
    },
}

#[derive(Debug, Clone, Copy, Default)]
pub struct SceneOptions {
    /// Label every cell with its dump index and the score read, and show the scroll line.
    pub debug: bool,
    /// Drawing live over the game: say nothing off the veteran list (any other game
    /// screen) or while the rows can't be found (a transition), where a screenshot gets a
    /// banner explaining why it has no boxes.
    pub live: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Scene {
    pub shapes: Vec<Shape>,
}

impl Scene {
    /// `marks` and `scores` are indexed like the dump the frame was analyzed against.
    pub fn build(
        a: &FrameAnalysis,
        marks: &[Option<Mark>],
        scores: &[Option<i64>],
        health: &DumpHealth,
        opts: SceneOptions,
    ) -> Scene {
        let mut shapes = Vec::new();
        if a.problem.is_none() {
            for cell in &a.cells {
                let Some(mark) = cell.dump_index.and_then(|i| marks[i]) else {
                    continue;
                };
                let color = match mark {
                    Mark::Transfer => RED,
                    Mark::TeamTrials => GRAY,
                };
                let rect = Rect {
                    x0: cell.rect.x0 + 1,
                    y0: cell.rect.y0 + 1,
                    x1: cell.rect.x1 - 1,
                    y1: cell.rect.y1 - 1,
                };
                shapes.push(Shape::Fill {
                    rect,
                    color,
                    alpha: 0.4,
                });
                shapes.push(Shape::Outline {
                    rect,
                    color,
                    width: 2,
                });
            }
        }
        let quiet = |p: Problem| opts.live && matches!(p, Problem::NotRoster | Problem::NoPillRows);
        let banner = match (a.problem, &a.summary) {
            (Some(p), _) if quiet(p) => None,
            (Some(p), _) => Some((p.message().to_uppercase(), RED)),
            (None, Some(s)) => health.banner(s).map(|b| (b, YELLOW)),
            _ => None,
        };
        // The chip: how many of the visible pills fit the veteran they were matched to.
        // Shown whenever the cells were matched against the dump.
        let chip = a.summary.as_ref().and_then(|s| {
            let color = match a.problem {
                None if banner.is_some() => YELLOW,
                None => GREEN,
                Some(Problem::LowConfidence) => RED,
                Some(_) => return None,
            };
            Some((format!("MATCH {}/{}", s.good, s.read), color))
        });
        let mut x = BANNER_AT.0;
        for (text, color) in chip.into_iter().chain(banner) {
            let w = label_width(&text, 2);
            shapes.push(Shape::Label {
                x,
                y: BANNER_AT.1,
                text,
                color,
                scale: 2,
            });
            x += w + CHIP_GAP;
        }
        if opts.debug {
            debug_shapes(&mut shapes, a, scores);
        }
        Scene { shapes }
    }

    pub fn is_empty(&self) -> bool {
        self.shapes.is_empty()
    }

    pub fn paint(&self, c: &mut impl Canvas) {
        for s in &self.shapes {
            match s {
                Shape::Fill { rect, color, alpha } => {
                    for y in rect.y0..rect.y1 {
                        for x in rect.x0..rect.x1 {
                            c.blend(x, y, *color, *alpha);
                        }
                    }
                }
                Shape::Outline { rect, color, width } => {
                    for y in rect.y0..rect.y1 {
                        for x in rect.x0..rect.x1 {
                            let edge = x < rect.x0 + width
                                || x >= rect.x1 - width
                                || y < rect.y0 + width
                                || y >= rect.y1 - width;
                            if edge {
                                c.blend(x, y, *color, 1.0);
                            }
                        }
                    }
                }
                Shape::Label {
                    x,
                    y,
                    text,
                    color,
                    scale,
                } => font::draw_label(c, *x, *y, text, *color, *scale),
            }
        }
    }
}

fn debug_shapes(shapes: &mut Vec<Shape>, a: &FrameAnalysis, scores: &[Option<i64>]) {
    if let Some(s) = &a.scroll {
        let text = format!(
            "S {:.1} PILLS {:.2}/{:.2}{}",
            s.offset,
            s.pill_score,
            s.pill_runner_up,
            s.thumb
                .map_or(String::new(), |t| format!(" THUMB {}+{}", t.top, t.len()))
        );
        shapes.push(Shape::Label {
            x: 640,
            y: 700,
            text,
            color: WHITE,
            scale: 2,
        });
    }
    for cell in &a.cells {
        let (text, color) = match (cell.dump_index, cell.pill) {
            (_, PillState::Empty) => ("EMPTY".to_string(), [160, 160, 160]),
            (_, PillState::Hidden) => ("HID".to_string(), [160, 160, 160]),
            (None, _) => (
                format!("NEW? {}", cell.text().unwrap_or("?")),
                [255, 200, 0],
            ),
            (Some(i), state) => {
                let want = scores[i].map_or("?".into(), format_score);
                let read = match state {
                    PillState::Read if cell.text() == Some(want.as_str()) => "=".to_string(),
                    PillState::Read => cell.text().unwrap_or("?").to_string(),
                    _ => "?".to_string(),
                };
                let good = cell.fit.is_some_and(|f| f < GOOD_FIT);
                let color = if good { [120, 255, 120] } else { [255, 140, 0] };
                (format!("#{} {want} {read}", i + 1), color)
            }
        };
        shapes.push(Shape::Outline {
            rect: cell.rect,
            color,
            width: 1,
        });
        shapes.push(Shape::Label {
            x: cell.rect.x0 + 2,
            y: cell.rect.y0 + 2,
            text,
            color,
            scale: 1,
        });
    }
}

/// Something shapes can be painted on, in reference-space pixels.
pub trait Canvas {
    /// Blends `color` over the pixel at (x, y) with opacity `alpha`. Off-canvas pixels
    /// are ignored.
    fn blend(&mut self, x: i32, y: i32, color: [u8; 3], alpha: f32);
}

impl Canvas for RgbImage {
    fn blend(&mut self, x: i32, y: i32, color: [u8; 3], a: f32) {
        if x < 0 || y < 0 || x >= self.width() as i32 || y >= self.height() as i32 {
            return;
        }
        let p = self.get_pixel_mut(x as u32, y as u32);
        for i in 0..3 {
            p[i] = (p[i] as f32 * (1.0 - a) + color[i] as f32 * a).round() as u8;
        }
    }
}

/// A transparent buffer for the overlay window, the size of the game's output. Holds
/// **premultiplied** RGBA. Each reference-space pixel covers the block of buffer pixels it
/// scales to, so the shapes land on the same cells at any 16:9 size.
pub struct OverlayCanvas {
    pub image: RgbaImage,
    sx: f32,
    sy: f32,
}

impl OverlayCanvas {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            image: RgbaImage::new(width, height),
            sx: width as f32 / REF_W as f32,
            sy: height as f32 / REF_H as f32,
        }
    }

    /// `scene` painted on a fresh transparent buffer of this size.
    pub fn render(scene: &Scene, width: u32, height: u32) -> RgbaImage {
        let mut c = Self::new(width, height);
        scene.paint(&mut c);
        c.image
    }
}

impl Canvas for OverlayCanvas {
    fn blend(&mut self, x: i32, y: i32, color: [u8; 3], a: f32) {
        let (w, h) = (self.image.width() as i32, self.image.height() as i32);
        let x0 = ((x as f32 * self.sx).round() as i32).max(0);
        let x1 = (((x + 1) as f32 * self.sx).round() as i32).min(w);
        let y0 = ((y as f32 * self.sy).round() as i32).max(0);
        let y1 = (((y + 1) as f32 * self.sy).round() as i32).min(h);
        let src = [
            color[0] as f32 * a,
            color[1] as f32 * a,
            color[2] as f32 * a,
            255.0 * a,
        ];
        for py in y0..y1 {
            for px in x0..x1 {
                let p = self.image.get_pixel_mut(px as u32, py as u32);
                // "Over" in premultiplied space, for every channel alike.
                for i in 0..4 {
                    p[i] = (src[i] + p[i] as f32 * (1.0 - a)).round() as u8;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analyze::Summary;
    use crate::registered::Registered;

    fn frame(problem: Option<Problem>, inserted: usize, game: Option<usize>) -> FrameAnalysis {
        FrameAnalysis {
            screen: None,
            problem,
            scroll: None,
            registered: game.map(|count| Registered {
                count,
                capacity: 260,
                margin: 9.0,
            }),
            cells: Vec::new(),
            summary: Some(Summary {
                read: 25,
                good: 24,
                inserted,
                deleted: 0,
                first_index: Some(0),
                shift: Some(0),
                count_diff: game.map(|g| g as i64 - 148),
            }),
        }
    }

    /// The status line's labels: (text, colour).
    fn status(a: &FrameAnalysis, h: &DumpHealth) -> Vec<(String, [u8; 3])> {
        Scene::build(a, &[], &[], h, SceneOptions::default())
            .shapes
            .into_iter()
            .filter_map(|s| match s {
                Shape::Label { text, color, .. } => Some((text, color)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn chip_says_how_many_pills_match() {
        let h = DumpHealth::new(148);
        assert_eq!(
            status(&frame(None, 0, Some(148)), &h),
            vec![("MATCH 24/25".to_string(), GREEN)]
        );
        let low = frame(Some(Problem::LowConfidence), 0, None);
        assert_eq!(status(&low, &h)[0], ("MATCH 24/25".to_string(), RED));
        // No chip without matched cells to report on.
        let mut wrong_sort = frame(Some(Problem::NotSortedByDate), 0, None);
        wrong_sort.summary = None;
        assert_eq!(status(&wrong_sort, &h).len(), 1);
    }

    #[test]
    fn stale_stays_until_a_new_dump() {
        let mut h = DumpHealth::new(148);
        assert_eq!(h.observe(&frame(None, 0, Some(148))), None);
        let news = h.observe(&frame(None, 2, Some(150))).unwrap();
        assert!(news.contains("150") && news.contains("+2"), "{news}");
        // A later frame that matches doesn't clear it, and the count is remembered.
        assert_eq!(h.observe(&frame(None, 0, None)), None);
        assert_eq!(
            status(&frame(None, 0, None), &h),
            vec![
                ("MATCH 24/25".to_string(), YELLOW),
                ("RE-DUMP: GAME 150, DUMP 148".to_string(), YELLOW)
            ]
        );
        // Problems on screen don't count as evidence.
        let mut h = DumpHealth::new(148);
        h.observe(&frame(Some(Problem::LowConfidence), 3, None));
        assert!(!h.stale);
    }

    #[test]
    fn old_dump_warns_only_when_nothing_else_does() {
        let mut h = DumpHealth::new(148);
        h.old_days = Some(9);
        assert_eq!(
            status(&frame(None, 0, Some(148)), &h)[1].0,
            "RE-DUMP: DUMP IS 9 DAYS OLD"
        );
        h.stale = true;
        assert_eq!(
            status(&frame(None, 0, None), &h)[1].0,
            "RE-DUMP: DUMP IS STALE"
        );
    }

    #[test]
    fn overlay_canvas_is_premultiplied_over() {
        let mut c = OverlayCanvas::new(REF_W, REF_H);
        c.blend(10, 10, RED, 0.4);
        let p = c.image.get_pixel(10, 10).0;
        assert_eq!(p, [92, 12, 16, 102]);
        // Opaque on top replaces it.
        c.blend(10, 10, WHITE, 1.0);
        assert_eq!(c.image.get_pixel(10, 10).0, [255, 255, 255, 255]);
        assert_eq!(c.image.get_pixel(11, 10).0, [0, 0, 0, 0]);
    }

    #[test]
    fn overlay_canvas_scales_blocks() {
        // 1920×1080 = 1.5×: reference px 1 covers buffer px 2 (round(1.5)..round(3.0)).
        let mut c = OverlayCanvas::new(1920, 1080);
        c.blend(1, 1, WHITE, 1.0);
        let lit: Vec<(u32, u32)> = c
            .image
            .enumerate_pixels()
            .filter(|(_, _, p)| p[3] > 0)
            .map(|(x, y, _)| (x, y))
            .collect();
        assert_eq!(lit, vec![(2, 2)]);
        // Adjacent reference pixels tile the buffer with no gaps.
        let mut c = OverlayCanvas::new(1920, 1080);
        for x in 0..4 {
            c.blend(x, 0, WHITE, 1.0);
        }
        let row: Vec<u8> = (0..7).map(|x| c.image.get_pixel(x, 0)[3]).collect();
        assert_eq!(row, vec![255, 255, 255, 255, 255, 255, 0]);
    }
}
