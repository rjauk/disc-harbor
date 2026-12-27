//! Recording from an input on this computer (a turntable or tape deck on
//! the line-in, a USB turntable...). The sound goes straight into a WAV
//! file in a temporary folder, so nothing is lost if anything goes wrong;
//! the loudness of every 10 ms is kept for finding the tracks, and a level
//! meter shows how loud it is. It can also be heard through the speakers.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::collections::VecDeque;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};

use crate::split::PER_SEC;

/// The sound inputs on this computer, the one Windows uses by default first.
pub fn input_devices() -> Vec<String> {
    let host = cpal::default_host();
    let mut names: Vec<String> = host.input_devices().map(|it| it.filter_map(|d| d.name().ok()).collect()).unwrap_or_default();
    names.dedup();
    if let Some(def) = host.default_input_device().and_then(|d| d.name().ok()) {
        if let Some(i) = names.iter().position(|n| *n == def) {
            let n = names.remove(i);
            names.insert(0, n);
        }
    }
    names
}

/// Linux: a tip when the desktop sound server's tools are missing, so the
/// inputs can only be reached the old way (where every choice records the
/// default input). Checked once.
pub fn missing_tools_hint() -> Option<&'static str> {
    #[cfg(target_os = "linux")]
    {
        static OK: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if !*OK.get_or_init(crate::pulse::available) {
            return Some("To choose between the line-in, microphone and other inputs, install the sound server's tools (sudo apt install pulseaudio-utils), then restart Disc Harbor. Until then, recording uses the input chosen in your sound settings.");
        }
    }
    None
}

/// What a source is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SourceKind {
    /// A sound input: line-in, microphone, USB turntable...
    Input,
    /// Everything this computer plays.
    Everything,
    /// One app (a row of Windows' Volume Mixer).
    App,
}

/// Something to record from.
#[derive(Clone, Debug, PartialEq)]
pub struct Source {
    /// How it's remembered: the input's name, "app:spotify.exe", or `EVERYTHING`.
    pub key: String,
    pub label: String,
    pub kind: SourceKind,
    /// An app playing sound right now.
    pub active: bool,
}

pub const EVERYTHING: &str = "loopback:everything";

/// Everything that can be recorded: the inputs, all the computer plays,
/// and the apps in the Volume Mixer.
pub fn sources() -> Vec<Source> {
    // Linux: the desktop's sound server lists the real inputs and their
    // connectors (line-in, microphone); the sound library's own list only
    // reaches the default one, whichever is picked.
    #[cfg(target_os = "linux")]
    if let Some(list) = crate::pulse::available().then(crate::pulse::sources).flatten() {
        let mut v: Vec<Source> = list.iter().map(|s| Source { key: s.key(), label: s.label(), kind: SourceKind::Input, active: false }).collect();
        v.push(Source { key: EVERYTHING.into(), label: "Everything this computer plays".into(), kind: SourceKind::Everything, active: false });
        return v;
    }
    let mut v: Vec<Source> = input_devices().into_iter().map(|n| Source { key: n.clone(), label: n, kind: SourceKind::Input, active: false }).collect();
    if cfg!(windows) {
        v.push(Source { key: EVERYTHING.into(), label: "Everything this computer plays".into(), kind: SourceKind::Everything, active: false });
    }
    for a in crate::appsound::playing_apps() {
        v.push(Source { key: format!("app:{}", a.exe), label: a.name, kind: SourceKind::App, active: a.active });
    }
    v
}

/// What the window shows while an input is open.
#[derive(Default)]
pub struct Live {
    /// The loudest sample since the meter last looked (0..1), left and right.
    pub peak: [f32; 2],
    /// Something reached full scale (too loud: it will sound distorted).
    pub clipped: bool,
    /// Loudness (dB) of every 10 ms recorded.
    pub env: Vec<f32>,
    /// Sound frames recorded (per channel).
    pub frames: u64,
    /// Where the recording was paused and carried on (index into `env`).
    pub breaks: Vec<usize>,
    pub error: Option<String>,
}

enum Msg {
    Audio(Vec<i16>),
    Stop,
}

/// Where the sound comes from while a source is open.
enum Capture {
    Device(cpal::Stream),
    /// An app's or the whole computer's sound, read by its own thread.
    Loopback(Arc<AtomicBool>, Option<std::thread::JoinHandle<()>>),
    /// Linux: an input of the desktop's sound server (or everything it plays).
    #[cfg(target_os = "linux")]
    Server(crate::pulse::Capture, bool),
}

/// An open input: the level meter runs; the sound is kept only while recording.
pub struct Recorder {
    capture: Capture,
    monitor: Option<cpal::Stream>,
    pub rate: u32,
    /// The source's name as shown.
    pub device: String,
    pub key: String,
    pub path: PathBuf,
    pub live: Arc<Mutex<Live>>,
    recording: Arc<AtomicBool>,
    /// Line Sync: waiting for the sound to start, then recording.
    armed: Arc<AtomicBool>,
    hear: Arc<AtomicBool>,
    ring: Arc<Mutex<VecDeque<[i16; 2]>>>,
    tx: Sender<Msg>,
    writer: Option<std::thread::JoinHandle<()>>,
}

/// The folder recordings are kept in until they are saved as tracks.
pub fn temp_folder() -> PathBuf {
    std::env::temp_dir().join("DiscHarbor").join("recordings")
}

/// Recordings left from earlier (not saved as tracks, or after a crash).
pub fn leftovers() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(temp_folder())
        .map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "wav")).collect())
        .unwrap_or_default();
    v.sort();
    v
}

fn wav_header(rate: u32, data_len: u32) -> [u8; 44] {
    let mut h = [0u8; 44];
    h[..4].copy_from_slice(b"RIFF");
    h[4..8].copy_from_slice(&(36u32.saturating_add(data_len)).to_le_bytes());
    h[8..16].copy_from_slice(b"WAVEfmt ");
    h[16..20].copy_from_slice(&16u32.to_le_bytes());
    h[20..22].copy_from_slice(&1u16.to_le_bytes());
    h[22..24].copy_from_slice(&2u16.to_le_bytes());
    h[24..28].copy_from_slice(&rate.to_le_bytes());
    h[28..32].copy_from_slice(&(rate * 4).to_le_bytes());
    h[32..34].copy_from_slice(&4u16.to_le_bytes());
    h[34..36].copy_from_slice(&16u16.to_le_bytes());
    h[36..40].copy_from_slice(b"data");
    h[40..44].copy_from_slice(&data_len.to_le_bytes());
    h
}

/// Save 16-bit stereo sound at `rate` as a WAV file.
pub fn write_wav(path: &Path, samples: &[i16], rate: u32) -> std::io::Result<()> {
    let mut out = Vec::with_capacity(44 + samples.len() * 2);
    out.extend_from_slice(&wav_header(rate, (samples.len() * 2) as u32));
    for s in samples {
        out.extend_from_slice(&s.to_le_bytes());
    }
    std::fs::write(path, out)
}

/// Loudness in dB of a block (sum of squares of the mono mix, frames).
fn block_db(sum_sq: f64, frames: usize) -> f32 {
    let ms = sum_sq / frames.max(1) as f64 / (32768.0 * 32768.0);
    (10.0 * ms.max(1e-10).log10()) as f32
}

/// Line Sync: notices when a quiet source starts playing. It learns the
/// source's quiet (hiss, or silence) for a moment first, then waits for
/// sound clearly above it for most of 0.2 s, so a click doesn't count.
pub struct SoundStart {
    block: usize,
    sum: f64,
    n: usize,
    /// The quietest 10 ms heard (not counting pure digital silence).
    floor: f32,
    blocks: usize,
    recent: VecDeque<bool>,
}

impl SoundStart {
    pub fn new(rate: u32) -> Self {
        SoundStart { block: (rate as usize / PER_SEC).max(1), sum: 0.0, n: 0, floor: -100.0, blocks: 0, recent: VecDeque::new() }
    }

    /// Feed sound (16-bit stereo): true once it has started.
    pub fn feed(&mut self, buf: &[i16]) -> bool {
        for f in buf.chunks_exact(2) {
            let m = (f[0] as f64 + f[1] as f64) * 0.5;
            self.sum += m * m;
            self.n += 1;
            if self.n < self.block {
                continue;
            }
            let db = block_db(self.sum, self.n);
            self.sum = 0.0;
            self.n = 0;
            self.blocks += 1;
            // A third of a second to learn the quiet; after that it can only
            // get quieter (a source that was silent stays silent).
            let learning = self.blocks <= PER_SEC / 3;
            if db > -90.0 && ((self.floor <= -90.0 && learning) || db < self.floor) {
                self.floor = db;
            }
            if learning {
                continue;
            }
            let threshold = (self.floor + 15.0).clamp(-55.0, -40.0);
            self.recent.push_back(db > threshold);
            if self.recent.len() > 20 {
                self.recent.pop_front();
            }
            if self.recent.iter().filter(|l| **l).count() >= 15 {
                return true;
            }
        }
        false
    }
}

impl Recorder {
    /// Open the source `key` (an input's name, "app:...", or `EVERYTHING`):
    /// the meter starts; nothing is kept yet.
    pub fn open(key: &str, ctx: eframe::egui::Context) -> Result<Recorder, String> {
        let (tx, rx) = std::sync::mpsc::channel::<Msg>();
        let live = Arc::new(Mutex::new(Live::default()));
        #[cfg(target_os = "linux")]
        let server = if key.starts_with(crate::pulse::KEY) || (key == EVERYTHING && crate::pulse::available()) {
            let tx2 = tx.clone();
            let send: Box<dyn Fn(Vec<i16>) + Send> = Box::new(move |v| {
                let _ = tx2.send(Msg::Audio(v));
            });
            if key == EVERYTHING {
                let cap = crate::pulse::start("@DEFAULT_MONITOR@", None, 48000, send)?;
                Some((Capture::Server(cap, false), 48000, "Everything this computer plays".to_string()))
            } else {
                let (name, port) = crate::pulse::parse_key(key).unwrap_or_default();
                let found = crate::pulse::sources().unwrap_or_default().into_iter().find(|s| s.name == name && s.port.as_ref().map(|p| &p.0) == port.as_ref());
                let Some(src) = found else {
                    return Err("That input isn't there any more (unplugged?): press Look again".into());
                };
                let cap = crate::pulse::start(&src.name, port.as_deref(), src.rate, send)?;
                Some((Capture::Server(cap, true), src.rate, src.label()))
            }
        } else {
            None
        };
        #[cfg(not(target_os = "linux"))]
        let server: Option<(Capture, u32, String)> = None;
        let (capture, rate, device) = if let Some(s) = server {
            s
        } else if key == EVERYTHING || key.starts_with("app:") {
            let (target, label) = if key == EVERYTHING {
                (crate::appsound::Target::Everything, "Everything this computer plays".to_string())
            } else {
                let exe = &key[4..];
                let apps = crate::appsound::playing_apps();
                let app = apps.iter().find(|a| a.exe == exe).ok_or_else(|| format!("{exe} isn't running, or hasn't played any sound yet: start it playing, then press Look again"))?;
                (crate::appsound::Target::App(app.pid), app.name.clone())
            };
            let stop = Arc::new(AtomicBool::new(false));
            let tx2 = tx.clone();
            let h = crate::appsound::start(target, Box::new(move |v| { let _ = tx2.send(Msg::Audio(v)); }), stop.clone())?;
            (Capture::Loopback(stop, Some(h)), crate::appsound::RATE, label)
        } else {
            let host = cpal::default_host();
            let dev = host
                .input_devices()
                .map_err(|e| format!("Couldn't list the sound inputs ({e})"))?
                .find(|d| d.name().ok().as_deref() == Some(key))
                .or_else(|| host.default_input_device())
                .ok_or("No sound input was found on this computer")?;
            let cfg = dev.default_input_config().map_err(|e| format!("The input can't be used: {e}"))?;
            let fmt = cfg.sample_format();
            let cfg: cpal::StreamConfig = cfg.into();
            let stream = match fmt {
                cpal::SampleFormat::F32 => build::<f32>(&dev, &cfg, tx.clone(), live.clone()),
                cpal::SampleFormat::I16 => build::<i16>(&dev, &cfg, tx.clone(), live.clone()),
                cpal::SampleFormat::U16 => build::<u16>(&dev, &cfg, tx.clone(), live.clone()),
                cpal::SampleFormat::I32 => build::<i32>(&dev, &cfg, tx.clone(), live.clone()),
                other => Err(format!("The input uses a sample format ({other}) this app can't record")),
            }?;
            stream.play().map_err(|e| format!("The input wouldn't start: {e}"))?;
            (Capture::Device(stream), cfg.sample_rate.0, dev.name().unwrap_or_default())
        };
        std::fs::create_dir_all(temp_folder()).map_err(|e| format!("Couldn't make a folder for the recording ({e})"))?;
        let path = temp_folder().join(format!("recording-{}.wav", chrono::Local::now().format("%Y%m%d-%H%M%S")));
        let recording = Arc::new(AtomicBool::new(false));
        let armed = Arc::new(AtomicBool::new(false));
        let hear = Arc::new(AtomicBool::new(false));
        let ring = Arc::new(Mutex::new(VecDeque::new()));
        let writer = {
            let (live, recording, armed, hear, ring, path) = (live.clone(), recording.clone(), armed.clone(), hear.clone(), ring.clone(), path.clone());
            std::thread::Builder::new()
                .name("recorder".into())
                .spawn(move || write_loop(rx, rate, &path, &live, &recording, &armed, &hear, &ring, &ctx))
                .map_err(|e| format!("Couldn't start recording ({e})"))?
        };
        Ok(Recorder { capture, monitor: None, rate, device, key: key.to_string(), path, live, recording, armed, hear, ring, tx, writer: Some(writer) })
    }

    /// Line Sync: start recording by itself as soon as the source starts
    /// playing (keeping the second before, so nothing is cut off); or stop
    /// waiting.
    pub fn sync(&self, on: bool) {
        self.armed.store(on && !self.recording(), Relaxed);
    }

    /// Waiting for the sound to start (Line Sync).
    pub fn armed(&self) -> bool {
        self.armed.load(Relaxed)
    }

    /// Whether listening along makes sense: not for sound that is
    /// already coming out of the speakers.
    pub fn can_hear(&self) -> bool {
        match &self.capture {
            Capture::Device(_) => true,
            Capture::Loopback(..) => false,
            #[cfg(target_os = "linux")]
            Capture::Server(_, input) => *input,
        }
    }

    /// The input's own volume in the sound server (percent), if it has one
    /// Disc Harbor can change (Linux).
    pub fn input_volume(&self) -> Option<u32> {
        #[cfg(target_os = "linux")]
        if let (Capture::Server(_, true), Some((name, _))) = (&self.capture, crate::pulse::parse_key(&self.key)) {
            return crate::pulse::volume(&name);
        }
        None
    }

    pub fn set_input_volume(&self, percent: u32) {
        #[cfg(target_os = "linux")]
        if let Some((name, _)) = crate::pulse::parse_key(&self.key) {
            crate::pulse::set_volume(&name, percent);
        }
        let _ = percent;
    }

    pub fn recording(&self) -> bool {
        self.recording.load(Relaxed)
    }

    /// Start or carry on keeping the sound (a carry-on marks a side change).
    pub fn record(&self, on: bool) {
        self.armed.store(false, Relaxed);
        self.recording.store(on, Relaxed);
    }

    /// Hear the input through the speakers (or stop).
    pub fn hear(&mut self, on: bool) -> Result<(), String> {
        let on = on && self.can_hear();
        self.hear.store(on, Relaxed);
        if on && self.monitor.is_none() {
            self.monitor = Some(open_output(self.ring.clone(), self.rate)?);
        } else if !on {
            self.monitor = None;
            self.ring.lock().unwrap_or_else(|e| e.into_inner()).clear();
        }
        Ok(())
    }

    /// Stop: the recording file is finished and closed.
    pub fn close(mut self) -> PathBuf {
        self.finish();
        self.path.clone()
    }

    fn finish(&mut self) {
        match &mut self.capture {
            Capture::Device(s) => {
                let _ = s.pause();
            }
            Capture::Loopback(stop, h) => {
                stop.store(true, Relaxed);
                if let Some(h) = h.take() {
                    let _ = h.join();
                }
            }
            #[cfg(target_os = "linux")]
            Capture::Server(c, _) => c.stop(),
        }
        self.monitor = None;
        let _ = self.tx.send(Msg::Stop);
        if let Some(w) = self.writer.take() {
            let _ = w.join();
        }
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.finish();
    }
}

fn build<T>(dev: &cpal::Device, cfg: &cpal::StreamConfig, tx: Sender<Msg>, live: Arc<Mutex<Live>>) -> Result<cpal::Stream, String>
where
    T: cpal::SizedSample,
    f32: cpal::FromSample<T>,
{
    let channels = cfg.channels as usize;
    dev.build_input_stream(
        cfg,
        move |data: &[T], _| {
            if channels == 0 {
                return;
            }
            // Stereo 16-bit: a mono input is copied to both sides; only the
            // first two channels of a bigger one are kept.
            let mut out = Vec::with_capacity(data.len() / channels * 2);
            for f in data.chunks(channels) {
                let l: f32 = cpal::Sample::to_sample::<f32>(f[0]);
                let r: f32 = if channels > 1 { cpal::Sample::to_sample::<f32>(f[1]) } else { l };
                out.push((l * 32767.0).round().clamp(-32768.0, 32767.0) as i16);
                out.push((r * 32767.0).round().clamp(-32768.0, 32767.0) as i16);
            }
            let _ = tx.send(Msg::Audio(out));
        },
        move |e| {
            live.lock().unwrap_or_else(|e| e.into_inner()).error = Some(format!("The input stopped working: {e}"));
        },
        None,
    )
    .map_err(|e| format!("The input can't be opened: {e}"))
}

#[allow(clippy::too_many_arguments)]
fn write_loop(rx: Receiver<Msg>, rate: u32, path: &Path, live: &Mutex<Live>, recording: &AtomicBool, armed: &AtomicBool, hear: &AtomicBool, ring: &Mutex<VecDeque<[i16; 2]>>, ctx: &eframe::egui::Context) {
    let block = (rate as usize / PER_SEC).max(1);
    // Line Sync: the last second heard while waiting, and the listener.
    let mut before: VecDeque<Vec<i16>> = VecDeque::new();
    let mut sync: Option<SoundStart> = None;
    let mut file: Option<std::io::BufWriter<std::fs::File>> = None;
    let mut data_len: u64 = 0;
    let (mut sum, mut n) = (0f64, 0usize);
    let mut was_recording = false;
    let mut last_header = std::time::Instant::now();
    let mut last_paint = std::time::Instant::now();
    let fix_header = |f: &mut std::io::BufWriter<std::fs::File>, len: u64| {
        let _ = f.flush();
        let inner = f.get_mut();
        let len = len.min(u32::MAX as u64 - 36) as u32;
        let _ = inner.seek(SeekFrom::Start(0)).and_then(|_| inner.write_all(&wav_header(rate, len))).and_then(|_| inner.seek(SeekFrom::End(0)));
    };
    for msg in rx {
        let Msg::Audio(mut buf) = msg else { break };
        // What has just come in (for listening along, which has heard the rest).
        let fresh = buf.len();
        if armed.load(Relaxed) && !recording.load(Relaxed) {
            let started = sync.get_or_insert_with(|| SoundStart::new(rate)).feed(&buf);
            before.push_back(buf.clone());
            while before.iter().map(|b| b.len() / 2).sum::<usize>() - before.front().map_or(0, |b| b.len() / 2) >= rate as usize {
                before.pop_front();
            }
            if started {
                // Keep the second before the sound began, then record on.
                let all: Vec<i16> = before.drain(..).flatten().collect();
                buf = all;
                sync = None;
                armed.store(false, Relaxed);
                recording.store(true, Relaxed);
            }
        } else {
            before.clear();
            sync = None;
        }
        let rec = recording.load(Relaxed);
        {
            let mut lv = live.lock().unwrap_or_else(|e| e.into_inner());
            for f in buf.chunks_exact(2) {
                for ch in 0..2 {
                    let v = f[ch].unsigned_abs() as f32 / 32768.0;
                    if v > lv.peak[ch] {
                        lv.peak[ch] = v;
                    }
                    if f[ch].unsigned_abs() >= 32700 {
                        lv.clipped = true;
                    }
                }
            }
            if rec {
                if !was_recording && lv.frames > 0 {
                    let at = lv.env.len();
                    lv.breaks.push(at);
                }
                for f in buf.chunks_exact(2) {
                    let m = (f[0] as f64 + f[1] as f64) * 0.5;
                    sum += m * m;
                    n += 1;
                    if n == block {
                        lv.env.push(block_db(sum, n));
                        sum = 0.0;
                        n = 0;
                    }
                }
                lv.frames += (buf.len() / 2) as u64;
            }
        }
        was_recording = rec;
        if rec {
            if file.is_none() {
                match std::fs::File::create(path) {
                    Ok(mut f) => {
                        let _ = f.write_all(&wav_header(rate, 0));
                        file = Some(std::io::BufWriter::with_capacity(1 << 20, f));
                    }
                    Err(e) => {
                        live.lock().unwrap_or_else(|e| e.into_inner()).error = Some(format!("Couldn't save the recording ({e})"));
                        recording.store(false, Relaxed);
                        continue;
                    }
                }
            }
            if let Some(f) = file.as_mut() {
                let bytes: Vec<u8> = buf.iter().flat_map(|s| s.to_le_bytes()).collect();
                if let Err(e) = f.write_all(&bytes) {
                    live.lock().unwrap_or_else(|e| e.into_inner()).error = Some(format!("Couldn't save the recording ({e}); is the disk full?"));
                    recording.store(false, Relaxed);
                }
                data_len += bytes.len() as u64;
                // Every few seconds the file is made complete, so even a
                // crash leaves a recording that opens.
                if last_header.elapsed().as_secs() >= 3 {
                    fix_header(f, data_len);
                    last_header = std::time::Instant::now();
                }
            }
        }
        if hear.load(Relaxed) {
            let mut r = ring.lock().unwrap_or_else(|e| e.into_inner());
            r.extend(buf[buf.len() - fresh..].chunks_exact(2).map(|f| [f[0], f[1]]));
            // A quarter of a second behind at most.
            let max = rate as usize / 4;
            while r.len() > max {
                r.pop_front();
            }
        }
        if last_paint.elapsed().as_millis() >= 60 {
            ctx.request_repaint();
            last_paint = std::time::Instant::now();
        }
    }
    if let Some(mut f) = file {
        fix_header(&mut f, data_len);
    }
}

/// Play what is put in `ring` (frames at `rate`) through the speakers.
pub fn open_output(ring: Arc<Mutex<VecDeque<[i16; 2]>>>, rate: u32) -> Result<cpal::Stream, String> {
    let dev = cpal::default_host().default_output_device().ok_or("No sound output was found on this computer")?;
    let cfg = dev.default_output_config().map_err(|e| format!("The sound output can't be used: {e}"))?;
    let fmt = cfg.sample_format();
    let cfg: cpal::StreamConfig = cfg.into();
    let stream = match fmt {
        cpal::SampleFormat::F32 => out_stream::<f32>(&dev, &cfg, ring, rate),
        cpal::SampleFormat::I16 => out_stream::<i16>(&dev, &cfg, ring, rate),
        cpal::SampleFormat::U16 => out_stream::<u16>(&dev, &cfg, ring, rate),
        cpal::SampleFormat::I32 => out_stream::<i32>(&dev, &cfg, ring, rate),
        other => Err(format!("The sound output uses a sample format ({other}) this app can't play to")),
    }?;
    stream.play().map_err(|e| format!("The sound output wouldn't start: {e}"))?;
    Ok(stream)
}

fn out_stream<T: cpal::SizedSample + cpal::FromSample<f32>>(dev: &cpal::Device, cfg: &cpal::StreamConfig, ring: Arc<Mutex<VecDeque<[i16; 2]>>>, rate: u32) -> Result<cpal::Stream, String> {
    let channels = cfg.channels as usize;
    let step = rate as f64 / cfg.sample_rate.0 as f64;
    let mut pos = 0f64;
    let mut cur = [0i16; 2];
    dev.build_output_stream(
        cfg,
        move |out: &mut [T], _| {
            let Ok(mut r) = ring.try_lock() else {
                out.iter_mut().for_each(|s| *s = T::from_sample(0.0f32));
                return;
            };
            for f in out.chunks_mut(channels.max(1)) {
                // As many input frames as this output frame moves on.
                pos += step;
                while pos >= 1.0 {
                    pos -= 1.0;
                    cur = r.pop_front().unwrap_or([0, 0]);
                }
                for (c, s) in f.iter_mut().enumerate() {
                    *s = T::from_sample(cur[c.min(1)] as f32 / 32768.0);
                }
            }
        },
        |e| eprintln!("sound output: {e}"),
        None,
    )
    .map_err(|e| format!("The sound output can't be opened: {e}"))
}

/// A recording file's sample rate and length (frames).
pub fn wav_info(path: &Path) -> Result<(u32, u64), String> {
    let mut f = std::fs::File::open(path).map_err(|e| format!("Couldn't open the recording ({e})"))?;
    let mut h = [0u8; 44];
    f.read_exact(&mut h).map_err(|_| "The recording is empty".to_string())?;
    if &h[..4] != b"RIFF" || &h[36..40] != b"data" {
        return Err("This isn't one of Disc Harbor's recordings".into());
    }
    let rate = u32::from_le_bytes([h[24], h[25], h[26], h[27]]);
    // The real size (a crash may have left the header a little behind).
    let len = f.metadata().map(|m| m.len()).unwrap_or(44).saturating_sub(44);
    Ok((rate, len / 4))
}

/// Frames `from..to` of a recording (interleaved stereo).
pub fn read_frames(path: &Path, from: u64, to: u64) -> Result<Vec<i16>, String> {
    let mut f = std::fs::File::open(path).map_err(|e| format!("Couldn't open the recording ({e})"))?;
    let (_, len) = wav_info(path)?;
    let (from, to) = (from.min(len), to.min(len));
    f.seek(SeekFrom::Start(44 + from * 4)).map_err(|e| e.to_string())?;
    let mut bytes = vec![0u8; ((to.saturating_sub(from)) * 4) as usize];
    f.read_exact(&mut bytes).map_err(|e| format!("Couldn't read the recording ({e})"))?;
    Ok(bytes.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect())
}

/// The loudness list of a recording file (for one left from earlier).
pub fn scan(path: &Path, progress: &dyn Fn(f32)) -> Result<(u32, u64, Vec<f32>), String> {
    let (rate, frames) = wav_info(path)?;
    let mut f = std::io::BufReader::with_capacity(1 << 20, std::fs::File::open(path).map_err(|e| e.to_string())?);
    f.seek(SeekFrom::Start(44)).map_err(|e| e.to_string())?;
    let block = (rate as usize / PER_SEC).max(1);
    let mut env = Vec::with_capacity(frames as usize / block + 1);
    let mut buf = vec![0u8; block * 4];
    let mut done = 0u64;
    while done + block as u64 <= frames {
        if f.read_exact(&mut buf).is_err() {
            break;
        }
        let mut sum = 0f64;
        for fr in buf.chunks_exact(4) {
            let m = (i16::from_le_bytes([fr[0], fr[1]]) as f64 + i16::from_le_bytes([fr[2], fr[3]]) as f64) * 0.5;
            sum += m * m;
        }
        env.push(block_db(sum, block));
        done += block as u64;
        if env.len() % (PER_SEC * 60) == 0 {
            progress(done as f32 / frames.max(1) as f32);
        }
    }
    Ok((rate, frames, env))
}

/// One track to save from a recording.
#[derive(Clone, Debug)]
pub struct SaveTrack {
    /// Frames `from..to` of the recording.
    pub from: u64,
    pub to: u64,
    pub tags: Vec<(String, String)>,
    pub path: PathBuf,
}

pub struct SaveJob {
    pub wav: PathBuf,
    pub rate: u32,
    pub tracks: Vec<SaveTrack>,
    pub flac: bool,
    pub clicks: bool,
    /// Mains hum to remove (50 or 60 Hz), 0 = none.
    pub hum: u8,
    pub cover: Option<Vec<u8>>,
    pub cover_file: bool,
}

/// Save each track of a recording as its own file. `progress` hears
/// (track, 0..1); `saved` each file written.
pub fn save(job: &SaveJob, cancel: &AtomicBool, progress: &dyn Fn(usize, f32), saved: &dyn Fn(usize, PathBuf)) -> Result<(), String> {
    let mut cover_saved = false;
    for (i, t) in job.tracks.iter().enumerate() {
        if cancel.load(Relaxed) {
            return Err("Stopped".into());
        }
        progress(i, 0.05);
        let mut s = read_frames(&job.wav, t.from, t.to)?;
        if job.clicks {
            progress(i, 0.2);
            crate::split::remove_clicks(&mut s, job.rate);
        }
        if job.hum == 50 || job.hum == 60 {
            progress(i, 0.35);
            crate::split::remove_hum(&mut s, job.rate, job.hum as f32);
        }
        crate::split::fade_ends(&mut s, job.rate);
        progress(i, 0.5);
        if let Some(dir) = t.path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("Couldn't make the folder {} ({e})", dir.display()))?;
        }
        // Written beside the final name first, so a stop never leaves a
        // half-written file with the real name.
        let part = t.path.with_extension("part");
        if job.flac {
            let bytes = crate::flacfile::encode_at(&s, job.rate, &t.tags, job.cover.as_deref())?;
            std::fs::write(&part, bytes).map_err(|e| format!("Couldn't save {} ({e})", t.path.display()))?;
        } else {
            write_wav(&part, &s, job.rate).map_err(|e| format!("Couldn't save {} ({e})", t.path.display()))?;
        }
        let _ = std::fs::remove_file(&t.path);
        std::fs::rename(&part, &t.path).map_err(|e| format!("Couldn't save {} ({e})", t.path.display()))?;
        if job.cover_file && !cover_saved {
            if let (Some(img), Some(dir)) = (&job.cover, t.path.parent()) {
                let name = if img.starts_with(&[0x89, b'P']) { "cover.png" } else { "cover.jpg" };
                if !dir.join(name).exists() {
                    let _ = std::fs::write(dir.join(name), img);
                }
                cover_saved = true;
            }
        }
        progress(i, 1.0);
        saved(i, t.path.clone());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Records two seconds from this computer's first input, then throws
    /// the file away. Run by hand: cargo test records_from_an_input -- --ignored --nocapture
    #[test]
    #[ignore]
    fn records_from_an_input() {
        let inputs = input_devices();
        println!("inputs: {inputs:?}");
        let Some(name) = inputs.first() else { return };
        let ctx = eframe::egui::Context::default();
        let r = Recorder::open(name, ctx).unwrap();
        r.record(true);
        std::thread::sleep(std::time::Duration::from_millis(1500));
        r.record(false);
        std::thread::sleep(std::time::Duration::from_millis(300));
        r.record(true);
        std::thread::sleep(std::time::Duration::from_millis(500));
        let rate = r.rate;
        let (frames, env, breaks, err) = {
            let l = r.live.lock().unwrap();
            (l.frames, l.env.len(), l.breaks.clone(), l.error.clone())
        };
        let path = r.close();
        let info = wav_info(&path);
        println!("{name}: {rate} Hz, {frames} frames, {env} loudness blocks, breaks {breaks:?}, error {err:?}, file {info:?}");
        assert!(frames > rate as u64);
        assert_eq!(info.unwrap().1, frames);
        assert_eq!(breaks.len(), 1);
        let _ = std::fs::remove_file(&path);
    }

    /// Lists every sound input the sound library sees, with its default
    /// format, and how loud a short listen to it is. Run by hand:
    /// cargo test lists_the_inputs -- --ignored --nocapture
    #[test]
    #[ignore]
    fn lists_the_inputs() {
        let host = cpal::default_host();
        println!("host: {:?}", host.id());
        println!("default: {:?}", host.default_input_device().and_then(|d| d.name().ok()));
        for d in host.input_devices().unwrap() {
            let name = d.name().unwrap_or_default();
            let cfg = d.default_input_config();
            println!("input {name:?}: {cfg:?}");
        }
        for s in sources() {
            println!("source {:?} {:?} {}", s.kind, s.key, s.label);
            if s.kind != SourceKind::Input {
                continue;
            }
            let ctx = eframe::egui::Context::default();
            match Recorder::open(&s.key, ctx) {
                Ok(r) => {
                    std::thread::sleep(std::time::Duration::from_millis(700));
                    let l = r.live.lock().unwrap();
                    println!("   opened as {:?} at {} Hz: peak {:?} clipped {} error {:?}", r.device, r.rate, l.peak, l.clipped, l.error);
                }
                Err(e) => println!("   {e}"),
            }
        }
    }

    /// `secs` of hiss (`amp` loud) then `tone_secs` of a 440 Hz tone, in
    /// 10 ms buffers like an input sends.
    fn hiss_then_tone(rate: u32, secs: f32, amp: f32, tone_secs: f32, tone: f32) -> Vec<Vec<i16>> {
        let mut seed = 12345u32;
        let n = (rate as f32 * (secs + tone_secs)) as usize;
        let quiet = (rate as f32 * secs) as usize;
        let s: Vec<i16> = (0..n)
            .flat_map(|i| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let noise = ((seed >> 16) as f32 / 32768.0 - 1.0) * amp;
                let t = if i >= quiet { (i as f32 * 440.0 * 2.0 * std::f32::consts::PI / rate as f32).sin() * tone } else { 0.0 };
                let v = (noise + t) as i16;
                [v, v]
            })
            .collect();
        s.chunks(rate as usize / 100 * 2).map(|c| c.to_vec()).collect()
    }

    #[test]
    fn line_sync_hears_the_sound_start_and_not_the_hiss() {
        let rate = 44100;
        // A deck's hiss alone never starts it.
        let mut d = SoundStart::new(rate);
        assert!(!hiss_then_tone(rate, 5.0, 60.0, 0.0, 0.0).iter().any(|b| d.feed(b)));
        // Music after the hiss does, within a quarter of a second.
        let mut d = SoundStart::new(rate);
        let at = hiss_then_tone(rate, 2.0, 60.0, 1.0, 6000.0).iter().position(|b| d.feed(b)).unwrap();
        assert!((200..=225).contains(&at), "{at}");
        // From an app: silence, then quiet music (about -40 dB).
        let mut d = SoundStart::new(rate);
        let at = hiss_then_tone(rate, 1.0, 0.0, 1.0, 450.0).iter().position(|b| d.feed(b)).unwrap();
        assert!((100..=125).contains(&at), "{at}");
        // A single click doesn't.
        let mut d = SoundStart::new(rate);
        let mut bufs = hiss_then_tone(rate, 3.0, 60.0, 0.0, 0.0);
        bufs[150].iter_mut().for_each(|v| *v = 20000);
        assert!(!bufs.iter().any(|b| d.feed(b)));
    }

    #[test]
    fn line_sync_records_from_just_before_the_sound() {
        let rate = 44100;
        let path = std::env::temp_dir().join(format!("dh-sync-{}.wav", std::process::id()));
        let (tx, rx) = std::sync::mpsc::channel();
        let live = Arc::new(Mutex::new(Live::default()));
        let (recording, armed, hear) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(true)), Arc::new(AtomicBool::new(false)));
        let ring = Arc::new(Mutex::new(VecDeque::new()));
        let w = {
            let (live, recording, armed, hear, ring, path) = (live.clone(), recording.clone(), armed.clone(), hear.clone(), ring.clone(), path.clone());
            std::thread::spawn(move || write_loop(rx, rate, &path, &live, &recording, &armed, &hear, &ring, &eframe::egui::Context::default()))
        };
        for b in hiss_then_tone(rate, 3.0, 60.0, 2.0, 6000.0) {
            tx.send(Msg::Audio(b)).unwrap();
        }
        tx.send(Msg::Stop).unwrap();
        w.join().unwrap();
        assert!(recording.load(Relaxed) && !armed.load(Relaxed));
        let l = live.lock().unwrap();
        // Two seconds of tone plus about a second of hiss before it.
        let secs = l.frames as f32 / rate as f32;
        assert!((2.8..3.1).contains(&secs), "{secs}");
        let first_loud = l.env.iter().position(|d| *d > -30.0).unwrap();
        assert!((70..=100).contains(&first_loud), "{first_loud}");
        drop(l);
        let (r, frames) = wav_info(&path).unwrap();
        assert_eq!((r, frames as f32 / rate as f32 > 2.8), (rate, true));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn tracks_are_cut_from_a_recording_and_saved_with_tags() {
        let dir = std::env::temp_dir().join(format!("dh-recsave-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let wav = dir.join("rec.wav");
        let rate = 48000u32;
        let s: Vec<i16> = (0..rate * 4).flat_map(|i| {
            let v = ((i as f32 * 0.03).sin() * 9000.0) as i16;
            [v, v]
        }).collect();
        write_wav(&wav, &s, rate).unwrap();
        let track = |n: u64, name: &str| SaveTrack { from: n * rate as u64, to: (n + 2) * rate as u64, tags: vec![("TITLE".into(), name.into())], path: dir.join(format!("{name}.flac")) };
        let job = SaveJob { wav, rate, tracks: vec![track(0, "One"), track(2, "Two")], flac: true, clicks: true, hum: 50, cover: None, cover_file: false };
        let got = std::sync::Mutex::new(Vec::new());
        save(&job, &AtomicBool::new(false), &|_, _| {}, &|i, p| got.lock().unwrap().push((i, p))).unwrap();
        assert_eq!(got.lock().unwrap().len(), 2);
        let meta = crate::audio::read_meta(&dir.join("Two.flac")).unwrap();
        assert_eq!(meta.title, "Two");
        assert!((meta.secs - 2.0).abs() < 0.05, "{}", meta.secs);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_recording_file_reads_back_and_its_loudness_is_measured() {
        let dir = std::env::temp_dir().join(format!("dh-rec-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("r.wav");
        // One second of a loud tone, one of near silence.
        let rate = 48000;
        let mut s: Vec<i16> = (0..rate).flat_map(|i| {
            let v = ((i as f32 * 0.05).sin() * 16000.0) as i16;
            [v, v]
        }).collect();
        s.extend(std::iter::repeat_n(3i16, rate * 2));
        write_wav(&path, &s, rate as u32).unwrap();
        assert_eq!(wav_info(&path).unwrap(), (48000, 96000));
        let (r, frames, env) = scan(&path, &|_| {}).unwrap();
        assert_eq!((r, frames, env.len()), (48000, 96000, 200));
        assert!(env[50] > -12.0 && env[150] < -70.0, "{} {}", env[50], env[150]);
        assert_eq!(read_frames(&path, 95999, 200000).unwrap(), vec![3, 3]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
