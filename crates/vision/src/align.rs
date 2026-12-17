//! Aligns the visible cells with the dump's veterans.
//!
//! The visible cells, in reading order, are a contiguous run of the game's list. The game's
//! list is the dump's list with veterans transferred since the dump removed and veterans
//! acquired since added. A semi-global alignment (Needleman–Wunsch: every cell aligned, the
//! dump free at both ends) finds where the run sits in the dump, allowing for both.

/// Scores and gap costs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AlignParams {
    /// Substitution score is `1 − fit`, clamped to `[min_sub, 1]`.
    pub min_sub: f32,
    /// A cell that is no dump veteran (acquired after the dump).
    pub insert: f32,
    /// A dump veteran between two cells that isn't on screen (transferred since).
    pub delete: f32,
    /// Penalty per list position between the alignment's start and the scrollbar's estimate.
    pub prior_per_index: f32,
}

impl Default for AlignParams {
    fn default() -> Self {
        Self {
            min_sub: -1.5,
            insert: -1.0,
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

/// Aligns `n` cells against `m` dump veterans. `sub(i, j)` is the substitution score of cell
/// `i` with veteran `j`; `prior` is the dump index the scrollbar suggests for cell 0.
pub fn align(
    n: usize,
    m: usize,
    sub: impl Fn(usize, usize) -> f32,
    prior: Option<f32>,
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
    }
    for i in 1..=n {
        for j in 0..=m {
            let mut best = (h[(i - 1) * w + j] + p.insert, Move::Insert);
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
    let (mut j, score) = (0..=m)
        .map(|j| (j, h[n * w + j]))
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .unwrap();
    let mut map = vec![None; n];
    let (mut inserted, mut deleted) = (0, 0);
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
        let p = AlignParams::default();
        align(
            seen.len(),
            dump.len(),
            |i, j| sub_score(seen[i].map(|s| if s == dump[j] { 0.0 } else { 3.0 }), &p),
            prior,
            &p,
        )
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
