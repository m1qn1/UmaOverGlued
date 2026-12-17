//! Layout constants in the 1280×720 reference space, measured in phase 0 (see PLAN.md).
//!
//! `S` is the scroll offset in px, 0 at the top of the list. Row `r` (0-based, whole list) has
//! its score pill centred at `ROW0_PILL_Y + ROW_PITCH·r − S`.

pub const REF_W: u32 = 1280;
pub const REF_H: u32 = 720;

pub const COLUMNS: usize = 5;
pub const ROW_PITCH: f32 = 88.115;
pub const COL_PITCH: f32 = 74.75;
/// Left edge of the score pill in column 0.
pub const PILL_X0: f32 = 186.0;
pub const PILL_W: i32 = 64;
/// Pill centre of row 0 at S = 0.
pub const ROW0_PILL_Y: f32 = 143.25;
/// The list panel's clip rect, x range.
pub const PANEL_X: (i32, i32) = (171, 566);
/// The list panel's top clip edge (both screens).
pub const PANEL_TOP: i32 = 52;
/// Cell box (portrait, badge and pill) relative to the pill's left edge and centre line.
pub const CELL_DX: (i32, i32) = (-4, 68);
pub const CELL_DY: (i32, i32) = (-82, 6);
/// Scrollbar column (thumb #7B798C on a #D3D2D9 track).
pub const SCROLLBAR_X: i32 = 558;
pub const THUMB_RGB: [u8; 3] = [0x7B, 0x79, 0x8C];
pub const TRACK_RGB: [u8; 3] = [0xD3, 0xD2, 0xD9];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScreenKind {
    /// Enhance → Veteran Roster.
    VeteranList,
    /// The same roster opened for Transfer (shorter list, "SP Held" bar below).
    Transfer,
}

impl ScreenKind {
    pub fn layout(self) -> ScreenLayout {
        match self {
            Self::VeteranList => ScreenLayout {
                kind: self,
                status_bar_top: 546,
                track: (61, 575),
                last_pill_y_at_bottom: 537.5,
            },
            Self::Transfer => ScreenLayout {
                kind: self,
                status_bar_top: 500,
                track: (61, 528),
                last_pill_y_at_bottom: 489.8,
            },
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::VeteranList => "veteran list",
            Self::Transfer => "transfer",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScreenLayout {
    pub kind: ScreenKind,
    /// The status bar ("Registered / Filters / sort") hides the list below this y.
    pub status_bar_top: i32,
    /// Scrollbar track, first and last y (inclusive).
    pub track: (i32, i32),
    /// Pill centre of the last row when scrolled to the bottom.
    pub last_pill_y_at_bottom: f32,
}

impl ScreenLayout {
    /// Visible part of the list: y from `PANEL_TOP` to the status bar.
    pub fn visible_y(&self) -> (i32, i32) {
        (PANEL_TOP, self.status_bar_top)
    }

    /// Largest scroll offset for a list of `count` veterans.
    pub fn max_scroll(&self, count: usize) -> f32 {
        let rows = count.div_ceil(COLUMNS).max(1);
        (ROW0_PILL_Y + ROW_PITCH * (rows - 1) as f32 - self.last_pill_y_at_bottom).max(0.0)
    }
}

/// Left edge of the pill in column `c`, rounded to a pixel.
pub fn pill_x(c: usize) -> i32 {
    (PILL_X0 + COL_PITCH * c as f32).round() as i32
}

/// Pill centre of whole-list row `r` at scroll offset `s`.
pub fn pill_y(r: i64, s: f32) -> f32 {
    ROW0_PILL_Y + ROW_PITCH * r as f32 - s
}

/// An axis-aligned rectangle; `x1`/`y1` exclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

impl Rect {
    pub fn height(&self) -> i32 {
        self.y1 - self.y0
    }

    pub fn clip_y(&self, (lo, hi): (i32, i32)) -> Option<Rect> {
        let r = Rect {
            y0: self.y0.max(lo),
            y1: self.y1.min(hi),
            ..*self
        };
        (r.y1 > r.y0).then_some(r)
    }
}

/// Full (unclipped) cell rect for column `c` with its pill centred at `pill_cy`.
pub fn cell_rect(c: usize, pill_cy: f32) -> Rect {
    let x = pill_x(c);
    let cy = pill_cy.round() as i32;
    Rect {
        x0: x + CELL_DX.0,
        y0: cy + CELL_DY.0,
        x1: x + CELL_DX.1,
        y1: cy + CELL_DY.1,
    }
}
