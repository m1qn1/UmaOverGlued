//! Which screen a frame shows, and how the list is sorted and filtered.

use crate::gray::Gray;
use crate::layout::ScreenKind;
use crate::templates::{
    FILTERS_RECT, ORDER_RECT, SORT_LABEL_RECT, TITLE_RECT, TRANSFER_BAR_DY, Templates,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortOrder {
    /// Newest first: the dump order.
    Desc,
    /// Oldest first: the dump order reversed.
    Asc,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScreenInfo {
    pub kind: ScreenKind,
    /// The sort button reads "Date Acquired".
    pub sorted_by_date: bool,
    pub order: SortOrder,
    /// "Filters: ON": the list is a subset the overlay can't reconstruct.
    pub filters_on: bool,
    /// Match scores, for the debug output.
    pub title_score: f32,
    pub bar_score: f32,
    pub sort_score: f32,
}

/// Minimum NCC for a UI element to count as present.
const PRESENT: f32 = 0.8;
/// Search radius around the expected position, px.
const SLACK: i32 = 3;

fn match_at(gray: &Gray, tpl: &Gray, (x, y): (i32, i32)) -> f32 {
    gray.best_ncc(tpl, (x - SLACK, x + SLACK), (y - SLACK, y + SLACK))
        .0
}

/// `None` when the frame isn't the veteran roster with its status bar visible (another
/// screen, or a dialog on top).
pub fn detect_screen(gray: &Gray, t: &Templates) -> Option<ScreenInfo> {
    let title_score = match_at(gray, &t.title, (TITLE_RECT.0, TITLE_RECT.1));
    if title_score < PRESENT {
        return None;
    }
    // The bar's position tells the screen apart; the order button is there whatever the sort.
    let order_scores = |dy: i32| {
        let at = (ORDER_RECT.0, ORDER_RECT.1 + dy);
        (
            match_at(gray, &t.order_desc, at),
            match_at(gray, &t.order_asc, at),
        )
    };
    let (kind, dy, (desc, asc)) = [
        (ScreenKind::VeteranList, 0),
        (ScreenKind::Transfer, TRANSFER_BAR_DY),
    ]
    .into_iter()
    .map(|(k, dy)| (k, dy, order_scores(dy)))
    .max_by(|a, b| a.2.0.max(a.2.1).total_cmp(&b.2.0.max(b.2.1)))
    .unwrap();
    let bar_score = desc.max(asc);
    if bar_score < PRESENT {
        return None;
    }
    let sort_score = match_at(
        gray,
        &t.sort_date,
        (SORT_LABEL_RECT.0, SORT_LABEL_RECT.1 + dy),
    );
    let filters_at = (FILTERS_RECT.0, FILTERS_RECT.1 + dy);
    let off = match_at(gray, &t.filters_off, filters_at);
    let on = match_at(gray, &t.filters_on, filters_at);
    Some(ScreenInfo {
        kind,
        sorted_by_date: sort_score >= PRESENT,
        order: if desc >= asc {
            SortOrder::Desc
        } else {
            SortOrder::Asc
        },
        filters_on: on > off,
        title_score,
        bar_score,
        sort_score,
    })
}
