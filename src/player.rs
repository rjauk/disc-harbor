//! Listening to music in the library on this computer, before sending it.
//!
//! A background thread decodes the file bit by bit into memory while the
//! sound card plays from it, so playback starts almost at once and seeking
//! back is instant.

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

#[derive(Default)]
struct Shared {
    /// Decoded audio: interleaved stereo at `rate`.
    samples: Mutex<Vec<f32>>,
    rate: AtomicU32,
    /// The whole file has been decoded.
    decoded_all: AtomicBool,
    /// Where playback is, in frames of the decoded audio.
    pos: Mutex<f64>,
    playing: AtomicBool,
    /// Playback reached the end of the track.
    ended: AtomicBool,
    /// f32 bits.
    volume: AtomicU32,
    /// Bumped for every new track so an old decoder stops.
    generation: AtomicU64,
    error: Mutex<Option<String>>,
    /// Counts the sound card's requests for audio: if it stops going up the
    /// sound output has stalled (its device was unplugged or switched).
    callbacks: AtomicU64,
    /// The sound output reported a problem (e.g. its device went away).
    output_failed: AtomicBool,
    /// The loudest sample played (left, right; f32 bits, 0..1) since the
    /// meters last looked.
    peak: [AtomicU32; 2],
}

pub struct Player {
    shared: Arc<Shared>,
    stream: Option<cpal::Stream>,
    /// The sound output in use (its name), to follow Windows when the
    /// default output is changed.
    device_name: String,
    /// The callback count last seen, and when it last went up.
    last_tick: (u64, std::time::Instant),
    last_device_check: std::time::Instant,
    /// Times in a row the sound output was reopened without it coming back.
    reopen_tries: u32,
    /// The library track loaded (its position in the library).
    pub track: Option<usize>,
    /// Length from the file's tags, until it is fully decoded.
    secs_hint: f64,
}

/// What `Player::watch` noticed about the sound output.
pub enum OutputNews {
    /// Reopened on this device (it had stalled, or Windows switched output).
    Reopened(String),
    /// It can't be got going again: playback was paused.
    Failed(String),
}

impl Player {
    pub fn new() -> Self {
        let shared = Arc::new(Shared::default());
        shared.volume.store(0.8f32.to_bits(), Relaxed);
        let now = std::time::Instant::now();
        Self {
            shared,
            stream: None,
            device_name: String::new(),
            last_tick: (0, now),
            last_device_check: now,
            reopen_tries: 0,
            track: None,
            secs_hint: 0.0,
        }
    }

    /// Called often while a track is loaded. Sound cards ask for audio many
    /// times a second; if they stop while playing (the device was unplugged,
    /// put to sleep or switched, e.g. headphones or Bluetooth), or Windows'
    /// default output changes, the output is opened again on the current
    /// default device and playback carries on from the same place.
    pub fn watch(&mut self) -> Option<OutputNews> {
        let now = std::time::Instant::now();
        let ticks = self.shared.callbacks.load(Relaxed);
        if ticks != self.last_tick.0 {
            self.last_tick = (ticks, now);
            self.reopen_tries = 0;
        }
        if self.stream.is_none() || self.track.is_none() {
            return None;
        }
        let playing = self.is_playing();
        let failed = self.shared.output_failed.load(Relaxed);
        let stalled = playing && now.duration_since(self.last_tick.1) > std::time::Duration::from_millis(1500);
        let mut switched = false;
        if playing && now.duration_since(self.last_device_check) > std::time::Duration::from_secs(3) {
            self.last_device_check = now;
            let current = cpal::default_host().default_output_device().and_then(|d| d.name().ok()).unwrap_or_default();
            switched = !current.is_empty() && current != self.device_name;
        }
        if !(failed || stalled || switched) {
            return None;
        }
        if self.reopen_tries >= 3 {
            self.shared.playing.store(false, Relaxed);
            self.reopen_tries = 0;
            self.last_tick.1 = now;
            return Some(OutputNews::Failed(
                "No sound is reaching the sound output. Check the speakers or headphones and Windows' sound settings, then press play again.".into(),
            ));
        }
        self.reopen_tries += 1;
        self.stream = None;
        self.last_tick.1 = now;
        match self.ensure_stream() {
            Ok(()) => Some(OutputNews::Reopened(self.device_name.clone())),
            Err(e) => {
                self.shared.playing.store(false, Relaxed);
                Some(OutputNews::Failed(e))
            }
        }
    }

    /// Start playing a file from the beginning.
    pub fn play(&mut self, index: usize, path: &Path, secs: f64) -> Result<(), String> {
        self.ensure_stream()?;
        let sh = &self.shared;
        sh.playing.store(false, Relaxed);
        let generation = {
            let mut v = sh.samples.lock().map_err(|_| "Audio playback stopped working")?;
            *v = Vec::new();
            sh.generation.fetch_add(1, Relaxed) + 1
        };
        if let Ok(mut p) = sh.pos.lock() {
            *p = 0.0;
        }
        sh.rate.store(0, Relaxed);
        sh.decoded_all.store(false, Relaxed);
        sh.ended.store(false, Relaxed);
        if let Ok(mut e) = sh.error.lock() {
            *e = None;
        }
        self.track = Some(index);
        self.secs_hint = secs;
        let shared = Arc::clone(sh);
        let path = path.to_path_buf();
        std::thread::Builder::new()
            .name("preview-decoder".into())
            .spawn(move || {
                let r = crate::audio::decode_stream(&path, &mut |rate, s| {
                    let Ok(mut v) = shared.samples.lock() else { return false };
                    if shared.generation.load(Relaxed) != generation {
                        return false;
                    }
                    if v.is_empty() {
                        shared.rate.store(rate, Relaxed);
                        // Room for the whole track up front, so the sound card is never kept waiting by a big copy.
                        v.reserve(((secs.max(1.0) + 5.0) * rate as f64 * 2.0) as usize);
                    }
                    v.extend_from_slice(s);
                    true
                });
                if shared.generation.load(Relaxed) == generation {
                    shared.decoded_all.store(true, Relaxed);
                    let empty = shared.samples.lock().map(|v| v.is_empty()).unwrap_or(true);
                    let err = match r {
                        Err(e) => Some(e),
                        Ok(()) if empty => Some("No audio could be read from this file".to_string()),
                        Ok(()) => None,
                    };
                    if let Some(e) = err {
                        shared.playing.store(false, Relaxed);
                        if let Ok(mut slot) = shared.error.lock() {
                            *slot = Some(e);
                        }
                    }
                }
            })
            .map_err(|e| format!("Couldn't start playback: {e}"))?;
        sh.playing.store(true, Relaxed);
        Ok(())
    }

    /// Pause, or carry on (from the start if the track had finished).
    pub fn toggle(&mut self) {
        if self.track.is_none() {
            return;
        }
        let sh = &self.shared;
        if sh.playing.load(Relaxed) {
            sh.playing.store(false, Relaxed);
        } else {
            if sh.ended.swap(false, Relaxed) {
                if let Ok(mut p) = sh.pos.lock() {
                    *p = 0.0;
                }
            }
            sh.playing.store(true, Relaxed);
        }
    }

    pub fn stop(&mut self) {
        let sh = &self.shared;
        sh.playing.store(false, Relaxed);
        if let Ok(mut v) = sh.samples.lock() {
            *v = Vec::new();
            sh.generation.fetch_add(1, Relaxed);
        }
        self.track = None;
    }

    pub fn is_playing(&self) -> bool {
        self.shared.playing.load(Relaxed)
    }

    /// Where playback is, in seconds.
    pub fn position(&self) -> f64 {
        let rate = self.shared.rate.load(Relaxed);
        if rate == 0 {
            return 0.0;
        }
        self.shared.pos.lock().map(|p| *p / rate as f64).unwrap_or(0.0)
    }

    /// Length of the track in seconds.
    pub fn duration(&self) -> f64 {
        let decoded = self.decoded_secs();
        if self.shared.decoded_all.load(Relaxed) && decoded > 0.0 {
            decoded
        } else {
            self.secs_hint.max(decoded)
        }
    }

    /// How much of the track is ready to play, in seconds.
    pub fn decoded_secs(&self) -> f64 {
        let rate = self.shared.rate.load(Relaxed);
        if rate == 0 {
            return 0.0;
        }
        self.shared.samples.lock().map(|v| (v.len() / 2) as f64 / rate as f64).unwrap_or(0.0)
    }

    pub fn seek(&mut self, secs: f64) {
        let rate = self.shared.rate.load(Relaxed) as f64;
        if rate == 0.0 {
            return;
        }
        let secs = secs.clamp(0.0, (self.duration() - 0.05).max(0.0));
        if let Ok(mut p) = self.shared.pos.lock() {
            *p = secs * rate;
        }
        self.shared.ended.store(false, Relaxed);
    }

    pub fn volume(&self) -> f32 {
        f32::from_bits(self.shared.volume.load(Relaxed))
    }

    pub fn set_volume(&self, v: f32) {
        self.shared.volume.store(v.clamp(0.0, 1.0).to_bits(), Relaxed);
    }

    /// How loud the sound played since last asked (left, right; 0..1, after
    /// the volume), for the meters.
    pub fn take_levels(&self) -> [f32; 2] {
        [0, 1].map(|ch| f32::from_bits(self.shared.peak[ch].swap(0, Relaxed)))
    }

    /// True once when the track has played to the end.
    pub fn take_ended(&self) -> bool {
        self.track.is_some() && self.shared.ended.swap(false, Relaxed)
    }

    pub fn take_error(&self) -> Option<String> {
        self.shared.error.lock().ok().and_then(|mut e| e.take())
    }

    /// Open the sound output the first time something is played.
    fn ensure_stream(&mut self) -> Result<(), String> {
        if self.stream.is_some() {
            return Ok(());
        }
        let host = cpal::default_host();
        let dev = host.default_output_device().ok_or("No sound output was found on this computer")?;
        let cfg = dev.default_output_config().map_err(|e| format!("The sound output can't be used: {e}"))?;
        let fmt = cfg.sample_format();
        let cfg: cpal::StreamConfig = cfg.into();
        let sh = Arc::clone(&self.shared);
        let stream = match fmt {
            cpal::SampleFormat::F32 => build::<f32>(&dev, &cfg, sh),
            cpal::SampleFormat::I16 => build::<i16>(&dev, &cfg, sh),
            cpal::SampleFormat::U16 => build::<u16>(&dev, &cfg, sh),
            cpal::SampleFormat::I32 => build::<i32>(&dev, &cfg, sh),
            other => Err(format!("The sound output uses a sample format ({other}) this app can't play to")),
        }?;
        stream.play().map_err(|e| format!("The sound output wouldn't start: {e}"))?;
        self.stream = Some(stream);
        self.device_name = dev.name().unwrap_or_default();
        self.shared.output_failed.store(false, Relaxed);
        self.last_tick.1 = std::time::Instant::now();
        self.last_device_check = self.last_tick.1;
        Ok(())
    }
}

fn build<T>(dev: &cpal::Device, cfg: &cpal::StreamConfig, sh: Arc<Shared>) -> Result<cpal::Stream, String>
where
    T: cpal::SizedSample + cpal::FromSample<f32>,
{
    let channels = cfg.channels as usize;
    let out_rate = cfg.sample_rate.0 as f64;
    let sh_err = Arc::clone(&sh);
    dev.build_output_stream(
        cfg,
        move |out: &mut [T], _| fill(out, channels, out_rate, &sh),
        move |e| {
            eprintln!("sound output: {e}");
            sh_err.output_failed.store(true, Relaxed);
        },
        None,
    )
    .map_err(|e| format!("The sound output can't be opened: {e}"))
}

/// Called by the sound card for more audio. Never waits on the decoder: if
/// the audio isn't there yet it plays silence and tries again next time.
fn fill<T: cpal::SizedSample + cpal::FromSample<f32>>(out: &mut [T], channels: usize, out_rate: f64, sh: &Shared) {
    let silence = |out: &mut [T]| out.iter_mut().for_each(|s| *s = T::from_sample(0.0f32));
    sh.callbacks.fetch_add(1, Relaxed);
    if !sh.playing.load(Relaxed) || channels == 0 {
        return silence(out);
    }
    let rate = sh.rate.load(Relaxed) as f64;
    let (Ok(samples), Ok(mut pos)) = (sh.samples.try_lock(), sh.pos.try_lock()) else {
        return silence(out);
    };
    if rate == 0.0 {
        return silence(out);
    }
    let frames = samples.len() / 2;
    let step = rate / out_rate;
    let vol = f32::from_bits(sh.volume.load(Relaxed));
    let done = sh.decoded_all.load(Relaxed);
    let mut peak = [0f32; 2];
    for frame in out.chunks_mut(channels) {
        let i = *pos as usize;
        if i + 1 >= frames {
            if done {
                sh.playing.store(false, Relaxed);
                sh.ended.store(true, Relaxed);
            }
            frame.iter_mut().for_each(|s| *s = T::from_sample(0.0f32));
            continue;
        }
        let f = (*pos - i as f64) as f32;
        let l = samples[i * 2] + (samples[i * 2 + 2] - samples[i * 2]) * f;
        let r = samples[i * 2 + 1] + (samples[i * 2 + 3] - samples[i * 2 + 1]) * f;
        let (l, r) = ((l * vol).clamp(-1.0, 1.0), (r * vol).clamp(-1.0, 1.0));
        peak[0] = peak[0].max(l.abs());
        peak[1] = peak[1].max(r.abs());
        if channels == 1 {
            frame[0] = T::from_sample((l + r) * 0.5);
        } else {
            frame[0] = T::from_sample(l);
            frame[1] = T::from_sample(r);
            for s in frame.iter_mut().skip(2) {
                *s = T::from_sample(0.0f32);
            }
        }
        *pos += step;
    }
    // For the meters: kept until the window looks (the loudest so far; the
    // bits of positive numbers sort as the numbers do).
    for (ch, p) in peak.iter().enumerate() {
        sh.peak[ch].fetch_max(p.to_bits(), Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fills_from_decoded_audio_and_stops_at_the_end() {
        let sh = Shared::default();
        sh.volume.store(1.0f32.to_bits(), Relaxed);
        sh.rate.store(48000, Relaxed);
        *sh.samples.lock().unwrap() = vec![0.5, -0.5, 0.25, -0.25, 0.0, 0.0];
        sh.decoded_all.store(true, Relaxed);
        sh.playing.store(true, Relaxed);
        let mut out = vec![9.0f32; 8];
        fill(&mut out, 2, 48000.0, &sh);
        assert_eq!(&out[..4], &[0.5, -0.5, 0.25, -0.25]);
        assert_eq!(&out[4..], &[0.0; 4]);
        assert!(!sh.playing.load(Relaxed));
        assert!(sh.ended.load(Relaxed));
        // The meters see how loud each side was.
        let peak = [0, 1].map(|ch| f32::from_bits(sh.peak[ch].load(Relaxed)));
        assert_eq!(peak, [0.5, 0.5]);
    }

    /// Plays a short tone on this computer's speakers (needs a sound output,
    /// so it only runs when asked: cargo test -- --ignored).
    #[test]
    #[ignore]
    fn plays_a_wav_file_to_the_end() {
        let path = std::env::temp_dir().join("disc-harbor-tone.wav");
        let tone: Vec<i16> = (0..44100 / 2).flat_map(|i| {
            let s = ((i as f32 * 440.0 * std::f32::consts::TAU / 44100.0).sin() * 3000.0) as i16;
            [s, s]
        }).collect();
        crate::audio::write_wav(&path, &tone).unwrap();
        let mut p = Player::new();
        p.play(0, &path, 0.5).unwrap();
        let start = std::time::Instant::now();
        while !p.take_ended() {
            assert!(start.elapsed().as_secs() < 5, "playback never finished");
            assert!(p.take_error().is_none());
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!((p.duration() - 0.5).abs() < 0.01);
        assert!(start.elapsed().as_millis() >= 400, "played in real time");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn waits_for_the_decoder_without_moving_on() {
        let sh = Shared::default();
        sh.volume.store(1.0f32.to_bits(), Relaxed);
        sh.rate.store(44100, Relaxed);
        *sh.samples.lock().unwrap() = vec![0.1, 0.1, 0.2, 0.2];
        sh.playing.store(true, Relaxed);
        let mut out = vec![0i16; 6];
        fill(&mut out, 2, 44100.0, &sh);
        assert_eq!(*sh.pos.lock().unwrap(), 1.0);
        assert!(sh.playing.load(Relaxed), "still playing while more audio is decoded");
    }
}
