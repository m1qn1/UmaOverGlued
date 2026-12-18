//! Aligns the visible cells with the dump's veterans.
//!
//! The visible cells, in reading order, are a contiguous run of the game's list. The game's
//! list is the dump's list with veterans transferred since the dump removed and veterans
//! acquired since added. A semi-global alignment (Needleman–Wunsch: every cell aligned, the
//! dump free at both ends) finds where the run sits in the dump, allowing for both.
//!
//! Veterans are only ever added at the newest end of the list, so a cell the dump doesn't
//! have is cheap only there (before the dump's first veteran, in the order shown). Anywhere
//! else it costs more than the worst match, so a slightly blurry cell next to a transferred
//! veteran is still matched rather than called new; a cell that really isn't in the dump
//! (a record the parser skipped) still comes out as new, since a bad match there would also
//! cost a deletion to get back in step.

/// Scores and gap costs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AlignParams {
    /// Substitution score is `1 − fit`, clamped to `[min_sub, 1]`. True scores fit ≤ ~1.3
    /// (≥ −0.3), so the clamp only bounds clearly wrong ones. It must stay below
    /// `insert + delete`: a clearly wrong match must not beat "new veteran here, a dump
    /// veteran transferred" (seen live: the 3 newest transferred and 1 added since the dump).
    pub min_sub: f32,
    /// A cell that is no dump veteran, at the newest end (acquired after the dump).
    pub insert: f32,
    /// A cell that is no dump veteran anywhere else: above `min_sub + delete` (a cell that
    /// really isn't in the dump stays new), below the worst plausible match + `delete`.
    pub insert_inside: f32,
    /// A dump veteran between two cells that isn't on screen (transferred since).
    pub delete: f32,
    /// Penalty per list position between the alignment's start and the scrollbar's estimate.
    pub prior_per_index: f32,
}

impl Default for AlignParams {
    fn default() -> Self {
        Self {
            min_sub: -2.5,
            insert: -1.0,
            insert_inside: -2.0,
            delete: -0.8,
            prior_per_index: 0.002,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Alignment {
    /// Per cell: the dump index it shows, or `None` for a veteran the dump doesn't have.
    pub map: Vec<Option<usize>>,
    pub score: f32,
    /// Cells with no dump veteran.
    pub inserted: usize,
    /// Dump veterans skipped between aligned cells.
    pub deleted: usize,
}

/// What's known about where the visible run sits in the game's list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ends {
    /// Where veterans acquired after the dump show up.
    pub new_at: NewEnd,
    /// The first cell is the list's first: nothing is above the window, so dump veterans
    /// before the first aligned one were transferred (deletions, not a free start).
    pub list_start: bool,
    /// The last cell is the list's last: likewise for dump veterans after it.
    pub list_end: bool,
}

impl Ends {
    /// Nothing known about the list's ends; veterans are added before dump veteran 0.
    pub fn free(new_at: NewEnd) -> Self {
        Self {
            new_at,
            list_start: false,
            list_end: false,
        }
    }
}

/// Where veterans acquired after the dump show up, in the order the cells are aligned in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NewEnd {
    /// Before dump veteran 0 (the list sorted newest first).
    Start,
    /// After the last dump veteran (oldest first).
    End,
}

/// Aligns `n` cells against `m` dump veterans. `sub(i, j)` is the substitution score of cell
/// `i` with veteran `j`; `prior` is the dump index the scrollbar suggests for cell 0.
pub fn align(
    n: usize,
    m: usize,
    sub: impl Fn(usize, usize) -> f32,
    prior: Option<f32>,
    ends: Ends,
    p: &AlignParams,
) -> Alignment {
    #[derive(Clone, Copy, PartialEq)]
    enum Move {
        Start,
        Diag,
        Insert,
        Delete,
    }
    let w = m + 1;
    let mut h = vec![f32::NEG_INFINITY; (n + 1) * w];
    let mut mv = vec![Move::Start; (n + 1) * w];
    for (j, start) in h[..w].iter_mut().enumerate() {
        *start = prior.map_or(0.0, |pr| -p.prior_per_index * (j as f32 - pr).abs());
        if ends.list_start {
            *start += p.delete * j as f32;
        }
    }
    for i in 1..=n {
        for j in 0..=m {
            // Cell i − 1 placed after the first j dump veterans.
            let at_new_end = match ends.new_at {
                NewEnd::Start => j == 0,
                NewEnd::End => j == m,
            };
            let insert = if at_new_end {
                p.insert
            } else {
                p.insert_inside
            };
            let mut best = (h[(i - 1) * w + j] + insert, Move::Insert);
            if j > 0 {
                let d = h[(i - 1) * w + j - 1] + sub(i - 1, j - 1);
                if d > best.0 {
                    best = (d, Move::Diag);
                }
                let del = h[i * w + j - 1] + p.delete;
                if del > best.0 {
                    best = (del, Move::Delete);
                }
            }
            h[i * w + j] = best.0;
            mv[i * w + j] = best.1;
        }
    }
    // Dump veterans after the last aligned one: below the window, or (at the list's end)
    // transferred.
    let trailing = |j: usize| {
        if ends.list_end {
            p.delete * (m - j) as f32
        } else {
            0.0
        }
    };
    let (mut j, score) = (0..=m)
        .map(|j| (j, h[n * w + j] + trailing(j)))
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .unwrap();
    let mut map = vec![None; n];
    let mut inserted = 0;
    let mut deleted = if ends.list_end { m - j } else { 0 };
    let mut i = n;
    while i > 0 {
        match mv[i * w + j] {
            Move::Diag => {
                map[i - 1] = Some(j - 1);
                i -= 1;
                j -= 1;
            }
            Move::Insert => {
                inserted += 1;
                i -= 1;
            }
            Move::Delete => {
                deleted += 1;
                j -= 1;
            }
            Move::Start => unreachable!("row 0 is only reached with i = 0"),
        }
    }
    if ends.list_start {
        deleted += j;
    }
    Alignment {
        map,
        score,
        inserted,
        deleted,
    }
}

/// Substitution score from a fit: how much worse the pill fits the veteran's score than its
/// own reading (0 = reads as that score). `None` (a pill that can't be read) matches
/// anything, weakly.
pub fn sub_score(fit: Option<f32>, p: &AlignParams) -> f32 {
    match fit {
        Some(f) => (1.0 - f).clamp(p.min_sub, 1.0),
        None => 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Cells read exactly as `seen`; `None` is an unreadable cell.
    fn run(seen: &[Option<i64>], dump: &[i64], prior: Option<f32>) -> Alignment {
        run_fit(seen, dump, prior, NewEnd::Start, |_| 0.0)
    }

    /// Like `run`, with `fit(i)` the fit of cell `i` to its own score.
    fn run_fit(
        seen: &[Option<i64>],
        dump: &[i64],
        prior: Option<f32>,
        new_end: NewEnd,
        fit: impl Fn(usize) -> f32,
    ) -> Alignment {
        let p = AlignParams::default();
        align(
            seen.len(),
            dump.len(),
            |i, j| sub_score(seen[i].map(|s| if s == dump[j] { fit(i) } else { 3.0 }), &p),
            prior,
            Ends::free(new_end),
            &p,
        )
    }

    #[test]
    fn at_the_top_skipped_veterans_were_transferred() {
        // Seen live: since the dump, its 3 newest veterans were transferred and one was
        // added. At the top of the list nothing is above the window, so the new one can't
        // be the dump's #3 with #1 and #2 "above the screen".
        let dump: Vec<i64> = (0..20).map(|i| 4000 + i * 19).collect();
        let mut seen = vec![Some(1)];
        seen.extend(dump[3..12].iter().map(|&s| Some(s)));
        let p = AlignParams::default();
        // The new one's pill fits #3's score as badly as a different number does.
        let sub = |i: usize, j: usize| {
            let f = match seen[i] {
                Some(s) if s == dump[j] => 0.0,
                _ if i == 0 && j == 2 => 4.0,
                _ => 3.0,
            };
            sub_score(Some(f), &p)
        };
        let top = Ends {
            list_start: true,
            ..Ends::free(NewEnd::Start)
        };
        let a = align(seen.len(), dump.len(), sub, Some(0.0), top, &p);
        assert_eq!(a.map[0], None);
        assert_eq!(a.map[1..], (3..12).map(Some).collect::<Vec<_>>());
        assert_eq!((a.inserted, a.deleted), (1, 3));
        // Oldest first, at the end of the list: the same veterans from the other side.
        let rev: Vec<i64> = dump.iter().rev().copied().collect();
        let seen_rev: Vec<Option<i64>> = seen.iter().rev().copied().collect();
        let n = seen_rev.len();
        let sub = |i: usize, j: usize| {
            let f = match seen_rev[i] {
                Some(s) if s == rev[j] => 0.0,
                _ if i == n - 1 && j == 17 => 4.0,
                _ => 3.0,
            };
            sub_score(Some(f), &p)
        };
        let bottom = Ends {
            list_end: true,
            ..Ends::free(NewEnd::End)
        };
        let a = align(n, rev.len(), sub, None, bottom, &p);
        assert_eq!(a.map[n - 1], None);
        assert_eq!((a.inserted, a.deleted), (1, 3));
    }

    #[test]
    fn blurry_last_cell_after_a_transferred_veteran_is_matched() {
        // Seen live: the window's last cell follows a veteran transferred since the dump,
        // and its pill fits its score only so-so (1.25). Calling it new must not be cheaper
        // than the deletion plus the match.
        let dump: Vec<i64> = (0..20).map(|i| 3000 + i * 13).collect();
        let seen: Vec<Option<i64>> = [4, 5, 6, 7, 9].iter().map(|&i| Some(dump[i])).collect();
        let a = run_fit(&seen, &dump, None, NewEnd::Start, |i| {
            if i == 4 { 1.25 } else { 0.0 }
        });
        assert_eq!(a.map, vec![Some(4), Some(5), Some(6), Some(7), Some(9)]);
        assert_eq!((a.inserted, a.deleted), (0, 1));
    }

    #[test]
    fn new_veterans_at_the_end_when_oldest_first() {
        // Ascending: the dump (oldest first) and then two veterans acquired since.
        let dump: Vec<i64> = (0..10).map(|i| 7000 + i * 17).collect();
        let mut seen: Vec<Option<i64>> = dump[6..].iter().map(|&s| Some(s)).collect();
        seen.extend([Some(1), Some(2)]);
        let a = run_fit(&seen, &dump, None, NewEnd::End, |_| 0.0);
        assert_eq!(a.map, vec![Some(6), Some(7), Some(8), Some(9), None, None]);
        // Not in the dump in the middle of the list (a skipped record): still new.
        let mut seen: Vec<Option<i64>> = dump[2..8].iter().map(|&s| Some(s)).collect();
        seen.insert(3, Some(5));
        let a = run(&seen, &dump, None);
        assert_eq!(
            a.map,
            vec![Some(2), Some(3), Some(4), None, Some(5), Some(6), Some(7)]
        );
    }

    #[test]
    fn finds_the_offset_in_a_current_dump() {
        let dump: Vec<i64> = (0..40).map(|i| 1000 + i * 7 % 13 * 100 + i).collect();
        let seen: Vec<Option<i64>> = dump[12..27].iter().map(|&s| Some(s)).collect();
        let a = run(&seen, &dump, None);
        assert_eq!(a.map, (12..27).map(Some).collect::<Vec<_>>());
        assert_eq!((a.inserted, a.deleted), (0, 0));
    }

    #[test]
    fn handles_new_and_transferred_veterans() {
        let dump: Vec<i64> = (0..30).map(|i| 5000 + i * 37).collect();
        // Two new veterans on top, then the dump with #3 and #7 transferred.
        let mut game = vec![Some(1), Some(2)];
        game.extend(
            dump.iter()
                .enumerate()
                .filter(|(i, _)| *i != 3 && *i != 7)
                .map(|(_, &s)| Some(s)),
        );
        let seen = &game[0..15];
        let a = run(seen, &dump, None);
        let want: Vec<Option<usize>> = [None, None]
            .into_iter()
            .chain([0, 1, 2, 4, 5, 6, 8, 9, 10, 11, 12, 13, 14].map(Some))
            .collect();
        assert_eq!(a.map, want);
        assert_eq!((a.inserted, a.deleted), (2, 2));
    }

    #[test]
    fn unreadable_cells_follow_their_neighbours() {
        let dump: Vec<i64> = (0..20).map(|i| 9000 + i * 11).collect();
        let mut seen: Vec<Option<i64>> = dump[5..15].iter().map(|&s| Some(s)).collect();
        seen[4] = None;
        let a = run(&seen, &dump, None);
        assert_eq!(a.map[4], Some(9));
    }

    #[test]
    fn prior_breaks_ties_between_repeats() {
        // The same three scores twice; the scrollbar says the second copy.
        let dump = vec![1, 2, 3, 9, 9, 9, 1, 2, 3];
        let seen = vec![Some(1), Some(2), Some(3)];
        assert_eq!(run(&seen, &dump, Some(6.0)).map[0], Some(6));
        assert_eq!(run(&seen, &dump, Some(0.0)).map[0], Some(0));
    }
}
