//! Parity with UmaGluer: compares this crate against `tools/oracle/oracle.mjs`, which runs
//! UmaGluer's own TypeScript on the same dump, filters and targets.
//!
//! Uses every `local/dump_*/expected/oracle.json`. That data is private and git-ignored, so
//! the test skips (and says so) when there is none. Regenerate after changing inputs:
//!
//!   node tools/oracle/oracle.mjs --umagluer <UmaGluer repo> \
//!     --dump local/dump_1/dumps/trained_chara_data.json \
//!     --filters local/filters/filters.json --targets local/filters/targets.json \
//!     --out local/dump_1/expected/oracle.json

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use uma_core::filters::{condition_value, normalize_condition};
use uma_core::{
    Condition, Filter, GameData, Scope, SparkTarget, TargetContext, Uma, WhiteKey, g1_bonus,
    is_hidden, parse_filters, parse_filters_value, parse_targets, passes_filter, read_umadump,
    sort_by_acquired, spark_stars, target_affinity,
};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

fn oracle_files(root: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(root.join("local")) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("dump_"))
        .map(|e| e.path().join("expected/oracle.json"))
        .filter(|p| p.is_file())
        .collect();
    files.sort();
    files
}

#[test]
fn matches_umagluer_oracle() {
    let root = repo_root();
    let files = oracle_files(&root);
    if files.is_empty() {
        eprintln!("SKIPPED: no local/dump_*/expected/oracle.json (private data, see tools/oracle)");
        return;
    }
    let mut failures = Vec::new();
    for file in &files {
        let label = file.strip_prefix(&root).unwrap().display().to_string();
        let mismatches = check(&root, file);
        eprintln!("{label}: {} mismatches", mismatches.len());
        failures.extend(mismatches.into_iter().map(|m| format!("{label}: {m}")));
    }
    if !failures.is_empty() {
        let shown: Vec<_> = failures.iter().take(40).cloned().collect();
        panic!(
            "{} mismatches with UmaGluer:\n{}",
            failures.len(),
            shown.join("\n")
        );
    }
}

fn read(root: &Path, rel: &str) -> String {
    fs::read_to_string(root.join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

fn check(root: &Path, file: &Path) -> Vec<String> {
    let oracle: Value = serde_json::from_str(&fs::read_to_string(file).unwrap()).unwrap();
    let meta = &oracle["meta"];
    let data = GameData::bundled();
    let mut bad = Vec::new();
    let mut eq = |what: String, ours: Value, theirs: &Value| {
        if ours != *theirs {
            bad.push(format!("{what}: ours {ours} vs UmaGluer {theirs}"));
        }
    };

    eq(
        "game data syncedAt".into(),
        json!(data.synced_at),
        &meta["gameDataSyncedAt"],
    );

    // Inputs, read the way UmaGluer reads them.
    let dump: Value =
        serde_json::from_str(&read(root, meta["dumpPath"].as_str().unwrap())).unwrap();
    let filters = parse_filters(&read(root, meta["filtersPath"].as_str().unwrap()));
    let targets = parse_targets(&read(root, meta["targetsPath"].as_str().unwrap()));
    let extra = parse_filters_value(&oracle["extraFilters"]);
    let all_filters: Vec<Filter> = filters.iter().chain(&extra).cloned().collect();
    eq("targets".into(), json!(targets), &meta["targets"]);
    eq(
        "filters".into(),
        Value::Array(filters.iter().map(filter_json).collect()),
        &oracle["filters"],
    );

    let parsed = read_umadump(&dump, data).expect("dump parses");
    eq("skipped".into(), json!(parsed.skipped), &oracle["skipped"]);
    let mut veterans = parsed.veterans;
    sort_by_acquired(&mut veterans);

    let expected = oracle["veterans"].as_array().unwrap();
    eq(
        "veteran count".into(),
        json!(veterans.len()),
        &json!(expected.len()),
    );

    let spark_conditions: Vec<Condition> = oracle["sparkConditions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| normalize_condition(c).expect("spark condition"))
        .collect();
    let characters: Vec<i64> = oracle["affinityCharacters"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c.as_i64().unwrap())
        .collect();
    let ctx = TargetContext {
        data,
        targets: &targets,
    };

    for (i, (v, e)) in veterans.iter().zip(expected).enumerate() {
        let at = |what: &str| {
            format!(
                "#{} (trained_chara_id {:?}) {what}",
                i + 1,
                v.trained_chara_id
            )
        };
        eq(
            at("trained_chara_id"),
            json!(v.trained_chara_id),
            &e["trainedCharaId"],
        );
        eq(
            at("acquiredAt"),
            json!(v.acquired_at_ms),
            &iso_to_ms(&e["acquiredAt"]),
        );

        let p = &e["parsed"];
        let mut theirs = uma_expected(p);
        theirs["traineeId"] = e["traineeId"].clone();
        eq(at("veteran sparks"), uma_json(&v.uma), &theirs);
        eq(
            at("white spark order"),
            json!(sorted(v.uma.white.iter().map(|(k, _)| k.to_string()))),
            &p["white"],
        );
        for (slot, parent) in v.parents.iter().enumerate() {
            let theirs = &p["parents"][slot];
            let theirs = if theirs.is_null() {
                Value::Null
            } else {
                uma_expected(theirs)
            };
            eq(
                at(&format!("parent {}", slot + 1)),
                parent.as_ref().map_or(Value::Null, uma_json),
                &theirs,
            );
        }

        for (j, f) in all_filters.iter().enumerate() {
            let ef = &e["filters"][j];
            let values: Vec<i64> = f
                .conditions
                .iter()
                .map(|c| condition_value(c, v, &ctx))
                .collect();
            eq(
                at(&format!("filter {:?} values", f.name)),
                json!(values),
                &ef["values"],
            );
            eq(
                at(&format!("filter {:?} passes", f.name)),
                json!(passes_filter(f, v, &ctx)),
                &ef["passes"],
            );
        }
        eq(
            at("hidden"),
            json!(is_hidden(v, &filters, &ctx)),
            &e["hidden"],
        );
        eq(
            at("hidden with extra filters"),
            json!(is_hidden(v, &all_filters, &ctx)),
            &e["hiddenWithExtra"],
        );

        let stars: Vec<i64> = spark_conditions
            .iter()
            .map(|c| match c {
                Condition::Spark(s) => spark_stars(v, s),
                Condition::Affinity { .. } => unreachable!(),
            })
            .collect();
        if json!(stars) != e["sparkStars"] {
            for (k, c) in spark_conditions.iter().enumerate() {
                eq(
                    at(&format!("stars {}", condition_label(c))),
                    json!(stars[k]),
                    &e["sparkStars"][k],
                );
            }
        }

        eq(at("g1Bonus"), json!(g1_bonus(v)), &e["g1Bonus"]);
        let no_targets = TargetContext { data, targets: &[] };
        eq(
            at("affinity, no targets"),
            json!(uma_core::FilterContext::affinity(&no_targets, v, true)),
            &e["affinityNoTargets"],
        );
        let own: Vec<i64> = data.character_of(v.uma.trainee_id).into_iter().collect();
        let own_only = TargetContext {
            data,
            targets: &own,
        };
        eq(
            at("affinity, own character only"),
            json!(uma_core::FilterContext::affinity(&own_only, v, true)),
            &e["affinityOwnCharacterOnly"],
        );

        let ours: Vec<Value> = characters
            .iter()
            .map(|&t| {
                target_affinity(data, v, t).map_or(Value::Null, |a| {
                    json!([a.direct, a.via_parents[0], a.via_parents[1], a.g1, a.total])
                })
            })
            .collect();
        if Value::Array(ours.clone()) != e["targetAffinity"] {
            for (k, t) in characters.iter().enumerate() {
                eq(
                    at(&format!("affinity for character {t}")),
                    ours[k].clone(),
                    &e["targetAffinity"][k],
                );
            }
        }
    }
    bad
}

fn sorted(it: impl Iterator<Item = String>) -> Vec<String> {
    let mut v: Vec<String> = it.collect();
    v.sort();
    v
}

/// The fields of UmaGluer's parsed umamusume the oracle writes, built from ours.
fn uma_json(u: &Uma) -> Value {
    let white: serde_json::Map<String, Value> = u
        .white
        .iter()
        .map(|(k, s)| (k.to_string(), json!(s)))
        .collect();
    json!({
        "traineeId": u.trainee_id,
        "greenStars": u.green_stars,
        "blue": { "type": u.blue.kind.as_str(), "stars": u.blue.stars },
        "pink": { "type": u.pink.kind.as_str(), "stars": u.pink.stars },
        "whiteStars": white,
        "g1Wins": sorted(u.g1_wins.iter().cloned()),
    })
}

fn uma_expected(p: &Value) -> Value {
    json!({
        "traineeId": p["traineeId"],
        "greenStars": p["greenStars"],
        "blue": p["blue"],
        "pink": p["pink"],
        "whiteStars": p["whiteStars"],
        "g1Wins": p["g1Wins"],
    })
}

/// Our filter in UmaGluer's stored shape, to compare normalisation.
fn filter_json(f: &Filter) -> Value {
    json!({
        "id": f.id,
        "name": f.name,
        "active": f.active,
        "conditions": f.conditions.iter().map(condition_json).collect::<Vec<_>>(),
    })
}

fn condition_json(c: &Condition) -> Value {
    match c {
        Condition::Affinity {
            value,
            include_targets,
        } => {
            // JS numbers have no int/float split; write integral values as integers.
            let value = if value.fract() == 0.0 {
                json!(*value as i64)
            } else {
                json!(value)
            };
            json!({ "kind": "affinity", "value": value, "includeTargets": include_targets })
        }
        Condition::Spark(s) => {
            let scope = match s.scope {
                Scope::Total => "total",
                Scope::Veteran => "veteran",
            };
            let mut obj = json!({ "scope": scope, "stars": s.stars });
            let extra = match &s.target {
                SparkTarget::Blue(b) => json!({ "kind": "blue", "spark": b.as_str() }),
                SparkTarget::Pink(p) => json!({ "kind": "pink", "spark": p.as_str() }),
                SparkTarget::White(WhiteKey::Skill(id)) => {
                    json!({ "kind": "skill", "skillId": id })
                }
                SparkTarget::White(WhiteKey::Race(r)) => json!({ "kind": "race", "race": r }),
                SparkTarget::White(WhiteKey::Scenario(id)) => {
                    json!({ "kind": "scenario", "scenarioId": id })
                }
            };
            obj.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            obj
        }
    }
}

fn condition_label(c: &Condition) -> String {
    condition_json(c).to_string()
}

/// "2025-09-16T19:30:58.000Z" → Unix ms, so the two sides compare as numbers.
fn iso_to_ms(v: &Value) -> Value {
    let Some(s) = v.as_str() else {
        return Value::Null;
    };
    let n = |a: usize, b: usize| s[a..b].parse::<i64>().unwrap();
    let (y, m, d) = (n(0, 4), n(5, 7), n(8, 10));
    let (hh, mm, ss, ms) = (n(11, 13), n(14, 16), n(17, 19), n(20, 23));
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let doy = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    json!(((days * 24 + hh) * 60 + mm) * 60_000 + ss * 1000 + ms)
}
