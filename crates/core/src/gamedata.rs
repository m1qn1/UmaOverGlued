//! GameTora data that UmaGluer generates (`scripts/sync-gametora.ts`), bundled from
//! `data/gametora/`. Only the tables the parser and affinity need are loaded.

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use serde::Deserialize;

use crate::affinity::AffinityIndex;

#[derive(Debug, Clone)]
pub struct Trainee {
    pub character_id: i64,
    pub name: String,
    pub title: String,
}

#[derive(Debug)]
pub struct GameData {
    /// `meta.json` `syncedAt`: when UmaGluer last synced from GameTora.
    pub synced_at: String,
    pub(crate) skill_by_group: HashMap<i64, i64>,
    pub(crate) race_by_group: HashMap<i64, String>,
    pub(crate) scenario_groups: HashSet<i64>,
    pub(crate) race_by_saddle: HashMap<i64, String>,
    /// Every known trainee (card id → trainee), released or not, as UmaGluer's `traineeById`.
    pub trainees: HashMap<i64, Trainee>,
    pub(crate) affinity: AffinityIndex,
}

#[derive(Deserialize)]
struct SparkFactorsJson {
    skills: Vec<SkillFactor>,
    races: Vec<RaceFactor>,
    scenarios: Vec<ScenarioFactor>,
}

#[derive(Deserialize)]
struct SkillFactor {
    group: i64,
    #[serde(rename = "skillId")]
    skill_id: i64,
}

#[derive(Deserialize)]
struct RaceFactor {
    group: i64,
    race: String,
}

#[derive(Deserialize)]
struct ScenarioFactor {
    group: i64,
}

#[derive(Deserialize)]
struct WinSaddle {
    id: i64,
    race: String,
}

#[derive(Deserialize)]
struct TraineeJson {
    id: i64,
    #[serde(rename = "characterId")]
    character_id: i64,
    name: String,
    title: String,
}

#[derive(Debug, Deserialize)]
pub(crate) struct AffinityGroupJson {
    pub points: i64,
    pub characters: Vec<i64>,
}

#[derive(Deserialize)]
struct MetaJson {
    #[serde(rename = "syncedAt")]
    synced_at: String,
}

/// The raw JSON files, as UmaGluer writes them.
pub struct GameDataSources<'a> {
    pub spark_factors: &'a str,
    pub win_saddles: &'a str,
    pub trainees: &'a str,
    pub affinity: &'a str,
    pub meta: &'a str,
}

impl GameData {
    /// The data bundled into the binary from `data/gametora/`.
    pub fn bundled() -> &'static GameData {
        static DATA: OnceLock<GameData> = OnceLock::new();
        DATA.get_or_init(|| {
            GameData::from_json(GameDataSources {
                spark_factors: include_str!("../../../data/gametora/spark-factors.json"),
                win_saddles: include_str!("../../../data/gametora/win-saddles.json"),
                trainees: include_str!("../../../data/gametora/trainees.json"),
                affinity: include_str!("../../../data/gametora/affinity.json"),
                meta: include_str!("../../../data/gametora/meta.json"),
            })
            .expect("bundled game data is valid")
        })
    }

    pub fn from_json(src: GameDataSources<'_>) -> Result<GameData, serde_json::Error> {
        let factors: SparkFactorsJson = serde_json::from_str(src.spark_factors)?;
        let saddles: Vec<WinSaddle> = serde_json::from_str(src.win_saddles)?;
        let trainees: Vec<TraineeJson> = serde_json::from_str(src.trainees)?;
        let groups: Vec<AffinityGroupJson> = serde_json::from_str(src.affinity)?;
        let meta: MetaJson = serde_json::from_str(src.meta)?;
        // `new Map(list.map(...))`: a later entry with the same key wins, as with HashMap::insert.
        Ok(GameData {
            synced_at: meta.synced_at,
            skill_by_group: factors
                .skills
                .into_iter()
                .map(|f| (f.group, f.skill_id))
                .collect(),
            race_by_group: factors
                .races
                .into_iter()
                .map(|f| (f.group, f.race))
                .collect(),
            scenario_groups: factors.scenarios.into_iter().map(|f| f.group).collect(),
            race_by_saddle: saddles.into_iter().map(|s| (s.id, s.race)).collect(),
            trainees: trainees
                .into_iter()
                .map(|t| {
                    (
                        t.id,
                        Trainee {
                            character_id: t.character_id,
                            name: t.name,
                            title: t.title,
                        },
                    )
                })
                .collect(),
            affinity: AffinityIndex::new(groups),
        })
    }

    /// The character a trainee (card) belongs to, as UmaGluer's `characterOf`.
    pub fn character_of(&self, trainee_id: i64) -> Option<i64> {
        self.trainees.get(&trainee_id).map(|t| t.character_id)
    }

    /// All character ids that have a trainee, ascending.
    pub fn characters(&self) -> Vec<i64> {
        let mut ids: Vec<i64> = self.trainees.values().map(|t| t.character_id).collect();
        ids.sort_unstable();
        ids.dedup();
        ids
    }
}
