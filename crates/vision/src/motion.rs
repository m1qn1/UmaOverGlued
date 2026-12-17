//! Is the list moving? Compares the list panel between frames, so the overlay can hide its
//! boxes while the list scrolls and analyze each frame once it holds still.
//!
//! Only the list panel (and its status bar) counts: the rest of the screen has animated
//! characters, and the analysis only reads the panel.

use image::RgbImage;

use crate::layout::{PANEL_TOP, PANEL_X};

/// Bottom of the area compared: the veteran list's status bar (the transfer screen's is
/// higher, so its bar is inside this too).
const PANEL_BOTTOM: i32 = 582;
/// Side of the square blocks the panel is averaged over, px.
const BLOCK: i32 = 8;
/// A block whose mean luminance moved by more than this has changed.
const BLOCK_DELTA: f32 = 6.0;
/// More than this share of changed blocks means the panel changed. A still list scores exactly
/// 0 (gamescope's stream is lossless); the fade after a sort change ends around 0.0025-0.016.
pub const CHANGED: f32 = 0.002;

/// Mean luminance of each `BLOCK`×`BLOCK` block of the list panel.
#[derive(Debug, Clone, PartialEq)]
pub struct PanelSignature {
    means: Vec<f32>,
}

impl PanelSignature {
    /// Signature of a 1280×720 frame.
    pub fn of(img: &RgbImage) -> Self {
        let (x0, x1) = PANEL_X;
        let (bw, bh) = ((x1 - x0) / BLOCK, (PANEL_BOTTOM - PANEL_TOP) / BLOCK);
        let mut means = Vec::with_capacity((bw * bh) as usize);
        for by in 0..bh {
            for bx in 0..bw {
                let mut sum = 0.0;
                for y in 0..BLOCK {
                    for x in 0..BLOCK {
                        let p = img.get_pixel(
                            (x0 + bx * BLOCK + x) as u32,
                            (PANEL_TOP + by * BLOCK + y) as u32,
                        );
                        sum += 0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32;
                    }
                }
                means.push(sum / (BLOCK * BLOCK) as f32);
            }
        }
        Self { means }
    }

    /// Share of blocks that changed between the two signatures, 0..1.
    pub fn diff(&self, other: &Self) -> f32 {
        let changed = self
            .means
            .iter()
            .zip(&other.means)
            .filter(|(a, b)| (*a - *b).abs() > BLOCK_DELTA)
            .count();
        changed as f32 / self.means.len().max(1) as f32
    }

    pub fn differs(&self, other: &Self) -> bool {
        self.diff(other) > CHANGED
    }
}

/// What to do with the newest frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// The panel just started changing: hide the boxes.
    StartedMoving,
    /// Still moving, or still settling.
    Wait,
    /// Still for long enough and different from the last analyzed frame: analyze it.
    Analyze,
    /// Nothing changed since the last analysis: keep its result.
    Unchanged,
}

/// Tracks the panel across frames and says when a frame is worth analyzing.
#[derive(Debug, Clone)]
pub struct StillDetector {
    /// Frames the panel must stay unchanged before it counts as still.
    pub settle_frames: u32,
    prev: Option<PanelSignature>,
    unchanged_for: u32,
    moving: bool,
    analyzed: Option<PanelSignature>,
}

impl StillDetector {
    pub fn new(settle_frames: u32) -> Self {
        Self {
            settle_frames,
            prev: None,
            unchanged_for: 0,
            moving: false,
            analyzed: None,
        }
    }

    /// Feeds the next frame's signature.
    pub fn step(&mut self, sig: PanelSignature) -> Step {
        let changed = self.prev.as_ref().is_none_or(|p| p.differs(&sig));
        self.prev = Some(sig);
        if changed {
            self.unchanged_for = 0;
            let started = !self.moving && self.analyzed.is_some();
            self.moving = true;
            return if started {
                Step::StartedMoving
            } else {
                Step::Wait
            };
        }
        self.unchanged_for += 1;
        if self.unchanged_for < self.settle_frames {
            return Step::Wait;
        }
        self.moving = false;
        let sig = self.prev.as_ref().unwrap();
        if self.analyzed.as_ref().is_some_and(|a| !a.differs(sig)) {
            return Step::Unchanged;
        }
        self.analyzed = Some(sig.clone());
        Step::Analyze
    }

    /// Forget the last analysis, so the next still frame is analyzed again.
    pub fn reset(&mut self) {
        *self = Self::new(self.settle_frames);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(seed: u32, shift: u32) -> RgbImage {
        // A textured frame; `shift` scrolls it up by that many px.
        RgbImage::from_fn(1280, 720, |x, y| {
            let v = ((x / 5 * 37 + (y + shift) / 7 * 91 + seed * 13) % 200) as u8;
            image::Rgb([v, v.wrapping_add(20), v / 2])
        })
    }

    #[test]
    fn identical_frames_do_not_differ() {
        let a = PanelSignature::of(&frame(1, 0));
        assert_eq!(a.diff(&a), 0.0);
    }

    #[test]
    fn a_scroll_of_a_few_px_differs() {
        let a = PanelSignature::of(&frame(1, 0));
        let b = PanelSignature::of(&frame(1, 3));
        assert!(a.differs(&b), "diff {}", a.diff(&b));
    }

    #[test]
    fn changes_outside_the_panel_are_ignored() {
        let a = frame(1, 0);
        let mut b = a.clone();
        for y in 0..720 {
            for x in 600..1280 {
                b.put_pixel(x, y, image::Rgb([255, 0, 0]));
            }
        }
        assert_eq!(PanelSignature::of(&a).diff(&PanelSignature::of(&b)), 0.0);
    }

    #[test]
    fn detector_waits_for_the_list_to_settle() {
        let mut d = StillDetector::new(2);
        let sig = |s| PanelSignature::of(&frame(1, s));
        // First frame: nothing to compare with.
        assert_eq!(d.step(sig(0)), Step::Wait);
        assert_eq!(d.step(sig(0)), Step::Wait);
        assert_eq!(d.step(sig(0)), Step::Analyze);
        assert_eq!(d.step(sig(0)), Step::Unchanged);
        // Scrolling.
        assert_eq!(d.step(sig(10)), Step::StartedMoving);
        assert_eq!(d.step(sig(20)), Step::Wait);
        assert_eq!(d.step(sig(20)), Step::Wait);
        assert_eq!(d.step(sig(20)), Step::Analyze);
        // Back to where it was analyzed before: still a new position for us.
        assert_eq!(d.step(sig(0)), Step::StartedMoving);
        assert_eq!(d.step(sig(0)), Step::Wait);
        assert_eq!(d.step(sig(0)), Step::Analyze);
    }
}
