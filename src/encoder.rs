//! LP2 / LP4 encoding (ATRAC3) with atracdenc, an open-source encoder.
//!
//! On Windows the encoder program is built into Disc Harbor (unmodified
//! atracdenc 0.2.3, LGPL-2.1, see third_party/atracdenc) and written out to the
//! app's data folder the first time it's needed. Elsewhere, an `atracdenc`
//! on the PATH is used. A different encoder program can be chosen in Settings.

use std::path::{Path, PathBuf};

use crate::audio::{self, AtracKind};

pub const BUNDLED_VERSION: &str = "0.2.3";

#[cfg(target_os = "windows")]
static BUNDLED: &[u8] = include_bytes!("../third_party/atracdenc/atracdenc.exe");

/// Where the encoder that will be used comes from.
#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    /// Chosen by the person in Settings.
    Custom(PathBuf),
    /// The copy built into this app.
    BuiltIn,
    /// Found on the system PATH.
    OnPath(PathBuf),
}

impl Source {
    pub fn describe(&self) -> String {
        match self {
            Source::Custom(p) => format!("your encoder program ({})", p.display()),
            Source::BuiltIn => format!("the built-in atracdenc {BUNDLED_VERSION}"),
            // The one inside the Mac app (or next to the program) came with it.
            Source::OnPath(p) if came_with_app(p) => format!("the built-in atracdenc {BUNDLED_VERSION}"),
            Source::OnPath(p) => format!("atracdenc found at {}", p.display()),
        }
    }
}

/// The encoder to use, if any: Settings choice, then built-in, then PATH.
pub fn resolve(custom: &str) -> Option<Source> {
    let custom = custom.trim();
    if !custom.is_empty() {
        return Some(Source::Custom(PathBuf::from(custom)));
    }
    if cfg!(target_os = "windows") {
        return Some(Source::BuiltIn);
    }
    find_on_path().map(Source::OnPath)
}

/// The encoder sits in the app's own folder (it came in the download).
fn came_with_app(p: &Path) -> bool {
    let Some(here) = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.to_path_buf())) else { return false };
    p.parent().is_some_and(|d| d == here || d == here.join("../Resources"))
}

fn find_on_path() -> Option<PathBuf> {
    let names: &[&str] = if cfg!(target_os = "windows") { &["atracdenc.exe"] } else { &["atracdenc"] };
    // Next to the app (or in a Mac app's Resources), then the usual
    // places: an app opened from the Mac's Finder or a Linux menu doesn't
    // get the terminal's PATH, so Homebrew's and ~/.local/bin are added.
    let mut places: Vec<PathBuf> = Vec::new();
    if let Some(here) = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf())) {
        places.push(here.join("../Resources"));
        places.push(here);
    }
    places.extend(std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect::<Vec<_>>()).unwrap_or_default());
    if !cfg!(target_os = "windows") {
        places.extend(["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"].map(PathBuf::from));
        places.extend(dirs::home_dir().map(|h| h.join(".local/bin")));
    }
    places.iter().flat_map(|d| names.iter().map(move |n| d.join(n))).find(|p| p.is_file())
}

/// Write the built-in encoder to the app's data folder (once) and return its path.
#[cfg(target_os = "windows")]
fn bundled_path() -> Result<PathBuf, String> {
    let dir = dirs::data_local_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("DiscHarbor")
        .join(format!("atracdenc-{BUNDLED_VERSION}"));
    let exe = dir.join("atracdenc.exe");
    let ok = std::fs::metadata(&exe).map(|m| m.len() == BUNDLED.len() as u64).unwrap_or(false);
    if !ok {
        std::fs::create_dir_all(&dir).map_err(|e| format!("Couldn't prepare the encoder folder: {e}"))?;
        let tmp = dir.join("atracdenc.exe.part");
        std::fs::write(&tmp, BUNDLED).map_err(|e| format!("Couldn't set up the built-in encoder: {e}"))?;
        std::fs::rename(&tmp, &exe).map_err(|e| format!("Couldn't set up the built-in encoder: {e}"))?;
    }
    Ok(exe)
}

#[cfg(not(target_os = "windows"))]
fn bundled_path() -> Result<PathBuf, String> {
    Err("There's no built-in encoder on this system; install atracdenc".into())
}

fn program(src: &Source) -> Result<PathBuf, String> {
    match src {
        Source::Custom(p) | Source::OnPath(p) => Ok(p.clone()),
        Source::BuiltIn => bundled_path(),
    }
}

/// The atracdenc codec name for each long-play mode.
pub fn codec_arg(kind: AtracKind) -> &'static str {
    match kind {
        AtracKind::Lp2 => "atrac3",    // 132 kbps
        // 66 kbps. (atracdenc's help text says "atrac3_lp", but the program
        // itself only accepts "atrac3_lp4".)
        AtracKind::Lp4 => "atrac3_lp4",
    }
}

/// Encode CD-quality samples (44.1 kHz stereo) to raw ATRAC3 frames for the recorder.
pub fn encode_pcm(pcm: &[i16], kind: AtracKind, custom: &str) -> Result<Vec<u8>, String> {
    let src = resolve(custom).ok_or(
        "LP2/LP4 needs the atracdenc encoder. Install it (it's free and open source) or choose its program in Settings, or record in SP.",
    )?;
    let exe = program(&src)?;
    let dir = std::env::temp_dir().join("disc-harbor");
    let _ = std::fs::create_dir_all(&dir);
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let wav = dir.join(format!("in-{stamp}.wav"));
    let out = dir.join(format!("out-{stamp}.oma"));
    audio::write_wav(&wav, pcm).map_err(|e| format!("Couldn't write a temporary file: {e}"))?;
    let result = run(&exe, kind, &wav, &out);
    let _ = std::fs::remove_file(&wav);
    let bytes = result.and_then(|_| std::fs::read(&out).map_err(|e| format!("The encoder produced no file: {e}")));
    let _ = std::fs::remove_file(&out);
    let bytes = bytes?;
    let (got, data) = audio::parse_atrac_bytes(&bytes).ok_or("The encoder's output wasn't LP2/LP4 audio")?;
    if got != kind {
        return Err("The encoder produced a different long-play mode than asked for".into());
    }
    Ok(data)
}


/// Raw frames from an encoder run, with what the OMA header says about them.
pub struct Encoded {
    /// 0 = ATRAC3, 1 = ATRAC3plus.
    pub codec: u8,
    /// The three codec parameter bytes from the header.
    #[allow(dead_code)]
    pub params: [u8; 3],
    pub frame_size: usize,
    pub data: Vec<u8>,
}

/// Encode CD-quality samples with any of atracdenc's codecs ("atrac3",
/// "atrac3_lp4", "atrac3plus") and return the frames from its OMA file.
pub fn encode_pcm_codec(pcm: &[i16], codec: &str, custom: &str) -> Result<Encoded, String> {
    let src = resolve(custom).ok_or("This needs the atracdenc encoder. Install it or choose its program in Settings.")?;
    let exe = program(&src)?;
    let dir = std::env::temp_dir().join("disc-harbor");
    let _ = std::fs::create_dir_all(&dir);
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let wav = dir.join(format!("in-{stamp}.wav"));
    let out = dir.join(format!("out-{stamp}.oma"));
    audio::write_wav(&wav, pcm).map_err(|e| format!("Couldn't write a temporary file: {e}"))?;
    let result = run_codec(&exe, codec, &wav, &out);
    let _ = std::fs::remove_file(&wav);
    let bytes = result.and_then(|_| std::fs::read(&out).map_err(|e| format!("The encoder produced no file: {e}")));
    let _ = std::fs::remove_file(&out);
    parse_oma(&bytes?).ok_or_else(|| "The encoder's output wasn't in the expected format".into())
}

/// Split an OMA file (96-byte "EA3" header, then frames).
pub fn parse_oma(b: &[u8]) -> Option<Encoded> {
    if b.len() < 96 || &b[0..3] != b"EA3" {
        return None;
    }
    let hlen = u16::from_be_bytes([b[4], b[5]]) as usize;
    let hlen = if hlen >= 96 && hlen <= b.len() { hlen } else { 96 };
    let codec = b[32];
    let params = [b[33], b[34], b[35]];
    let p = (((params[1] as usize) << 8) | params[2] as usize) & 0x3ff;
    let frame_size = match codec {
        0 => p * 8,
        1 => (p + 1) * 8,
        _ => return None,
    };
    if frame_size == 0 {
        return None;
    }
    let mut data = b[hlen..].to_vec();
    data.truncate(data.len() / frame_size * frame_size);
    Some(Encoded { codec, params, frame_size, data })
}

/// Tracks encoded together as one continuous piece and cut apart again.
pub struct AlbumEncoded {
    /// 0 = ATRAC3, 1 = ATRAC3plus.
    pub codec: u8,
    pub frame_size: usize,
    /// Each track's frames, in order.
    pub tracks: Vec<Vec<u8>>,
}

/// Gapless albums: encode tracks that follow on as one continuous piece of
/// music, then cut it back into tracks at the frames nearest the points where
/// one track ended and the next began. Encoding each track on its own adds a
/// moment of silence at both ends; this way the music runs on unbroken (each
/// track mark moves by at most half a frame, 12 ms in LP2/LP4, 23 ms in
/// ATRAC3plus). The tracks are read one at a time into a temporary file, so
/// a whole album doesn't have to fit in memory. `reading(i)` is told as track
/// `i` is read.
pub fn encode_album(paths: &[PathBuf], codec: &str, custom: &str, reading: &mut dyn FnMut(usize)) -> Result<AlbumEncoded, String> {
    use std::io::{Seek, SeekFrom, Write};
    let src = resolve(custom).ok_or("This needs the atracdenc encoder. Install it or choose its program in Settings.")?;
    let exe = program(&src)?;
    let dir = std::env::temp_dir().join("disc-harbor");
    let _ = std::fs::create_dir_all(&dir);
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let wav = dir.join(format!("album-{stamp}.wav"));
    let out = dir.join(format!("album-{stamp}.oma"));
    let written = (|| -> Result<Vec<u64>, String> {
        let io = |e: std::io::Error| format!("Couldn't write a temporary file: {e}");
        let mut f = std::io::BufWriter::new(std::fs::File::create(&wav).map_err(io)?);
        f.write_all(&wav_header(0)).map_err(io)?;
        // Where each track ends, in stereo samples from the start.
        let mut ends = Vec::with_capacity(paths.len());
        let mut total: u64 = 0;
        for (i, p) in paths.iter().enumerate() {
            reading(i);
            let pcm = audio::decode_to_cd_pcm(p)?;
            let mut bytes = Vec::with_capacity(pcm.len() * 2);
            for s in &pcm {
                bytes.extend_from_slice(&s.to_le_bytes());
            }
            f.write_all(&bytes).map_err(io)?;
            total += pcm.len() as u64 / 2;
            ends.push(total);
        }
        let data_len = u32::try_from(total * 4).map_err(|_| "Too much music to send as one gapless piece".to_string())?;
        f.seek(SeekFrom::Start(0)).map_err(io)?;
        f.write_all(&wav_header(data_len)).map_err(io)?;
        f.flush().map_err(io)?;
        Ok(ends)
    })();
    let result = written.and_then(|ends| {
        run_codec(&exe, codec, &wav, &out)?;
        let bytes = std::fs::read(&out).map_err(|e| format!("The encoder produced no file: {e}"))?;
        let e = parse_oma(&bytes).ok_or("The encoder's output wasn't in the expected format")?;
        let per_frame = if e.codec == 1 { 2048 } else { 1024 };
        let total_frames = e.data.len() / e.frame_size;
        let cuts = cut_points(&ends, per_frame, total_frames).ok_or("The music was too short to send gapless")?;
        let mut tracks = Vec::with_capacity(cuts.len());
        let mut from = 0;
        for to in cuts {
            tracks.push(e.data[from * e.frame_size..to * e.frame_size].to_vec());
            from = to;
        }
        Ok(AlbumEncoded { codec: e.codec, frame_size: e.frame_size, tracks })
    });
    let _ = std::fs::remove_file(&wav);
    let _ = std::fs::remove_file(&out);
    result
}

/// A 44.1 kHz 16-bit stereo WAV header for `data_len` bytes of samples.
fn wav_header(data_len: u32) -> Vec<u8> {
    let mut h = Vec::with_capacity(44);
    h.extend_from_slice(b"RIFF");
    h.extend_from_slice(&(36u32.saturating_add(data_len)).to_le_bytes());
    h.extend_from_slice(b"WAVEfmt ");
    h.extend_from_slice(&16u32.to_le_bytes());
    h.extend_from_slice(&1u16.to_le_bytes());
    h.extend_from_slice(&2u16.to_le_bytes());
    h.extend_from_slice(&44100u32.to_le_bytes());
    h.extend_from_slice(&(44100u32 * 4).to_le_bytes());
    h.extend_from_slice(&4u16.to_le_bytes());
    h.extend_from_slice(&16u16.to_le_bytes());
    h.extend_from_slice(b"data");
    h.extend_from_slice(&data_len.to_le_bytes());
    h
}

/// Where to cut `total` frames into tracks that end at `ends` (in samples
/// from the start): each at the frame boundary nearest its end, every track
/// keeping at least one frame, and the last taking all that's left.
/// Gives the frame each track ends at, or None when there are fewer frames
/// than tracks.
fn cut_points(ends: &[u64], per_frame: u64, total: usize) -> Option<Vec<usize>> {
    let n = ends.len();
    if n == 0 || total < n {
        return None;
    }
    let mut cuts = Vec::with_capacity(n);
    let mut prev = 0usize;
    for (k, &end) in ends.iter().enumerate() {
        let cut = if k + 1 == n {
            total
        } else {
            let nearest = ((end + per_frame / 2) / per_frame) as usize;
            // Room for this track and one frame for each that follows.
            nearest.clamp(prev + 1, total - (n - k - 1))
        };
        cuts.push(cut);
        prev = cut;
    }
    Some(cuts)
}

fn run(exe: &Path, kind: AtracKind, wav: &Path, out: &Path) -> Result<(), String> {
    run_codec(exe, codec_arg(kind), wav, out)
}

thread_local! {
    /// Set by `stoppable`: raising it stops this thread's encoder run.
    static STOP: std::cell::RefCell<Option<std::sync::Arc<std::sync::atomic::AtomicBool>>> = const { std::cell::RefCell::new(None) };
}

/// What an encoder run that was stopped reports.
pub const STOPPED: &str = "The encoder was stopped";

/// Run `f` on this thread so that raising `stop` ends any encoder it's
/// running (the encoder program is closed and `STOPPED` comes back).
pub fn stoppable<T>(stop: std::sync::Arc<std::sync::atomic::AtomicBool>, f: impl FnOnce() -> T) -> T {
    STOP.with(|s| *s.borrow_mut() = Some(stop));
    let r = f();
    STOP.with(|s| *s.borrow_mut() = None);
    r
}

fn stop_asked() -> bool {
    STOP.with(|s| s.borrow().as_ref().is_some_and(|f| f.load(std::sync::atomic::Ordering::Relaxed)))
}

/// The last few lines a program printed (for the log).
fn tail(text: &str, n: usize) -> String {
    // atracdenc redraws its progress with carriage returns: keep the last.
    let lines: Vec<&str> = text.lines().filter_map(|l| l.rsplit('\r').map(str::trim).find(|s| !s.is_empty())).collect();
    lines[lines.len().saturating_sub(n)..].join("\n")
}

fn run_codec(exe: &Path, codec: &str, wav: &Path, out: &Path) -> Result<(), String> {
    use crate::activity;
    use std::io::Read;
    let mut cmd = std::process::Command::new(exe);
    cmd.args(["-e", codec, "-i"]).arg(wav).arg("-o").arg(out);
    // Nothing to type in: an encoder that asked would otherwise wait forever.
    cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // no console window
    }
    let wav_mb = std::fs::metadata(wav).map(|m| m.len() as f64 / 1_048_576.0).unwrap_or(0.0);
    activity::info("Encoder", format!("Running {} -e {codec} on {wav_mb:.1} MB of audio", exe.display()));
    let timer = activity::Timer::start();
    let mut child = cmd.spawn().map_err(|e| {
        let msg = format!("Couldn't start the encoder ({}): {e}", exe.display());
        activity::error("Encoder", &msg);
        msg
    })?;
    // Read what it prints as it goes, so a chatty encoder never fills the pipe and stalls.
    let reader = |pipe: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut s = Vec::new();
            if let Some(mut p) = pipe {
                let _ = p.read_to_end(&mut s);
            }
            String::from_utf8_lossy(&s).to_string()
        })
    };
    let out_t = reader(child.stdout.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
    let err_t = reader(child.stderr.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
    let mut said_slow = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) => {}
            Err(e) => {
                let _ = child.kill();
                return Err(format!("Lost track of the encoder: {e}"));
            }
        }
        if stop_asked() {
            let _ = child.kill();
            let _ = child.wait();
            activity::info("Encoder", format!("Stopped the encoder when asked ({})", timer.took()));
            return Err(STOPPED.into());
        }
        if !said_slow && timer.elapsed() >std::time::Duration::from_secs(120) {
            said_slow = true;
            activity::warn("Encoder", "The encoder has been running for 2 minutes and hasn't finished yet");
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    };
    let stdout = out_t.join().unwrap_or_default();
    let stderr = err_t.join().unwrap_or_default();
    // Windows couldn't load a part it needs (STATUS_DLL_NOT_FOUND): the
    // Visual C++ runtime isn't on this computer.
    if status.code() == Some(0xC000_0135_u32 as i32) {
        activity::error("Encoder", "The encoder couldn't start: the Visual C++ runtime is missing");
        return Err(format!(
            "The LP2/LP4 encoder needs Microsoft's free \"Visual C++ Redistributable\" (x86), which isn't on this computer. Install it from {} (Settings has a link), then try again.",
            crate::install::RUNTIME_URL
        ));
    }
    let printed = tail(&format!("{stdout}\n{stderr}"), 6);
    if !status.success() {
        activity::error("Encoder", format!("The encoder failed ({status}, {}). It said:\n{printed}", timer.took()));
        let last = printed.lines().last().unwrap_or("").to_string();
        return Err(format!("The encoder failed: {last}"));
    }
    let out_kb = std::fs::metadata(out).map(|m| m.len() / 1024).unwrap_or(0);
    activity::info("Encoder", format!("The encoder finished ({}), {out_kb} KB out", timer.took()));
    if !printed.is_empty() {
        activity::debug("Encoder", format!("It said:\n{printed}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_last_lines_an_encoder_printed() {
        assert_eq!(tail("start\n10%\r20%\r30%\ndone\n\n", 2), "30%\ndone");
        assert_eq!(tail("", 3), "");
    }

    /// A stopped encoder run ends straight away (on a program that would
    /// otherwise run on for a minute).
    #[cfg(unix)]
    #[test]
    fn an_encoder_run_can_be_stopped() {
        let dir = std::env::temp_dir().join(format!("dh-enc-stop-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let fake = dir.join("slow-encoder");
        std::fs::write(&fake, "#!/bin/sh\nexec sleep 60\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let s2 = stop.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(400));
            s2.store(true, std::sync::atomic::Ordering::Relaxed);
        });
        let started = std::time::Instant::now();
        let r = stoppable(stop, || run_codec(&fake, "atrac3", &dir.join("in.wav"), &dir.join("out.oma")));
        assert_eq!(r, Err(STOPPED.to_string()));
        assert!(started.elapsed() < std::time::Duration::from_secs(10));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cuts_at_the_nearest_frame() {
        // Tracks ending at 1.4, 2.6 and 5 frames' worth of samples.
        assert_eq!(cut_points(&[1434, 2662, 5120], 1024, 6), Some(vec![1, 3, 6]));
        // Every track keeps a frame, even a very short one.
        assert_eq!(cut_points(&[10, 20, 3000], 1024, 4), Some(vec![1, 2, 4]));
        assert_eq!(cut_points(&[5000, 5100], 1024, 5), Some(vec![4, 5]));
        assert_eq!(cut_points(&[10, 20], 1024, 1), None);
    }

    /// Two tracks encoded as one gapless piece: each gets about its own
    /// length in whole frames, and together they're the whole encode.
    #[test]
    fn encodes_an_album_gapless() {
        if resolve("").is_none() {
            eprintln!("no encoder on this system; skipped");
            return;
        }
        let dir = std::env::temp_dir().join(format!("dh-gapless-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let tone = |secs: f32, hz: f32| -> Vec<i16> {
            (0..(44100.0 * secs) as usize)
                .flat_map(|i| {
                    let v = ((i as f32 * hz * std::f32::consts::TAU / 44100.0).sin() * 9000.0) as i16;
                    [v, v]
                })
                .collect()
        };
        let a = dir.join("a.wav");
        let b = dir.join("b.wav");
        audio::write_wav(&a, &tone(1.5, 440.0)).unwrap();
        audio::write_wav(&b, &tone(1.0, 660.0)).unwrap();
        let mut read = Vec::new();
        let album = encode_album(&[a, b], "atrac3", "", &mut |i| read.push(i)).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(read, vec![0, 1]);
        assert_eq!((album.codec, album.frame_size), (0, 384));
        let frames: Vec<usize> = album.tracks.iter().map(|t| t.len() / 384).collect();
        // 1.5 s = 64.6 frames of 1024 samples.
        assert!((64..=66).contains(&frames[0]), "{frames:?}");
        assert!((43..=50).contains(&frames[1]), "{frames:?}");
        assert!(album.tracks.iter().all(|t| t.len() % 384 == 0));
    }

    /// Encodes a short tone with the real encoder in both long-play modes
    /// and checks the output has the right frame size for the recorder.
    #[test]
    fn encodes_lp2_and_lp4() {
        if resolve("").is_none() {
            eprintln!("no encoder on this system; skipped");
            return;
        }
        let pcm: Vec<i16> = (0..44100 * 2)
            .flat_map(|i| {
                let v = ((i as f32 * 440.0 * std::f32::consts::TAU / 44100.0).sin() * 9000.0) as i16;
                [v, v]
            })
            .collect();
        for (kind, frame) in [(AtracKind::Lp2, 384), (AtracKind::Lp4, 192)] {
            let data = encode_pcm(&pcm, kind, "").unwrap();
            assert!(!data.is_empty());
            assert_eq!(data.len() % frame, 0, "{kind:?} length {} not whole frames", data.len());
            // 2 s of audio: 1024 samples per frame, about 86 frames.
            let frames = data.len() / frame;
            assert!((80..=100).contains(&frames), "{kind:?}: {frames} frames");
        }
    }

    /// ATRAC3plus (Hi-MD's Hi-SP) from the same encoder.
    #[test]
    fn encodes_atrac3plus() {
        if resolve("").is_none() {
            return;
        }
        let pcm: Vec<i16> = (0..44100 * 2)
            .flat_map(|i| {
                let v = ((i as f32 * 440.0 * std::f32::consts::TAU / 44100.0).sin() * 9000.0) as i16;
                [v, v]
            })
            .collect();
        let e = encode_pcm_codec(&pcm, "atrac3plus", "").unwrap();
        eprintln!("atrac3plus: codec {} params {:02x?} frame {} bytes, {} frames", e.codec, e.params, e.frame_size, e.data.len() / e.frame_size);
        assert_eq!(e.codec, 1);
        assert_eq!(e.data.len() % e.frame_size, 0);
    }
}
