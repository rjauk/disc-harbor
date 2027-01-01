//! Writing to Hi-MD discs, through Disc Harbor's Hi-MD writer.
//!
//! The writer itself is a separate program, disc-harbor-himd (in the
//! himd-writer folder of the source), shipped next to Disc Harbor. It's
//! ported from the himd-js library, which is licensed under the GPL version 2
//! only, so it keeps that licence and stays its own program: Disc Harbor
//! (GPL-3.0 or later) only starts it with a job file and reads back a result
//! file and progress lines. See LICENSES.md.
//!
//! This side turns music into the disc's audio formats (decoding, and the
//! atracdenc encoder for ATRAC), and hands the writer the finished audio.

use crate::activity;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// `progress(FINISHING, 0.0)`: every track is written and the writer is
/// finishing the disc (saving the track list, the recorder saving everything
/// to the disc, then signing it), which can take half a minute.
pub const FINISHING: usize = usize::MAX;

/// The writer's program file, next to Disc Harbor's own.
pub const HELPER_FILE: &str = if cfg!(target_os = "windows") { "disc-harbor-himd.exe" } else { "disc-harbor-himd" };

/// Where the writer is, when it's there.
pub fn helper_path() -> Option<PathBuf> {
    static FOUND: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    FOUND
        .get_or_init(|| {
            let exe = std::env::current_exe().ok()?;
            let p = exe.parent()?.join(HELPER_FILE);
            p.is_file().then_some(p)
        })
        .clone()
}

/// Hi-MD writing is available (the writer program is installed alongside).
pub fn available() -> bool {
    helper_path().is_some()
}

const MISSING: &str = "Disc Harbor's Hi-MD writer (disc-harbor-himd) isn't in the program's folder. Download Disc Harbor again and keep all its files together.";

/// The formats Disc Harbor can write to Hi-MD.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum HimdMode {
    /// Uncompressed CD quality.
    Pcm,
    /// ATRAC3plus at 352 kbps.
    Atrac3Plus352,
    /// ATRAC3 at 132 kbps.
    Lp2,
    /// ATRAC3 at 66 kbps.
    Lp4,
    /// MP3 files exactly as they are (Hi-MD recorders play MP3).
    Mp3,
}

impl HimdMode {
    pub const ALL: [HimdMode; 5] = [HimdMode::Pcm, HimdMode::Atrac3Plus352, HimdMode::Lp2, HimdMode::Lp4, HimdMode::Mp3];

    pub fn short(self) -> &'static str {
        match self {
            HimdMode::Pcm => "PCM",
            HimdMode::Atrac3Plus352 => "ATRAC3plus 352",
            HimdMode::Lp2 => "LP2",
            HimdMode::Lp4 => "LP4",
            HimdMode::Mp3 => "MP3 as is",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            HimdMode::Pcm => "PCM (lossless, CD quality)",
            HimdMode::Atrac3Plus352 => "ATRAC3plus 352 kbps",
            HimdMode::Lp2 => "LP2 (ATRAC3 132 kbps)",
            HimdMode::Lp4 => "LP4 (ATRAC3 66 kbps)",
            HimdMode::Mp3 => "MP3 as is (no conversion)",
        }
    }
    pub fn note(self) -> &'static str {
        match self {
            HimdMode::Pcm => "Lossless, about 94 min per 1 GB disc",
            HimdMode::Atrac3Plus352 => "Near-CD, about 6.5 h per 1 GB disc",
            HimdMode::Lp2 => "About 17 h per 1 GB disc",
            HimdMode::Lp4 => "About 34 h per 1 GB disc",
            HimdMode::Mp3 => "MP3 files go on exactly as they are: nothing lost",
        }
    }
    /// Bytes of disc per second of music (for estimates; MP3: at 320 kbps,
    /// the most an MP3 uses; the files' own sizes are used where known).
    pub fn bytes_per_sec(self) -> f64 {
        match self {
            HimdMode::Pcm => 176_400.0,
            HimdMode::Atrac3Plus352 => 44_100.0,
            HimdMode::Lp2 => 16_538.0,
            HimdMode::Lp4 => 8_269.0,
            HimdMode::Mp3 => 40_000.0,
        }
    }
    pub fn needs_encoder(self) -> bool {
        !matches!(self, HimdMode::Pcm | HimdMode::Mp3)
    }
    /// Can this format be written on this computer? MP3s only need the
    /// disc's files (they aren't signed), so they work everywhere; the
    /// others need the recorder's signing commands, which Disc Harbor sends
    /// on Windows and Linux, and on a Mac only with the Direct USB
    /// experiment switched on (macOS 26 doesn't allow it).
    pub fn writable_here(self) -> bool {
        self == HimdMode::Mp3 || cfg!(any(target_os = "windows", target_os = "linux")) || (cfg!(target_os = "macos") && mac_direct_usb())
    }
    /// The format to start with: PCM where it can be written, otherwise MP3.
    pub fn first_choice() -> HimdMode {
        if HimdMode::Pcm.writable_here() { HimdMode::Pcm } else { HimdMode::Mp3 }
    }
}

static MAC_DIRECT_USB: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The Mac "Direct USB" experiment (Settings): whether PCM and the ATRAC
/// formats are offered for Hi-MD discs on a Mac.
pub fn mac_direct_usb() -> bool {
    MAC_DIRECT_USB.load(std::sync::atomic::Ordering::Relaxed)
}

pub fn set_mac_direct_usb(on: bool) {
    MAC_DIRECT_USB.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// Can this file go onto a Hi-MD disc as it is (an MP3)?
pub fn is_mp3(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("mp3"))
}

/// The kind of audio in a prepared track (as the writer names it).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Pcm,
    Atrac3plus,
    Atrac3,
    /// An MP3 file as it is (the writer finds its frames).
    Mp3,
}

/// A track ready to go onto the disc: audio already in the disc's format.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Prepared {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub format: Format,
    /// Bytes per audio frame.
    pub frame_size: usize,
    /// The raw frames (PCM: 16-bit big-endian stereo), in a temporary file.
    pub data_file: PathBuf,
}

const LOG: &str = "Hi-MD";

/// Turn a music file into audio for the disc. `step` is told what's
/// happening ("Reading the music file", "Encoding to LP4").
/// `reading(fraction)` is told how far reading the file has got.
pub fn prepare(path: &Path, mode: HimdMode, title: &str, artist: &str, album: &str, encoder: &str, step: &mut dyn FnMut(&str), reading: &mut dyn FnMut(f32)) -> Result<Prepared, String> {
    let r = prepare_inner(path, mode, title, artist, album, encoder, step, reading);
    if let Err(e) = &r {
        activity::error(LOG, format!("Couldn't prepare \"{title}\" ({}): {e}", path.display()));
    }
    r
}

#[allow(clippy::too_many_arguments)]
fn prepare_inner(path: &Path, mode: HimdMode, title: &str, artist: &str, album: &str, encoder: &str, step: &mut dyn FnMut(&str), reading: &mut dyn FnMut(f32)) -> Result<Prepared, String> {
    let size_mb = std::fs::metadata(path).map(|m| format!("{:.1} MB", m.len() as f64 / 1_048_576.0)).unwrap_or_else(|e| format!("can't see the file: {e}"));
    activity::info(LOG, format!("Preparing \"{title}\" in {}: {} ({size_mb})", mode.short(), path.display()));
    if mode == HimdMode::Mp3 {
        // A copy of the file as it is (the copy is removed after writing).
        if !is_mp3(path) {
            return Err("Not an MP3 file, so it can't go on as it is: choose PCM or an ATRAC format for it".into());
        }
        step("Reading the MP3 file");
        let timer = activity::Timer::start();
        let dir = std::env::temp_dir().join("disc-harbor");
        let _ = std::fs::create_dir_all(&dir);
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let data_file = dir.join(format!("himd-{stamp}.mp3"));
        let bytes = crate::audio::read_whole_with(path, &mut |done, size| {
            if let Some(s) = size.filter(|s| *s > 0) {
                reading((done as f64 / s as f64).min(1.0) as f32);
            }
        })
        .map_err(|e| format!("Couldn't read the MP3 file: {e}"))?;
        std::fs::write(&data_file, bytes).map_err(|e| format!("Couldn't write a temporary file: {e}"))?;
        activity::info(LOG, format!("Copied the MP3 ({})", timer.took()));
        return Ok(Prepared { title: title.to_string(), artist: artist.to_string(), album: album.to_string(), format: Format::Mp3, frame_size: 0, data_file });
    }
    step("Reading the music file");
    let timer = activity::Timer::start();
    let pcm = crate::audio::decode_to_cd_pcm_with(path, reading)?;
    activity::info(LOG, format!("Read {:.1} s of music ({})", pcm.len() as f64 / 2.0 / 44100.0, timer.took()));
    if mode != HimdMode::Pcm {
        step(&format!("Encoding to {}", mode.short()));
    }
    let (format, frame_size, data) = match mode {
        HimdMode::Pcm => {
            let mut b = Vec::with_capacity(pcm.len() * 2);
            for s in &pcm {
                b.extend_from_slice(&s.to_be_bytes());
            }
            (Format::Pcm, 64, b)
        }
        HimdMode::Atrac3Plus352 => {
            let e = crate::encoder::encode_pcm_codec(&pcm, "atrac3plus", encoder)?;
            if e.codec != 1 {
                return Err("The encoder didn't produce ATRAC3plus".into());
            }
            (Format::Atrac3plus, e.frame_size, e.data)
        }
        HimdMode::Mp3 => unreachable!("handled above"),
        HimdMode::Lp2 | HimdMode::Lp4 => {
            let codec = if mode == HimdMode::Lp2 { "atrac3" } else { "atrac3_lp4" };
            let e = crate::encoder::encode_pcm_codec(&pcm, codec, encoder)?;
            if e.codec != 0 {
                return Err("The encoder didn't produce ATRAC3".into());
            }
            (Format::Atrac3, e.frame_size, e.data)
        }
    };
    stage(format, frame_size, data, title, artist, album)
}

/// Gapless albums: tracks that follow on in an album, encoded as one piece
/// and cut apart at the nearest frames (see `encoder::encode_album`), so the
/// music runs on without a gap. PCM needs none of this: its frames are tiny.
/// Each track is (file, title, artist, album). `reading(i)` is told as track
/// `i` is read.
pub fn prepare_album(tracks: &[(PathBuf, String, String, String)], mode: HimdMode, encoder: &str, reading: &mut dyn FnMut(usize)) -> Result<Vec<Prepared>, String> {
    let (codec, format, want) = match mode {
        HimdMode::Pcm | HimdMode::Mp3 => return tracks.iter().map(|(p, t, ar, al)| prepare(p, mode, t, ar, al, encoder, &mut |_| {}, &mut |_| {})).collect(),
        HimdMode::Atrac3Plus352 => ("atrac3plus", Format::Atrac3plus, 1),
        HimdMode::Lp2 => ("atrac3", Format::Atrac3, 0),
        HimdMode::Lp4 => ("atrac3_lp4", Format::Atrac3, 0),
    };
    let paths: Vec<PathBuf> = tracks.iter().map(|t| t.0.clone()).collect();
    activity::info(LOG, format!("Preparing {} tracks as one gapless piece in {}, starting with {}", tracks.len(), mode.short(), paths[0].display()));
    let timer = activity::Timer::start();
    let album = crate::encoder::encode_album(&paths, codec, encoder, &mut |i| {
        activity::debug(LOG, format!("Reading track {} of the gapless piece: {}", i + 1, paths[i].display()));
        reading(i)
    })
    .inspect_err(|e| activity::error(LOG, format!("Couldn't prepare the gapless tracks: {e}")))?;
    activity::info(LOG, format!("Prepared the gapless tracks ({})", timer.took()));
    if album.codec != want {
        return Err(format!("The encoder didn't produce {}", mode.short()));
    }
    let mut out = Vec::with_capacity(tracks.len());
    for ((_, title, artist, alb), data) in tracks.iter().zip(album.tracks) {
        match stage(format, album.frame_size, data, title, artist, alb) {
            Ok(p) => out.push(p),
            Err(e) => {
                for p in &out {
                    let _ = std::fs::remove_file(&p.data_file);
                }
                return Err(e);
            }
        }
    }
    Ok(out)
}

/// Put a track's frames in a temporary file for the writer.
fn stage(format: Format, frame_size: usize, data: Vec<u8>, title: &str, artist: &str, album: &str) -> Result<Prepared, String> {
    if frame_size == 0 || data.len() < frame_size {
        return Err("The track is too short".into());
    }
    let dir = std::env::temp_dir().join("disc-harbor");
    let _ = std::fs::create_dir_all(&dir);
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let data_file = dir.join(format!("himd-{stamp}.bin"));
    std::fs::write(&data_file, &data).map_err(|e| format!("Couldn't write a temporary file: {e}"))?;
    Ok(Prepared { title: title.to_string(), artist: artist.to_string(), album: album.to_string(), format, frame_size, data_file })
}

/// How a job went, when nothing was written (or nothing more could be).
pub enum BatchError {
    /// Nothing was changed; Windows wants admin rights for the recorder's commands.
    NeedsAdmin,
    Failed(String),
}

// ---------------------------------------------------------------------------
// Talking to the writer: a job file in, a result file and progress lines out.

#[derive(Serialize, Clone, Copy, Debug)]
#[serde(rename_all = "snake_case")]
enum Action {
    Write,
    Wipe,
    Finish,
    RenameDisc,
    RenameTrack,
    NeedsFinishing,
    RenameMany,
    DeleteTracks,
    MoveTrack,
    SetGroups,
    Export,
}

/// A group of tracks on a Hi-MD disc: first and last track (positions in
/// the disc's play order, inclusive) and its name.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Group {
    pub first: usize,
    pub last: usize,
    pub title: String,
}

/// A track to copy back to the computer, and the file to make.
#[derive(Serialize, Clone, Debug)]
pub struct Export {
    pub pos: usize,
    pub file: PathBuf,
}

#[derive(Serialize, Clone)]
struct Job<'a> {
    action: Action,
    root: &'a Path,
    safety_dir: Option<PathBuf>,
    tracks: &'a [Prepared],
    title: &'a str,
    pos: usize,
    to: usize,
    positions: &'a [usize],
    groups: &'a [Group],
    names: &'a [(usize, String)],
    disc_title: Option<&'a str>,
    exports: &'a [Export],
    cancel_file: Option<PathBuf>,
}

impl<'a> Job<'a> {
    fn new(action: Action, root: &'a Path) -> Self {
        Job {
            action,
            root,
            safety_dir: safety_dir(),
            tracks: &[],
            title: "",
            pos: 0,
            to: 0,
            positions: &[],
            groups: &[],
            names: &[],
            disc_title: None,
            exports: &[],
            cancel_file: None,
        }
    }
}

#[derive(Deserialize)]
enum Outcome {
    Done(Vec<Option<String>>),
    Answer(bool),
    NeedsAdmin,
    Failed(String),
}

/// Temporary files for one run of the writer.
struct Files {
    job: PathBuf,
    result: PathBuf,
    cancel: PathBuf,
}

impl Files {
    fn new() -> Files {
        let dir = std::env::temp_dir().join("disc-harbor");
        let _ = std::fs::create_dir_all(&dir);
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        Files {
            job: dir.join(format!("himd-job-{stamp}.json")),
            result: dir.join(format!("himd-result-{stamp}.json")),
            cancel: dir.join(format!("himd-cancel-{stamp}.txt")),
        }
    }

    /// Tell the writer which tracks have been cancelled (when that changed).
    fn note_cancelled(&self, count: usize, cancelled: &dyn Fn(usize) -> bool, told: &mut usize) {
        let list: Vec<String> = (0..count).filter(|i| cancelled(*i)).map(|i| i.to_string()).collect();
        if list.len() != *told {
            *told = list.len();
            let _ = std::fs::write(&self.cancel, list.join("\n"));
        }
    }

    fn outcome(&self) -> Result<Outcome, String> {
        let out = std::fs::read(&self.result).map_err(|_| "The Hi-MD writer didn't report back.".to_string())?;
        serde_json::from_slice(&out).map_err(|_| "The Hi-MD writer's report was unreadable.".to_string())
    }
}

impl Drop for Files {
    fn drop(&mut self) {
        for p in [&self.job, &self.result, &self.cancel] {
            let _ = std::fs::remove_file(p);
        }
    }
}

/// Run the writer with a job and wait for it. `progress` gets the writer's
/// progress lines; `cancelled(i)` is passed on through the cancel file.
fn run(job: Job, progress: &mut dyn FnMut(usize, f32), cancelled: &dyn Fn(usize) -> bool) -> Result<Outcome, String> {
    let helper = helper_path().ok_or(MISSING)?;
    run_at(&helper, None, job, progress, cancelled)
}

/// Run `helper` (through `via`, e.g. pkexec, when given) on a job.
fn run_at(helper: &Path, via: Option<&str>, mut job: Job, progress: &mut dyn FnMut(usize, f32), cancelled: &dyn Fn(usize) -> bool) -> Result<Outcome, String> {
    use std::io::BufRead;
    let files = Files::new();
    job.cancel_file = Some(files.cancel.clone());
    std::fs::write(&files.job, serde_json::to_vec(&job).unwrap_or_default()).map_err(|e| format!("Couldn't write a temporary file: {e}"))?;
    let mut cmd = match via {
        Some(v) => {
            let mut c = std::process::Command::new(v);
            c.arg(helper);
            c
        }
        None => std::process::Command::new(helper),
    };
    cmd.arg(&files.job).arg(&files.result).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    cmd.stderr(std::process::Stdio::piped());
    let count = job.tracks.len().max(job.exports.len());
    let what = format!("{:?} ({} track(s)) on {}", job.action, count.max(job.positions.len()).max(job.names.len()), job.root.display());
    let done_word = if matches!(job.action, Action::Export) { "copied to the computer" } else { "written" };
    match via {
        Some(v) => activity::info(LOG, format!("Starting the Hi-MD writer through {v} (the computer asks for a password): {what}")),
        None => activity::info(LOG, format!("Starting the Hi-MD writer: {what}")),
    }
    let timer = activity::Timer::start();
    let mut child = cmd.spawn().map_err(|e| {
        let msg = match via {
            Some(v) => format!("Couldn't ask for your password ({v}: {e}). Run install.sh from the Disc Harbor download again and add the permission rule, then plug the recorder in again."),
            None => format!("Couldn't start the Hi-MD writer: {e}"),
        };
        activity::error(LOG, &msg);
        msg
    })?;
    // The writer's lines come in on their own threads, so this side can keep
    // passing on cancels, and notice a writer that's gone quiet.
    let (lines_tx, lines) = std::sync::mpsc::channel::<String>();
    if let Some(out) = child.stdout.take() {
        std::thread::spawn(move || {
            for line in std::io::BufReader::new(out).lines().map_while(Result::ok) {
                if lines_tx.send(line).is_err() {
                    break;
                }
            }
        });
    }
    if let Some(err) = child.stderr.take() {
        // Anything the writer (or pkexec) complains about goes in the activity log.
        std::thread::spawn(move || {
            for line in std::io::BufReader::new(err).lines().map_while(Result::ok) {
                if !line.trim().is_empty() {
                    activity::info("Hi-MD writer", line);
                }
            }
        });
    }
    let mut told = 0usize;
    let mut heard = false;
    let mut gave_up = false;
    let mut quiet_said = 0u64;
    let mut last_logged: Option<(usize, u32)> = None;
    loop {
        files.note_cancelled(count, cancelled, &mut told);
        match lines.recv_timeout(std::time::Duration::from_millis(250)) {
            Ok(line) => {
                let mut parts = line.split_whitespace();
                if parts.next() == Some("progress") {
                    if let (Some(Ok(i)), Some(Ok(f))) = (parts.next().map(str::parse::<usize>), parts.next().map(str::parse::<f32>)) {
                        if !heard {
                            activity::info(LOG, format!("The writer started writing ({} after it was started)", timer.took()));
                        }
                        heard = true;
                        // A line in the log for each tenth of each track.
                        let tenth = (f * 10.0) as u32;
                        if last_logged != Some((i, tenth)) {
                            last_logged = Some((i, tenth));
                            activity::debug(LOG, format!("Track {}: {:.0}%", i + 1, f * 100.0));
                        }
                        progress(i, f);
                    }
                } else if line.trim() == "finishing" {
                    activity::info(LOG, format!("Every track is written; finishing the disc ({} after the writer was started)", timer.took().trim_start_matches("took ")));
                    progress(FINISHING, 0.0);
                } else {
                    activity::debug("Hi-MD writer", line);
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            // The writer closed its output: it has finished.
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
        // Every track was cancelled before the writer began writing (it's
        // still starting up, or waiting for a password): nothing on the disc
        // has changed, so it's safe to stop it here.
        // (Once a password has been given the writer runs as root and can't
        // be stopped from here; it reads the cancel file and skips every
        // track instead, so this keeps waiting for it.)
        if count > 0 && !heard && !gave_up && (0..count).all(cancelled) {
            gave_up = true;
            match child.kill() {
                Ok(()) => {
                    let _ = child.wait();
                    activity::info(LOG, format!("Stopped the Hi-MD writer before it wrote anything: every track was cancelled ({})", timer.took()));
                    return Ok(Outcome::Done(vec![Some(crate::device::CANCELLED.to_string()); count]));
                }
                Err(e) => activity::info(LOG, format!("Every track was cancelled; the writer will skip them (it couldn't be stopped: {e})")),
            }
        }
        // Say so in the log while the writer stays silent, every 30 seconds.
        let secs = timer.elapsed().as_secs();
        if !heard && count > 0 && secs >= 30 && secs / 30 > quiet_said {
            quiet_said = secs / 30;
            activity::warn(
                LOG,
                format!(
                    "The writer has said nothing for {secs} s{} (its own log, himd-log.txt, may say what it's waiting for)",
                    if via.is_some() { "; it may still be waiting for the password" } else { "" }
                ),
            );
        }
    }
    let status = child.wait();
    let code = status.as_ref().map(|s| s.to_string()).unwrap_or_else(|e| e.to_string());
    activity::info(LOG, format!("The Hi-MD writer finished ({code}, {})", timer.took()));
    // pkexec: 126 = the password prompt was dismissed, 127 = not authorised.
    if via.is_some() && !files.result.exists() {
        if let Ok(Some(126 | 127)) = status.as_ref().map(|s| s.code()) {
            activity::warn(LOG, "The password wasn't given, so nothing was written");
            return Err("Writing to the Hi-MD disc was cancelled (the computer asked for your password and it wasn't given).".into());
        }
    }
    let r = files.outcome();
    match &r {
        Ok(Outcome::Done(v)) => {
            for (i, t) in v.iter().enumerate() {
                match t {
                    None => activity::info(LOG, format!("Track {}: {done_word}", i + 1)),
                    Some(e) if e == crate::device::CANCELLED => activity::info(LOG, format!("Track {}: cancelled", i + 1)),
                    Some(e) => activity::error(LOG, format!("Track {}: {e}", i + 1)),
                }
            }
        }
        Ok(Outcome::Answer(a)) => activity::debug(LOG, format!("The writer answered {a}")),
        Ok(Outcome::NeedsAdmin) => activity::info(LOG, "The writer needs more rights to talk to the recorder"),
        Ok(Outcome::Failed(e)) | Err(e) => activity::error(LOG, format!("The writer failed: {e}")),
    }
    r
}

/// Run the writer as root: Linux asks for the person's password (pkexec).
/// Progress lines still come back.
#[cfg(target_os = "linux")]
fn run_elevated(job: Job, progress: &mut dyn FnMut(usize, f32), cancelled: &dyn Fn(usize) -> bool) -> Result<Outcome, String> {
    let helper = helper_path().ok_or(MISSING)?;
    run_at(&helper, Some("pkexec"), job, progress, cancelled)
}

/// Run the writer as root on a Mac: macOS asks for an administrator's
/// password (osascript's "with administrator privileges"). Its progress lines
/// and notes go to two files, read here as they grow; cancelled tracks are
/// passed on through the cancel file.
#[cfg(target_os = "macos")]
fn run_elevated(mut job: Job, progress: &mut dyn FnMut(usize, f32), cancelled: &dyn Fn(usize) -> bool) -> Result<Outcome, String> {
    use std::io::{Read, Seek};
    let helper = helper_path().ok_or(MISSING)?;
    let files = Files::new();
    job.cancel_file = Some(files.cancel.clone());
    std::fs::write(&files.job, serde_json::to_vec(&job).unwrap_or_default()).map_err(|e| format!("Couldn't write a temporary file: {e}"))?;
    let out_file = files.job.with_extension("out.txt");
    let err_file = files.job.with_extension("err.txt");
    let _ = std::fs::write(&out_file, b"");
    let _ = std::fs::write(&err_file, b"");
    let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
    let q = |p: &Path| format!("'{}'", p.display().to_string().replace('\'', r"'\''"));
    let shell = format!(
        "DH_HIMD_FOR={uid}:{gid} {} {} {} >>{} 2>>{}",
        q(&helper),
        q(&files.job),
        q(&files.result),
        q(&out_file),
        q(&err_file)
    );
    let apple = |s: &str| s.replace('\\', r"\\").replace('"', "\\\"");
    let script = format!(
        "with timeout of 86400 seconds\ndo shell script \"{}\" with administrator privileges with prompt \"{}\"\nend timeout",
        apple(&shell),
        apple("Disc Harbor needs an administrator's password to send the Hi-MD recorder its disc commands (macOS only lets the administrator talk to a USB disc directly).")
    );
    let count = job.tracks.len().max(job.exports.len());
    activity::info(
        LOG,
        format!("Starting the Hi-MD writer as administrator (macOS asks for a password): {:?} ({count} track(s)) on {}", job.action, job.root.display()),
    );
    let timer = activity::Timer::start();
    let mut child = std::process::Command::new("/usr/bin/osascript")
        .arg("-e")
        .arg(&script)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("Couldn't ask for the administrator's password (osascript: {e})"))?;
    // osascript's own complaints (a cancelled prompt says -128).
    let osa_err = child.stderr.take().map(|mut e| {
        std::thread::spawn(move || {
            let mut s = String::new();
            let _ = e.read_to_string(&mut s);
            s
        })
    });
    // Read whatever a file has gained since last time, as whole lines.
    let tail = |path: &Path, at: &mut u64, rest: &mut String| -> Vec<String> {
        let Ok(mut f) = std::fs::File::open(path) else { return Vec::new() };
        if f.seek(std::io::SeekFrom::Start(*at)).is_err() {
            return Vec::new();
        }
        let mut buf = Vec::new();
        let _ = f.read_to_end(&mut buf);
        *at += buf.len() as u64;
        rest.push_str(&String::from_utf8_lossy(&buf));
        let mut lines = Vec::new();
        while let Some(i) = rest.find('\n') {
            lines.push(rest[..i].to_string());
            rest.drain(..=i);
        }
        lines
    };
    let (mut out_at, mut err_at) = (0u64, 0u64);
    let (mut out_rest, mut err_rest) = (String::new(), String::new());
    let mut told = 0usize;
    let mut heard = false;
    let mut last_logged: Option<(usize, u32)> = None;
    let mut handle = |line: String, heard: &mut bool, progress: &mut dyn FnMut(usize, f32)| {
        let mut parts = line.split_whitespace();
        match parts.next() {
            Some("progress") => {
                if let (Some(Ok(i)), Some(Ok(f))) = (parts.next().map(str::parse::<usize>), parts.next().map(str::parse::<f32>)) {
                    if !*heard {
                        activity::info(LOG, format!("The writer started writing ({} after it was started)", timer.took()));
                    }
                    *heard = true;
                    let tenth = (f * 10.0) as u32;
                    if last_logged != Some((i, tenth)) {
                        last_logged = Some((i, tenth));
                        activity::debug(LOG, format!("Track {}: {:.0}%", i + 1, f * 100.0));
                    }
                    progress(i, f);
                }
            }
            Some("finishing") => {
                activity::info(LOG, format!("Every track is written; finishing the disc ({} after the writer was started)", timer.took().trim_start_matches("took ")));
                progress(FINISHING, 0.0);
            }
            _ if !line.trim().is_empty() => activity::debug("Hi-MD writer", line),
            _ => {}
        }
    };
    let status = loop {
        files.note_cancelled(count, cancelled, &mut told);
        for line in tail(&out_file, &mut out_at, &mut out_rest) {
            handle(line, &mut heard, progress);
        }
        for line in tail(&err_file, &mut err_at, &mut err_rest) {
            if !line.trim().is_empty() {
                activity::info("Hi-MD writer", line);
            }
        }
        match child.try_wait() {
            Ok(Some(s)) => break Ok(s),
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(250)),
            Err(e) => break Err(e),
        }
    };
    // The last lines written before it ended.
    for line in tail(&out_file, &mut out_at, &mut out_rest).into_iter().chain((!out_rest.is_empty()).then(|| std::mem::take(&mut out_rest))) {
        handle(line, &mut heard, progress);
    }
    for line in tail(&err_file, &mut err_at, &mut err_rest).into_iter().chain((!err_rest.is_empty()).then(|| std::mem::take(&mut err_rest))) {
        activity::info("Hi-MD writer", line);
    }
    let _ = std::fs::remove_file(&out_file);
    let _ = std::fs::remove_file(&err_file);
    let osa = osa_err.and_then(|t| t.join().ok()).unwrap_or_default();
    let code = status.as_ref().map(|s| s.to_string()).unwrap_or_else(|e| e.to_string());
    activity::info(LOG, format!("The Hi-MD writer finished ({code}, {})", timer.took()));
    if !files.result.exists() {
        if osa.contains("-128") {
            activity::warn(LOG, "The password wasn't given, so nothing was written");
            return Err("Writing to the Hi-MD disc was cancelled (macOS asked for an administrator's password and it wasn't given).".into());
        }
        if !osa.trim().is_empty() {
            activity::error(LOG, format!("Asking for the password failed: {}", osa.trim()));
            return Err(format!("The Hi-MD writer couldn't be started as administrator ({}).", osa.trim()));
        }
    }
    let r = files.outcome();
    match &r {
        Ok(Outcome::Done(v)) => {
            let done_word = if matches!(job.action, Action::Export) { "copied to the computer" } else { "written" };
            for (i, t) in v.iter().enumerate() {
                match t {
                    None => activity::info(LOG, format!("Track {}: {done_word}", i + 1)),
                    Some(e) if e == crate::device::CANCELLED => activity::info(LOG, format!("Track {}: cancelled", i + 1)),
                    Some(e) => activity::error(LOG, format!("Track {}: {e}", i + 1)),
                }
            }
        }
        Ok(Outcome::Answer(a)) => activity::debug(LOG, format!("The writer answered {a}")),
        Ok(Outcome::NeedsAdmin) => activity::info(LOG, "The writer still needs more rights to talk to the recorder"),
        Ok(Outcome::Failed(e)) | Err(e) => activity::error(LOG, format!("The writer failed: {e}")),
    }
    r
}

/// What the person sees while the system asks for permission.
pub const ASKS: &str = if cfg!(target_os = "windows") { "Windows asks for permission" } else { "the computer asks for your password" };

/// Run the writer with admin rights (Windows asks first). No progress lines
/// come back this way; cancelled tracks are still passed on.
#[cfg(target_os = "windows")]
fn run_elevated(mut job: Job, _progress: &mut dyn FnMut(usize, f32), cancelled: &dyn Fn(usize) -> bool) -> Result<Outcome, String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, WAIT_TIMEOUT};
    use windows_sys::Win32::System::Threading::WaitForSingleObject;
    use windows_sys::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};

    let helper = helper_path().ok_or(MISSING)?;
    let files = Files::new();
    job.cancel_file = Some(files.cancel.clone());
    std::fs::write(&files.job, serde_json::to_vec(&job).unwrap_or_default()).map_err(|e| format!("Couldn't write a temporary file: {e}"))?;
    let params = format!("\"{}\" \"{}\"", files.job.display(), files.result.display());
    let wide = |s: &std::ffi::OsStr| s.encode_wide().chain(Some(0)).collect::<Vec<u16>>();
    let verb = wide("runas".as_ref());
    let file = wide(helper.as_os_str());
    let args = wide(params.as_ref());
    // SAFETY: the strings outlive the call, and the process handle is closed once.
    unsafe {
        let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_NOCLOSEPROCESS;
        info.lpVerb = verb.as_ptr();
        info.lpFile = file.as_ptr();
        info.lpParameters = args.as_ptr();
        info.nShow = 0;
        if ShellExecuteExW(&mut info) == 0 {
            let err = GetLastError();
            return Err(if err == 1223 {
                "Writing to the Hi-MD disc was cancelled (Windows asked for permission and it wasn't given).".into()
            } else {
                format!("Couldn't start the Hi-MD writer (Windows error {err}).")
            });
        }
        if !info.hProcess.is_null() {
            let mut told = 0usize;
            while WaitForSingleObject(info.hProcess, 300) == WAIT_TIMEOUT {
                files.note_cancelled(job.tracks.len(), cancelled, &mut told);
            }
            CloseHandle(info.hProcess);
        }
    }
    files.outcome()
}

fn track_results(v: Vec<Option<String>>) -> Vec<Result<(), String>> {
    v.into_iter().map(|e| e.map_or(Ok(()), Err)).collect()
}

/// Add a plain explanation to errors people can't make sense of alone.
fn explain(e: String) -> String {
    // "Read-only file system (os error 30)": Linux (or macOS) mounted the
    // disc so it can be read but not written.
    if e.contains("os error 30") || e.to_lowercase().contains("read-only file system") {
        return format!(
            "{e}. This computer has the Hi-MD disc open read-only, so nothing was written. \
             If the disc's record-protect tab is open, slide it closed, then plug the recorder in again. \
             Disc Harbor's Hi-MD log (himd-log.txt in its settings folder) says why the disc is read-only."
        );
    }
    e
}

fn as_batch(r: Result<Outcome, String>) -> Result<Vec<Option<String>>, BatchError> {
    match r {
        Ok(Outcome::Done(v)) => Ok(v.into_iter().map(|t| t.map(explain)).collect()),
        Ok(Outcome::NeedsAdmin) => Err(BatchError::NeedsAdmin),
        Ok(Outcome::Failed(e)) | Err(e) => Err(BatchError::Failed(explain(e))),
        Ok(Outcome::Answer(_)) => Err(BatchError::Failed("The Hi-MD writer gave an unexpected answer.".into())),
    }
}

#[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
fn as_plain(r: Result<Outcome, String>) -> Result<Vec<Option<String>>, String> {
    match as_batch(r) {
        Ok(v) => Ok(v),
        Err(BatchError::NeedsAdmin) => Err(REFUSED.into()),
        Err(BatchError::Failed(e)) => Err(e),
    }
}

const REFUSED: &str = if cfg!(target_os = "windows") {
    "Windows refused access to the recorder even with permission."
} else {
    "The computer refused access to the recorder even with your password."
};

/// Run a job; if the system wants more rights for it, ask (Windows, Linux).
fn run_asking(job: Job, progress: &mut dyn FnMut(usize, f32)) -> Result<Vec<Option<String>>, String> {
    #[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
    {
        let again = job.clone();
        match as_batch(run(job, progress, &|_| false)) {
            Err(BatchError::NeedsAdmin) => as_plain(run_elevated(again, progress, &|_| false)),
            Err(BatchError::Failed(e)) => Err(e),
            Ok(v) => Ok(v),
        }
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
    match as_batch(run(job, progress, &|_| false)) {
        Err(BatchError::NeedsAdmin) => Err(REFUSED.into()),
        Err(BatchError::Failed(e)) => Err(e),
        Ok(v) => Ok(v),
    }
}

/// Write a batch of prepared tracks. One result per track, or an error if
/// nothing could be done. `cancelled(i)` says whether track i should be skipped.
pub fn write_batch(root: &Path, tracks: &[Prepared], progress: &mut dyn FnMut(usize, f32), cancelled: &dyn Fn(usize) -> bool) -> Result<Vec<Result<(), String>>, BatchError> {
    let job = Job { tracks, ..Job::new(Action::Write, root) };
    as_batch(run(job, progress, cancelled)).map(track_results)
}

/// The same, with more rights (Windows asks for permission, Linux for the
/// person's password).
#[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
pub fn write_batch_elevated(root: &Path, tracks: &[Prepared], progress: &mut dyn FnMut(usize, f32), cancelled: &dyn Fn(usize) -> bool) -> Result<Vec<Result<(), String>>, String> {
    let job = Job { tracks, ..Job::new(Action::Write, root) };
    as_plain(run_elevated(job, progress, cancelled)).map(track_results)
}

/// Erase every track on the disc. Other files stored on the disc are kept.
pub fn wipe(root: &Path) -> Result<(), BatchError> {
    as_batch(run(Job::new(Action::Wipe, root), &mut |_, _| {}, &|_| false)).map(|_| ())
}

#[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
pub fn wipe_elevated(root: &Path) -> Result<(), String> {
    as_plain(run_elevated(Job::new(Action::Wipe, root), &mut |_, _| {}, &|_| false)).map(|_| ())
}

/// Ask the recorder to confirm (sign) the disc as it is now.
pub fn finish_disc(root: &Path) -> Result<(), BatchError> {
    as_batch(run(Job::new(Action::Finish, root), &mut |_, _| {}, &|_| false)).map(|_| ())
}

#[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
pub fn finish_disc_elevated(root: &Path) -> Result<(), String> {
    as_plain(run_elevated(Job::new(Action::Finish, root), &mut |_, _| {}, &|_| false)).map(|_| ())
}

/// The more-rights versions aren't available on this system.
#[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
pub fn write_batch_elevated(_: &Path, _: &[Prepared], _: &mut dyn FnMut(usize, f32), _: &dyn Fn(usize) -> bool) -> Result<Vec<Result<(), String>>, String> {
    Err(REFUSED.into())
}
#[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
pub fn wipe_elevated(_: &Path) -> Result<(), String> {
    Err(REFUSED.into())
}
#[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
pub fn finish_disc_elevated(_: &Path) -> Result<(), String> {
    Err(REFUSED.into())
}

/// The recorder didn't confirm the last change to this disc.
pub fn needs_finishing(root: &Path) -> bool {
    if !available() {
        return false;
    }
    matches!(run(Job::new(Action::NeedsFinishing, root), &mut |_, _| {}, &|_| false), Ok(Outcome::Answer(true)))
}

/// Rename the disc (only the track list changes; no signing needed).
pub fn rename_disc(root: &Path, title: &str) -> Result<(), String> {
    let job = Job { title, ..Job::new(Action::RenameDisc, root) };
    run_asking(job, &mut |_, _| {}).map(|_| ())
}

/// Rename the track at this position in the play order.
pub fn rename_track(root: &Path, pos: usize, title: &str) -> Result<(), String> {
    let job = Job { title, pos, ..Job::new(Action::RenameTrack, root) };
    run_asking(job, &mut |_, _| {}).map(|_| ())
}

/// Rename several tracks, and the disc too when given, in one go.
pub fn rename_many(root: &Path, disc_title: Option<&str>, names: &[(usize, String)]) -> Result<(), String> {
    let job = Job { disc_title, names, ..Job::new(Action::RenameMany, root) };
    run_asking(job, &mut |_, _| {}).map(|_| ())
}

/// Delete tracks (positions in the play order). Only the track list
/// changes, so the recorder doesn't have to sign anything.
pub fn delete_tracks(root: &Path, positions: &[usize]) -> Result<(), String> {
    let job = Job { positions, ..Job::new(Action::DeleteTracks, root) };
    run_asking(job, &mut |_, _| {}).map(|_| ())
}

/// Move a track to another place in the play order.
pub fn move_track(root: &Path, from: usize, to: usize) -> Result<(), String> {
    let job = Job { pos: from, to, ..Job::new(Action::MoveTrack, root) };
    run_asking(job, &mut |_, _| {}).map(|_| ())
}

/// Replace the disc's groups.
pub fn set_groups(root: &Path, groups: &[Group]) -> Result<(), String> {
    let job = Job { groups, ..Job::new(Action::SetGroups, root) };
    run_asking(job, &mut |_, _| {}).map(|_| ())
}

/// Copy tracks back to the computer. One result per track; `progress(i, f)`
/// as each is read, `cancelled(i)` to skip or stop one.
pub fn export_tracks(root: &Path, exports: &[Export], progress: &mut dyn FnMut(usize, f32), cancelled: &dyn Fn(usize) -> bool) -> Result<Vec<Result<(), String>>, String> {
    let job = Job { exports, ..Job::new(Action::Export, root) };
    match as_batch(run(job, progress, cancelled)) {
        Ok(v) => Ok(track_results(v)),
        Err(BatchError::NeedsAdmin) => Err("The Hi-MD writer asked for more rights just to read the disc.".into()),
        Err(BatchError::Failed(e)) => Err(e),
    }
}

/// The file a Hi-MD track is saved as on the computer: "03 Title.wav" in
/// `dir`, with the ending that suits its format.
pub fn export_file(dir: &Path, pos: usize, title: &str, codec: crate::himd::Codec) -> PathBuf {
    use crate::himd::Codec;
    let safe: String = title.chars().map(|c| if c.is_alphanumeric() || " -()'&,.".contains(c) { c } else { '_' }).collect();
    let safe = safe.trim().trim_end_matches('.');
    let base = format!("{:02} {}", pos + 1, if safe.is_empty() { "Track" } else { safe });
    let ext = match codec {
        Codec::Atrac3Plus => "oma",
        Codec::Mp3 => "mp3",
        _ => "wav",
    };
    // Don't overwrite a file that's already there.
    let mut p = dir.join(format!("{base}.{ext}"));
    let mut n = 2;
    while p.exists() {
        p = dir.join(format!("{base} ({n}).{ext}"));
        n += 1;
    }
    p
}

/// Where the Hi-MD writer keeps its log and backups.
pub fn safety_dir() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("DiscHarbor").join("himd"))
}

/// (free, total) bytes on the drive.
pub fn disk_space(root: &Path) -> Option<(u64, u64)> {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
        let w: Vec<u16> = root.as_os_str().to_string_lossy().encode_utf16().chain(Some(0)).collect();
        let (mut free, mut total) = (0u64, 0u64);
        // SAFETY: a null-terminated path and two out-values.
        let ok = unsafe { GetDiskFreeSpaceExW(w.as_ptr(), &mut free, &mut total, std::ptr::null_mut()) };
        return (ok != 0).then_some((free, total));
    }
    #[allow(unreachable_code)]
    {
        let _ = root;
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A read-only disc on Linux gets a plain explanation; other errors don't.
    #[test]
    fn explains_a_read_only_disc() {
        let e = explain("Couldn't write the track: Read-only file system (os error 30)".into());
        assert!(e.contains("open read-only, so nothing was written"));
        assert_eq!(explain("The disc is full".into()), "The disc is full");
    }

    /// The job file says what the writer expects (same names and shapes).
    #[test]
    fn job_files_match_the_writer() {
        let t = Prepared {
            title: "A".into(),
            artist: "B".into(),
            album: String::new(),
            format: Format::Atrac3plus,
            frame_size: 2048,
            data_file: PathBuf::from("x.bin"),
        };
        let tracks = [t];
        let job = Job { tracks: &tracks, ..Job::new(Action::RenameTrack, Path::new("E:\\")) };
        let v: serde_json::Value = serde_json::to_value(&job).unwrap();
        assert_eq!(v["action"], "rename_track");
        assert_eq!(v["tracks"][0]["format"], "atrac3plus");
        assert_eq!(v["tracks"][0]["frame_size"], 2048);
        assert_eq!(serde_json::to_value(Format::Mp3).unwrap(), "mp3");
        let o: Outcome = serde_json::from_str(r#"{"Done":[null,"Cancelled"]}"#).unwrap();
        assert!(matches!(o, Outcome::Done(v) if v[1].as_deref() == Some("Cancelled")));
        assert!(matches!(serde_json::from_str::<Outcome>(r#""NeedsAdmin""#).unwrap(), Outcome::NeedsAdmin));
        assert!(matches!(serde_json::from_str::<Outcome>(r#"{"Answer":true}"#).unwrap(), Outcome::Answer(true)));
    }

    /// The real writer program (built next to the tests by `cargo test --workspace`).
    fn built_writer() -> Option<PathBuf> {
        let exe = std::env::current_exe().ok()?;
        exe.ancestors().skip(1).take(6).map(|d| d.join(HELPER_FILE)).find(|p| p.is_file())
    }

    /// Edits a made-up disc folder through the real writer program, the way
    /// the app does: MP3s on, groups, a move, names, copying back, deleting.
    /// Run by hand after building: `cargo test -- --ignored through_the_real_writer`.
    #[test]
    #[ignore]
    fn edits_a_disc_through_the_real_writer() {
        let helper = built_writer().expect("build the workspace first");
        let root = std::env::temp_dir().join(format!("dh-himd-edit-{}", std::process::id()));
        let dir = root.join("HMDHIFI");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&dir).unwrap();
        // An empty track list as a freshly formatted disc has it.
        let mut t = vec![0u8; 0x50000];
        t[0..4].copy_from_slice(b"TIF ");
        let put = |t: &mut Vec<u8>, at: usize, v: u16| t[at..at + 2].copy_from_slice(&v.to_be_bytes());
        for s in 0..2047usize {
            put(&mut t, 0x8000 + 0x50 * s + 38, s as u16 + 1);
        }
        for f in 0..4095usize {
            put(&mut t, 0x30000 + 0x10 * f + 14, f as u16 + 1);
            put(&mut t, 0x40000 + 0x10 * f + 14, f as u16 + 1);
        }
        std::fs::write(dir.join("TRKIDX00.HMA"), &t).unwrap();
        std::fs::write(dir.join("ATDATA00.HMA"), []).unwrap();
        std::fs::write(dir.join("MCLIST00.HMA"), vec![0u8; 0x70 + 32000]).unwrap();
        // Three small MP3s: 128 kbps frames of 417 bytes.
        let mp3 = |seed: u8| -> Vec<u8> {
            (0..40).flat_map(|n: u32| {
                let mut f = vec![0xFF, 0xFB, 0x90, 0x00];
                f.extend((4..417).map(|i| (i as u32 * 31 + n * 7 + seed as u32) as u8));
                f
            }).collect()
        };
        let tracks: Vec<Prepared> = ["One", "Two", "Three"]
            .iter()
            .enumerate()
            .map(|(i, name)| {
                let data_file = root.join(format!("{name}.mp3"));
                std::fs::write(&data_file, mp3(i as u8)).unwrap();
                Prepared { title: name.to_string(), artist: "Artist".into(), album: "Album".into(), format: Format::Mp3, frame_size: 0, data_file }
            })
            .collect();
        let run = |job: Job| match run_at(&helper, None, job, &mut |_, _| {}, &|_| false) {
            Ok(Outcome::Done(v)) => v,
            Ok(Outcome::Failed(e)) => panic!("failed: {e}"),
            _ => panic!("unexpected outcome"),
        };
        let r = run(Job { tracks: &tracks, ..Job::new(Action::Write, &root) });
        assert!(r.iter().all(Option::is_none), "{r:?}");
        let read = || crate::himd::open(&root).unwrap();
        let titles = || read().tracks.iter().map(|t| t.title.clone()).collect::<Vec<_>>();
        assert_eq!(titles(), ["One", "Two", "Three"]);

        let groups = [Group { first: 1, last: 2, title: "Pair".into() }];
        run(Job { groups: &groups, ..Job::new(Action::SetGroups, &root) });
        assert_eq!(read().groups, vec![crate::himd::HimdGroup { title: "Pair".into(), first: 1, last: 2 }]);

        run(Job { pos: 2, to: 0, ..Job::new(Action::MoveTrack, &root) });
        assert_eq!(titles(), ["Three", "One", "Two"]);

        let names = [(0usize, "Drei".to_string()), (2, "Zwei".to_string())];
        run(Job { names: &names, disc_title: Some("Renamed disc"), ..Job::new(Action::RenameMany, &root) });
        assert_eq!(titles(), ["Drei", "One", "Zwei"]);
        assert_eq!(read().title, "Renamed disc");

        let out = root.join("saved");
        std::fs::create_dir_all(&out).unwrap();
        let file = export_file(&out, 0, "Drei", crate::himd::Codec::Mp3);
        assert!(file.ends_with("01 Drei.mp3"));
        let exports = [Export { pos: 0, file: file.clone() }];
        let r = run(Job { exports: &exports, ..Job::new(Action::Export, &root) });
        assert!(r[0].is_none(), "{r:?}");
        assert_eq!(std::fs::read(&file).unwrap(), mp3(2), "the MP3 comes back as it went on");

        run(Job { positions: &[0, 2], ..Job::new(Action::DeleteTracks, &root) });
        assert_eq!(titles(), ["One"]);
        assert!(read().groups.is_empty() || read().groups[0].first == 0);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A writer that says nothing (stuck starting up, or waiting for a
    /// password) is stopped when every track is cancelled, rather than waited
    /// for: what hung on Linux.
    #[cfg(unix)]
    #[test]
    fn a_silent_writer_is_stopped_when_everything_is_cancelled() {
        let dir = std::env::temp_dir().join(format!("dh-himd-silent-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("silent.sh");
        std::fs::write(&script, "exec sleep 60\n").unwrap();
        let t = Prepared { title: "A".into(), artist: String::new(), album: String::new(), format: Format::Pcm, frame_size: 64, data_file: dir.join("x.bin") };
        let tracks = [t];
        let started = std::time::Instant::now();
        let asked = std::cell::Cell::new(0);
        // Cancelled a moment after starting.
        let cancelled = |_: usize| {
            asked.set(asked.get() + 1);
            started.elapsed() > std::time::Duration::from_millis(600)
        };
        let r = run_at(&script, Some("sh"), Job { tracks: &tracks, ..Job::new(Action::Write, &dir) }, &mut |_, _| {}, &cancelled);
        assert!(started.elapsed() < std::time::Duration::from_secs(10), "waited {:?}", started.elapsed());
        assert!(matches!(r, Ok(Outcome::Done(ref v)) if v[0].as_deref() == Some(crate::device::CANCELLED)));
        assert!(asked.get() > 1, "the cancel was checked while the writer was silent");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A real LP4 conversion with the installed atracdenc (run by hand:
    /// `cargo test -- --ignored converts_to_lp4`).
    #[test]
    #[ignore]
    fn converts_to_lp4() {
        let dir = std::env::temp_dir().join(format!("dh-lp4-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let wav = dir.join("tone.wav");
        let pcm: Vec<i16> = (0..44100 * 2 * 20).map(|i| ((i as f32 / 2.0 * 0.0627).sin() * 8000.0) as i16).collect();
        crate::audio::write_wav(&wav, &pcm).unwrap();
        let mut steps = Vec::new();
        let p = prepare(&wav, HimdMode::Lp4, "Tone", "", "", "", &mut |s| steps.push(s.to_string()), &mut |_| {}).unwrap();
        assert_eq!(steps, ["Reading the music file", "Encoding to LP4"]);
        assert_eq!(p.format, Format::Atrac3);
        assert_eq!(p.frame_size, 192);
        assert!(std::fs::metadata(&p.data_file).unwrap().len() > 100_000);
        let _ = std::fs::remove_file(&p.data_file);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Jobs go to the writer and its answers come back (on a folder with no disc).
    #[test]
    fn talks_to_the_writer() {
        let Some(writer) = built_writer() else {
            eprintln!("disc-harbor-himd isn't built; skipping");
            return;
        };
        let dir = std::env::temp_dir().join(format!("dh-himd-talk-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let none = |_: usize| false;
        let r = run_at(&writer, None, Job::new(Action::NeedsFinishing, &dir), &mut |_, _| {}, &none);
        assert!(matches!(r, Ok(Outcome::Answer(false))));
        let r = run_at(&writer, None, Job { title: "New name", ..Job::new(Action::RenameDisc, &dir) }, &mut |_, _| {}, &none);
        assert!(matches!(r, Ok(Outcome::Failed(ref e)) if e.contains("No Hi-MD disc")), "{:?}", r.as_ref().err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
