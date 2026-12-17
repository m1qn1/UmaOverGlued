//! Reading the user's files: the umadump export, UmaGluer filters and targets, and the Team
//! Trials list. Shared by the `analyze` CLI and the app.

use std::collections::HashSet;
use std::path::Path;

use serde_json::Value;

use crate::{Filter, GameData, Veteran, parse_filters_value, read_umadump, sort_by_acquired};

/// A loaded umadump.
pub struct Dump {
    /// In the game's "Date Acquired, descending" order.
    pub veterans: Vec<Veteran>,
    /// Records that could not be read, with the reason.
    pub skipped: Vec<String>,
}

fn read_json(p: &Path) -> Result<Value, String> {
    let text = std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{}: {e}", p.display()))
}

/// An umadump export (Werseter's `trained_chara_data.json` or rockisch's `data.json`),
/// sorted the way the game lists it.
pub fn load_dump(p: &Path) -> Result<Dump, String> {
    let parsed = read_umadump(&read_json(p)?, GameData::bundled())
        .map_err(|e| format!("{}: {e}", p.display()))?;
    let mut veterans = parsed.veterans;
    sort_by_acquired(&mut veterans);
    Ok(Dump {
        veterans,
        skipped: parsed.skipped,
    })
}

/// UmaGluer filters (the value of its `umagluer.filters` key).
pub fn load_filters(p: &Path) -> Result<Vec<Filter>, String> {
    match read_json(p)? {
        v @ Value::Array(_) => Ok(parse_filters_value(&v)),
        _ => Err(format!(
            "{}: expected a JSON array of filters (UmaGluer's umagluer.filters)",
            p.display()
        )),
    }
}

/// UmaGluer affinity targets (the value of its `umagluer.targets` key): character ids.
pub fn load_targets(p: &Path) -> Result<Vec<i64>, String> {
    let v = read_json(p)?;
    if !v.is_array() {
        return Err(format!(
            "{}: expected a JSON array of character ids (UmaGluer's umagluer.targets)",
            p.display()
        ));
    }
    Ok(crate::parse_targets(&v.to_string()))
}

/// The Team Trials team: a JSON array of `trained_chara_id`.
pub fn load_tt(p: &Path) -> Result<HashSet<i64>, String> {
    serde_json::from_value::<Vec<i64>>(read_json(p)?)
        .map(|ids| ids.into_iter().collect())
        .map_err(|e| {
            format!(
                "{}: expected a JSON array of trained_chara_id: {e}",
                p.display()
            )
        })
}
