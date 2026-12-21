//! What the user set up in the control window, saved between runs as JSON in the
//! platform's config folder (`~/.config/umaoverglued/settings.json`,
//! `%APPDATA%\UmaOverGlued\config\settings.json`).
//!
//! The dump is kept by path (umadump rewrites the same file, and the app reloads it when it
//! changes). Filters and targets are made in the window or imported, and kept in UmaGluer's format.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use uma_core::{Filter, filters_to_value, parse_filters_value};
use uma_platform::FKey;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// The umadump export (`trained_chara_data.json` or `data.json`).
    pub dump: Option<PathBuf>,
    /// UmaGluer filters, as imported (the `umagluer.filters` JSON array). Kept as JSON so
    /// toggling a filter changes only its `active` field.
    pub filters: Value,
    /// UmaGluer affinity targets (`umagluer.targets`): character ids.
    pub targets: Vec<i64>,
    /// `trained_chara_id`s on the Team Trials team (gray boxes).
    pub team_trials: Vec<i64>,
    pub hotkeys: bool,
    /// "F8".
    pub hide_key: String,
    pub debug_key: String,
    /// Debug labels on every cell.
    pub debug_labels: bool,
    /// Say "re-dump" once the dump file is this old (0 = never).
    pub max_dump_age_days: u64,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            dump: None,
            filters: Value::Array(Vec::new()),
            targets: Vec::new(),
            team_trials: Vec::new(),
            hotkeys: true,
            hide_key: "F8".into(),
            debug_key: "F9".into(),
            debug_labels: false,
            max_dump_age_days: 7,
        }
    }
}

impl Settings {
    /// The settings file, or a default if there's none. A broken file is reported and
    /// replaced by defaults (the old file is kept as `.bak`).
    pub fn load(path: &Path) -> (Self, Option<String>) {
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (Self::default(), None),
            Err(e) => return (Self::default(), Some(format!("{}: {e}", path.display()))),
        };
        match serde_json::from_str(&text) {
            Ok(s) => (s, None),
            Err(e) => {
                let _ = std::fs::rename(path, path.with_extension("json.bak"));
                (
                    Self::default(),
                    Some(format!(
                        "{}: {e} (moved aside as .bak, using defaults)",
                        path.display()
                    )),
                )
            }
        }
    }

    /// Writes the settings (to a temporary file first, so a crash can't leave half a file).
    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        let tmp = path.with_extension("json.tmp");
        let text = serde_json::to_string_pretty(self).expect("settings serialize");
        std::fs::write(&tmp, text).map_err(|e| format!("{}: {e}", tmp.display()))?;
        std::fs::rename(&tmp, path).map_err(|e| format!("{}: {e}", path.display()))
    }

    pub fn parsed_filters(&self) -> Vec<Filter> {
        parse_filters_value(&self.filters)
    }

    /// Turns the filter with this id on or off.
    pub fn set_filter_active(&mut self, id: &str, active: bool) {
        if let Value::Array(items) = &mut self.filters {
            for f in items.iter_mut() {
                if f.get("id").and_then(Value::as_str) == Some(id)
                    && let Some(obj) = f.as_object_mut()
                {
                    obj.insert("active".into(), Value::Bool(active));
                }
            }
        }
    }

    /// Adds a filter made in the window, in UmaGluer's format.
    pub fn add_filter(&mut self, f: &Filter) {
        self.filter_items().push(f.to_value());
    }

    pub fn remove_filter(&mut self, id: &str) {
        self.filter_items()
            .retain(|f| f.get("id").and_then(Value::as_str) != Some(id));
    }

    /// Adds imported filters to the ones already here; one with the same id as a filter here
    /// replaces it (re-importing an edited set updates it instead of doubling it). Unreadable
    /// entries are skipped. Returns (added, replaced).
    pub fn merge_filters(&mut self, incoming: &Value) -> (usize, usize) {
        let Value::Array(items) = incoming else {
            return (0, 0);
        };
        let (mut added, mut replaced) = (0, 0);
        let mine = self.filter_items();
        for item in items {
            let Some(f) = parse_filters_value(&Value::Array(vec![item.clone()])).pop() else {
                continue;
            };
            match mine
                .iter_mut()
                .find(|m| m.get("id").and_then(Value::as_str) == Some(f.id.as_str()))
            {
                Some(m) => {
                    *m = item.clone();
                    replaced += 1;
                }
                None => {
                    mine.push(item.clone());
                    added += 1;
                }
            }
        }
        (added, replaced)
    }

    /// The filters as UmaGluer imports them (and this app does): the `umagluer.filters`
    /// JSON array, readable ones only.
    pub fn export_filters(&self) -> String {
        serde_json::to_string_pretty(&filters_to_value(&self.parsed_filters()))
            .expect("filters serialize")
    }

    /// The filters array; anything else stored there (a hand-edited file) is replaced.
    fn filter_items(&mut self) -> &mut Vec<Value> {
        if !self.filters.is_array() {
            self.filters = Value::Array(Vec::new());
        }
        match &mut self.filters {
            Value::Array(items) => items,
            _ => unreachable!(),
        }
    }

    /// The hotkeys to register: (hide, debug), `None` when off or unset.
    pub fn keys(&self) -> (Option<FKey>, Option<FKey>) {
        if !self.hotkeys {
            return (None, None);
        }
        let hide = FKey::parse(&self.hide_key);
        let debug = FKey::parse(&self.debug_key).filter(|k| Some(*k) != hide);
        (hide, debug)
    }
}

/// Where the app keeps its files.
#[derive(Clone)]
pub struct Dirs {
    pub settings: PathBuf,
    /// The log and saved debug frames.
    pub data: PathBuf,
}

impl Dirs {
    pub fn standard() -> Self {
        match directories::ProjectDirs::from("", "", "UmaOverGlued") {
            Some(d) => Self {
                settings: d.config_dir().join("settings.json"),
                data: d.data_dir().to_path_buf(),
            },
            // No home folder: next to the executable's working directory.
            None => Self {
                settings: PathBuf::from("uma_over_glued_settings.json"),
                data: PathBuf::from("uma_over_glued_data"),
            },
        }
    }
}

/// What a JSON file the user picked or dropped holds.
#[derive(Debug, PartialEq)]
pub enum FileKind {
    Dump,
    Filters(Value),
    Targets(Vec<i64>),
    /// A JSON array of `trained_chara_id` (the `--tt` file of earlier versions).
    TeamTrials(Vec<i64>),
}

/// Tells an UmaGluer filters / targets export from a umadump by its shape. Targets and a TT
/// list are both arrays of numbers: character ids are 4 digits (1001…), `trained_chara_id`s
/// are small counters, so ids ≥ 1000 mean targets.
pub fn classify(text: &str) -> Result<FileKind, String> {
    let v: Value = serde_json::from_str(text).map_err(|e| format!("not JSON: {e}"))?;
    match &v {
        Value::Array(items) if items.is_empty() => Err("an empty list: nothing to import".into()),
        Value::Array(items) if items.iter().all(Value::is_object) => {
            if items.iter().any(|i| i.get("conditions").is_some()) {
                if parse_filters_value(&v).is_empty() {
                    return Err("no filter in it could be read".into());
                }
                Ok(FileKind::Filters(v))
            } else {
                Ok(FileKind::Dump)
            }
        }
        Value::Array(items) if items.iter().all(Value::is_i64) => {
            let ids: Vec<i64> = items.iter().filter_map(Value::as_i64).collect();
            if ids.iter().all(|&i| (1000..10000).contains(&i)) {
                Ok(FileKind::Targets(ids))
            } else {
                Ok(FileKind::TeamTrials(ids))
            }
        }
        Value::Object(_) => Ok(FileKind::Dump),
        _ => Err("not a umadump export or an UmaGluer filters / targets list".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_toggles() {
        let dir = std::env::temp_dir().join(format!("uog_settings_{}", std::process::id()));
        let path = dir.join("settings.json");
        let (s, err) = Settings::load(&path);
        assert_eq!((s.clone(), err), (Settings::default(), None));
        let mut s = s;
        s.filters = serde_json::json!([{"id": "a", "name": "A", "active": true,
            "conditions": [{"kind": "blue", "scope": "total", "spark": "speed", "stars": 3}]}]);
        s.set_filter_active("a", false);
        assert!(!s.parsed_filters()[0].active);
        s.save(&path).unwrap();
        assert_eq!(Settings::load(&path).0, s);
        std::fs::write(&path, "{broken").unwrap();
        let (d, err) = Settings::load(&path);
        assert_eq!(d, Settings::default());
        assert!(err.unwrap().contains(".bak"));
        assert!(path.with_extension("json.bak").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn adds_merges_removes_and_exports() {
        let mut s = Settings::default();
        let a = r#"{"id":"a","name":"A","active":true,"conditions":[{"kind":"blue","scope":"total","spark":"speed","stars":3}]}"#;
        let b = r#"{"id":"b","name":"B","active":false,"conditions":[{"kind":"affinity","value":51,"includeTargets":false}]}"#;
        let first: Value = serde_json::from_str(&format!("[{a}]")).unwrap();
        assert_eq!(s.merge_filters(&first), (1, 0));
        let renamed = a.replace(r#""name":"A""#, r#""name":"A2""#);
        let second: Value =
            serde_json::from_str(&format!(r#"[{renamed}, {b}, {{"id":"junk"}}]"#)).unwrap();
        assert_eq!(s.merge_filters(&second), (1, 1));
        let names: Vec<String> = s.parsed_filters().into_iter().map(|f| f.name).collect();
        assert_eq!(names, ["A2", "B"]);

        let mut made = s.parsed_filters()[1].clone();
        made.id = "c".into();
        s.add_filter(&made);
        s.remove_filter("a");
        let exported = s.export_filters();
        assert!(matches!(classify(&exported).unwrap(), FileKind::Filters(_)));
        let back = uma_core::parse_filters(&exported);
        assert_eq!(
            back.iter().map(|f| f.id.as_str()).collect::<Vec<_>>(),
            ["b", "c"]
        );
        assert_eq!(back, s.parsed_filters());
    }

    #[test]
    fn keys_must_differ() {
        let mut s = Settings::default();
        assert_eq!(s.keys(), (FKey::new(8), FKey::new(9)));
        s.debug_key = "F8".into();
        assert_eq!(s.keys(), (FKey::new(8), None));
        s.hotkeys = false;
        assert_eq!(s.keys(), (None, None));
    }

    #[test]
    fn classifies_imports() {
        assert_eq!(
            classify("[1001, 1024]").unwrap(),
            FileKind::Targets(vec![1001, 1024])
        );
        assert_eq!(
            classify("[12, 40]").unwrap(),
            FileKind::TeamTrials(vec![12, 40])
        );
        assert_eq!(classify(r#"{"data": []}"#).unwrap(), FileKind::Dump);
        assert_eq!(classify(r#"[{"card_id": 1}]"#).unwrap(), FileKind::Dump);
        let f = r#"[{"id":"a","name":"A","active":true,"conditions":[{"kind":"blue","scope":"total","spark":"speed","stars":3}]}]"#;
        assert!(matches!(classify(f).unwrap(), FileKind::Filters(_)));
        assert!(classify("[]").is_err());
        assert!(classify("nope").is_err());
    }
}
