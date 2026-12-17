//! Veterans as UmaGluer models them (`src/veterans/model.ts`), plus the game fields the
//! overlay needs (`rank_score`, `is_locked`).

use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BlueSpark {
    Speed,
    Stamina,
    Power,
    Guts,
    Wit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PinkSpark {
    Turf,
    Dirt,
    Sprint,
    Mile,
    Medium,
    Long,
    Front,
    Pace,
    Late,
    End,
}

impl BlueSpark {
    pub const ALL: [BlueSpark; 5] = [
        Self::Speed,
        Self::Stamina,
        Self::Power,
        Self::Guts,
        Self::Wit,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Speed => "speed",
            Self::Stamina => "stamina",
            Self::Power => "power",
            Self::Guts => "guts",
            Self::Wit => "wit",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|b| b.as_str() == s)
    }

    /// Factor group id (factor id = group * 100 + stars).
    pub(crate) fn from_group(group: i64) -> Option<Self> {
        Some(match group {
            1 => Self::Speed,
            2 => Self::Stamina,
            3 => Self::Power,
            4 => Self::Guts,
            5 => Self::Wit,
            _ => return None,
        })
    }
}

impl PinkSpark {
    pub const ALL: [PinkSpark; 10] = [
        Self::Turf,
        Self::Dirt,
        Self::Sprint,
        Self::Mile,
        Self::Medium,
        Self::Long,
        Self::Front,
        Self::Pace,
        Self::Late,
        Self::End,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Turf => "turf",
            Self::Dirt => "dirt",
            Self::Sprint => "sprint",
            Self::Mile => "mile",
            Self::Medium => "medium",
            Self::Long => "long",
            Self::Front => "front",
            Self::Pace => "pace",
            Self::Late => "late",
            Self::End => "end",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.as_str() == s)
    }

    pub(crate) fn from_group(group: i64) -> Option<Self> {
        Some(match group {
            11 => Self::Turf,
            12 => Self::Dirt,
            21 => Self::Front,
            22 => Self::Pace,
            23 => Self::Late,
            24 => Self::End,
            31 => Self::Sprint,
            32 => Self::Mile,
            33 => Self::Medium,
            34 => Self::Long,
            _ => return None,
        })
    }
}

/// Which white spark: a skill, a G1 race (by name; variants share it) or a scenario.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum WhiteKey {
    Skill(i64),
    Race(String),
    Scenario(i64),
}

impl fmt::Display for WhiteKey {
    /// Same text as UmaGluer's `whiteSparkKey`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Skill(id) => write!(f, "skill:{id}"),
            Self::Race(name) => write!(f, "race:{name}"),
            Self::Scenario(id) => write!(f, "scenario:{id}"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TypedSpark<T> {
    pub kind: T,
    /// 1–3.
    pub stars: u8,
}

/// One umamusume's sparks (UmaGluer's `ParentVeteran`).
#[derive(Debug, Clone, PartialEq)]
pub struct Uma {
    pub trainee_id: i64,
    pub green_stars: u8,
    pub blue: TypedSpark<BlueSpark>,
    pub pink: TypedSpark<PinkSpark>,
    /// At most one entry per key, in first-seen order.
    pub white: Vec<(WhiteKey, u8)>,
    /// G1 races won, by name, deduplicated in first-seen order.
    pub g1_wins: Vec<String>,
}

impl Uma {
    pub fn white_stars(&self, key: &WhiteKey) -> u8 {
        self.white
            .iter()
            .find(|(k, _)| k == key)
            .map_or(0, |(_, s)| *s)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Veteran {
    pub uma: Uma,
    /// Parents at `position_id` 10 and 20; `None` when missing or unreadable.
    pub parents: [Option<Uma>; 2],
    pub trained_chara_id: Option<i64>,
    /// Acquisition time in Unix ms (`create_time`, read as UTC).
    pub acquired_at_ms: Option<i64>,
    /// Shown under the portrait in the game's list. Not used by UmaGluer.
    pub rank_score: Option<i64>,
    /// Locked veterans can't be transferred. Not used by UmaGluer.
    pub is_locked: bool,
}

impl Veteran {
    /// The veteran and both parents (UmaGluer's `[v, ...v.parents]`).
    pub fn umas(&self) -> [Option<&Uma>; 3] {
        [
            Some(&self.uma),
            self.parents[0].as_ref(),
            self.parents[1].as_ref(),
        ]
    }

    /// Sort time. UmaGluer falls back to the time the record was added (the import time, so
    /// newer than everything); a veteran without a date therefore sorts first here too.
    pub fn sort_time(&self) -> i64 {
        self.acquired_at_ms.unwrap_or(i64::MAX)
    }
}

/// Newest first, like the game's list sorted by "Date Acquired, descending". Stable, like
/// UmaGluer's `sortByAcquired`, so veterans with the same time keep their dump order.
pub fn sort_by_acquired(veterans: &mut [Veteran]) {
    veterans.sort_by_key(|v| std::cmp::Reverse(v.sort_time()));
}
