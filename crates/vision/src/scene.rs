//! What to draw for an analyzed frame: a box on each veteran to transfer (red) or on the Team
//! Trials team (gray), a banner when the boxes can't be trusted or the dump is stale, and in
//! debug mode a label on every cell.
//!
//! Shapes are in the 1280×720 reference space. `Scene::paint` draws them on any `Canvas`:
//! a screenshot (the `analyze` CLI) or the live overlay's transparent buffer
//! (`OverlayCanvas`), so both show exactly the same thing.

use std::collections::HashSet;

use image::{RgbImage, RgbaImage};
use uma_core::{Filter, TargetContext, Veteran, is_hidden};

use crate::analyze::{FrameAnalysis, GOOD_FIT, PillState, Problem};
use crate::font;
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
const WHITE: [u8; 3] = [255, 255, 255];
/// Where banners go: just above the list panel.
const BANNER_AT: (i32, i32) = (175, 36);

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
            (None, Some(s)) if s.stale() => {
                Some(("DUMP IS STALE: RE-DUMP SOON".to_string(), YELLOW))
            }
            _ => None,
        };
        if let Some((text, color)) = banner {
            shapes.push(Shape::Label {
                x: BANNER_AT.0,
                y: BANNER_AT.1,
                text,
                color,
                scale: 2,
            });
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
