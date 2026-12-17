//! Saved veteran filters (port of UmaGluer's `src/veterans/filters.ts`).
//!
//! Each filter is a set of minimums that must all be met. A veteran that passes at least one
//! active filter is strong enough to keep; the rest are transfer candidates (the overlay's
//! red boxes). Filters are read from the JSON UmaGluer keeps in `localStorage["umagluer.filters"]`.

use serde_json::Value;

use crate::affinity::{best_target_affinity, g1_bonus};
use crate::gamedata::GameData;
use crate::model::{BlueSpark, PinkSpark, Veteran, WhiteKey};
use crate::umadump::as_int;

/// Whether spark stars are added up over the veteran and its parents, or taken from the veteran alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Total,
    Veteran,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SparkTarget {
    Blue(BlueSpark),
    Pink(PinkSpark),
    White(WhiteKey),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SparkCondition {
    pub scope: Scope,
    pub target: SparkTarget,
    /// Minimum stars. Any integer is accepted, as in UmaGluer.
    pub stars: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Condition {
    Spark(SparkCondition),
    /// Minimum affinity score. Off: only the trainee-independent G1 bonus. On: the best score
    /// over the target trainees.
    Affinity {
        value: f64,
        include_targets: bool,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Filter {
    pub id: String,
    pub name: String,
    pub active: bool,
    /// Never empty.
    pub conditions: Vec<Condition>,
}

/// Stars of the condition's spark, summed over the umamusume in its scope (0 when absent).
pub fn spark_stars(v: &Veteran, c: &SparkCondition) -> i64 {
    let umas = v.umas();
    let umas = match c.scope {
        Scope::Veteran => &umas[..1],
        Scope::Total => &umas[..],
    };
    umas.iter()
        .flatten()
        .map(|u| {
            i64::from(match &c.target {
                SparkTarget::Blue(b) if u.blue.kind == *b => u.blue.stars,
                SparkTarget::Pink(p) if u.pink.kind == *p => u.pink.stars,
                SparkTarget::White(key) => u.white_stars(key),
                _ => 0,
            })
        })
        .sum()
}

pub trait FilterContext {
    /// The veteran's affinity score, as UmaGluer's list shows it.
    fn affinity(&self, v: &Veteran, include_targets: bool) -> i64;
}

/// UmaGluer's list context (`src/veterans/view.ts`): best score over the targets, or the G1
/// bonus alone when targets are off or none of them can be scored.
pub struct TargetContext<'a> {
    pub data: &'a GameData,
    /// Character ids.
    pub targets: &'a [i64],
}

impl FilterContext for TargetContext<'_> {
    fn affinity(&self, v: &Veteran, include_targets: bool) -> i64 {
        include_targets
            .then(|| best_target_affinity(self.data, v, self.targets))
            .flatten()
            .map_or_else(|| g1_bonus(v), |a| a.total)
    }
}

/// The value a condition compares against its minimum.
pub fn condition_value(c: &Condition, v: &Veteran, ctx: &impl FilterContext) -> i64 {
    match c {
        Condition::Spark(s) => spark_stars(v, s),
        Condition::Affinity {
            include_targets, ..
        } => ctx.affinity(v, *include_targets),
    }
}

pub fn condition_passes(c: &Condition, v: &Veteran, ctx: &impl FilterContext) -> bool {
    match c {
        Condition::Spark(s) => spark_stars(v, s) >= s.stars,
        Condition::Affinity {
            value,
            include_targets,
        } => ctx.affinity(v, *include_targets) as f64 >= *value,
    }
}

/// All conditions are met.
pub fn passes_filter(f: &Filter, v: &Veteran, ctx: &impl FilterContext) -> bool {
    f.conditions.iter().all(|c| condition_passes(c, v, ctx))
}

/// Kept (hidden from UmaGluer's list) when the veteran passes at least one active filter.
/// Not hidden = transfer candidate.
pub fn is_hidden(v: &Veteran, filters: &[Filter], ctx: &impl FilterContext) -> bool {
    filters.iter().any(|f| f.active && passes_filter(f, v, ctx))
}

/// Parses `umagluer.filters`. Like UmaGluer's `loadFilters`, anything unreadable is dropped
/// instead of failing: invalid JSON gives no filters.
pub fn parse_filters(json: &str) -> Vec<Filter> {
    serde_json::from_str::<Value>(json).map_or_else(|_| Vec::new(), |v| parse_filters_value(&v))
}

pub fn parse_filters_value(value: &Value) -> Vec<Filter> {
    match value {
        Value::Array(items) => items.iter().filter_map(normalize_filter).collect(),
        _ => Vec::new(),
    }
}

/// Parses `umagluer.targets`: character ids, integers only, deduplicated in order.
pub fn parse_targets(json: &str) -> Vec<i64> {
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(json) else {
        return Vec::new();
    };
    let mut out: Vec<i64> = Vec::new();
    for id in items.iter().filter_map(as_int) {
        if !out.contains(&id) {
            out.push(id);
        }
    }
    out
}

fn normalize_filter(raw: &Value) -> Option<Filter> {
    let f = raw.as_object()?;
    let id = f.get("id")?.as_str()?;
    let name = f.get("name")?.as_str()?;
    let Value::Array(conditions) = f.get("conditions")? else {
        return None;
    };
    let conditions: Vec<Condition> = conditions.iter().filter_map(normalize_condition).collect();
    if conditions.is_empty() {
        return None;
    }
    Some(Filter {
        id: id.to_owned(),
        name: name.to_owned(),
        // `f.active !== false`
        active: f.get("active") != Some(&Value::Bool(false)),
        conditions,
    })
}

pub fn normalize_condition(raw: &Value) -> Option<Condition> {
    let c = raw.as_object()?;
    let kind = c.get("kind").and_then(Value::as_str);
    if kind == Some("affinity") {
        let value = c.get("value")?.as_f64().filter(|v| v.is_finite())?;
        return Some(Condition::Affinity {
            value,
            include_targets: c.get("includeTargets") == Some(&Value::Bool(true)),
        });
    }
    let scope = match c.get("scope").and_then(Value::as_str) {
        Some("veteran") => Scope::Veteran,
        _ => Scope::Total,
    };
    let stars = c.get("stars").and_then(as_int)?;
    let target = match kind? {
        "blue" => SparkTarget::Blue(BlueSpark::parse(c.get("spark")?.as_str()?)?),
        "pink" => SparkTarget::Pink(PinkSpark::parse(c.get("spark")?.as_str()?)?),
        "skill" => SparkTarget::White(WhiteKey::Skill(c.get("skillId").and_then(as_int)?)),
        "race" => SparkTarget::White(WhiteKey::Race(c.get("race")?.as_str()?.to_owned())),
        "scenario" => SparkTarget::White(WhiteKey::Scenario(c.get("scenarioId").and_then(as_int)?)),
        _ => return None,
    };
    Some(Condition::Spark(SparkCondition {
        scope,
        target,
        stars,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalisation_matches_umagluer() {
        let filters = parse_filters(
            r#"[
              {"id":"a","name":"A","conditions":[{"kind":"blue","spark":"power","stars":3}]},
              {"id":"b","name":"B","active":false,"conditions":[{"kind":"affinity","value":0}]},
              {"id":"c","name":"C","active":"no","conditions":[{"kind":"pink","spark":"nope","stars":1}]},
              {"id":"d","name":"D","active":0,"conditions":[{"kind":"skill","skillId":1.0,"stars":2.0,"scope":"veteran"}]},
              {"name":"no id","conditions":[{"kind":"blue","spark":"wit","stars":1}]},
              {"id":"e","name":"E","conditions":[{"kind":"blue","spark":"wit","stars":1.5}]}
            ]"#,
        );
        let ids: Vec<&str> = filters.iter().map(|f| f.id.as_str()).collect();
        assert_eq!(ids, ["a", "b", "d"]); // c: no valid condition; no id; e: non-integer stars
        assert_eq!(
            filters[0].conditions[0],
            Condition::Spark(SparkCondition {
                scope: Scope::Total,
                target: SparkTarget::Blue(BlueSpark::Power),
                stars: 3,
            })
        );
        assert!(!filters[1].active);
        assert!(filters[2].active, "only a literal false deactivates");
        assert_eq!(
            filters[1].conditions[0],
            Condition::Affinity {
                value: 0.0,
                include_targets: false
            }
        );
        assert!(parse_filters("not json").is_empty());
        assert!(parse_filters("{}").is_empty());
    }

    #[test]
    fn targets_keep_integers_once() {
        assert_eq!(
            parse_targets("[1001, 1006, 1001, \"1014\", 1014.0, 2.5]"),
            [1001, 1006, 1014]
        );
        assert!(parse_targets("null").is_empty());
    }
}
