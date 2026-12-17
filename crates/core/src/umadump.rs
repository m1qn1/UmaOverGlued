//! Reads veterans from an umadump export (port of UmaGluer's `src/veterans/umadump.ts`).
//!
//! Both forks write the game's own veteran records:
//!   - Werseter/umadump: `trained_chara_data.json` (or a career's `veteran.json`)
//!   - rockisch/umadump: `data.json`
//!
//! They differ only in how sparks are listed: `factor_info_array` vs `factor_id_array`.

use std::fmt;

use serde_json::{Map, Value};

use crate::gamedata::GameData;
use crate::model::{BlueSpark, PinkSpark, TypedSpark, Uma, Veteran, WhiteKey};

/// Green (unique skill) sparks use the card id as the group, e.g. 10010102 = card 100101, 2★.
const MIN_CARD_GROUP: i64 = 100_000;
/// Parent slots in `succession_chara_array`; 11/12 and 21/22 are grandparents.
const PARENT_POSITIONS: [i64; 2] = [10, 20];

#[derive(Debug, Clone, PartialEq)]
pub struct UmadumpResult {
    /// In dump order; use [`crate::sort_by_acquired`] for the game's order.
    pub veterans: Vec<Veteran>,
    /// Records that could not be read, with the reason (same wording as UmaGluer).
    pub skipped: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UmadumpError;

impl fmt::Display for UmadumpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(
            "This file doesn’t look like an umadump veteran export. Choose trained_chara_data.json \
             (Werseter/umadump) or data.json (rockisch/umadump).",
        )
    }
}

impl std::error::Error for UmadumpError {}

pub fn read_umadump(json: &Value, data: &GameData) -> Result<UmadumpResult, UmadumpError> {
    let records = find_veteran_records(json)?;
    let mut result = UmadumpResult {
        veterans: Vec::new(),
        skipped: Vec::new(),
    };

    for (i, raw) in records.iter().enumerate() {
        let name = match raw.get("card_id").and_then(as_int) {
            Some(id) => trainee_name(data, id),
            None => format!("Record {}", i + 1),
        };
        let main = match umamusume(raw, data) {
            Ok(u) => u,
            Err(reason) => {
                result.skipped.push(format!("{name}: {reason}."));
                continue;
            }
        };
        let ancestors: &[Value] = match raw.get("succession_chara_array") {
            Some(Value::Array(a)) => a,
            _ => &[],
        };
        let parents = PARENT_POSITIONS.map(|position| {
            ancestors
                .iter()
                .filter_map(Value::as_object)
                .find(|a| {
                    a.get("position_id")
                        .is_some_and(|p| js_number_eq(p, position))
                })
                .and_then(|p| umamusume(p, data).ok())
        });
        result.veterans.push(Veteran {
            uma: main,
            parents,
            trained_chara_id: raw.get("trained_chara_id").and_then(as_int),
            acquired_at_ms: raw.get("create_time").and_then(acquired_at_ms),
            rank_score: raw.get("rank_score").and_then(as_int),
            is_locked: raw.get("is_locked").and_then(as_int) == Some(1),
        });
    }
    Ok(result)
}

fn umamusume(raw: &Map<String, Value>, data: &GameData) -> Result<Uma, &'static str> {
    let trainee_id = raw
        .get("card_id")
        .and_then(as_int)
        .ok_or("it has no card id")?;
    let factor_ids = factor_ids_of(raw).ok_or("its sparks are missing")?;

    // Every veteran gets a green spark; when the export has none, assume the minimum.
    let mut green = 1u8;
    let mut blue = None;
    let mut pink = None;
    let mut white: Vec<(WhiteKey, u8)> = Vec::new();
    let mut set_white = |key: WhiteKey, stars: u8| {
        // JS Map.set: an existing key keeps its position and takes the new value.
        match white.iter_mut().find(|(k, _)| *k == key) {
            Some(entry) => entry.1 = stars,
            None => white.push((key, stars)),
        }
    };
    for id in factor_ids {
        // Math.floor(id / 100) and JS `%` (sign follows the dividend), as in Rust.
        let group = id.div_euclid(100);
        let stars = id % 100;
        // Unknown star counts and spark kinds the app doesn't track are dropped.
        if !(1..=3).contains(&stars) {
            continue;
        }
        let s = stars as u8;
        if group >= MIN_CARD_GROUP {
            green = s;
        } else if let Some(kind) = BlueSpark::from_group(group) {
            blue = Some(TypedSpark { kind, stars: s });
        } else if let Some(kind) = PinkSpark::from_group(group) {
            pink = Some(TypedSpark { kind, stars: s });
        } else if let Some(&skill_id) = data.skill_by_group.get(&group) {
            set_white(WhiteKey::Skill(skill_id), s);
        } else if let Some(race) = data.race_by_group.get(&group) {
            set_white(WhiteKey::Race(race.clone()), s);
        } else if data.scenario_groups.contains(&group) {
            set_white(WhiteKey::Scenario(group), s);
        }
    }
    let (Some(blue), Some(pink)) = (blue, pink) else {
        return Err("it has no blue or pink spark");
    };

    let mut g1_wins: Vec<String> = Vec::new();
    if let Some(Value::Array(saddles)) = raw.get("win_saddle_id_array") {
        for id in saddles {
            // Map.get(id): only a number equal to a saddle id matches.
            let race = as_int(id).and_then(|id| data.race_by_saddle.get(&id));
            if let Some(race) = race
                && !g1_wins.contains(race)
            {
                g1_wins.push(race.clone());
            }
        }
    }
    Ok(Uma {
        trainee_id,
        green_stars: green,
        blue,
        pink,
        white,
        g1_wins,
    })
}

/// The export is a list of veteran records. Also accepts a single record (Werseter's
/// per-career `veteran.json`) and the raw game response the list comes from.
fn find_veteran_records(json: &Value) -> Result<Vec<&Map<String, Value>>, UmadumpError> {
    let mut list = json;
    if let Some(obj) = list.as_object()
        && let Some(data @ Value::Object(_)) = obj.get("data")
    {
        list = data;
    }
    let candidates: Vec<&Value> = match list {
        Value::Object(obj) => {
            // `obj.trained_chara ?? obj.trained_chara_array ?? (isRecord(obj) ? [obj] : obj)`
            let present = |k: &str| obj.get(k).filter(|v| !v.is_null());
            match present("trained_chara").or_else(|| present("trained_chara_array")) {
                Some(Value::Array(a)) => a.iter().collect(),
                Some(_) => return Err(UmadumpError),
                None if is_veteran_record(list) => vec![list],
                None => return Err(UmadumpError),
            }
        }
        Value::Array(a) => a.iter().collect(),
        _ => return Err(UmadumpError),
    };
    if candidates.is_empty() || !candidates.iter().all(|v| is_veteran_record(v)) {
        return Err(UmadumpError);
    }
    Ok(candidates
        .into_iter()
        .filter_map(Value::as_object)
        .collect())
}

fn is_veteran_record(value: &Value) -> bool {
    value.as_object().is_some_and(|o| {
        o.contains_key("card_id")
            && o.contains_key("succession_chara_array")
            && factor_ids_of(o).is_some()
    })
}

fn factor_ids_of(raw: &Map<String, Value>) -> Option<Vec<i64>> {
    if let Some(Value::Array(ids)) = raw.get("factor_id_array") {
        return Some(ids.iter().filter_map(as_int).collect());
    }
    if let Some(Value::Array(infos)) = raw.get("factor_info_array") {
        return Some(
            infos
                .iter()
                .filter_map(|f| f.as_object()?.get("factor_id").and_then(as_int))
                .collect(),
        );
    }
    None
}

fn trainee_name(data: &GameData, trainee_id: i64) -> String {
    match data.trainees.get(&trainee_id) {
        Some(t) => format!("{} {}", t.name, t.title),
        None => format!("Unknown umamusume #{trainee_id}"),
    }
}

/// `Number.isInteger(value)`: integral JSON numbers, including ones written as `3.0`.
pub(crate) fn as_int(value: &Value) -> Option<i64> {
    if let Some(i) = value.as_i64() {
        return Some(i);
    }
    let f = value.as_f64()?;
    // `as` saturates out-of-range values, which still compare the same way here.
    (f.is_finite() && f.fract() == 0.0).then_some(f as i64)
}

/// `value === n` for a JSON value and an integer.
fn js_number_eq(value: &Value, n: i64) -> bool {
    value.as_f64() == Some(n as f64)
}

/// The record's acquisition time in Unix ms. The game writes "YYYY-MM-DD HH:MM:SS" without a
/// time zone, read as UTC; Unix timestamps (seconds or ms) are accepted too.
///
/// UmaGluer uses `Date.parse`, which also takes legacy non-ISO formats; only ISO-style dates
/// are read here.
pub(crate) fn acquired_at_ms(value: &Value) -> Option<i64> {
    let text = value.as_str().map(str::trim).unwrap_or("");
    let ms = if value.is_number() || (!text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()))
    {
        let n = if value.is_number() {
            value.as_f64()?
        } else {
            text.parse::<f64>().ok()?
        };
        if n.is_nan() || n <= 0.0 {
            return None;
        }
        if n < 1e12 { n * 1000.0 } else { n }
    } else if !text.is_empty() {
        let iso = text.replacen(' ', "T", 1);
        parse_iso_utc(&iso)? as f64
    } else {
        return None;
    };
    // new Date(ms) truncates to whole ms.
    ms.is_finite().then(|| ms.trunc() as i64)
}

/// `YYYY-MM-DDTHH:MM[:SS[.fff]]` with an optional `Z` or `±HH:MM`/`±HHMM` (UTC when absent).
fn parse_iso_utc(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    let num = |from: usize, len: usize| -> Option<i64> {
        let part = s.get(from..from + len)?;
        part.bytes()
            .all(|c| c.is_ascii_digit())
            .then(|| part.parse().ok())?
    };
    let (year, month, day) = (num(0, 4)?, num(5, 2)?, num(8, 2)?);
    if b.get(4) != Some(&b'-') || b.get(7) != Some(&b'-') || b.get(10) != Some(&b'T') {
        return None;
    }
    let (hour, minute) = (num(11, 2)?, num(14, 2)?);
    if b.get(13) != Some(&b':') {
        return None;
    }
    let mut i = 16;
    let mut second = 0;
    let mut millis = 0;
    if b.get(i) == Some(&b':') {
        second = num(i + 1, 2)?;
        i += 3;
        if b.get(i) == Some(&b'.') {
            let start = i + 1;
            let mut end = start;
            while b.get(end).is_some_and(u8::is_ascii_digit) {
                end += 1;
            }
            if end == start {
                return None;
            }
            let digits = &s[start..end];
            millis = format!("{:0<3}", &digits[..digits.len().min(3)])
                .parse()
                .ok()?;
            i = end;
        }
    }
    let offset_min = match &s[i..] {
        "" | "Z" | "z" => 0,
        rest => {
            let sign = match rest.as_bytes()[0] {
                b'+' => 1,
                b'-' => -1,
                _ => return None,
            };
            let digits: String = rest[1..].chars().filter(|c| *c != ':').collect();
            if digits.len() != 4 || !digits.bytes().all(|c| c.is_ascii_digit()) {
                return None;
            }
            sign * (digits[..2].parse::<i64>().ok()? * 60 + digits[2..].parse::<i64>().ok()?)
        }
    };
    if !(1..=12).contains(&month)
        || day < 1
        || day > days_in_month(year, month)
        || hour > 24
        || minute > 59
        || second > 59
    {
        return None;
    }
    if hour == 24 && (minute, second, millis) != (0, 0, 0) {
        return None;
    }
    let days = days_from_civil(year, month, day);
    Some(((days * 24 + hour) * 60 + minute - offset_min) * 60_000 + second * 1000 + millis)
}

fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        2 if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Days since 1970-01-01 (Howard Hinnant's algorithm).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn acquired_at_reads_game_format_as_utc() {
        // 2024-06-20T12:34:56Z
        assert_eq!(
            acquired_at_ms(&json!("2024-06-20 12:34:56")),
            Some(1_718_886_896_000)
        );
        assert_eq!(
            acquired_at_ms(&json!("2024-06-20T12:34:56Z")),
            Some(1_718_886_896_000)
        );
        assert_eq!(
            acquired_at_ms(&json!("2024-06-20T14:34:56+02:00")),
            Some(1_718_886_896_000)
        );
        assert_eq!(
            acquired_at_ms(&json!(1_718_886_896)),
            Some(1_718_886_896_000)
        );
        assert_eq!(
            acquired_at_ms(&json!("1718886896000")),
            Some(1_718_886_896_000)
        );
        assert_eq!(acquired_at_ms(&json!(0)), None);
        assert_eq!(acquired_at_ms(&json!("")), None);
        assert_eq!(acquired_at_ms(&json!("yesterday")), None);
        assert_eq!(acquired_at_ms(&json!("2024-02-30 00:00:00")), None);
    }

    #[test]
    fn integers_follow_number_is_integer() {
        assert_eq!(as_int(&json!(3)), Some(3));
        assert_eq!(as_int(&json!(3.0)), Some(3));
        assert_eq!(as_int(&json!(3.5)), None);
        assert_eq!(as_int(&json!("3")), None);
    }
}
