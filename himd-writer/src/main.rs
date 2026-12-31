//! disc-harbor-himd: the Hi-MD disc writer that Disc Harbor runs.
//!
//! A separate program under the GNU GPL version 2 only, because it is ported
//! from the himd-js library (GPL-2.0-only). Disc Harbor itself (GPL-3.0 or
//! later) only starts this program and talks to it through two small files:
//!
//!   disc-harbor-himd <job.json> <result.json>
//!
//! The job says what to do (write tracks, erase, finish, rename, delete or
//! move tracks, set the groups, copy tracks back to the computer, or ask
//! whether a disc needs finishing). While writing it prints progress lines,
//! "progress <track> <fraction>", on its output. The result file holds the
//! outcome. Nothing else is shared between the two programs.

#![cfg_attr(windows, windows_subsystem = "windows")]

mod crypto;
#[cfg(target_os = "macos")]
mod mac;
mod mounts;
mod mp3;
mod scsi;
mod write;

use std::io::Write as _;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use write::{BatchError, Prepared};

/// What Disc Harbor asks for.
#[derive(Deserialize, Debug)]
#[serde(rename_all = "snake_case")]
enum Action {
    Write,
    Wipe,
    Finish,
    RenameDisc,
    RenameTrack,
    NeedsFinishing,
    /// Rename several tracks (and perhaps the disc) at once.
    RenameMany,
    DeleteTracks,
    MoveTrack,
    SetGroups,
    /// Copy tracks back to the computer.
    Export,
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
    /// Where to move the track to (position in play order).
    #[serde(default)]
    to: usize,
    /// Tracks to delete (positions in play order).
    #[serde(default)]
    positions: Vec<usize>,
    /// The disc's new groups.
    #[serde(default)]
    groups: Vec<write::Group>,
    /// Renaming several tracks: (position, new name); and the disc's new name.
    #[serde(default)]
    names: Vec<(usize, String)>,
    #[serde(default)]
    disc_title: Option<String>,
    /// Tracks to copy back to the computer.
    #[serde(default)]
    exports: Vec<write::Export>,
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
    use mounts::ReadOnly;
    let m = mounts::mount_of(root)?;
    let dev_ro = mounts::dev_read_only(&m.dev);
    // The system's own answer covers anything the details above miss.
    let why = m.read_only(dev_ro).or_else(|| mounts::statvfs_read_only(&m.point).then_some(ReadOnly::Filesystem))?;
    let what = m.describe(dev_ro);
    write::log(&format!("read-only disc: {what} ({})", why.explain()));
    if unsafe { libc::geteuid() } != 0 {
        write::log("  asking to run as root to make it writable");
        return Some(Outcome::NeedsAdmin);
    }
    for note in mounts::kernel_notes(&m.source) {
        write::log(&format!("  kernel: {note}"));
    }
    if why == ReadOnly::Device {
        mounts::set_rw(&m.dev);
    }
    let r = mounts::remount_rw(&m.point);
    let now = mounts::mount_of(root);
    let still = now.as_ref().map_or(true, |n| n.read_only(mounts::dev_read_only(&n.dev)).is_some() || mounts::statvfs_read_only(&n.point));
    match r {
        Ok(()) if !still => {
            write::log("  made it writable");
            None
        }
        r => {
            let e = r.err().unwrap_or_else(|| "it stayed read-only".into());
            write::log(&format!("  couldn't make it writable: {e}"));
            let tip = match why {
                ReadOnly::Device => "Check that the disc's record-protect tab is closed, then unplug the recorder and plug it in again.",
                _ => "Unplug the recorder and plug it in again; if it happens again, the details in Disc Harbor's Hi-MD log help find out why.",
            };
            Some(Outcome::Failed(format!("The Hi-MD disc is read-only: {} ({e}). {tip} [{what}]", why.explain())))
        }
    }
}

fn run(job: Job) -> Outcome {
    if let Some(dir) = job.safety_dir.clone() {
        write::set_safety_dir(dir);
    }
    // Every job is noted, so the log shows how far the writer got.
    if !matches!(job.action, Action::NeedsFinishing) {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        let who = if unsafe { libc::geteuid() } == 0 { ", as root" } else { "" };
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        let who = "";
        write::log(&format!(
            "writer {} started: {:?} of {} track(s) on {}{who}",
            env!("CARGO_PKG_VERSION"),
            job.action,
            job.tracks.len().max(job.positions.len()).max(job.exports.len()).max(job.names.len()),
            job.root.display()
        ));
    }
    // Copying back only reads the disc, so a read-only disc is fine for it.
    #[cfg(target_os = "linux")]
    if !matches!(job.action, Action::NeedsFinishing | Action::Export) {
        if let Some(o) = make_writable(&job.root) {
            return o;
        }
    }
    match job.action {
        Action::NeedsFinishing => Outcome::Answer(write::needs_finishing(&job.root)),
        Action::RenameDisc => plain(write::rename_disc(&job.root, &job.title)),
        Action::RenameTrack => plain(write::rename_track(&job.root, job.pos, &job.title)),
        Action::RenameMany => plain(write::rename_many(&job.root, job.disc_title.as_deref(), &job.names)),
        Action::DeleteTracks => plain(write::delete_tracks(&job.root, &job.positions)),
        Action::MoveTrack => plain(write::move_track(&job.root, job.pos, job.to)),
        Action::SetGroups => plain(write::set_groups(&job.root, &job.groups)),
        Action::Export => {
            let cf = CancelFile { path: job.cancel_file.clone(), last: Default::default(), seen: Default::default() };
            let mut out = std::io::stdout();
            let mut last = (usize::MAX, -1.0f32);
            let mut progress = |i: usize, f: f32| {
                if i != last.0 || f - last.1 >= 0.01 || f >= 1.0 {
                    last = (i, f);
                    let _ = writeln!(out, "progress {i} {f:.3}");
                    let _ = out.flush();
                }
            };
            match write::export_tracks(&job.root, &job.exports, &mut progress, &|i| cf.is(i)) {
                Ok(v) => Outcome::Done(v.into_iter().map(|r| r.err()).collect()),
                Err(e) => Outcome::Failed(e),
            }
        }
        Action::Wipe => batch(write::wipe(&job.root)),
        Action::Finish => batch(write::finish_disc(&job.root)),
        Action::Write => {
            let cf = CancelFile { path: job.cancel_file.clone(), last: Default::default(), seen: Default::default() };
            let mut out = std::io::stdout();
            let mut last = (usize::MAX, -1.0f32);
            let mut progress = |i: usize, f: f32| {
                if i == write::FINISHING {
                    let _ = writeln!(out, "finishing");
                    let _ = out.flush();
                    return;
                }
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
    // macOS: the helper that takes the recorder over for its commands (mac.rs).
    #[cfg(target_os = "macos")]
    if let [flag, location, disk] = args.as_slice() {
        if flag == "--mac-link" {
            std::process::exit(mac::serve_link(location, disk));
        }
    }
    let [job_file, result_file] = args.as_slice() else {
        eprintln!("usage: disc-harbor-himd <job.json> <result.json>");
        std::process::exit(2);
    };
    let job = std::fs::read(job_file).ok().and_then(|b| serde_json::from_slice::<Job>(&b).ok());
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    let safety = job.as_ref().and_then(|j| j.safety_dir.clone());
    #[cfg(target_os = "linux")]
    let root = job.as_ref().map(|j| j.root.clone());
    let outcome = match job {
        Some(job) => run(job),
        None => Outcome::Failed("The Hi-MD writer couldn't read its job.".into()),
    };
    let failed = matches!(outcome, Outcome::Failed(_));
    // Turned read-only part-way (Linux does that when it finds a problem
    // with the filesystem): note the disc's state for working out why.
    #[cfg(target_os = "linux")]
    if serde_json::to_string(&outcome).is_ok_and(|s| s.contains("os error 30")) {
        if let Some(m) = root.as_deref().and_then(mounts::mount_of) {
            write::log(&format!("read-only while writing: {}", m.describe(mounts::dev_read_only(&m.dev))));
            for note in mounts::kernel_notes(&m.source) {
                write::log(&format!("  kernel: {note}"));
            }
        }
    }
    let _ = std::fs::write(result_file, serde_json::to_vec(&outcome).unwrap_or_default());
    // Started as root for the person (pkexec): hand back the log and backups.
    #[cfg(target_os = "linux")]
    if let (Some(uid), Some(dir)) = (mounts::as_root_for(), safety) {
        mounts::give_back(&dir, uid);
    }
    // Started as root for the person (the Mac's administrator prompt): the same.
    #[cfg(target_os = "macos")]
    if let (Some(uid), Some(dir)) = (mac::as_root_for(), safety) {
        mounts::give_back(&dir, uid);
    }
    std::process::exit(if failed { 1 } else { 0 });
}
