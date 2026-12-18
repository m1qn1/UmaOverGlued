//! The user's files (dump, filters, targets, TT team): loading them into what the overlay
//! needs, and noticing when they change so a fresh dump or new filters apply without a
//! restart.

use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

use uma_core::inputs::{load_dump, load_filters, load_targets, load_tt};
use uma_core::{GameData, TargetContext};
use uma_vision::scene::{Mark, marks};

#[derive(Debug, Clone)]
pub struct Paths {
    pub dump: PathBuf,
    pub filters: Option<PathBuf>,
    pub targets: Option<PathBuf>,
    pub tt: Option<PathBuf>,
}

impl Paths {
    fn all(&self) -> Vec<&PathBuf> {
        std::iter::once(&self.dump)
            .chain(&self.filters)
            .chain(&self.targets)
            .chain(&self.tt)
            .collect()
    }
}

/// Everything the overlay needs from the files, indexed like the dump in the game's
/// "Date Acquired, descending" order.
pub struct Loaded {
    pub marks: Vec<Option<Mark>>,
    pub scores: Vec<Option<i64>>,
    /// Dump records that couldn't be read, with the reason.
    pub skipped: Vec<String>,
    pub any_active_filter: bool,
    /// When the dump file was written: when the dump was taken.
    pub dump_written: Option<SystemTime>,
}

impl Loaded {
    pub fn load(p: &Paths) -> Result<Self, String> {
        let dump = load_dump(&p.dump)?;
        let filters = p
            .filters
            .as_deref()
            .map(load_filters)
            .transpose()?
            .unwrap_or_default();
        let targets = p
            .targets
            .as_deref()
            .map(load_targets)
            .transpose()?
            .unwrap_or_default();
        let tt =
            p.tt.as_deref()
                .map(load_tt)
                .transpose()?
                .unwrap_or_default();
        let ctx = TargetContext {
            data: GameData::bundled(),
            targets: &targets,
        };
        Ok(Self {
            marks: marks(&dump.veterans, &filters, &ctx, &tt),
            scores: dump.veterans.iter().map(|v| v.rank_score).collect(),
            skipped: dump.skipped,
            any_active_filter: filters.iter().any(|f| f.active),
            dump_written: std::fs::metadata(&p.dump).and_then(|m| m.modified()).ok(),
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

/// Notices changes to the input files. A change counts once the files have stayed the same
/// for one more check, so a file that's still being written isn't read half-done.
pub struct Watcher {
    stamps: Vec<Stamp>,
    pending: Option<Vec<Stamp>>,
    next_check: Instant,
}

impl Watcher {
    pub fn new(p: &Paths) -> Self {
        Self {
            stamps: p.all().into_iter().map(stamp).collect(),
            pending: None,
            next_check: Instant::now() + CHECK_EVERY,
        }
    }

    /// Whether the files changed and have settled: time to reload.
    pub fn changed(&mut self, p: &Paths) -> bool {
        if Instant::now() < self.next_check {
            return false;
        }
        self.next_check = Instant::now() + CHECK_EVERY;
        let now: Vec<Stamp> = p.all().into_iter().map(stamp).collect();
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
        let p = Paths {
            dump: dump.clone(),
            filters: None,
            targets: None,
            tt: None,
        };
        let mut w = Watcher::new(&p);
        let check = |w: &mut Watcher| {
            w.next_check = Instant::now();
            w.changed(&p)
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
