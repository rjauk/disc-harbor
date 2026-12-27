//! Linux: recording through the desktop's sound server (PipeWire or
//! PulseAudio), the way the desktop's own sound settings see the inputs.
//!
//! The plain sound layer (ALSA) that the sound library uses on Linux hands
//! every one of its virtual devices ("default", "pipewire", "pulse"...) to
//! the server's *default* input, usually the microphone, so picking another
//! one changed nothing. Here each input of the server is listed, and each
//! of its connectors (an onboard card's microphone and line-in are two
//! "ports" of one input); recording asks for exactly that one, with the
//! server's own tools (`pactl` to list and switch, `parec` to record).

use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

/// One thing to record from: an input, or one connector of it.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct PulseSource {
    /// The server's name for the input ("alsa_input.pci-0000_00_1f.3.analog-stereo").
    pub name: String,
    /// "Built-in Audio Analog Stereo".
    pub description: String,
    /// The connector ("analog-input-linein") and what it's called ("Line In").
    pub port: Option<(String, String)>,
    /// Something is plugged into the connector (as far as the card can tell).
    pub plugged: bool,
    /// The connector the input listens to now.
    pub active: bool,
    /// A copy of what an output plays (not a real input).
    pub monitor: bool,
    pub rate: u32,
    /// The input's volume (100 = as it comes).
    pub volume: Option<u32>,
}

impl PulseSource {
    /// How it is remembered: "pulse:<input>" or "pulse:<input>|<connector>".
    pub fn key(&self) -> String {
        match &self.port {
            Some((p, _)) => format!("{KEY}{}|{p}", self.name),
            None => format!("{KEY}{}", self.name),
        }
    }

    pub fn label(&self) -> String {
        let mut s = match &self.port {
            Some((_, d)) => format!("{d}  ·  {}", self.description),
            None => self.description.clone(),
        };
        if self.port.is_some() && !self.plugged {
            s.push_str("  (nothing plugged in?)");
        }
        s
    }
}

pub const KEY: &str = "pulse:";

/// Split a key into the input's name and the connector.
pub fn parse_key(key: &str) -> Option<(String, Option<String>)> {
    let rest = key.strip_prefix(KEY)?;
    Some(match rest.split_once('|') {
        Some((n, p)) => (n.to_string(), Some(p.to_string())),
        None => (rest.to_string(), None),
    })
}

fn pactl(args: &[&str]) -> Option<String> {
    let out = Command::new("pactl").args(args).env("LC_ALL", "C").stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).to_string())
}

/// The sound server's tools are there, and the server answers.
pub fn available() -> bool {
    which("parec") && pactl(&["info"]).is_some()
}

fn which(prog: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(prog).is_file()))
}

/// The input the desktop uses by default.
pub fn default_source() -> Option<String> {
    let info = pactl(&["info"])?;
    info.lines().find_map(|l| l.trim().strip_prefix("Default Source:").map(|s| s.trim().to_string()))
}

/// Everything that can be recorded, the desktop's default input first and,
/// within an input, the connector it listens to now first. Monitors (copies
/// of an output) are left out: "everything this computer plays" covers them.
pub fn sources() -> Option<Vec<PulseSource>> {
    let text = pactl(&["list", "sources"])?;
    let mut v = parse_sources(&text);
    v.retain(|s| !s.monitor);
    let def = default_source().unwrap_or_default();
    v.sort_by_key(|s| (s.name != def, !s.active));
    Some(v)
}

/// Read `pactl list sources` (in English): one entry per input, or per
/// connector of an input that has several.
pub fn parse_sources(text: &str) -> Vec<PulseSource> {
    let mut out = Vec::new();
    for block in text.split("\nSource #").map(|b| b.trim_start_matches("Source #")) {
        let mut base = PulseSource { rate: 48000, ..Default::default() };
        let mut ports: Vec<(String, String, bool)> = Vec::new();
        let mut active_port = String::new();
        let mut in_ports = false;
        let mut class = String::new();
        for line in block.lines() {
            let indent = line.len() - line.trim_start().len();
            let l = line.trim();
            if in_ports {
                // Each connector: "analog-input-linein: Line In (type: Line, priority: 8100, ..., available)".
                if indent >= 2 && line.starts_with("\t\t") {
                    if let Some((id, rest)) = l.split_once(": ") {
                        let desc = rest.split(" (").next().unwrap_or(rest).trim().to_string();
                        let plugged = !rest.contains("not available");
                        ports.push((id.to_string(), desc, plugged));
                    }
                    continue;
                }
                in_ports = false;
            }
            if let Some(s) = l.strip_prefix("Name:") {
                base.name = s.trim().to_string();
            } else if let Some(s) = l.strip_prefix("Description:") {
                base.description = s.trim().to_string();
            } else if let Some(s) = l.strip_prefix("Monitor of Sink:") {
                base.monitor = s.trim() != "n/a";
            } else if let Some(s) = l.strip_prefix("Sample Specification:") {
                if let Some(r) = s.split_whitespace().find_map(|w| w.strip_suffix("Hz")).and_then(|r| r.parse::<u32>().ok()) {
                    base.rate = r.clamp(8000, 192_000);
                }
            } else if let Some(s) = l.strip_prefix("Volume:") {
                // "front-left: 65536 / 100% / 0.00 dB,   front-right: ..."
                base.volume = s.split('/').nth(1).and_then(|p| p.trim().trim_end_matches('%').parse::<u32>().ok());
            } else if l == "Ports:" {
                in_ports = true;
            } else if let Some(s) = l.strip_prefix("Active Port:") {
                active_port = s.trim().to_string();
            } else if let Some(s) = l.strip_prefix("device.class = ") {
                class = s.trim_matches('"').to_string();
            }
        }
        if base.name.is_empty() {
            continue;
        }
        if class == "monitor" || base.name.ends_with(".monitor") {
            base.monitor = true;
        }
        if base.description.is_empty() {
            base.description = base.name.clone();
        }
        if ports.len() <= 1 {
            base.active = true;
            base.plugged = ports.first().is_none_or(|p| p.2);
            out.push(base);
        } else {
            for (id, desc, plugged) in ports {
                let active = id == active_port;
                out.push(PulseSource { port: Some((id, desc)), plugged, active, ..base.clone() });
            }
        }
    }
    out
}

/// The input's volume (percent), as the desktop's sound settings show it.
pub fn volume(name: &str) -> Option<u32> {
    let text = pactl(&["list", "sources"])?;
    parse_sources(&text).into_iter().find(|s| s.name == name).and_then(|s| s.volume)
}

pub fn set_volume(name: &str, percent: u32) {
    let _ = pactl(&["set-source-volume", name, &format!("{percent}%")]);
}

/// Open the desktop's sound settings at its inputs.
pub fn open_settings() {
    let tries: [&[&str]; 5] = [&["pavucontrol", "-t", "4"], &["cinnamon-settings", "sound"], &["gnome-control-center", "sound"], &["mate-volume-control"], &["systemsettings", "kcm_pulseaudio"]];
    for t in tries {
        if which(t[0]) && Command::new(t[0]).args(&t[1..]).spawn().is_ok() {
            return;
        }
    }
}

/// What a recording from the sound server needs to be stopped.
pub struct Capture {
    child: Arc<Mutex<Child>>,
    thread: Option<std::thread::JoinHandle<()>>,
    stop: Arc<AtomicBool>,
}

impl Capture {
    pub fn stop(&mut self) {
        self.stop.store(true, Relaxed);
        if let Ok(mut c) = self.child.lock() {
            let _ = c.kill();
            let _ = c.wait();
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Start recording `device` (a server input's name, or "@DEFAULT_MONITOR@"
/// for everything this computer plays), on `port` if given (the input is
/// switched to that connector first). `send` gets 16-bit stereo at `rate`.
pub fn start(device: &str, port: Option<&str>, rate: u32, send: Box<dyn Fn(Vec<i16>) + Send>) -> Result<Capture, String> {
    if let Some(p) = port {
        if pactl(&["set-source-port", device, p]).is_none() {
            return Err(format!("The sound server wouldn't switch the input to that connector ({p})"));
        }
    }
    let mut child = Command::new("parec")
        .arg(format!("--device={device}"))
        .args(["--format=s16le", "--channels=2", "--raw", "--latency-msec=30", "--client-name=Disc Harbor", "--stream-name=Recording"])
        .arg(format!("--rate={rate}"))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Couldn't start the sound server's recorder, parec ({e}). On Mint and Ubuntu it comes with the \"pulseaudio-utils\" package"))?;
    let mut stdout = child.stdout.take().ok_or("parec gave no sound")?;
    let mut stderr = child.stderr.take();
    let child = Arc::new(Mutex::new(child));
    let stop = Arc::new(AtomicBool::new(false));
    let (ready_tx, ready_rx) = std::sync::mpsc::channel::<bool>();
    let thread = {
        let stop = stop.clone();
        std::thread::Builder::new()
            .name("parec".into())
            .spawn(move || {
                // 20 ms at a time.
                let mut buf = vec![0u8; (rate as usize / 50).max(64) * 4];
                let mut left: Vec<u8> = Vec::new();
                let mut first = true;
                while !stop.load(Relaxed) {
                    let n = match stdout.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => n,
                    };
                    if first {
                        first = false;
                        let _ = ready_tx.send(true);
                    }
                    left.extend_from_slice(&buf[..n]);
                    let whole = left.len() / 4 * 4;
                    let pcm: Vec<i16> = left[..whole].chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
                    left.drain(..whole);
                    if !pcm.is_empty() {
                        send(pcm);
                    }
                }
                if first {
                    let _ = ready_tx.send(false);
                }
            })
            .map_err(|e| format!("Couldn't start recording ({e})"))?
    };
    let mut cap = Capture { child, thread: Some(thread), stop };
    match ready_rx.recv_timeout(std::time::Duration::from_secs(4)) {
        Ok(true) => Ok(cap),
        Ok(false) => {
            cap.stop();
            let mut why = String::new();
            if let Some(e) = stderr.as_mut() {
                let _ = e.read_to_string(&mut why);
            }
            let why = why.lines().map(str::trim).filter(|l| !l.is_empty()).last().unwrap_or("it stopped straight away").to_string();
            Err(format!("The sound server wouldn't record from that input ({why})"))
        }
        // Still starting (the server can take a moment to wake a card): carry on.
        Err(_) => Ok(cap),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "Source #0\n\tState: SUSPENDED\n\tName: alsa_output.pci-0000_00_1f.3.analog-stereo.monitor\n\tDescription: Monitor of Built-in Audio Analog Stereo\n\tDriver: PipeWire\n\tSample Specification: s32le 2ch 48000Hz\n\tVolume: front-left: 65536 / 100% / 0.00 dB,   front-right: 65536 / 100% / 0.00 dB\n\tMonitor of Sink: alsa_output.pci-0000_00_1f.3.analog-stereo\n\tProperties:\n\t\tdevice.class = \"monitor\"\n\nSource #1\n\tState: RUNNING\n\tName: alsa_input.pci-0000_00_1f.3.analog-stereo\n\tDescription: Built-in Audio Analog Stereo\n\tDriver: PipeWire\n\tSample Specification: s32le 2ch 44100Hz\n\tChannel Map: front-left,front-right\n\tMute: no\n\tVolume: front-left: 98304 / 150% / 10.57 dB,   front-right: 98304 / 150% / 10.57 dB\n\t        balance 0.00\n\tMonitor of Sink: n/a\n\tProperties:\n\t\tdevice.class = \"sound\"\n\tPorts:\n\t\tanalog-input-front-mic: Front Microphone (type: Mic, priority: 8500, latency offset: 0 usec, availability group: Legacy 1, not available)\n\t\tanalog-input-linein: Line In (type: Line, priority: 8100, latency offset: 0 usec, availability group: Legacy 3, available)\n\tActive Port: analog-input-front-mic\n\tFormats:\n\t\tpcm\n\nSource #2\n\tName: alsa_input.usb-Behringer_UCA222-00.analog-stereo\n\tDescription: UCA222 Analog Stereo\n\tSample Specification: s16le 2ch 48000Hz\n\tVolume: front-left: 65536 / 100% / 0.00 dB\n\tMonitor of Sink: n/a\n\tPorts:\n\t\tanalog-input: Analog Input (type: Analog, priority: 10000, availability unknown)\n\tActive Port: analog-input\n";

    #[test]
    fn lists_the_inputs_and_their_connectors() {
        let v = parse_sources(SAMPLE);
        let names: Vec<String> = v.iter().map(|s| s.label()).collect();
        assert_eq!(v.len(), 4, "{names:?}");
        assert!(v[0].monitor);
        let line = v.iter().find(|s| s.port.as_ref().is_some_and(|p| p.1 == "Line In")).unwrap();
        assert_eq!(line.key(), "pulse:alsa_input.pci-0000_00_1f.3.analog-stereo|analog-input-linein");
        assert!(line.plugged && !line.active);
        assert_eq!(line.rate, 44100);
        assert_eq!(line.volume, Some(150));
        let mic = v.iter().find(|s| s.port.as_ref().is_some_and(|p| p.1 == "Front Microphone")).unwrap();
        assert!(!mic.plugged && mic.active);
        let usb = v.last().unwrap();
        assert_eq!(usb.port, None);
        assert_eq!(usb.label(), "UCA222 Analog Stereo");
        assert_eq!(parse_key(&line.key()), Some(("alsa_input.pci-0000_00_1f.3.analog-stereo".into(), Some("analog-input-linein".into()))));
    }

    /// Records half a second from each input the sound server has. Run by
    /// hand: cargo test records_from_the_sound_server -- --ignored --nocapture
    #[test]
    #[ignore]
    fn records_from_the_sound_server() {
        println!("available: {}, default {:?}", available(), default_source());
        let mut list = sources().unwrap_or_default();
        list.push(PulseSource { name: "@DEFAULT_MONITOR@".into(), description: "everything".into(), rate: 48000, ..Default::default() });
        for s in list {
            let got = Arc::new(Mutex::new(0usize));
            let g = got.clone();
            let port = s.port.as_ref().map(|p| p.0.clone());
            match start(&s.name, port.as_deref(), s.rate, Box::new(move |v| *g.lock().unwrap() += v.len() / 2)) {
                Ok(mut c) => {
                    std::thread::sleep(std::time::Duration::from_millis(500));
                    c.stop();
                    println!("{} [{}]: {} frames in 0.5 s at {} Hz", s.label(), s.key(), got.lock().unwrap(), s.rate);
                }
                Err(e) => println!("{}: {e}", s.label()),
            }
        }
    }
}
