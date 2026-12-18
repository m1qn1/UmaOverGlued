//! The user's inputs (dump, filters, targets, TT team): loading them into what the overlay
//! needs, and noticing when the dump file changes so a fresh dump applies without a
//! restart.

use std::collections::HashSet;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

use serde_json::Value;
use uma_core::inputs::load_dump;
use uma_core::{GameData, TargetContext, parse_filters_value};
use uma_vision::scene::{Mark, marks};

use crate::settings::Settings;

/// What the overlay works from: the settings' inputs.
#[derive(Debug, Clone, PartialEq)]
pub struct Inputs {
    pub dump: Option<PathBuf>,
    pub filters: Value,
    pub targets: Vec<i64>,
    pub tt: HashSet<i64>,
}

impl Inputs {
    pub fn of(s: &Settings) -> Self {
        Self {
            dump: s.dump.clone(),
            filters: s.filters.clone(),
            targets: s.targets.clone(),
            tt: s.team_trials.iter().copied().collect(),
        }
    }
}

/// One dump veteran, for the control window's list.
#[derive(Debug, Clone)]
pub struct VetRow {
    pub trained_chara_id: Option<i64>,
    pub score: Option<i64>,
    /// "Special Week", or the card id when the card isn't known.
    pub name: String,
    /// The outfit ("[Special Dreamer]").
    pub title: String,
    /// "2024-06-20".
    pub acquired: String,
    pub mark: Option<Mark>,
}

/// Everything the overlay needs from the inputs, indexed like the dump in the game's
/// "Date Acquired, descending" order.
pub struct Loaded {
    pub marks: Vec<Option<Mark>>,
    pub scores: Vec<Option<i64>>,
    pub rows: Vec<VetRow>,
    /// Dump records that couldn't be read, with the reason.
    pub skipped: Vec<String>,
    pub any_active_filter: bool,
    /// When the dump file was written: when the dump was taken.
    pub dump_written: Option<SystemTime>,
}

impl Loaded {
    /// Fails when there's no dump or it can't be read.
    pub fn load(i: &Inputs) -> Result<Self, String> {
        let path = i.dump.as_ref().ok_or("no umadump imported yet")?;
        let dump = load_dump(path)?;
        let filters = parse_filters_value(&i.filters);
        let data = GameData::bundled();
        let ctx = TargetContext {
            data,
            targets: &i.targets,
        };
        let marks = marks(&dump.veterans, &filters, &ctx, &i.tt);
        let rows = dump
            .veterans
            .iter()
            .zip(&marks)
            .map(|(v, &mark)| {
                let card = data.trainees.get(&v.uma.trainee_id);
                VetRow {
                    trained_chara_id: v.trained_chara_id,
                    score: v.rank_score,
                    name: card
                        .map_or_else(|| format!("card {}", v.uma.trainee_id), |t| t.name.clone()),
                    title: card.map_or_else(String::new, |t| t.title.clone()),
                    acquired: v.acquired_at_ms.map_or_else(String::new, date),
                    mark,
                }
            })
            .collect();
        Ok(Self {
            marks,
            scores: dump.veterans.iter().map(|v| v.rank_score).collect(),
            rows,
            skipped: dump.skipped,
            any_active_filter: filters.iter().any(|f| f.active),
            dump_written: std::fs::metadata(path).and_then(|m| m.modified()).ok(),
        })
    }

    pub fn count(&self, m: Mark) -> usize {
        self.marks.iter().filter(|x| **x == Some(m)).count()
    }

    /// How long ago the dump was taken.
    pub fn dump_age(&self) -> Option<Duration> {
        SystemTime::now().duration_since(self.dump_written?).ok()
    }

    /// One line for the log.
    pub fn describe(&self) -> String {
        let age = self
            .dump_age()
            .map_or(String::new(), |a| format!(" (taken {} ago)", human(a)));
        format!(
            "dump: {} veterans{age}, {} transfer candidates, {} on the TT team",
            self.scores.len(),
            self.count(Mark::Transfer),
            self.count(Mark::TeamTrials),
        )
    }
}

/// Unix ms → "2024-06-20" (UTC, like the dump's `create_time`).
fn date(ms: i64) -> String {
    // Howard Hinnant's civil_from_days.
    let z = ms.div_euclid(86_400_000) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

/// "3 d 4 h", "5 h 12 min", "40 s".
pub fn human(d: Duration) -> String {
    let s = d.as_secs();
    match s {
        0..60 => format!("{s} s"),
        60..3600 => format!("{} min", s / 60),
        3600..86400 => format!("{} h {} min", s / 3600, s % 3600 / 60),
        _ => format!("{} d {} h", s / 86400, s % 86400 / 3600),
    }
}

/// A file's identity for change detection: modification time and size (`None` if missing).
type Stamp = Option<(SystemTime, u64)>;

fn stamp(p: &PathBuf) -> Stamp {
    let m = std::fs::metadata(p).ok()?;
    Some((m.modified().ok()?, m.len()))
}

/// How often the files are checked.
const CHECK_EVERY: Duration = Duration::from_secs(1);

/// Notices changes to the dump file. A change counts once the file has stayed the same for
/// one more check, so a file that's still being written isn't read half-done.
pub struct Watcher {
    stamps: Stamp,
    pending: Option<Stamp>,
    next_check: Instant,
}

impl Watcher {
    pub fn new(dump: Option<&PathBuf>) -> Self {
        Self {
            stamps: dump.and_then(stamp),
            pending: None,
            next_check: Instant::now() + CHECK_EVERY,
        }
    }

    /// Whether the file changed and has settled: time to reload.
    pub fn changed(&mut self, dump: Option<&PathBuf>) -> bool {
        if Instant::now() < self.next_check {
            return false;
        }
        self.next_check = Instant::now() + CHECK_EVERY;
        let now = dump.and_then(stamp);
        if now == self.stamps {
            self.pending = None;
            return false;
        }
        if self.pending.as_ref() == Some(&now) {
            self.stamps = now;
            self.pending = None;
            return true;
        }
        self.pending = Some(now);
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        assert_eq!(date(0), "1970-01-01");
        // 2024-06-20 12:34:56 UTC
        assert_eq!(date(1_718_886_896_000), "2024-06-20");
        assert_eq!(date(951_782_400_000), "2000-02-29");
    }

    #[test]
    fn human_durations() {
        assert_eq!(human(Duration::from_secs(40)), "40 s");
        assert_eq!(human(Duration::from_secs(150)), "2 min");
        assert_eq!(human(Duration::from_secs(3 * 3600 + 120)), "3 h 2 min");
        assert_eq!(human(Duration::from_secs(2 * 86400 + 5 * 3600)), "2 d 5 h");
    }

    #[test]
    fn watcher_waits_for_the_file_to_settle() {
        let dir = std::env::temp_dir().join(format!("uog_watch_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let dump = dir.join("dump.json");
        std::fs::write(&dump, "[]").unwrap();
        let mut w = Watcher::new(Some(&dump));
        let check = |w: &mut Watcher| {
            w.next_check = Instant::now();
            w.changed(Some(&dump))
        };
        assert!(!check(&mut w), "nothing changed");
        std::fs::write(&dump, "[1, 2]").unwrap();
        assert!(!check(&mut w), "changed, not settled yet");
        assert!(check(&mut w), "settled");
        assert!(!check(&mut w), "reported once");
        std::fs::remove_file(&dump).unwrap();
        assert!(!check(&mut w));
        assert!(check(&mut w), "a deleted file is a change too");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
