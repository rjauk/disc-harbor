//! Talking to MiniDisc recorders over USB (Net MD), on a background thread.
//!
//! The UI sends [`Cmd`]s and receives [`Ev`]s. A demo recorder with a pretend
//! disc behaves the same way, so the app can be explored without hardware.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_lite::future::block_on;
use minidisc::netmd::commands::OperatingStatus;
use minidisc::netmd::interface::{Channels, DiscFormat, Encoding, MDTrack, WireFormat};
use minidisc::netmd::{NetMDContext, DEVICE_IDS_CROSSUSB};

use crate::audio::{self, AtracKind};

/// Frames per second in the recorder's time units.
const FPS: f64 = 512.0;

/// The error text of a transfer the person cancelled.
pub const CANCELLED: &str = "Cancelled";

/// What the scout says when nothing MiniDisc-like is plugged in (an
/// ordinary state, not an error).
/// A Sony USB device without a driver that isn't a known Net MD model (often
/// a Hi-MD Walkman in Hi-MD mode, or one whose disc was stopped by Disconnect).
pub const UNKNOWN_SONY: &str = "A Sony device without a driver is plugged in, but it isn't a known Net MD recorder. If it's a Hi-MD Walkman, insert a standard (non Hi-MD) MiniDisc so it starts in Net MD mode, then plug it in again. You can still try setting up the USB driver.";

pub const NONE_PLUGGED_IN: &str = "No MiniDisc recorder found. Plug it in with its USB cable, switch it on with a disc inserted, then press Connect. Press \"USB devices\" to see what Windows can see.";

/// Transfers the person has cancelled, shared between the UI and the workers.
#[derive(Clone, Default)]
pub struct Cancels(Arc<Mutex<HashSet<u64>>>);

impl Cancels {
    pub fn cancel(&self, id: u64) {
        if let Ok(mut s) = self.0.lock() {
            s.insert(id);
        }
    }

    pub fn is(&self, id: u64) -> bool {
        self.0.lock().map(|s| s.contains(&id)).unwrap_or(false)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecMode {
    Sp,
    Lp2,
    Lp4,
}

impl RecMode {
    pub fn label(self) -> &'static str {
        match self {
            RecMode::Sp => "SP (best quality)",
            RecMode::Lp2 => "LP2 (2x time)",
            RecMode::Lp4 => "LP4 (4x time)",
        }
    }
    pub fn short(self) -> &'static str {
        match self {
            RecMode::Sp => "SP",
            RecMode::Lp2 => "LP2",
            RecMode::Lp4 => "LP4",
        }
    }
    /// How many seconds of disc (in SP terms) one second of music uses.
    pub fn disc_factor(self) -> f64 {
        match self {
            RecMode::Sp => 1.0,
            RecMode::Lp2 => 0.5,
            RecMode::Lp4 => 0.25,
        }
    }
}

#[derive(Clone, Debug)]
pub struct DiscTrack {
    pub title: String,
    pub secs: f64,
    pub mode: &'static str,
    pub stereo: bool,
    pub protected: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DiscGroup {
    pub title: String,
    /// 0-based track numbers.
    pub tracks: Vec<u16>,
}

#[derive(Clone, Debug, Default)]
pub struct DiscInfo {
    pub title: String,
    pub tracks: Vec<DiscTrack>,
    pub groups: Vec<DiscGroup>,
    pub used_secs: f64,
    pub total_secs: f64,
    pub left_secs: f64,
    pub write_protected: bool,
}

impl DiscInfo {
    pub fn group_of(&self, track: u16) -> Option<&DiscGroup> {
        self.groups.iter().find(|g| g.tracks.contains(&track))
    }
}

#[derive(Clone, Debug)]
pub struct SendJob {
    pub id: u64,
    pub path: Option<PathBuf>,
    pub title: String,
    pub secs: f64,
    pub mode: RecMode,
    pub atrac: Option<AtracKind>,
    pub encoder: String,
    /// Gapless albums: tracks with the same run follow on from each other in
    /// an album, and are sent so the music runs on without a gap.
    pub run: Option<u64>,
}

/// Bytes of one SP frame as the recorder takes it: 512 stereo 16-bit samples
/// (11.6 ms). The end of a track that doesn't fill one is padded with silence.
const SP_FRAME: usize = 2048;

/// Gapless albums, while a batch is sent.
#[derive(Default)]
struct Gapless {
    /// SP: the end of the last track that didn't fill a whole frame, to go at
    /// the start of the job named instead of being padded with silence.
    carry: Option<(u64, Vec<u8>)>,
    /// LP2/LP4: tracks already encoded together with the rest of their album.
    encoded: std::collections::HashMap<u64, Vec<u8>>,
}

/// An ATRAC file already in the mode it's sent in: it goes as it is,
/// without being decoded.
fn passes_through(j: &SendJob) -> bool {
    matches!((j.mode, j.atrac), (RecMode::Lp2, Some(AtracKind::Lp2)) | (RecMode::Lp4, Some(AtracKind::Lp4)))
}

/// Can `b` be sent straight on from `a` with no gap?
fn same_run(a: &SendJob, b: &SendJob) -> bool {
    a.run.is_some() && a.run == b.run && a.mode == b.mode && a.atrac.is_none() && b.atrac.is_none() && a.path.is_some() && b.path.is_some()
}

/// SP: cut `data` to whole frames, giving back what's left over (for the
/// start of the next track).
fn sp_whole_frames(data: &mut Vec<u8>) -> Vec<u8> {
    let whole = data.len() / SP_FRAME * SP_FRAME;
    if whole == 0 {
        return Vec::new();
    }
    data.split_off(whole)
}

#[derive(Debug)]
pub enum Cmd {
    Connect,
    ConnectDemo,
    Disconnect,
    Refresh,
    RenameDisc(String),
    RenameTrack(u16, String),
    Delete(Vec<u16>),
    Move(u16, u16),
    SetGroups(Vec<DiscGroup>),
    EraseDisc,
    Play,
    Pause,
    Stop,
    Next,
    Prev,
    GoTo(u16),
    Eject,
    Send(SendJob),
    SaveToPc(u16, PathBuf),
    /// Attach Windows' built-in WinUSB driver to this device (asks for admin rights).
    InstallDriver(String),
    /// Give a Hi-MD Walkman its USB storage driver back (asks for admin rights).
    RestoreDriver(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum PlayState {
    Unknown,
    Stopped,
    Playing,
    Paused,
    Seeking,
    NoDisc,
    Reading,
}

#[derive(Debug)]
pub enum Ev {
    Searching,
    Connected { name: String, demo: bool, can_save: bool },
    NotFound(String),
    Disconnected(String),
    Disc(Option<DiscInfo>),
    Status { state: PlayState, track: u16, time: String },
    Busy(String),
    Idle,
    JobStarted(u64),
    JobStage(u64, String),
    JobProgress(u64, f32),
    JobDone(u64, Result<(), String>),
    Info(String),
    Error(String),
    /// A recorder is plugged in but has no usable driver yet: (name, instance id, is a known Net MD model).
    DriverNeeded(Option<(String, String, bool)>),
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    DriverInstalling(bool),
    /// From the scout: the recorders ready to use, as (USB identity, name).
    Recorders(Vec<(String, String)>),
    /// A Hi-MD recorder's Disconnect finished (or didn't).
    Ejected(Result<(), String>),
    /// From the scout: the recorders on USB by model, usable yet or not.
    OnUsb(Vec<String>),
    /// From the scout: a Hi-MD Walkman that has the WinUSB driver, so Windows
    /// can't show it as a drive: (model, instance id).
    WrongDriver(Option<(String, String)>),
    /// Putting a Hi-MD Walkman's driver back is under way (or finished).
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    DriverRestoring(bool),
}

/// What a worker thread looks after.
#[derive(Clone, Debug, PartialEq)]
pub enum Role {
    /// Watches USB: lists the recorders that are plugged in, reports ones
    /// that still need a driver and sets drivers up. Never opens a recorder.
    Scout,
    /// Talks to one recorder, found by its USB identity.
    Recorder(String),
    /// The pretend recorder.
    Demo,
}

/// A recorder's identity on USB: Windows' device instance id (it includes
/// the USB port for recorders without a serial number), the USB port on a
/// Mac, or bus and address elsewhere. Two recorders of the same model get
/// different ones.
fn usb_key(info: &cross_usb::DeviceInfo) -> String {
    usb_key_from(&format!("{info:?}"))
}

/// The identity, read from the USB library's description of the device.
fn usb_key_from(dbg: &str) -> String {
    if let Some(start) = dbg.find("instance_id: \"") {
        let rest = &dbg[start + 14..];
        if let Some(end) = rest.find('"') {
            return rest[..end].replace("\\\\", "\\");
        }
    }
    // A Mac gives a recorder a new address whenever it starts afresh (as it
    // does after being let go of), but its location (the USB port) stays.
    if let Some(start) = dbg.find("location_id: ") {
        let loc: String = dbg[start + 13..].chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
        if !loc.is_empty() {
            return format!("USB port {loc}");
        }
    }
    let grab = |name: &str| -> String {
        dbg.find(name)
            .map(|s| dbg[s + name.len()..].chars().take_while(|c| c.is_ascii_digit()).collect())
            .unwrap_or_default()
    };
    format!("bus {} address {}", grab("bus_number: "), grab("device_address: "))
}

/// macOS has no driver for a Net MD recorder, so it leaves it "unconfigured":
/// it shows on USB, but none of its parts (interfaces) can be used, and
/// opening it fails. Choose its first configuration, as Web MiniDisc does,
/// then wait for macOS to list its interfaces. True if it was needed.
#[cfg(target_os = "macos")]
fn configure_on_mac(key: &str) -> Result<bool, String> {
    let find = || -> Option<nusb::DeviceInfo> {
        nusb::list_devices().ok()?.find(|d| usb_key_from(&format!("{d:?}")) == key)
    };
    let Some(info) = find() else { return Ok(false) };
    if info.interfaces().next().is_some() {
        return Ok(false);
    }
    let dev = info.open().map_err(|e| format!("couldn't open it ({e})"))?;
    let value = dev.configurations().next().map(|c| c.configuration_value()).unwrap_or(1);
    dev.set_configuration(value).map_err(|e| format!("couldn't set configuration {value} ({e})"))?;
    drop(dev);
    for _ in 0..20 {
        if find().is_some_and(|d| d.interfaces().next().is_some()) {
            return Ok(true);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(true)
}

/// The Net MD recorders plugged in and usable now, as (identity, name).
pub fn list_recorders() -> Vec<(String, String)> {
    use cross_usb::prelude::UsbDeviceInfo;
    let Ok(list) = block_on(cross_usb::get_device_list(DEVICE_IDS_CROSSUSB.to_vec())) else { return Vec::new() };
    let mut out: Vec<(String, String)> = Vec::new();
    for info in list {
        let (vid, pid) = (block_on(info.vendor_id()), block_on(info.product_id()));
        // Only real matches (the library's filter only checks the product id).
        let Some(name) = crate::usbdriver::NETMD_IDS.iter().find(|(v, p, _)| *v == vid && *p == pid).map(|x| x.2.to_string()) else { continue };
        let key = usb_key(&info);
        if !out.iter().any(|(k, _)| *k == key) {
            out.push((key, name));
        }
    }
    out.sort();
    out
}

enum Backend {
    None,
    Real { ctx: NetMDContext, fails: u32 },
    Demo(DemoDevice),
}

pub struct Worker {
    tx: Sender<Ev>,
    ui: eframe::egui::Context,
    backend: Backend,
    groups: Vec<DiscGroup>,
    disc_title: String,
    track_count: u16,
    /// What was on USB last time we looked.
    last_seen: Vec<crate::usbdriver::Seen>,
    /// Connect by itself when the recorder is plugged in.
    auto: bool,
    cancels: Cancels,
    role: Role,
    /// The recorders the scout reported last (None: not reported yet).
    last_recs: Option<Vec<(String, String)>>,
    /// The recorders on USB last time the scout looked (usable yet or not).
    last_on_usb: Option<Vec<String>>,
    /// The Hi-MD Walkman on the wrong driver the scout reported last.
    last_wrong: Option<Option<(String, String)>>,
    /// When talking to the recorder last crashed (to stop a reconnect loop).
    crashes: Vec<std::time::Instant>,
    /// The disc has been read and the UI has it.
    disc_loaded: bool,
    /// The recorder's state at the last look.
    last_state: PlayState,
    /// Looks in a row that found no disc.
    no_disc_polls: u32,
    /// Don't try reading an unready disc again before this.
    next_disc_try: Option<std::time::Instant>,
    /// Reads of the disc that failed since it last loaded.
    quiet_fails: u32,
}

pub fn spawn(ui: eframe::egui::Context, cancels: Cancels, role: Role) -> (Sender<Cmd>, Receiver<Ev>) {
    let (cmd_tx, cmd_rx) = mpsc::channel::<Cmd>();
    let (ev_tx, ev_rx) = mpsc::channel::<Ev>();
    std::thread::Builder::new()
        .name("minidisc-worker".into())
        .spawn(move || {
            let mut w = Worker {
                tx: ev_tx,
                ui,
                backend: Backend::None,
                groups: Vec::new(),
                disc_title: String::new(),
                track_count: 0,
                last_seen: Vec::new(),
                auto: true,
                cancels,
                role,
                last_recs: None,
                last_on_usb: None,
                last_wrong: None,
                crashes: Vec::new(),
                disc_loaded: false,
                last_state: PlayState::Unknown,
                no_disc_polls: 0,
                next_disc_try: None,
                quiet_fails: 0,
            };
            w.run(cmd_rx);
        })
        .expect("worker thread");
    (cmd_tx, ev_rx)
}

type AnyErr = Box<dyn std::error::Error>;

impl Worker {
    fn send(&self, ev: Ev) {
        let _ = self.tx.send(ev);
        self.ui.request_repaint();
    }

    fn run(&mut self, rx: Receiver<Cmd>) {
        loop {
            let wait = match self.backend {
                Backend::None => Duration::from_secs(2),
                _ => Duration::from_millis(1500),
            };
            let msg = rx.recv_timeout(wait);
            if matches!(msg, Err(RecvTimeoutError::Disconnected)) {
                break;
            }
            // A crash inside the MiniDisc library must not kill this thread:
            // the app would then wait forever (e.g. on "Saving groups").
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match msg {
                Ok(Cmd::Send(job)) => {
                    // Everything queued together goes in one session (a moment's
                    // wait so all of a Send click is here, for gapless albums).
                    std::thread::sleep(Duration::from_millis(150));
                    let mut jobs = vec![job];
                    let mut other = None;
                    while let Ok(c) = rx.try_recv() {
                        match c {
                            Cmd::Send(j) => jobs.push(j),
                            c => {
                                other = Some(c);
                                break;
                            }
                        }
                    }
                    self.send_batch(jobs);
                    if let Some(c) = other {
                        self.handle(c);
                    }
                }
                Ok(cmd) => self.handle(cmd),
                Err(_) => {
                    if matches!(self.backend, Backend::None) {
                        self.watch();
                    } else {
                        self.poll();
                    }
                }
            }));
            if let Err(p) = outcome {
                self.recover(p);
            }
        }
    }

    /// After a crash while talking to the recorder: let go of it, tell the
    /// app (so nothing waits forever) and connect again by itself.
    fn recover(&mut self, p: Box<dyn std::any::Any + Send>) {
        let why = p
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| p.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "unexpected reply".into());
        let was_connected = !matches!(self.backend, Backend::None);
        self.backend = Backend::None;
        // Reconnect by itself once or twice, but don't loop forever if the
        // same problem comes straight back each time.
        let now = std::time::Instant::now();
        self.crashes.retain(|t| now.duration_since(*t) < Duration::from_secs(60));
        self.crashes.push(now);
        let give_up = self.crashes.len() >= 3;
        self.auto = !give_up;
        self.send(Ev::Idle);
        if was_connected && give_up {
            self.crashes.clear();
            self.send(Ev::Error(format!(
                "The recorder keeps giving answers Disc Harbor can't handle ({why}), so it has stopped reconnecting. Unplug the recorder and plug it back in, then press Connect."
            )));
            self.send(Ev::Disc(None));
            self.send(Ev::Disconnected("Stopped reconnecting after repeated problems".into()));
        } else if was_connected {
            self.send(Ev::Error(format!(
                "The recorder stopped answering properly ({why}). Disc Harbor let go of it and will reconnect by itself - check the disc before carrying on."
            )));
            self.send(Ev::Disc(None));
            self.send(Ev::Disconnected("Reconnecting to the recorder after a problem".into()));
        } else {
            self.send(Ev::Error(format!("Something went wrong looking for recorders ({why})")));
        }
    }

    fn handle(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::Connect => {
                self.auto = true;
                self.connect();
            }
            Cmd::InstallDriver(id) => self.install_driver(id),
            Cmd::RestoreDriver(id) => self.restore_driver(id),
            Cmd::ConnectDemo => {
                self.backend = Backend::Demo(DemoDevice::new());
                self.send(Ev::Connected { name: "Demo recorder (no hardware)".into(), demo: true, can_save: true });
                self.refresh();
            }
            Cmd::Disconnect => {
                if let Backend::Real { ctx, .. } = &mut self.backend {
                    let _ = block_on(ctx.interface_mut().release());
                }
                self.backend = Backend::None;
                self.auto = false;
                self.send(Ev::Disc(None));
                self.send(Ev::Disconnected("Disconnected".into()));
            }
            Cmd::Refresh => self.refresh(),
            Cmd::Send(job) => self.send_track(job),
            Cmd::SaveToPc(track, path) => self.save_to_pc(track, path),
            other => {
                self.send(Ev::Busy(busy_text(&other)));
                let result = self.edit(other);
                if let Err(e) = result {
                    self.send(Ev::Error(e));
                }
                self.refresh();
                self.send(Ev::Idle);
            }
        }
    }

    /// While nothing is connected, glance at USB to notice a recorder being
    /// plugged in (and connect), or one that still needs its driver.
    fn watch(&mut self) {
        match self.role.clone() {
            Role::Demo => {}
            Role::Recorder(key) => {
                // Unplugged earlier: connect again when it comes back.
                if self.auto && list_recorders().iter().any(|(k, _)| *k == key) {
                    self.connect();
                }
            }
            Role::Scout => {
                let (seen, on_usb, wrong) = crate::usbdriver::scan_with_recorders();
                if self.last_wrong.as_ref() != Some(&wrong) {
                    if let Some((model, id)) = &wrong {
                        crate::activity::warn(
                            "Recorders",
                            format!("{model} (Hi-MD mode) has the WinUSB driver on this USB port ({id}), so Windows can't show it as a drive"),
                        );
                    }
                    self.last_wrong = Some(wrong.clone());
                    self.send(Ev::WrongDriver(wrong));
                }
                if self.last_on_usb.as_ref() != Some(&on_usb) {
                    let before = self.last_on_usb.clone().unwrap_or_default();
                    for n in on_usb.iter().filter(|n| !before.contains(n)) {
                        crate::activity::info("Recorders", format!("{n} appeared on USB"));
                    }
                    for n in before.iter().filter(|n| !on_usb.contains(n)) {
                        crate::activity::info("Recorders", format!("{n} went from USB"));
                    }
                    self.last_on_usb = Some(on_usb.clone());
                    self.send(Ev::OnUsb(on_usb));
                }
                let recs = list_recorders();
                if self.last_recs.as_ref() != Some(&recs) {
                    self.last_recs = Some(recs.clone());
                    self.send(Ev::Recorders(recs));
                }
                if seen == self.last_seen {
                    return;
                }
                self.last_seen = seen.clone();
                if !self.report_driver(&seen) {
                    self.send(Ev::DriverNeeded(None));
                }
            }
        }
    }

    /// Tell the UI about a plugged-in device without a usable driver. True if there was one.
    fn report_driver(&self, seen: &[crate::usbdriver::Seen]) -> bool {
        let Some(s) = seen.iter().find(|s| !s.ready) else { return false };
        if s.known {
            self.send(Ev::NotFound(format!(
                "Your {} is plugged in, but Windows hasn't given it a USB driver yet (it shows as \"Unknown device\"). Press \"Set up USB driver\" below - it's a one-time step and uses the driver that comes with Windows.",
                s.name
            )));
        } else {
            self.send(Ev::NotFound(UNKNOWN_SONY.into()));
        }
        self.send(Ev::DriverNeeded(Some((s.name.clone(), s.instance_id.clone(), s.known))));
        true
    }

    fn install_driver(&mut self, id: String) {
        #[cfg(target_os = "windows")]
        {
            self.send(Ev::DriverInstalling(true));
            self.send(Ev::Busy("Setting up the USB driver - choose Yes when Windows asks".into()));
            let result = crate::usbdriver::install_with_prompt(&id);
            self.send(Ev::DriverInstalling(false));
            self.send(Ev::Idle);
            match result {
                Ok(()) => {
                    self.send(Ev::Info("USB driver set up. Connecting to the recorder...".into()));
                    // Windows restarts the device with the new driver; wait for it.
                    for _ in 0..15 {
                        if crate::usbdriver::scan().iter().any(|s| s.known && s.ready) {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(700));
                    }
                    self.auto = true;
                    self.connect();
                }
                Err(e) => {
                    self.send(Ev::Error(e.clone()));
                    self.send(Ev::NotFound(format!(
                        "The driver setup didn't finish: {e} You can also do it by hand with the steps below."
                    )));
                }
            }
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = id;
            self.send(Ev::Info("No driver is needed on this system.".into()));
        }
    }

    /// Give a Hi-MD Walkman its USB storage driver back, so it shows up as a drive.
    fn restore_driver(&mut self, id: String) {
        #[cfg(target_os = "windows")]
        {
            self.send(Ev::DriverRestoring(true));
            self.send(Ev::Busy("Putting the Walkman's own USB driver back - choose Yes when Windows asks".into()));
            let result = crate::usbdriver::restore_with_prompt(&id);
            match &result {
                Ok(()) => crate::activity::info("Recorders", format!("Put the USB storage driver back on {id}")),
                Err(e) => crate::activity::error("Recorders", format!("Couldn't put the USB storage driver back on {id}: {e}")),
            }
            // Windows finds the Walkman again with its storage driver; give it a moment.
            if result.is_ok() {
                for _ in 0..20 {
                    if crate::usbdriver::himd_on_winusb(&crate::usbdriver::list_usb()).is_none() {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(500));
                }
            }
            self.last_wrong = None;
            self.last_on_usb = None;
            self.last_seen.clear();
            self.send(Ev::DriverRestoring(false));
            self.send(Ev::Idle);
            match result {
                Ok(()) => self.send(Ev::Info(
                    "Driver put back. Windows is setting the Walkman up as a drive - it'll open in its own tab in a few seconds.".into(),
                )),
                Err(e) => self.send(Ev::Error(e)),
            }
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = id;
            self.send(Ev::Info("No driver change is needed on this system.".into()));
        }
    }

    fn connect(&mut self) {
        match self.role.clone() {
            Role::Demo => {}
            Role::Scout => self.look_around(),
            Role::Recorder(key) => self.open_recorder(&key),
        }
    }

    /// The scout's "Connect": look at USB again now and say what's there
    /// (`NONE_PLUGGED_IN` when there's nothing at all).
    fn look_around(&mut self) {
        self.send(Ev::Searching);
        self.last_seen.clear();
        self.last_recs = None;
        self.watch();
        let recs = self.last_recs.clone().unwrap_or_default();
        let needs_driver = self.last_seen.iter().any(|s| !s.ready);
        if needs_driver {
            // Already explained by report_driver.
            return;
        }
        if !recs.is_empty() {
            // The window opens a tab for each recorder.
            self.send(Ev::NotFound(String::new()));
            return;
        }
        let driverless: Vec<_> = crate::usbdriver::list_usb()
            .into_iter()
            .filter(|e| !e.has_driver() && !e.instance_id.to_uppercase().contains("&MI_"))
            .collect();
        let msg = if let Some(e) = driverless.first() {
            format!(
                "No known MiniDisc recorder found, but Windows lists a USB device without a driver: \"{}\" (USB id {}, problem code {}). Press \"USB devices\" to see it and set up a driver for it.",
                e.name,
                e.ids(),
                e.problem
            )
        } else {
            NONE_PLUGGED_IN.into()
        };
        self.send(Ev::NotFound(msg));
    }

    /// Open the one recorder this worker looks after.
    fn open_recorder(&mut self, key: &str) {
        self.send(Ev::Searching);
        #[cfg(target_os = "macos")]
        match configure_on_mac(key) {
            Ok(true) => crate::activity::info("Recorders", "Chose the recorder's USB configuration (macOS leaves it unset)"),
            Ok(false) => {}
            Err(e) => crate::activity::warn("Recorders", format!("Couldn't choose the recorder's USB configuration: {e}")),
        }
        let found = block_on(cross_usb::get_device_list(DEVICE_IDS_CROSSUSB.to_vec()))
            .ok()
            .and_then(|mut list| list.find(|i| usb_key(i) == key));
        let Some(info) = found else {
            self.backend = Backend::None;
            self.send(Ev::NotFound("This recorder isn't plugged in at the moment. Plug it in again and it connects by itself.".into()));
            return;
        };
        match block_on(NetMDContext::new(info)) {
            Ok(ctx) => {
                let name = ctx
                    .interface()
                    .device
                    .device_name()
                    .unwrap_or("Net MD recorder")
                    .to_string();
                let can_save = name.contains("RH1");
                self.backend = Backend::Real { ctx, fails: 0 };
                self.send(Ev::Connected { name, demo: false, can_save });
                // It may still be reading its disc: if so, it loads by itself
                // once it's ready (no error meanwhile).
                self.last_state = PlayState::Unknown;
                self.quiet_fails = 0;
                self.read_disc_now(true);
            }
            Err(e) => {
                self.backend = Backend::None;
                // Don't keep retrying (and repeating the message) every few seconds.
                self.auto = false;
                // The full chain of reasons, for the activity log.
                crate::activity::warn("Recorders", format!("Opening {key} failed: {e:?}"));
                let hint = if cfg!(target_os = "linux") {
                    " On Linux, your user needs permission to use the device - see Help."
                } else if cfg!(target_os = "macos") {
                    " On a Mac, quit any other MiniDisc program (or a browser tab using Web MiniDisc) first."
                } else {
                    ""
                };
                self.send(Ev::NotFound(format!(
                    "The recorder is plugged in but couldn't be opened ({e}). It may be in use by another program. Try unplugging it and plugging it back in, then press Connect.{hint}"
                )));
            }
        }
    }

    fn refresh(&mut self) {
        self.read_disc_now(false);
    }

    /// Read the disc and tell the UI. `quiet`: a try by itself (no error
    /// in the log if the recorder isn't ready yet; it's tried again).
    fn read_disc_now(&mut self, quiet: bool) {
        let disc = match &mut self.backend {
            Backend::None => None,
            Backend::Demo(d) => Some(d.disc.clone()),
            Backend::Real { ctx, .. } => match block_on(read_disc(ctx)) {
                Ok(d) => Some(d),
                Err(e) => {
                    self.quiet_fails += 1;
                    // Still not readable after a while: say so once.
                    if quiet && self.quiet_fails != 6 {
                        crate::activity::debug("Recorders", format!("Disc not readable yet: {e}"));
                    } else {
                        self.send(Ev::Error(format!("Couldn't read the disc: {e}")));
                    }
                    None
                }
            },
        };
        self.disc_loaded = disc.is_some();
        if self.disc_loaded {
            self.quiet_fails = 0;
        }
        self.no_disc_polls = 0;
        if disc.is_none() {
            self.next_disc_try = Some(std::time::Instant::now() + Duration::from_secs(3));
        }
        if let Some(d) = &disc {
            self.groups = d.groups.clone();
            self.disc_title = d.title.clone();
            self.track_count = d.tracks.len() as u16;
        }
        self.send(Ev::Disc(disc));
        self.poll();
    }

    fn poll(&mut self) {
        let status = match &mut self.backend {
            Backend::None => return,
            Backend::Demo(d) => Ok(d.status()),
            Backend::Real { ctx, fails, .. } => match block_on(ctx.device_status()) {
                Ok(st) => {
                    *fails = 0;
                    let state = match st.state {
                        Some(OperatingStatus::Playing) => PlayState::Playing,
                        Some(OperatingStatus::Paused) => PlayState::Paused,
                        Some(OperatingStatus::FastForward) | Some(OperatingStatus::Rewind) => PlayState::Seeking,
                        Some(OperatingStatus::NoDisc) => PlayState::NoDisc,
                        Some(OperatingStatus::ReadingTOC) => PlayState::Reading,
                        Some(_) => PlayState::Stopped,
                        None => PlayState::Unknown,
                    };
                    let state = if st.disc_present { state } else { PlayState::NoDisc };
                    Ok((state, st.track as u16, format!("{}:{:02}", st.time.minute, st.time.second)))
                }
                Err(e) => {
                    *fails += 1;
                    Err((*fails, e.to_string()))
                }
            },
        };
        match status {
            Ok((state, track, time)) => {
                let before = std::mem::replace(&mut self.last_state, state.clone());
                self.send(Ev::Status { state: state.clone(), track, time });
                if matches!(self.backend, Backend::Real { .. }) {
                    self.follow_disc(&before, &state);
                }
            }
            Err((fails, msg)) if fails >= 3 => {
                self.backend = Backend::None;
                self.send(Ev::Disc(None));
                self.send(Ev::Disconnected(format!("Lost contact with the recorder ({msg})")));
            }
            Err(_) => {}
        }
    }

    /// Load the disc by itself once the recorder has read it (it may still
    /// be reading when it connects) or when a disc is put in, and let go of
    /// it when the disc comes out.
    fn follow_disc(&mut self, before: &PlayState, now: &PlayState) {
        let gone = matches!(now, PlayState::NoDisc);
        if gone {
            self.no_disc_polls += 1;
            // Twice in a row, so a passing hiccup doesn't hide the disc.
            if self.disc_loaded && self.no_disc_polls >= 2 {
                self.disc_loaded = false;
                self.groups.clear();
                self.disc_title.clear();
                self.track_count = 0;
                self.send(Ev::Disc(None));
                crate::activity::info("Recorders", "The disc was taken out");
            }
            return;
        }
        self.no_disc_polls = 0;
        if matches!(now, PlayState::Reading | PlayState::Unknown) {
            return;
        }
        let new_disc = matches!(before, PlayState::NoDisc | PlayState::Reading);
        let due = self.next_disc_try.is_none_or(|t| std::time::Instant::now() >= t);
        if (new_disc || !self.disc_loaded) && due {
            self.next_disc_try = None;
            self.read_disc_now(true);
            if self.disc_loaded {
                crate::activity::info("Recorders", format!("Loaded the disc by itself ({} tracks)", self.track_count));
            }
        }
    }

    /// Commands that change the disc or control playback.
    fn edit(&mut self, cmd: Cmd) -> Result<(), String> {
        let groups_before = self.groups.clone();
        let n = self.track_count;
        // Work out how groups change before the disc does.
        let new_groups = match &cmd {
            Cmd::Delete(list) => Some(groups_after_delete(&groups_before, list)),
            Cmd::Move(from, to) => Some(groups_after_move(&groups_before, n, *from, *to)),
            Cmd::SetGroups(g) => Some(g.clone()),
            Cmd::EraseDisc => Some(Vec::new()),
            _ => None,
        };
        match &mut self.backend {
            Backend::None => return Err("No recorder is connected".into()),
            Backend::Demo(d) => d.apply(&cmd),
            Backend::Real { ctx, .. } => {
                let r: Result<(), AnyErr> = block_on(async {
                    if let Cmd::RenameDisc(t) = &cmd {
                        let t = audio::md_safe_title(t);
                        ctx.rename_disc(&t, None).await?;
                        return Ok(());
                    }
                    let md = ctx.interface_mut();
                    match &cmd {
                        Cmd::RenameTrack(i, t) => {
                            md.set_track_title(*i, &audio::md_safe_title(t), false).await?;
                        }
                        Cmd::Delete(list) => {
                            let mut list = list.clone();
                            list.sort_unstable();
                            list.dedup();
                            for i in list.into_iter().rev() {
                                md.erase_track(i).await?;
                            }
                        }
                        Cmd::Move(a, b) => {
                            md.move_track(*a, *b).await?;
                        }
                        Cmd::SetGroups(_) => {}
                        Cmd::EraseDisc => md.erase_disc().await?,
                        Cmd::Play => md.play().await?,
                        Cmd::Pause => md.pause().await?,
                        Cmd::Stop => md.stop().await?,
                        Cmd::Next => md.track_change(minidisc::netmd::interface::Direction::Next).await?,
                        Cmd::Prev => md.track_change(minidisc::netmd::interface::Direction::Previous).await?,
                        Cmd::GoTo(i) => {
                            md.go_to_track(*i).await?;
                        }
                        Cmd::Eject => md.eject_disc().await?,
                        _ => {}
                    }
                    Ok(())
                });
                r.map_err(|e| format!("The recorder refused: {e}"))?;
            }
        }
        // Keep group names attached to the right tracks.
        if let Some(g) = new_groups {
            if g.len() != groups_before.len()
                || g.iter().zip(&groups_before).any(|(a, b)| a.tracks != b.tracks || a.title != b.title)
                || matches!(cmd, Cmd::SetGroups(_))
            {
                self.write_groups(g)?;
            }
        }
        Ok(())
    }

    fn write_groups(&mut self, groups: Vec<DiscGroup>) -> Result<(), String> {
        let raw = compose_raw_title(&self.disc_title, &groups);
        match &mut self.backend {
            Backend::Demo(d) => {
                d.disc.groups = groups.into_iter().filter(|g| !g.tracks.is_empty()).collect();
                Ok(())
            }
            Backend::Real { ctx, .. } => block_on(ctx.interface_mut().set_disc_title(&raw, false))
                .map_err(|e| format!("Couldn't save the groups: {e}")),
            Backend::None => Ok(()),
        }
    }

    fn send_track(&mut self, job: SendJob) {
        let id = job.id;
        if self.cancels.is(id) {
            self.send(Ev::JobDone(id, Err(CANCELLED.into())));
            return;
        }
        self.send(Ev::JobStarted(id));
        self.send(Ev::Busy(format!("Sending \"{}\"", job.title)));
        let result = self.send_track_inner(&job);
        if let Err(e) = &result {
            if e != CANCELLED {
                self.send(Ev::Error(format!("\"{}\": {e}", job.title)));
            }
        }
        self.send(Ev::JobDone(id, result));
        self.refresh();
        self.send(Ev::Idle);
    }

    fn send_track_inner(&mut self, job: &SendJob) -> Result<(), String> {
        if let Backend::Demo(d) = &mut self.backend {
            for step in 0..=40 {
                if self.cancels.is(job.id) {
                    return Err(CANCELLED.into());
                }
                std::thread::sleep(Duration::from_millis(45));
                let _ = self.tx.send(Ev::JobProgress(job.id, step as f32 / 40.0));
                self.ui.request_repaint();
            }
            let used = job.secs * job.mode.disc_factor();
            if used > d.disc.left_secs {
                return Err("Not enough space left on the disc".into());
            }
            d.add_track(&job.title, job.secs, job.mode);
            return Ok(());
        }
        let Backend::Real { .. } = &self.backend else {
            return Err("No recorder is connected".into());
        };
        let (format, data) = self.prepare_audio(job)?;

        // 2. Send it.
        self.send(Ev::JobStage(job.id, "Recording".into()));
        let tx = self.tx.clone();
        let ui = self.ui.clone();
        let jid = job.id;
        let progress = move |a: usize, b: usize| {
            let (done, total) = if a > b { (b, a) } else { (a, b) };
            if total > 0 {
                let _ = tx.send(Ev::JobProgress(jid, done as f32 / total as f32));
                ui.request_repaint();
            }
        };
        let track = MDTrack {
            title: audio::md_safe_title(&job.title),
            format,
            data,
            chunk_size: 0x400,
            full_width_title: None,
        };
        let Backend::Real { ctx, .. } = &mut self.backend else { unreachable!() };
        block_on(ctx.download(track, progress)).map_err(|e| format!("Transfer failed: {e}"))?;
        Ok(())
    }

    /// Send several tracks in one secure session with the recorder, the way
    /// Web MiniDisc does. Some recorders (Sony Hi-MD Walkmans in Net MD mode
    /// among them) reject a new session right after a track was written, so
    /// opening one per track made every track after the first fail.
    fn send_batch(&mut self, jobs: Vec<SendJob>) {
        if !matches!(self.backend, Backend::Real { .. }) {
            for j in jobs {
                self.send_track(j);
            }
            return;
        }
        self.send(Ev::Busy(format!("Recording {} track(s)", jobs.len())));
        crate::activity::info("Net MD", format!("Recording {} track(s)", jobs.len()));
        // The music is read in the background, a track or two ahead, so a
        // slow network folder is read while the track before is recorded.
        audio::read_ahead(jobs.iter().filter(|j| !passes_through(j)).filter_map(|j| j.path.clone()).collect());
        let mut key: Option<[u8; 8]> = None;
        // Tracks cancelled while they were being sent: the recorder can't stop
        // part-way, so they are taken off the disc again afterwards.
        let mut to_erase: Vec<u16> = Vec::new();
        let mut gap = Gapless::default();
        for i in 0..jobs.len() {
            let job = jobs[i].clone();
            if self.cancels.is(job.id) {
                self.send(Ev::JobDone(job.id, Err(CANCELLED.into())));
                continue;
            }
            self.send(Ev::JobStarted(job.id));
            let timer = crate::activity::Timer::start();
            crate::activity::info("Net MD", format!("\"{}\" in {:?}: {}", job.title, job.mode, job.path.as_ref().map(|p| p.display().to_string()).unwrap_or_default()));
            let result = self.prepare_gapless(&jobs, i, &mut gap).and_then(|(format, data)| {
                crate::activity::debug("Net MD", format!("\"{}\" is ready to record ({} KB, {})", job.title, data.len() / 1024, timer.took()));
                if self.cancels.is(job.id) {
                    return Err(CANCELLED.to_string());
                }
                let mut last = String::new();
                // One retry with a fresh session if the recorder refuses.
                for attempt in 0..2 {
                    let Backend::Real { ctx, .. } = &mut self.backend else { return Err("The recorder was disconnected".into()) };
                    if key.is_none() {
                        match block_on(open_session(ctx)) {
                            Ok(k) => key = Some(k),
                            Err(e) => {
                                last = e;
                                block_on(close_session(ctx));
                                std::thread::sleep(Duration::from_millis(1500));
                                continue;
                            }
                        }
                    }
                    let _ = self.tx.send(Ev::JobStage(job.id, if attempt == 0 { "Recording".into() } else { "Recording (second try)".into() }));
                    self.ui.request_repaint();
                    let tx = self.tx.clone();
                    let ui = self.ui.clone();
                    let jid = job.id;
                    let progress = move |a: usize, b: usize| {
                        let (done, total) = if a > b { (b, a) } else { (a, b) };
                        if total > 0 {
                            let _ = tx.send(Ev::JobProgress(jid, done as f32 / total as f32));
                            ui.request_repaint();
                        }
                    };
                    let track = MDTrack {
                        title: audio::md_safe_title(&job.title),
                        format: format.clone(),
                        data: data.clone(),
                        chunk_size: 0x400,
                        full_width_title: None,
                    };
                    match block_on(send_in_session(ctx, track, key.as_ref().unwrap(), progress)) {
                        Ok(index) => return Ok(index),
                        Err(e) => {
                            last = format!("Transfer failed: {e}");
                            block_on(close_session(ctx));
                            key = None;
                            std::thread::sleep(Duration::from_millis(1500));
                        }
                    }
                }
                Err(last)
            });
            let result = match result {
                Ok(index) if self.cancels.is(job.id) => {
                    to_erase.push(index);
                    Err(CANCELLED.to_string())
                }
                Ok(_) => Ok(()),
                Err(e) => Err(e),
            };
            match &result {
                Ok(()) => crate::activity::info("Net MD", format!("Recorded \"{}\" ({} from start to finish)", job.title, timer.took().trim_start_matches("took "))),
                Err(e) if e == CANCELLED => crate::activity::info("Net MD", format!("\"{}\" was cancelled", job.title)),
                Err(e) => {
                    crate::activity::error("Net MD", format!("Couldn't record \"{}\": {e}", job.title));
                    self.send(Ev::Error(format!("\"{}\": {e}", job.title)));
                }
            }
            self.send(Ev::JobDone(job.id, result));
        }
        if let Backend::Real { ctx, .. } = &mut self.backend {
            if key.is_some() {
                block_on(close_session(ctx));
            }
            if !to_erase.is_empty() {
                let _ = self.tx.send(Ev::Busy("Removing the cancelled track(s)".into()));
                self.ui.request_repaint();
                to_erase.sort_unstable();
                let mut failed = false;
                for i in to_erase.into_iter().rev() {
                    failed |= block_on(ctx.interface_mut().erase_track(i)).is_err();
                }
                if failed {
                    let _ = self.tx.send(Ev::Error("Couldn't remove a cancelled track from the disc; delete it by hand".into()));
                }
            }
        }
        self.refresh();
        self.send(Ev::Idle);
    }

    /// `prepare_audio` for job `i` of a batch, gapless where it follows on
    /// in an album from the job before or into the one after.
    fn prepare_gapless(&self, jobs: &[SendJob], i: usize, gap: &mut Gapless) -> Result<(WireFormat, Vec<u8>), String> {
        let job = &jobs[i];
        let next = jobs.get(i + 1).filter(|n| same_run(job, n) && !self.cancels.is(n.id));
        match (job.mode, job.atrac) {
            (RecMode::Sp, None) => {
                let (format, mut data) = self.prepare_audio(job)?;
                // The end of the track before, which didn't fill a frame.
                if let Some((for_id, mut carry)) = gap.carry.take() {
                    if for_id == job.id {
                        carry.extend_from_slice(&data);
                        data = carry;
                    }
                }
                // This track's own unfinished frame goes on to the next.
                if let Some(n) = next {
                    let rest = sp_whole_frames(&mut data);
                    if !rest.is_empty() {
                        gap.carry = Some((n.id, rest));
                    }
                }
                Ok((format, data))
            }
            (RecMode::Lp2 | RecMode::Lp4, None) => {
                let kind = if job.mode == RecMode::Lp2 { AtracKind::Lp2 } else { AtracKind::Lp4 };
                let wire = if kind == AtracKind::Lp2 { WireFormat::LP2 } else { WireFormat::LP4 };
                if let Some(d) = gap.encoded.remove(&job.id) {
                    return Ok((wire, d));
                }
                if next.is_none() {
                    return self.prepare_audio(job);
                }
                // Encode this track and the rest of its album as one piece.
                let mut run: Vec<&SendJob> = vec![job];
                for n in &jobs[i + 1..] {
                    if !same_run(job, n) {
                        break;
                    }
                    if !self.cancels.is(n.id) {
                        run.push(n);
                    }
                }
                let label = if kind == AtracKind::Lp2 { "LP2" } else { "LP4" };
                self.send(Ev::JobStage(job.id, format!("Encoding {} tracks in {label} as one (gapless)", run.len())));
                let paths: Vec<PathBuf> = run.iter().filter_map(|j| j.path.clone()).collect();
                let count = paths.len().max(1);
                let album = crate::encoder::encode_album(&paths, crate::encoder::codec_arg(kind), &job.encoder, &mut |k| {
                    self.send(Ev::JobProgress(job.id, k as f32 / count as f32));
                })?;
                let frame = if kind == AtracKind::Lp2 { 384 } else { 192 };
                if album.codec != 0 || album.frame_size != frame {
                    return Err(format!("The encoder didn't produce {label} audio"));
                }
                for (j, data) in run.iter().zip(album.tracks) {
                    gap.encoded.insert(j.id, data);
                }
                gap.encoded.remove(&job.id).ok_or_else(|| "The album's encoding came out short".to_string()).map(|d| (wire, d))
            }
            _ => self.prepare_audio(job),
        }
    }

    /// Turn a music file into what the recorder takes: PCM for SP, ATRAC3 for LP2/LP4
    /// (an ATRAC file already in the mode asked for goes as it is: see `passes_through`).
    fn prepare_audio(&self, job: &SendJob) -> Result<(WireFormat, Vec<u8>), String> {
        let path = job.path.clone().ok_or("This is a sample track with no audio file behind it")?;
        let (format, data) = match (job.mode, job.atrac) {
            (RecMode::Lp2, Some(AtracKind::Lp2)) | (RecMode::Lp4, Some(AtracKind::Lp4)) => {
                self.send(Ev::JobStage(job.id, "Reading the ATRAC file".into()));
                let (_, d) = audio::read_atrac_file(&path).ok_or("Couldn't read the ATRAC file")?;
                (if job.mode == RecMode::Lp2 { WireFormat::LP2 } else { WireFormat::LP4 }, d)
            }
            (RecMode::Sp, _) => {
                self.send(Ev::JobStage(job.id, "Reading the music file".into()));
                let pcm = audio::decode_to_cd_pcm_with(&path, &mut |f| self.send(Ev::JobProgress(job.id, f)))?;
                let mut bytes = Vec::with_capacity(pcm.len() * 2);
                for s in pcm {
                    bytes.extend_from_slice(&s.to_be_bytes());
                }
                (WireFormat::Pcm, bytes)
            }
            (mode, _) => {
                let kind = if mode == RecMode::Lp2 { AtracKind::Lp2 } else { AtracKind::Lp4 };
                self.send(Ev::JobStage(job.id, "Reading the music file".into()));
                let pcm = audio::decode_to_cd_pcm_with(&path, &mut |f| self.send(Ev::JobProgress(job.id, f)))?;
                self.send(Ev::JobStage(job.id, format!("Encoding {}", if kind == AtracKind::Lp2 { "LP2" } else { "LP4" })));
                let d = crate::encoder::encode_pcm(&pcm, kind, &job.encoder)?;
                (if mode == RecMode::Lp2 { WireFormat::LP2 } else { WireFormat::LP4 }, d)
            }
        };
        Ok((format, data))
    }

    fn save_to_pc(&mut self, track: u16, folder: PathBuf) {
        let id = u64::MAX - track as u64;
        self.send(Ev::Busy(format!("Copying track {} to this computer", track + 1)));
        let result: Result<PathBuf, String> = match &mut self.backend {
            Backend::Demo(d) => {
                let title = d.disc.tracks.get(track as usize).map(|t| t.title.clone()).unwrap_or_default();
                for step in 0..=20 {
                    std::thread::sleep(Duration::from_millis(40));
                    let _ = self.tx.send(Ev::JobProgress(id, step as f32 / 20.0));
                    self.ui.request_repaint();
                }
                Err(format!("\"{title}\" is on the demo disc only - connect a real MZ-RH1 to copy tracks back"))
            }
            Backend::Real { ctx, .. } => {
                let tx = self.tx.clone();
                let ui = self.ui.clone();
                let progress = move |a: usize, b: usize| {
                    let (done, total) = if a > b { (b, a) } else { (a, b) };
                    if total > 0 {
                        let _ = tx.send(Ev::JobProgress(id, done as f32 / total as f32));
                        ui.request_repaint();
                    }
                };
                block_on(async {
                    let md = ctx.interface_mut();
                    let title = md.track_title(track, false).await.unwrap_or_default();
                    let (fmt, _frames, data) = md
                        .save_track_to_array(track, Some(progress))
                        .await
                        .map_err(|e| format!("The recorder refused: {e}"))?;
                    let safe: String = title
                        .chars()
                        .map(|c| if c.is_alphanumeric() || c == ' ' || c == '-' { c } else { '_' })
                        .collect();
                    let base = format!("{:02} {}", track + 1, if safe.trim().is_empty() { "Track" } else { safe.trim() });
                    let (name, mut bytes) = match fmt {
                        DiscFormat::SPMono | DiscFormat::SPStereo => {
                            let ch = if fmt == DiscFormat::SPStereo { 2 } else { 1 };
                            (format!("{base}.aea"), audio::aea_header(&title, ch, (data.len() / 212) as u32))
                        }
                        DiscFormat::LP2 => (format!("{base}.wav"), audio::atrac3_wav_header(AtracKind::Lp2, data.len() as u32)),
                        DiscFormat::LP4 => (format!("{base}.wav"), audio::atrac3_wav_header(AtracKind::Lp4, data.len() as u32)),
                    };
                    bytes.extend_from_slice(&data);
                    let out = folder.join(name);
                    std::fs::write(&out, bytes).map_err(|e| format!("Couldn't save the file: {e}"))?;
                    Ok(out)
                })
            }
            Backend::None => Err("No recorder is connected".into()),
        };
        match result {
            Ok(p) => self.send(Ev::Info(format!("Saved {}", p.display()))),
            Err(e) => self.send(Ev::Error(e)),
        }
        self.send(Ev::JobProgress(id, 1.0));
        self.send(Ev::Idle);
    }
}

/// ISO/IEC 9797-1 MAC algorithm 3 (the "retail MAC"): single DES in CBC
/// mode with the key's first half, then the last block decrypted with the
/// second half and encrypted with the first. (Zero padding.)
fn retail_mac(message: &[u8], key: &[u8; 16]) -> [u8; 8] {
    use des::cipher::generic_array::GenericArray;
    use des::cipher::{BlockDecrypt, BlockEncrypt, KeyInit};
    let first = des::Des::new_from_slice(&key[..8]).expect("an 8-byte key");
    let second = des::Des::new_from_slice(&key[8..]).expect("an 8-byte key");
    let mut h = GenericArray::from([0u8; 8]);
    for block in message.chunks(8) {
        for (x, b) in h.iter_mut().zip(block) {
            *x ^= b;
        }
        first.encrypt_block(&mut h);
    }
    second.decrypt_block(&mut h);
    first.encrypt_block(&mut h);
    h.into()
}

/// Eight random bytes, for the key exchange.
fn random8() -> [u8; 8] {
    let mut b = [0u8; 8];
    getrandom::getrandom(&mut b).expect("random numbers");
    b
}

/// The open-source key block (EKB 26422642) that Net MD recorders accept,
/// as used by the minidisc library, netmd-js and Web MiniDisc.
const EKB_ID: i32 = 0x2642_2642;
const EKB_ROOT_KEY: [u8; 16] = [0x12, 0x34, 0x56, 0x78, 0x9a, 0xbc, 0xde, 0xf0, 0x0f, 0xed, 0xcb, 0xa9, 0x87, 0x65, 0x43, 0x21];
const EKB_CHAINS: [[u8; 16]; 2] = [
    [0x25, 0x45, 0x06, 0x4d, 0xea, 0xca, 0x14, 0xf9, 0x96, 0xbd, 0xc8, 0xa4, 0x06, 0xc2, 0x2b, 0x81],
    [0xfb, 0x60, 0xbd, 0xdd, 0x0d, 0xbc, 0xab, 0x84, 0x8a, 0x00, 0x5e, 0x03, 0x19, 0x4d, 0x3e, 0xda],
];
const EKB_SIGNATURE: [u8; 24] = [
    0x8f, 0x2b, 0xc3, 0x52, 0xe8, 0x6c, 0x5e, 0xd3, 0x06, 0xdc, 0xae, 0x18, 0xd2, 0xf3, 0x8c, 0x7f, 0x89, 0xb5, 0xe1, 0x85,
    0x55, 0xa1, 0x05, 0xea,
];

/// Start a secure session for sending tracks; returns the session key.
async fn open_session(ctx: &mut NetMDContext) -> Result<[u8; 8], String> {
    // Wait (up to ~30 s) until the recorder is ready, e.g. done writing the disc's table of contents.
    for _ in 0..150 {
        match ctx.device_status().await {
            Ok(s) if matches!(s.state, Some(OperatingStatus::DiscBlank) | Some(OperatingStatus::Ready)) => break,
            _ => futures_lite::future::yield_now().await,
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    let md = ctx.interface_mut();
    let _ = md.session_key_forget().await;
    let _ = md.leave_secure_session().await;
    md.acquire().await.map_err(|e| format!("The recorder wouldn't start a transfer: {e}"))?;
    let _ = md.disable_new_track_protection(1).await;
    md.enter_secure_session().await.map_err(|e| format!("The recorder refused a secure session: {e}"))?;
    md.leaf_id().await.map_err(|e| format!("The recorder didn't give its key id: {e}"))?;
    md.send_key_data(EKB_ID, EKB_CHAINS, 9, EKB_SIGNATURE)
        .await
        .map_err(|e| format!("The recorder refused the key data: {e}"))?;
    let nonce = random8();
    let device_nonce = md.session_key_exchange(nonce.to_vec()).await.map_err(|e| format!("The key exchange failed: {e}"))?;
    let mut both = nonce.to_vec();
    both.extend_from_slice(&device_nonce);
    if both.len() != 16 {
        return Err("The recorder's key exchange reply was unexpected".into());
    }
    Ok(retail_mac(&both, &EKB_ROOT_KEY))
}

/// End the secure session and let the recorder go back to normal.
async fn close_session(ctx: &mut NetMDContext) {
    let md = ctx.interface_mut();
    let _ = md.session_key_forget().await;
    let _ = md.leave_secure_session().await;
    let _ = md.release().await;
}

/// Send one track inside an open session.
/// Returns where on the disc the new track went.
async fn send_in_session<F: Fn(usize, usize)>(ctx: &mut NetMDContext, mut track: MDTrack, key: &[u8; 8], progress: F) -> Result<u16, String> {
    let md = ctx.interface_mut();
    md.setup_download(&track.content_id(), &track.get_kek(), key).await.map_err(|e| e.to_string())?;
    let wire = track.data_format();
    let disc = match wire {
        WireFormat::Pcm => DiscFormat::SPStereo,
        WireFormat::L105kbps | WireFormat::LP2 => DiscFormat::LP2,
        WireFormat::LP4 => DiscFormat::LP4,
    };
    let frames = track.frame_count() as u32;
    let size = track.total_size() as u32;
    let title = track.title.clone();
    let packets = track.get_encrypting_iterator();
    let (index, _, _) = md
        .send_track(wire as u8, disc as u8, frames, size, packets, key, progress)
        .await
        .map_err(|e| e.to_string())?;
    md.set_track_title(index, &title, false).await.map_err(|e| e.to_string())?;
    md.commit_track(index, key).await.map_err(|e| e.to_string())?;
    Ok(index)
}

fn busy_text(cmd: &Cmd) -> String {
    match cmd {
        Cmd::RenameDisc(_) => "Renaming the disc".into(),
        Cmd::RenameTrack(i, _) => format!("Renaming track {}", i + 1),
        Cmd::Delete(l) => format!("Deleting {} track(s)", l.len()),
        Cmd::Move(a, b) => format!("Moving track {} to {}", a + 1, b + 1),
        Cmd::SetGroups(_) => "Saving groups".into(),
        Cmd::EraseDisc => "Erasing the disc".into(),
        Cmd::Eject => "Ejecting".into(),
        _ => "Talking to the recorder".into(),
    }
}

async fn read_disc(ctx: &mut NetMDContext) -> Result<DiscInfo, AnyErr> {
    let md = ctx.interface_mut();
    let flags = md.disc_flags().await?;
    let title = md.disc_title(false).await?;
    let cap = md.disc_capacity().await?;
    let mut used = cap[0].as_frames() as f64;
    let mut total = cap[1].as_frames() as f64;
    let mut left = cap[2].as_frames() as f64;
    while total > FPS * 60.0 * 82.0 {
        used /= 2.0;
        total /= 2.0;
        left /= 2.0;
    }
    let count = md.track_count().await?;
    let mut tracks = Vec::with_capacity(count as usize);
    for i in 0..count {
        let (enc, ch) = md.track_encoding(i).await?;
        let len = md.track_length(i).await?;
        let tf = md.track_flags(i).await.unwrap_or(0);
        let title = md.track_title(i, false).await.unwrap_or_default();
        tracks.push(DiscTrack {
            title,
            secs: len.as_duration().as_secs_f64(),
            mode: match enc {
                Encoding::SP => "SP",
                Encoding::LP2 => "LP2",
                Encoding::LP4 => "LP4",
            },
            stereo: matches!(ch, Channels::Stereo),
            protected: tf == 0x03,
        });
    }
    // Groups live in the disc title. Read with our own forgiving parser: the
    // library's one crashes on titles it doesn't expect (for example when
    // the recorder keeps no full-width copy of the group names).
    let groups = match md.raw_disc_title(false).await {
        Ok(raw) => parse_raw_groups(&raw, count),
        Err(_) => Vec::new(),
    };
    Ok(DiscInfo {
        title,
        tracks,
        groups,
        used_secs: used / FPS,
        total_secs: total / FPS,
        left_secs: left / FPS,
        write_protected: flags & 0x40 != 0,
    })
}


/// The groups in a raw disc title ("0;Disc//1-3;Group A//5;Solo//"), with
/// tracks counted from 0. Anything that doesn't make sense is skipped rather
/// than trusted: unreadable ranges, ranges past the last track, and tracks
/// already in an earlier group.
pub fn parse_raw_groups(raw: &str, track_count: u16) -> Vec<DiscGroup> {
    let mut out: Vec<DiscGroup> = Vec::new();
    if !raw.contains("//") {
        return out;
    }
    let mut taken = HashSet::new();
    for part in raw.split("//") {
        let Some((range, name)) = part.split_once(';') else { continue };
        let range = range.trim();
        if range.is_empty() || range == "0" {
            continue;
        }
        let (a, b) = match range.split_once('-') {
            Some((a, b)) => (a.trim().parse::<u16>(), b.trim().parse::<u16>()),
            None => (range.parse::<u16>(), range.parse::<u16>()),
        };
        let (Ok(a), Ok(b)) = (a, b) else { continue };
        let b = b.min(track_count);
        if a == 0 || a > b {
            continue;
        }
        let tracks: Vec<u16> = (a - 1..b).filter(|t| taken.insert(*t)).collect();
        if !tracks.is_empty() {
            out.push(DiscGroup { title: name.to_string(), tracks });
        }
    }
    out
}

/// The disc title holds group names: "0;Disc//1-3;Group A//4-6;Group B//".
pub fn compose_raw_title(title: &str, groups: &[DiscGroup]) -> String {
    let groups: Vec<_> = groups.iter().filter(|g| !g.tracks.is_empty()).collect();
    if groups.is_empty() {
        return audio::md_safe_title(title);
    }
    let mut s = String::new();
    if !title.is_empty() {
        s.push_str(&format!("0;{}//", audio::md_safe_title(title)));
    }
    let mut sorted = groups.clone();
    sorted.sort_by_key(|g| g.tracks.iter().min().copied().unwrap_or(0));
    for g in sorted {
        let a = g.tracks.iter().min().unwrap() + 1;
        let b = g.tracks.iter().max().unwrap() + 1;
        let t = audio::md_safe_title(&g.title);
        if a == b {
            s.push_str(&format!("{a};{t}//"));
        } else {
            s.push_str(&format!("{a}-{b};{t}//"));
        }
    }
    s
}

fn longest_run(mut v: Vec<u16>) -> Vec<u16> {
    v.sort_unstable();
    v.dedup();
    let mut best: Vec<u16> = Vec::new();
    let mut cur: Vec<u16> = Vec::new();
    for x in v {
        if cur.last().map(|l| l + 1 == x).unwrap_or(true) {
            cur.push(x);
        } else {
            if cur.len() > best.len() {
                best = cur.clone();
            }
            cur = vec![x];
        }
    }
    if cur.len() > best.len() {
        best = cur;
    }
    best
}

pub fn groups_after_delete(groups: &[DiscGroup], deleted: &[u16]) -> Vec<DiscGroup> {
    groups
        .iter()
        .map(|g| DiscGroup {
            title: g.title.clone(),
            tracks: g
                .tracks
                .iter()
                .filter(|t| !deleted.contains(t))
                .map(|t| t - deleted.iter().filter(|d| *d < t).count() as u16)
                .collect(),
        })
        .filter(|g| !g.tracks.is_empty())
        .collect()
}

pub fn groups_after_move(groups: &[DiscGroup], n: u16, from: u16, to: u16) -> Vec<DiscGroup> {
    let mut order: Vec<u16> = (0..n).collect();
    if (from as usize) < order.len() {
        let x = order.remove(from as usize);
        order.insert((to as usize).min(order.len()), x);
    }
    let new_pos = |old: u16| order.iter().position(|o| *o == old).unwrap_or(old as usize) as u16;
    groups
        .iter()
        .map(|g| DiscGroup {
            title: g.title.clone(),
            tracks: longest_run(g.tracks.iter().map(|t| new_pos(*t)).collect()),
        })
        .filter(|g| !g.tracks.is_empty())
        .collect()
}

// ---------------------------------------------------------------------------
// Demo recorder

struct DemoDevice {
    disc: DiscInfo,
    state: PlayState,
    track: u16,
    pos: f64,
    last: std::time::Instant,
}

impl DemoDevice {
    fn new() -> Self {
        let rows: &[(&str, f64, &str)] = &[
            ("Morning Static", 201.0, "SP"),
            ("Postcard From Osaka", 254.0, "SP"),
            ("Cassette Weather", 188.0, "SP"),
            ("Neon Rain", 312.0, "LP2"),
            ("Late Bus", 227.0, "LP2"),
            ("Quiet Machines", 276.0, "LP2"),
            ("Shoreline Tape", 243.0, "LP2"),
        ];
        let tracks: Vec<DiscTrack> = rows
            .iter()
            .map(|(t, s, m)| DiscTrack { title: t.to_string(), secs: *s, mode: m, stereo: true, protected: false })
            .collect();
        let mut disc = DiscInfo {
            title: "Mix Tape Vol. 3".into(),
            tracks,
            groups: vec![
                DiscGroup { title: "Side A".into(), tracks: vec![0, 1, 2] },
                DiscGroup { title: "Side B".into(), tracks: vec![3, 4, 5, 6] },
            ],
            total_secs: 80.0 * 60.0,
            ..Default::default()
        };
        recalc(&mut disc);
        Self { disc, state: PlayState::Stopped, track: 0, pos: 0.0, last: std::time::Instant::now() }
    }

    fn status(&mut self) -> (PlayState, u16, String) {
        let now = std::time::Instant::now();
        if self.state == PlayState::Playing {
            self.pos += now.duration_since(self.last).as_secs_f64();
            if let Some(t) = self.disc.tracks.get(self.track as usize) {
                if self.pos >= t.secs {
                    self.pos = 0.0;
                    self.track = (self.track + 1) % self.disc.tracks.len().max(1) as u16;
                }
            }
        }
        self.last = now;
        if self.disc.tracks.is_empty() && self.state != PlayState::NoDisc {
            self.state = PlayState::Stopped;
        }
        let p = self.pos as u64;
        (self.state.clone(), self.track, format!("{}:{:02}", p / 60, p % 60))
    }

    fn add_track(&mut self, title: &str, secs: f64, mode: RecMode) {
        self.disc.tracks.push(DiscTrack {
            title: audio::md_safe_title(title),
            secs,
            mode: mode.short(),
            stereo: true,
            protected: false,
        });
        recalc(&mut self.disc);
    }

    fn apply(&mut self, cmd: &Cmd) {
        self.status();
        let n = self.disc.tracks.len() as u16;
        match cmd {
            Cmd::RenameDisc(t) => self.disc.title = audio::md_safe_title(t),
            Cmd::RenameTrack(i, t) => {
                if let Some(tr) = self.disc.tracks.get_mut(*i as usize) {
                    tr.title = audio::md_safe_title(t);
                }
            }
            Cmd::Delete(list) => {
                let mut list = list.clone();
                list.sort_unstable();
                list.dedup();
                for i in list.into_iter().rev() {
                    if (i as usize) < self.disc.tracks.len() {
                        self.disc.tracks.remove(i as usize);
                    }
                }
                self.track = 0;
                self.pos = 0.0;
            }
            Cmd::Move(a, b) => {
                if *a < n {
                    let t = self.disc.tracks.remove(*a as usize);
                    let b = (*b as usize).min(self.disc.tracks.len());
                    self.disc.tracks.insert(b, t);
                }
            }
            Cmd::EraseDisc => {
                self.disc.tracks.clear();
                self.disc.title.clear();
                self.state = PlayState::Stopped;
            }
            Cmd::Play if !self.disc.tracks.is_empty() => self.state = PlayState::Playing,
            Cmd::Pause => {
                if self.state == PlayState::Playing {
                    self.state = PlayState::Paused
                }
            }
            Cmd::Stop => {
                self.state = PlayState::Stopped;
                self.pos = 0.0;
            }
            Cmd::Next if n > 0 => {
                self.track = (self.track + 1) % n;
                self.pos = 0.0;
            }
            Cmd::Prev if n > 0 => {
                self.track = if self.pos > 3.0 { self.track } else { (self.track + n - 1) % n };
                self.pos = 0.0;
            }
            Cmd::GoTo(i) if *i < n => {
                self.track = *i;
                self.pos = 0.0;
                self.state = PlayState::Playing;
            }
            Cmd::Eject => {
                self.state = PlayState::NoDisc;
            }
            _ => {}
        }
        recalc(&mut self.disc);
    }
}

fn recalc(disc: &mut DiscInfo) {
    disc.used_secs = disc
        .tracks
        .iter()
        .map(|t| {
            t.secs
                * match t.mode {
                    "LP2" => 0.5,
                    "LP4" => 0.25,
                    _ => 1.0,
                }
        })
        .sum();
    disc.left_secs = (disc.total_secs - disc.used_secs).max(0.0);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// SP gapless: each track but the last ends on a whole frame, the rest
    /// carried into the next, and not a sample is lost or added.
    #[test]
    fn sp_gapless_keeps_every_sample() {
        let tracks: Vec<Vec<u8>> = [5000usize, 3000, 1000, 7000].iter().enumerate().map(|(k, n)| vec![k as u8 + 1; *n]).collect();
        let mut carry: Vec<u8> = Vec::new();
        let mut sent: Vec<Vec<u8>> = Vec::new();
        for (k, t) in tracks.iter().enumerate() {
            let mut data = std::mem::take(&mut carry);
            data.extend_from_slice(t);
            if k + 1 < tracks.len() {
                carry = sp_whole_frames(&mut data);
            }
            sent.push(data);
        }
        for s in &sent[..3] {
            assert_eq!(s.len() % SP_FRAME, 0, "{}", s.len());
        }
        let all_in: Vec<u8> = tracks.concat();
        assert_eq!(sent.concat(), all_in);
        assert_eq!(sent.iter().map(Vec::len).collect::<Vec<_>>(), vec![4096, 2048, 2048, 7808]);

        let job = |id: u64, run: Option<u64>| SendJob { id, path: Some("a.flac".into()), title: String::new(), secs: 1.0, mode: RecMode::Sp, atrac: None, encoder: String::new(), run };
        assert!(same_run(&job(1, Some(1)), &job(2, Some(1))));
        assert!(!same_run(&job(1, Some(1)), &job(2, Some(2))));
        assert!(!same_run(&job(1, None), &job(2, None)));
    }

    /// Lists the recorders on this computer's USB without opening them
    /// (run by hand: cargo test lists_plugged_in -- --ignored --nocapture).
    #[test]
    #[ignore]
    fn lists_plugged_in_recorders() {
        for (key, name) in list_recorders() {
            println!("ready: {name} = {key}");
        }
        for s in crate::usbdriver::scan() {
            println!("seen: {} {:04x}:{:04x} ready={} driver={:?} id={}", s.name, s.vid, s.pid, s.ready, s.driver, s.instance_id);
        }
    }

    /// Two recorders of the same model get different identities.
    #[test]
    fn tells_identical_recorders_apart() {
        let win = |port: &str| {
            format!(
                "DeviceInfo {{ device_info: DeviceInfo {{ bus_number: 0, device_address: 3, vendor_id: 0x054C, product_id: 0x0184, \
                 instance_id: \"USB\\\\VID_054C&PID_0184\\\\5&1A2B3C&0&{port}\", parent_instance_id: \"x\", port_number: {port} }} }}"
            )
        };
        assert_eq!(usb_key_from(&win("3")), "USB\\VID_054C&PID_0184\\5&1A2B3C&0&3");
        assert_ne!(usb_key_from(&win("3")), usb_key_from(&win("4")));
        let linux = "DeviceInfo { device_info: DeviceInfo { bus_number: 1, device_address: 12, vendor_id: 0x054C } }";
        assert_eq!(usb_key_from(linux), "bus 1 address 12");
        // On a Mac the address changes when the recorder starts afresh; the
        // port (location) doesn't, so it's still the same recorder.
        let mac = |addr: &str| {
            format!("DeviceInfo {{ device_info: DeviceInfo {{ bus_number: 0, device_address: {addr}, vendor_id: 0x04DD, location_id: 0x01100000, registry_entry_id: 0x1000A2F3C, interfaces: [] }} }}")
        };
        assert_eq!(usb_key_from(&mac("3")), "USB port 0x01100000");
        assert_eq!(usb_key_from(&mac("3")), usb_key_from(&mac("7")));
    }

    /// The session key is computed the way the minidisc library does it:
    /// DES-CBC over the first half, then triple-DES (A,B,A) CBC over the second.
    #[test]
    fn session_key_matches_the_library_formula() {
        use des::cipher::{generic_array::GenericArray, BlockEncrypt, KeyInit};
        let nonces: [u8; 16] = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16];
        let a = des::Des::new_from_slice(&EKB_ROOT_KEY[..8]).unwrap();
        let mut b1 = GenericArray::clone_from_slice(&nonces[..8]);
        a.encrypt_block(&mut b1);
        let mut k24 = [0u8; 24];
        k24[..16].copy_from_slice(&EKB_ROOT_KEY);
        k24[16..].copy_from_slice(&EKB_ROOT_KEY[..8]);
        let t = des::TdesEde3::new_from_slice(&k24).unwrap();
        let mut b2 = GenericArray::from([0u8; 8]);
        for i in 0..8 {
            b2[i] = nonces[8 + i] ^ b1[i];
        }
        t.encrypt_block(&mut b2);
        assert_eq!(retail_mac(&nonces, &EKB_ROOT_KEY), <[u8; 8]>::from(b2));
    }

    fn g(t: &str, v: &[u16]) -> DiscGroup {
        DiscGroup { title: t.into(), tracks: v.to_vec() }
    }

    #[test]
    fn raw_title_with_groups() {
        let s = compose_raw_title("My Disc", &[g("B", &[3, 4]), g("A", &[0, 1, 2])]);
        assert_eq!(s, "0;My Disc//1-3;A//4-5;B//");
        assert_eq!(compose_raw_title("Plain", &[]), "Plain");
        assert_eq!(compose_raw_title("", &[g("Solo", &[2])]), "3;Solo//");
    }

    #[test]
    fn reads_groups_back_without_crashing() {
        // What we write reads back the same.
        let groups = vec![g("A", &[0, 1, 2]), g("B", &[3, 4]), g("Solo", &[6])];
        let raw = compose_raw_title("My Disc", &groups);
        assert_eq!(parse_raw_groups(&raw, 8), groups);
        // Plain titles and odd ones give no groups, and never crash.
        assert!(parse_raw_groups("Just a title", 5).is_empty());
        assert!(parse_raw_groups("0;Disc//", 5).is_empty());
        assert!(parse_raw_groups("x-y;Bad//;NoRange//5-2;Backwards//0;T//", 9).is_empty());
        // Ranges past the end are cut short; overlaps go to the first group.
        assert_eq!(parse_raw_groups("1-3;A//2-9;B//", 4), vec![g("A", &[0, 1, 2]), g("B", &[3])]);
        assert!(parse_raw_groups("7;Gone//", 4).is_empty());
        // Names may contain semicolons.
        assert_eq!(parse_raw_groups("1;A;B//", 1), vec![g("A;B", &[0])]);
    }

    #[test]
    fn groups_follow_deletes() {
        let out = groups_after_delete(&[g("A", &[0, 1, 2]), g("B", &[3, 4])], &[1, 3]);
        assert_eq!(out[0].tracks, vec![0, 1]);
        assert_eq!(out[1].tracks, vec![2]);
        let out = groups_after_delete(&[g("A", &[0])], &[0]);
        assert!(out.is_empty());
    }

    #[test]
    fn groups_follow_moves() {
        // Move track 0 (in A) to the end: A keeps 1,2 -> now 0,1; B 3,4 -> 2,3.
        let out = groups_after_move(&[g("A", &[0, 1, 2]), g("B", &[3, 4])], 6, 0, 5);
        assert_eq!(out[0].tracks, vec![0, 1]);
        assert_eq!(out[1].tracks, vec![2, 3]);
        // Swap inside a group keeps it whole.
        let out = groups_after_move(&[g("A", &[0, 1, 2])], 3, 0, 1);
        assert_eq!(out[0].tracks, vec![0, 1, 2]);
    }
}
