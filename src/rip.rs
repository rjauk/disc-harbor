//! Background jobs for the CD ripper: reading a disc (track list,
//! CD-Text, MusicBrainz titles, cover) and ripping the chosen tracks into
//! tagged FLAC or WAV files.

use crate::cd::{self, CdText, Toc};
use crate::library::RipFields;
use crate::lookup::{self, Release};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;

pub enum RipEv {
    /// The disc's track list (and CD-Text) was read.
    Disc(String, Result<(Toc, Option<CdText>), String>),
    /// MusicBrainz is busy; the lookup will be tried again (message to show).
    Waiting(String, String),
    /// MusicBrainz answered (possibly with no matches).
    Releases(String, Result<Vec<Release>, String>),
    /// A release's cover (None = it has none or it couldn't be fetched).
    Cover(String, Option<Vec<u8>>),
    /// (track index in the plan, stage, 0..1 for this track)
    Progress(usize, String, f32),
    /// A track was saved.
    Saved(usize, PathBuf, cd::ReadReport),
    /// The whole rip ended: Ok = finished, Err = stopped by a problem or cancel.
    Done(Result<(), String>),
    Ejected(Result<(), String>),
    /// The CD drives found.
    Drives(Vec<cd::CdDrive>),
    /// How many of the files a rip would write exist already (for the paths with this hash).
    Existing(u64, usize),
}

type Job = Box<dyn FnOnce() + Send>;

/// Everything that talks to a CD drive (finding drives, reading a disc,
/// ripping, ejecting) runs on this one worker, one job after another: a
/// drive that is spinning up can take seconds to answer, and this way the
/// window never waits for it, and two jobs never fight over the drive.
fn on_cd_worker(job: Job) {
    static WORKER: std::sync::OnceLock<Sender<Job>> = std::sync::OnceLock::new();
    let tx = WORKER.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel::<Job>();
        std::thread::Builder::new()
            .name("cd-worker".into())
            .spawn(move || {
                for job in rx {
                    job();
                }
            })
            .expect("start the CD worker");
        tx
    });
    let _ = tx.send(job);
}

/// Find the CD drives (their names come from the drives themselves).
pub fn list_drives(tx: Sender<RipEv>, ctx: eframe::egui::Context) {
    on_cd_worker(Box::new(move || {
        let _ = tx.send(RipEv::Drives(cd::drives()));
        ctx.request_repaint();
    }));
}

/// Count, away from the window, which of `paths` exist already (the rip
/// folder is often on a network drive, where each check takes a moment).
pub fn count_existing(hash: u64, paths: Vec<PathBuf>, tx: Sender<RipEv>, ctx: eframe::egui::Context) {
    std::thread::spawn(move || {
        let n = paths.iter().filter(|p| p.exists()).count();
        let _ = tx.send(RipEv::Existing(hash, n));
        ctx.request_repaint();
    });
}

/// Read the disc in `letter` and, if it has audio, look it up.
pub fn read_disc(letter: String, tx: Sender<RipEv>, ctx: eframe::egui::Context) {
    on_cd_worker(Box::new(move || {
        let disc = cd::read_disc(&letter);
        let toc = disc.as_ref().ok().map(|d| d.0.clone());
        let _ = tx.send(RipEv::Disc(letter.clone(), disc));
        ctx.request_repaint();
        // The lookup needs the internet, not the drive: it goes on its own.
        let Some(toc) = toc else { return };
        std::thread::spawn(move || {
            let id = toc.musicbrainz_id();
            let waiting = |msg: String| {
                let _ = tx.send(RipEv::Waiting(letter.clone(), msg));
                ctx.request_repaint();
            };
            let found = lookup::lookup(&id, &toc.musicbrainz_toc(), toc.audio_tracks().len(), &waiting);
            let first_cover = found.as_ref().ok().and_then(|r| r.iter().find(|r| r.has_cover).map(|r| r.id.clone()));
            let _ = tx.send(RipEv::Releases(letter.clone(), found));
            ctx.request_repaint();
            if let Some(id) = first_cover {
                let _ = tx.send(RipEv::Cover(id.clone(), lookup::fetch_cover(&id)));
                ctx.request_repaint();
            }
        });
    }));
}

pub fn fetch_cover(release_id: String, tx: Sender<RipEv>, ctx: eframe::egui::Context) {
    std::thread::spawn(move || {
        let _ = tx.send(RipEv::Cover(release_id.clone(), lookup::fetch_cover(&release_id)));
        ctx.request_repaint();
    });
}

pub fn eject(letter: String, tx: Sender<RipEv>, ctx: eframe::egui::Context) {
    on_cd_worker(Box::new(move || {
        let _ = tx.send(RipEv::Ejected(cd::eject(&letter)));
        ctx.request_repaint();
    }));
}

/// One track to rip.
#[derive(Clone, Debug)]
pub struct PlanTrack {
    pub start: u32,
    pub sectors: u32,
    pub fields: RipFields,
    pub path: PathBuf,
}

pub struct Plan {
    pub letter: String,
    pub tracks: Vec<PlanTrack>,
    pub flac: bool,
    pub verify: bool,
    pub cover: Option<Vec<u8>>,
    pub cover_file: bool,
    pub eject: bool,
    pub total_tracks: u32,
}

pub fn tags(f: &RipFields, total: u32) -> Vec<(String, String)> {
    let mut t = vec![
        ("TITLE".to_string(), f.title.clone()),
        ("ARTIST".into(), f.artist.clone()),
        ("ALBUM".into(), f.album.clone()),
        ("ALBUMARTIST".into(), f.album_artist.clone()),
        ("TRACKNUMBER".into(), f.track.to_string()),
        ("TRACKTOTAL".into(), total.to_string()),
        ("DATE".into(), f.year.clone()),
    ];
    if f.disc > 0 {
        t.push(("DISCNUMBER".into(), f.disc.to_string()));
    }
    t
}

/// Rip every track in the plan, one after another.
pub fn run(plan: Plan, cancel: Arc<AtomicBool>, tx: Sender<RipEv>, ctx: eframe::egui::Context) {
    on_cd_worker(Box::new(move || {
        let result = (|| -> Result<(), String> {
            let mut cover_saved = false;
            for (i, t) in plan.tracks.iter().enumerate() {
                // Passed on only when it has moved on by 1% or the stage
                // changed, so the window isn't redrawn for every few sectors.
                let mut last: (String, f32) = (String::new(), -1.0);
                let mut progress = |stage: &str, f: f32| {
                    if stage == last.0 && (f - last.1).abs() < 0.01 && f < 1.0 {
                        return;
                    }
                    last = (stage.to_string(), f);
                    let _ = tx.send(RipEv::Progress(i, stage.to_string(), f));
                    ctx.request_repaint();
                };
                progress("Reading", 0.0);
                let is_cancelled = || cancel.load(Ordering::Relaxed);
                let (samples, report) = cd::rip_track(&plan.letter, t.start, t.sectors, plan.verify, &mut progress, &is_cancelled)?;
                progress("Saving", 1.0);
                if let Some(dir) = t.path.parent() {
                    std::fs::create_dir_all(dir).map_err(|e| format!("Couldn't make the folder {} ({e})", dir.display()))?;
                }
                // Written next to the final name first, so a stopped rip
                // never leaves a half-written file with the real name.
                let part = t.path.with_extension("part");
                if plan.flac {
                    let bytes = crate::flacfile::encode(&samples, &tags(&t.fields, plan.total_tracks), plan.cover.as_deref())?;
                    std::fs::write(&part, bytes).map_err(|e| format!("Couldn't save {} ({e})", t.path.display()))?;
                } else {
                    crate::audio::write_wav(&part, &samples).map_err(|e| format!("Couldn't save {} ({e})", t.path.display()))?;
                }
                let _ = std::fs::remove_file(&t.path);
                std::fs::rename(&part, &t.path).map_err(|e| format!("Couldn't save {} ({e})", t.path.display()))?;
                if plan.cover_file && !cover_saved {
                    if let (Some(img), Some(dir)) = (&plan.cover, t.path.parent()) {
                        let name = if img.starts_with(&[0x89, b'P']) { "cover.png" } else { "cover.jpg" };
                        let _ = std::fs::write(dir.join(name), img);
                        cover_saved = true;
                    }
                }
                let _ = tx.send(RipEv::Saved(i, t.path.clone(), report));
                ctx.request_repaint();
            }
            Ok(())
        })();
        let ok = result.is_ok();
        let _ = tx.send(RipEv::Done(result));
        ctx.request_repaint();
        if ok && plan.eject {
            let _ = tx.send(RipEv::Ejected(cd::eject(&plan.letter)));
            ctx.request_repaint();
        }
    }));
}
