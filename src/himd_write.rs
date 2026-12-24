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

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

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
    /// on Windows and Linux.
    pub fn writable_here(self) -> bool {
        self == HimdMode::Mp3 || cfg!(any(target_os = "windows", target_os = "linux"))
    }
    /// The format to start with: PCM where it can be written, otherwise MP3.
    pub fn first_choice() -> HimdMode {
        if HimdMode::Pcm.writable_here() { HimdMode::Pcm } else { HimdMode::Mp3 }
    }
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

/// Turn a music file into audio for the disc.
pub fn prepare(path: &Path, mode: HimdMode, title: &str, artist: &str, album: &str, encoder: &str) -> Result<Prepared, String> {
    if mode == HimdMode::Mp3 {
        // A copy of the file as it is (the copy is removed after writing).
        if !is_mp3(path) {
            return Err("Not an MP3 file, so it can't go on as it is: choose PCM or an ATRAC format for it".into());
        }
        let dir = std::env::temp_dir().join("disc-harbor");
        let _ = std::fs::create_dir_all(&dir);
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let data_file = dir.join(format!("himd-{stamp}.mp3"));
        std::fs::copy(path, &data_file).map_err(|e| format!("Couldn't read the MP3 file: {e}"))?;
        return Ok(Prepared { title: title.to_string(), artist: artist.to_string(), album: album.to_string(), format: Format::Mp3, frame_size: 0, data_file });
    }
    let pcm = crate::audio::decode_to_cd_pcm(path)?;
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
        HimdMode::Pcm | HimdMode::Mp3 => return tracks.iter().map(|(p, t, ar, al)| prepare(p, mode, t, ar, al, encoder)).collect(),
        HimdMode::Atrac3Plus352 => ("atrac3plus", Format::Atrac3plus, 1),
        HimdMode::Lp2 => ("atrac3", Format::Atrac3, 0),
        HimdMode::Lp4 => ("atrac3_lp4", Format::Atrac3, 0),
    };
    let paths: Vec<PathBuf> = tracks.iter().map(|t| t.0.clone()).collect();
    let album = crate::encoder::encode_album(&paths, codec, encoder, reading)?;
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

#[derive(Serialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum Action {
    Write,
    Wipe,
    Finish,
    RenameDisc,
    RenameTrack,
    NeedsFinishing,
}

#[derive(Serialize, Clone)]
struct Job<'a> {
    action: Action,
    root: &'a Path,
    safety_dir: Option<PathBuf>,
    tracks: &'a [Prepared],
    title: &'a str,
    pos: usize,
    cancel_file: Option<PathBuf>,
}

impl<'a> Job<'a> {
    fn new(action: Action, root: &'a Path) -> Self {
        Job { action, root, safety_dir: safety_dir(), tracks: &[], title: "", pos: 0, cancel_file: None }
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
    cmd.arg(&files.job).arg(&files.result).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = cmd.spawn().map_err(|e| match via {
        Some(v) => format!("Couldn't ask for your password ({v}: {e}). Run install.sh from the Disc Harbor download again and add the permission rule, then plug the recorder in again."),
        None => format!("Couldn't start the Hi-MD writer: {e}"),
    })?;
    let mut told = 0usize;
    files.note_cancelled(job.tracks.len(), cancelled, &mut told);
    if let Some(out) = child.stdout.take() {
        for line in std::io::BufReader::new(out).lines().map_while(Result::ok) {
            let mut parts = line.split_whitespace();
            if parts.next() == Some("progress") {
                if let (Some(Ok(i)), Some(Ok(f))) = (parts.next().map(str::parse::<usize>), parts.next().map(str::parse::<f32>)) {
                    progress(i, f);
                }
            }
            files.note_cancelled(job.tracks.len(), cancelled, &mut told);
        }
    }
    let status = child.wait();
    // pkexec: 126 = the password prompt was dismissed, 127 = not authorised.
    if via.is_some() && !files.result.exists() {
        if let Ok(Some(126 | 127)) = status.as_ref().map(|s| s.code()) {
            return Err("Writing to the Hi-MD disc was cancelled (the computer asked for your password and it wasn't given).".into());
        }
    }
    files.outcome()
}

/// Run the writer as root: Linux asks for the person's password (pkexec).
/// Progress lines still come back.
#[cfg(target_os = "linux")]
fn run_elevated(job: Job, progress: &mut dyn FnMut(usize, f32), cancelled: &dyn Fn(usize) -> bool) -> Result<Outcome, String> {
    let helper = helper_path().ok_or(MISSING)?;
    run_at(&helper, Some("pkexec"), job, progress, cancelled)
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

#[cfg(any(target_os = "windows", target_os = "linux"))]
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
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    {
        let again = job.clone();
        match as_batch(run(job, progress, &|_| false)) {
            Err(BatchError::NeedsAdmin) => as_plain(run_elevated(again, progress, &|_| false)),
            Err(BatchError::Failed(e)) => Err(e),
            Ok(v) => Ok(v),
        }
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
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
#[cfg(any(target_os = "windows", target_os = "linux"))]
pub fn write_batch_elevated(root: &Path, tracks: &[Prepared], progress: &mut dyn FnMut(usize, f32), cancelled: &dyn Fn(usize) -> bool) -> Result<Vec<Result<(), String>>, String> {
    let job = Job { tracks, ..Job::new(Action::Write, root) };
    as_plain(run_elevated(job, progress, cancelled)).map(track_results)
}

/// Erase every track on the disc. Other files stored on the disc are kept.
pub fn wipe(root: &Path) -> Result<(), BatchError> {
    as_batch(run(Job::new(Action::Wipe, root), &mut |_, _| {}, &|_| false)).map(|_| ())
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
pub fn wipe_elevated(root: &Path) -> Result<(), String> {
    as_plain(run_elevated(Job::new(Action::Wipe, root), &mut |_, _| {}, &|_| false)).map(|_| ())
}

/// Ask the recorder to confirm (sign) the disc as it is now.
pub fn finish_disc(root: &Path) -> Result<(), BatchError> {
    as_batch(run(Job::new(Action::Finish, root), &mut |_, _| {}, &|_| false)).map(|_| ())
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
pub fn finish_disc_elevated(root: &Path) -> Result<(), String> {
    as_plain(run_elevated(Job::new(Action::Finish, root), &mut |_, _| {}, &|_| false)).map(|_| ())
}

/// The more-rights versions aren't available on this system.
#[cfg(not(any(target_os = "windows", target_os = "linux")))]
pub fn write_batch_elevated(_: &Path, _: &[Prepared], _: &mut dyn FnMut(usize, f32), _: &dyn Fn(usize) -> bool) -> Result<Vec<Result<(), String>>, String> {
    Err(REFUSED.into())
}
#[cfg(not(any(target_os = "windows", target_os = "linux")))]
pub fn wipe_elevated(_: &Path) -> Result<(), String> {
    Err(REFUSED.into())
}
#[cfg(not(any(target_os = "windows", target_os = "linux")))]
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
