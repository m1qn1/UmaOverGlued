//! The log: printed, kept for the control window, and written to a file the user can send
//! along with a bug report.

use std::collections::VecDeque;
use std::fs::File;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Instant;

/// Lines kept for the control window.
const KEEP: usize = 1000;

pub struct Log {
    pub start: Instant,
    lines: Mutex<VecDeque<String>>,
    file: Mutex<Option<File>>,
    pub path: Option<PathBuf>,
    /// Called after each line (the control window repaints).
    notify: Mutex<Option<Box<dyn Fn() + Send>>>,
}

impl Log {
    /// A log that also writes to `path` (replacing the last run's log).
    pub fn new(path: Option<PathBuf>) -> Self {
        let file = path.as_ref().and_then(|p| {
            if let Some(dir) = p.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            File::create(p).ok()
        });
        Self {
            start: Instant::now(),
            lines: Mutex::new(VecDeque::new()),
            path: path.filter(|_| file.is_some()),
            file: Mutex::new(file),
            notify: Mutex::new(None),
        }
    }

    pub fn on_line(&self, f: impl Fn() + Send + 'static) {
        *self.notify.lock().unwrap() = Some(Box::new(f));
    }

    pub fn line(&self, msg: impl AsRef<str>) {
        let line = format!(
            "[{:8.3}s] {}",
            self.start.elapsed().as_secs_f32(),
            msg.as_ref()
        );
        println!("{line}");
        if let Some(f) = self.file.lock().unwrap().as_mut() {
            let _ = writeln!(f, "{line}");
        }
        {
            let mut lines = self.lines.lock().unwrap();
            if lines.len() == KEEP {
                lines.pop_front();
            }
            lines.push_back(line);
        }
        if let Some(f) = self.notify.lock().unwrap().as_ref() {
            f();
        }
    }

    /// The kept lines, oldest first.
    pub fn lines(&self) -> Vec<String> {
        self.lines.lock().unwrap().iter().cloned().collect()
    }
}
