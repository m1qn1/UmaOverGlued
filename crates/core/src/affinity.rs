//! Affinity (compatibility) as GameTora computes it for the global server
//! (port of UmaGluer's `src/veterans/affinity.ts`).
//!
//! Full formula for a trainee T with parents P1, P2 and grandparents G11, G12, G21, G22:
//!   relation(T, P1) + relation(T, P2) + relation(P1, P2)
//!   \+ relation(T, P1, G11) + relation(T, P1, G12) + relation(T, P2, G21) + relation(T, P2, G22)
//!   \+ 3 × shared G1 wins for (P1, P2), (P1, G11), (P1, G12), (P2, G21), (P2, G22)
//! where relation(...) sums the points of every affinity group holding all those characters.
//!
//! A veteran is a future parent and its own parents are the grandparents. Without the other
//! parent, what it brings is its "parent affinity": the terms that involve it and not P2.

use std::collections::HashMap;

use crate::gamedata::{AffinityGroupJson, GameData};
use crate::model::{Uma, Veteran};

/// Points per G1 race won by both umamusume in a pair.
pub const SHARED_G1_POINTS: i64 = 3;

#[derive(Debug)]
pub(crate) struct AffinityIndex {
    groups: Vec<AffinityGroupJson>,
    /// Group indices per character. A character listed twice in a group gets the group twice,
    /// as in UmaGluer's `buildAffinityIndex`.
    by_character: HashMap<i64, Vec<usize>>,
}

impl AffinityIndex {
    pub(crate) fn new(groups: Vec<AffinityGroupJson>) -> Self {
        let mut by_character: HashMap<i64, Vec<usize>> = HashMap::new();
        for (i, g) in groups.iter().enumerate() {
            for &c in &g.characters {
                by_character.entry(c).or_default().push(i);
            }
        }
        Self {
            groups,
            by_character,
        }
    }

    /// Sum of points of the groups that contain every given character.
    pub(crate) fn relation(&self, characters: &[i64]) -> i64 {
        let Some((first, rest)) = characters.split_first() else {
            return 0;
        };
        self.by_character.get(first).map_or(0, |groups| {
            groups
                .iter()
                .map(|&i| &self.groups[i])
                .filter(|g| rest.iter().all(|c| g.characters.contains(c)))
                .map(|g| g.points)
                .sum()
        })
    }
}

/// G1 races won by both.
fn shared_g1_wins(a: &Uma, b: &Uma) -> usize {
    a.g1_wins.iter().filter(|r| b.g1_wins.contains(r)).count()
}

/// The trainee-independent part: shared G1 wins between the veteran and each of its parents.
pub fn g1_bonus(v: &Veteran) -> i64 {
    v.parents
        .iter()
        .flatten()
        .map(|p| shared_g1_wins(&v.uma, p) as i64 * SHARED_G1_POINTS)
        .sum()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TargetAffinity {
    pub target_character_id: i64,
    /// relation(trainee, veteran)
    pub direct: i64,
    /// relation(trainee, veteran, parent) per parent; 0 for an empty slot.
    pub via_parents: [i64; 2],
    pub g1: i64,
    pub total: i64,
}

/// The veteran's parent affinity for a target trainee, or `None` when the target is the same
/// character as the veteran (it can't be its own parent) or the veteran's card is unknown.
pub fn target_affinity(
    data: &GameData,
    v: &Veteran,
    target_character_id: i64,
) -> Option<TargetAffinity> {
    let vet = data.character_of(v.uma.trainee_id)?;
    if vet == target_character_id {
        return None;
    }
    let index = &data.affinity;
    let direct = index.relation(&[target_character_id, vet]);
    let via_parents = v.parents.each_ref().map(|p| {
        match p.as_ref().and_then(|p| data.character_of(p.trainee_id)) {
            // A grandparent that is the trainee's own character adds nothing (as on GameTora).
            Some(c) if c != target_character_id => index.relation(&[target_character_id, vet, c]),
            _ => 0,
        }
    });
    let g1 = g1_bonus(v);
    Some(TargetAffinity {
        target_character_id,
        direct,
        via_parents,
        g1,
        total: direct + via_parents[0] + via_parents[1] + g1,
    })
}

/// The best score over the targets. On a tie the earlier target wins, as with UmaGluer's
/// stable sort.
pub fn best_target_affinity(
    data: &GameData,
    v: &Veteran,
    targets: &[i64],
) -> Option<TargetAffinity> {
    let mut best: Option<TargetAffinity> = None;
    for a in targets.iter().filter_map(|&t| target_affinity(data, v, t)) {
        if best.is_none_or(|b| a.total > b.total) {
            best = Some(a);
        }
    }
    best
}
