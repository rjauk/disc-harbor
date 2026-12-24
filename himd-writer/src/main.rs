//! disc-harbor-himd: the Hi-MD disc writer that Disc Harbor runs.
//!
//! A separate program under the GNU GPL version 2 only, because it is ported
//! from the himd-js library (GPL-2.0-only). Disc Harbor itself (GPL-3.0 or
//! later) only starts this program and talks to it through two small files:
//!
//!   disc-harbor-himd <job.json> <result.json>
//!
//! The job says what to do (write tracks, erase, finish, rename, or ask
//! whether a disc needs finishing). While writing it prints progress lines,
//! "progress <track> <fraction>", on its output. The result file holds the
//! outcome. Nothing else is shared between the two programs.

#![cfg_attr(windows, windows_subsystem = "windows")]

mod crypto;
mod mounts;
mod mp3;
mod scsi;
mod write;

use std::io::Write as _;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use write::{BatchError, Prepared};

/// What Disc Harbor asks for.
#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Action {
    Write,
    Wipe,
    Finish,
    RenameDisc,
    RenameTrack,
    NeedsFinishing,
}

#[derive(Deserialize)]
struct Job {
    action: Action,
    /// The drive the disc is in (e.g. "E:\").
    root: PathBuf,
    /// Where to keep the Hi-MD log and the backups of the disc's track list.
    #[serde(default)]
    safety_dir: Option<PathBuf>,
    #[serde(default)]
    tracks: Vec<Prepared>,
    /// The new name, for renaming.
    #[serde(default)]
    title: String,
    /// Which track to rename (position in play order).
    #[serde(default)]
    pos: usize,
    /// Lists the cancelled tracks (one position per line), written by Disc Harbor.
    #[serde(default)]
    cancel_file: Option<PathBuf>,
}

/// What the writer reports back.
#[derive(Serialize)]
enum Outcome {
    /// Done; for a write, one entry per track (None = written, Some = why not).
    Done(Vec<Option<String>>),
    /// A yes/no answer (does the disc need finishing?).
    Answer(bool),
    /// Windows wants admin rights to talk to the recorder; nothing was changed.
    NeedsAdmin,
    /// Nothing (more) could be done.
    Failed(String),
}

/// Reads the cancel file at most a few times a second.
struct CancelFile {
    path: Option<PathBuf>,
    last: std::cell::Cell<Option<std::time::Instant>>,
    seen: std::cell::RefCell<std::collections::HashSet<usize>>,
}

impl CancelFile {
    fn is(&self, i: usize) -> bool {
        let Some(p) = &self.path else { return false };
        let due = self.last.get().map(|t| t.elapsed() > std::time::Duration::from_millis(250)).unwrap_or(true);
        if due {
            self.last.set(Some(std::time::Instant::now()));
            if let Ok(s) = std::fs::read_to_string(p) {
                self.seen.borrow_mut().extend(s.lines().filter_map(|l| l.trim().parse::<usize>().ok()));
            }
        }
        self.seen.borrow().contains(&i)
    }
}

fn batch(r: Result<(), BatchError>) -> Outcome {
    match r {
        Ok(()) => Outcome::Done(Vec::new()),
        Err(BatchError::NeedsAdmin) => Outcome::NeedsAdmin,
        Err(BatchError::Failed(e)) => Outcome::Failed(e),
    }
}

fn plain(r: Result<(), String>) -> Outcome {
    match r {
        Ok(()) => Outcome::Done(Vec::new()),
        Err(e) => Outcome::Failed(e),
    }
}

/// Linux: a disc mounted read-only can't be written. As root (started through
/// pkexec) ask Linux to make it writable; otherwise ask Disc Harbor to start
/// the writer again that way. None = carry on.
#[cfg(target_os = "linux")]
fn make_writable(root: &std::path::Path) -> Option<Outcome> {
    let m = mounts::mount_of(root).filter(|m| m.ro)?;
    if unsafe { libc::geteuid() } != 0 {
        write::log(&format!("{} is mounted read-only; asking to run as root", m.point.display()));
        return Some(Outcome::NeedsAdmin);
    }
    match mounts::remount_rw(&m.point) {
        Ok(()) => {
            write::log(&format!("{} was mounted read-only; made it writable", m.point.display()));
            None
        }
        Err(e) => {
            write::log(&format!("{} is mounted read-only and remounting failed: {e}", m.point.display()));
            Some(Outcome::Failed(format!(
                "The Hi-MD disc is mounted read-only and Linux wouldn't make it writable ({e}). \
                 If the disc's record-protect tab is open, slide it closed, then plug the recorder in again."
            )))
        }
    }
}

fn run(job: Job) -> Outcome {
    if let Some(dir) = job.safety_dir.clone() {
        write::set_safety_dir(dir);
    }
    #[cfg(target_os = "linux")]
    if !matches!(job.action, Action::NeedsFinishing) {
        if let Some(o) = make_writable(&job.root) {
            return o;
        }
    }
    match job.action {
        Action::NeedsFinishing => Outcome::Answer(write::needs_finishing(&job.root)),
        Action::RenameDisc => plain(write::rename_disc(&job.root, &job.title)),
        Action::RenameTrack => plain(write::rename_track(&job.root, job.pos, &job.title)),
        Action::Wipe => batch(write::wipe(&job.root)),
        Action::Finish => batch(write::finish_disc(&job.root)),
        Action::Write => {
            let cf = CancelFile { path: job.cancel_file.clone(), last: Default::default(), seen: Default::default() };
            let mut out = std::io::stdout();
            let mut last = (usize::MAX, -1.0f32);
            let mut progress = |i: usize, f: f32| {
                // Only when it has moved on a little, to keep the output short.
                if i != last.0 || f - last.1 >= 0.01 || f >= 1.0 {
                    last = (i, f);
                    let _ = writeln!(out, "progress {i} {f:.3}");
                    let _ = out.flush();
                }
            };
            match write::write_batch(&job.root, &job.tracks, &mut progress, &|i| cf.is(i)) {
                Ok(v) => Outcome::Done(v.into_iter().map(|r| r.err()).collect()),
                Err(BatchError::NeedsAdmin) => Outcome::NeedsAdmin,
                Err(BatchError::Failed(e)) => Outcome::Failed(e),
            }
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--version") {
        println!("disc-harbor-himd {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    let [job_file, result_file] = args.as_slice() else {
        eprintln!("usage: disc-harbor-himd <job.json> <result.json>");
        std::process::exit(2);
    };
    let job = std::fs::read(job_file).ok().and_then(|b| serde_json::from_slice::<Job>(&b).ok());
    #[cfg(target_os = "linux")]
    let safety = job.as_ref().and_then(|j| j.safety_dir.clone());
    let outcome = match job {
        Some(job) => run(job),
        None => Outcome::Failed("The Hi-MD writer couldn't read its job.".into()),
    };
    let failed = matches!(outcome, Outcome::Failed(_));
    let _ = std::fs::write(result_file, serde_json::to_vec(&outcome).unwrap_or_default());
    // Started as root for the person (pkexec): hand back the log and backups.
    #[cfg(target_os = "linux")]
    if let (Some(uid), Some(dir)) = (mounts::as_root_for(), safety) {
        mounts::give_back(&dir, uid);
    }
    std::process::exit(if failed { 1 } else { 0 });
}
