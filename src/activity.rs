//! Disc Harbor's activity log: a file recording what the app does (each
//! step of sending, converting, writing, scanning and so on), so problems
//! can be worked out afterwards, even when the app had to be closed.
//!
//! Each line has the time, a level (ERROR, WARN, INFO, DEBUG), where it
//! came from and what happened. Which levels are written is set in
//! Settings. The file is kept small: at 2 MB it's renamed activity.1.log
//! (and the older ones moved along), keeping the newest five, so at most
//! about 10 MB. It's in the settings folder's "logs" folder.
//!
//! Safe to use from any thread. Before `init` (and in tests and
//! screenshots) nothing is written.

use std::io::Write;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

/// How much is written: each level includes the ones above it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Error = 0,
    Warn = 1,
    Info = 2,
    Debug = 3,
}

impl Level {
    pub const ALL: [Level; 4] = [Level::Error, Level::Warn, Level::Info, Level::Debug];

    pub fn from_u8(v: u8) -> Level {
        match v {
            0 => Level::Error,
            1 => Level::Warn,
            3 => Level::Debug,
            _ => Level::Info,
        }
    }

    fn tag(self) -> &'static str {
        match self {
            Level::Error => "ERROR",
            Level::Warn => "WARN ",
            Level::Info => "INFO ",
            Level::Debug => "DEBUG",
        }
    }

    /// What choosing this level in Settings records.
    pub fn label(self) -> &'static str {
        match self {
            Level::Error => "Errors only",
            Level::Warn => "Errors and warnings",
            Level::Info => "Errors, warnings and what happens (usual)",
            Level::Debug => "Everything, step by step (for finding a problem)",
        }
    }
}

/// The size a log file grows to before it's set aside.
const MAX_BYTES: u64 = 2 * 1024 * 1024;
/// How many set-aside files are kept (activity.1.log ... activity.4.log),
/// with the current one making five.
const KEEP_OLD: usize = 4;

struct Logger {
    level: Level,
    dir: PathBuf,
    file: Option<std::fs::File>,
    size: u64,
}

static LOGGER: OnceLock<Mutex<Logger>> = OnceLock::new();

/// Where the activity logs are kept.
pub fn dir() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("DiscHarbor").join("logs"))
}

/// The current log file.
pub fn current_file() -> Option<PathBuf> {
    dir().map(|d| d.join("activity.log"))
}

/// Start writing the log (once, when the app starts), at `level`.
pub fn init(level: Level) {
    let Some(dir) = dir() else { return };
    let _ = std::fs::create_dir_all(&dir);
    let mut l = Logger { level, dir, file: None, size: 0 };
    l.open();
    let _ = LOGGER.set(Mutex::new(l));
    info(
        "Disc Harbor",
        format!(
            "Started Disc Harbor {} on {} ({}); writing {} to this log",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
            std::env::consts::ARCH,
            level.label().to_lowercase()
        ),
    );
}

/// Change what's written (from Settings).
pub fn set_level(level: Level) {
    if let Some(m) = LOGGER.get() {
        let old = m.lock().map(|mut l| std::mem::replace(&mut l.level, level)).ok();
        if old != Some(level) {
            // Said at the level that's always kept, so the change shows.
            log(Level::Error.max(level), "Settings", &format!("The activity log now records: {}", level.label().to_lowercase()));
        }
    }
}

pub fn log(level: Level, source: &str, msg: &str) {
    let Some(m) = LOGGER.get() else { return };
    let Ok(mut l) = m.lock() else { return };
    if level > l.level {
        return;
    }
    let line = format_line(chrono::Local::now(), level, source, msg);
    l.write(&line);
}

/// From the crash handler: like `error`, but never waits for the log (the
/// crash may have happened while writing to it).
pub fn crash(msg: impl AsRef<str>) {
    let Some(m) = LOGGER.get() else { return };
    if let Ok(mut l) = m.try_lock() {
        let line = format_line(chrono::Local::now(), Level::Error, "Crash", msg.as_ref());
        l.write(&line);
    }
}

pub fn error(source: &str, msg: impl AsRef<str>) {
    log(Level::Error, source, msg.as_ref());
}
pub fn warn(source: &str, msg: impl AsRef<str>) {
    log(Level::Warn, source, msg.as_ref());
}
pub fn info(source: &str, msg: impl AsRef<str>) {
    log(Level::Info, source, msg.as_ref());
}
pub fn debug(source: &str, msg: impl AsRef<str>) {
    log(Level::Debug, source, msg.as_ref());
}

/// One log line: "2026-12-27 18:01:02.123 INFO  [Hi-MD] what happened".
/// Messages over several lines carry on indented, so each entry stays together.
fn format_line(at: chrono::DateTime<chrono::Local>, level: Level, source: &str, msg: &str) -> String {
    let stamp = at.format("%Y-%m-%d %H:%M:%S%.3f");
    let mut lines = msg.trim_end().lines();
    let mut out = format!("{stamp} {} [{source}] {}\n", level.tag(), lines.next().unwrap_or(""));
    for more in lines {
        out.push_str("        ");
        out.push_str(more);
        out.push('\n');
    }
    out
}

impl Logger {
    fn path(&self, n: usize) -> PathBuf {
        if n == 0 { self.dir.join("activity.log") } else { self.dir.join(format!("activity.{n}.log")) }
    }

    fn open(&mut self) {
        let p = self.path(0);
        self.file = std::fs::OpenOptions::new().create(true).append(true).open(&p).ok();
        self.size = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
    }

    fn write(&mut self, line: &str) {
        if self.size + line.len() as u64 > MAX_BYTES && self.size > 0 {
            self.rotate();
        }
        if let Some(f) = &mut self.file {
            if f.write_all(line.as_bytes()).is_ok() {
                let _ = f.flush();
                self.size += line.len() as u64;
            }
        }
    }

    /// Set the current file aside as activity.1.log, moving the older ones
    /// along and dropping the oldest.
    fn rotate(&mut self) {
        self.file = None;
        let _ = std::fs::remove_file(self.path(KEEP_OLD));
        for n in (1..KEEP_OLD).rev() {
            let _ = std::fs::rename(self.path(n), self.path(n + 1));
        }
        let _ = std::fs::rename(self.path(0), self.path(1));
        self.open();
    }
}

/// Times a step for the log: "took 1.2 s".
pub struct Timer(std::time::Instant);

impl Timer {
    pub fn start() -> Timer {
        Timer(std::time::Instant::now())
    }

    pub fn elapsed(&self) -> std::time::Duration {
        self.0.elapsed()
    }

    pub fn took(&self) -> String {
        let s = self.0.elapsed().as_secs_f64();
        if s < 10.0 { format!("took {s:.2} s") } else { format!("took {s:.0} s") }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_have_time_level_source_and_message() {
        let at = chrono::Local::now();
        let line = format_line(at, Level::Warn, "Hi-MD", "Waiting for the writer\nsecond line");
        assert!(line.contains(" WARN  [Hi-MD] Waiting for the writer\n"), "{line}");
        assert!(line.ends_with("        second line\n"), "{line}");
        assert!(line.starts_with(&at.format("%Y-%m-%d %H:%M:%S").to_string()));
    }

    #[test]
    fn levels_include_the_ones_above() {
        assert!(Level::Error < Level::Warn && Level::Warn < Level::Info && Level::Info < Level::Debug);
        for l in Level::ALL {
            assert_eq!(Level::from_u8(l as u8), l);
        }
        assert_eq!(Level::from_u8(9), Level::Info);
    }

    #[test]
    fn the_log_is_set_aside_when_it_grows_too_big() {
        let dir = std::env::temp_dir().join(format!("dh-activity-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut l = Logger { level: Level::Debug, dir: dir.clone(), file: None, size: 0 };
        l.open();
        let line = "x".repeat(1000) + "\n";
        // Enough for several files' worth: only the newest five are kept.
        for _ in 0..(MAX_BYTES as usize / line.len() + 1) * 7 {
            l.write(&line);
        }
        let mut names: Vec<String> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
        names.sort();
        assert_eq!(names, ["activity.1.log", "activity.2.log", "activity.3.log", "activity.4.log", "activity.log"]);
        for n in &names {
            let len = std::fs::metadata(dir.join(n)).unwrap().len();
            assert!(len <= MAX_BYTES, "{n} is {len} bytes");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
