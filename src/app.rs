//! The main window.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::Arc;

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontId, Key, Layout, Margin, Pos2, Rect, RichText,
    Sense, Stroke, StrokeKind, Vec2,
};

use crate::audio::{fmt_time, AtracKind};
use crate::device::{self, Cmd, DiscGroup, DiscInfo, Ev, PlayState, RecMode, SendJob};
use crate::library::{self, LibTrack, ScanMsg, Settings};

mod cleanupui;
mod coverui;
mod recui;
mod ripui;
mod vumeter;
use vumeter::VuMeter;
mod tagedit;
use tagedit::{menu_tracks, tag_menu};
mod delete;
mod binui;
mod installui;
mod updateui;
mod albumname;
mod jcarddraw;
mod jcardui;
mod labelui;
mod settingsui;
mod helpui;
mod farewellui;
mod glass;
use glass::{app_logo, ibtn, Icon, IconButton};

// Palette (original design).
/// Where people can support the project.
const COFFEE_URL: &str = "https://buymeacoffee.com/rjauk";
/// Why a Mac writes Hi-MD discs in "MP3 as is" only (unless the Direct USB
/// experiment is on).
const MAC_HIMD_MP3_ONLY: &str = "On a Mac, Hi-MD discs take \"MP3 as is\" only: PCM and the ATRAC formats need the recorder's own signing commands, \
     which macOS doesn't let programs send over USB at the moment. Write those from Windows or Linux. \
     (To try it on a newer macOS, turn on the Direct USB experiment in Settings > Sending to disc.)";
/// Where people report bugs and ask for features.
const ISSUES_URL: &str = "https://github.com/rjauk/disc-harbor/tree/main#reporting-bugs-and-asking-for-features";

/// Premultiplied colour from straight RGB and an alpha (for see-through glass).
const fn glass_rgba(r: u8, g: u8, b: u8, a: u8) -> Color32 {
    const fn m(c: u8, a: u8) -> u8 {
        ((c as u16 * a as u16 + 127) / 255) as u8
    }
    Color32::from_rgba_premultiplied(m(r, a), m(g, a), m(b, a), a)
}

/// Solid dark: the text colour on accent-filled buttons.
const BG: Color32 = Color32::from_rgb(0x10, 0x13, 0x17);
/// A dark inset (tracks of bars and meters), see-through.
const PANEL: Color32 = glass_rgba(0, 0, 0, 80);
/// Frosted glass: cards, boxes and buttons.
const PANEL2: Color32 = glass_rgba(255, 255, 255, 14);
/// Every other row.
const ROW_ALT: Color32 = glass_rgba(255, 255, 255, 6);
/// Hairlines and edges.
const LINE: Color32 = glass_rgba(255, 255, 255, 28);
const ACCENT: Color32 = Color32::from_rgb(0x39, 0xb5, 0xe0);
const ACCENT_DIM: Color32 = Color32::from_rgb(0x1d, 0x4f, 0x66);
const AMBER: Color32 = Color32::from_rgb(0xf0, 0xa6, 0x40);
const TEXT: Color32 = Color32::from_rgb(0xd8, 0xde, 0xe6);
const DIM: Color32 = Color32::from_rgb(0x8a, 0x94, 0xa3);
const RED: Color32 = Color32::from_rgb(0xe0, 0x5a, 0x5a);
const GREEN: Color32 = Color32::from_rgb(0x5a, 0xc4, 0x7a);

#[derive(Clone, PartialEq)]
enum Conn {
    Disconnected,
    Searching,
    Connected { name: String, demo: bool, can_save: bool },
}

#[derive(Clone, PartialEq)]
enum JobState {
    Waiting,
    Stage(String, f32),
    /// Cancel was pressed while the track was being written.
    Cancelling(f32),
    Done,
    Failed(String),
    Cancelled,
}

impl JobState {
    /// Still waiting or being written.
    fn active(&self) -> bool {
        matches!(self, JobState::Waiting | JobState::Stage(..) | JobState::Cancelling(_))
    }

    /// How far along this track is, 0..1.
    fn fraction(&self) -> f32 {
        match self {
            JobState::Waiting => 0.0,
            JobState::Stage(_, f) | JobState::Cancelling(f) => *f,
            _ => 1.0,
        }
    }

    /// For the activity log.
    fn describe(&self) -> String {
        match self {
            JobState::Waiting => "waiting".into(),
            JobState::Stage(s, f) => format!("{s}, {:.0}%", f * 100.0),
            JobState::Cancelling(_) => "already cancelling".into(),
            JobState::Done => "done".into(),
            JobState::Failed(e) => format!("failed: {e}"),
            JobState::Cancelled => "cancelled".into(),
        }
    }
}

/// Room kept per Net MD track (SP seconds): tracks take a little more
/// than their length on the disc.
const TRACK_SLACK_SECS: f64 = 2.0;
/// Room kept back on a Hi-MD disc (bytes).
const HIMD_SLACK_BYTES: f64 = 512.0 * 1024.0;

/// Bytes a track takes on a Hi-MD disc: its audio plus the 64-byte header
/// of every 16 KB block, rounded up to whole blocks.
fn himd_track_bytes(secs: f64, mode: crate::himd_write::HimdMode) -> f64 {
    blocks_for(secs * mode.bytes_per_sec())
}

/// `audio` bytes in whole 16 KB blocks (with each block's header).
fn blocks_for(audio: f64) -> f64 {
    ((audio / 16320.0).ceil() + 1.0) * 16384.0
}

/// Bytes a library track takes on a Hi-MD disc: an MP3 sent as it is takes
/// about its file size (less its tags), anything else its length in the mode.
fn himd_cost(t: &library::LibTrack, mode: crate::himd_write::HimdMode) -> f64 {
    if mode == crate::himd_write::HimdMode::Mp3 && t.size > 0 {
        blocks_for(t.size as f64)
    } else {
        himd_track_bytes(t.secs, mode)
    }
}

/// Hi-MD batch stages: waiting its turn, and written but not yet signed.
const HIMD_QUEUED: &str = "Waiting to write";

/// How to get the atracdenc encoder that LP2, LP4 and ATRAC3plus need.
fn encoder_help() -> &'static str {
    if cfg!(target_os = "windows") {
        "Needs the atracdenc encoder - see Settings › Long play."
    } else if cfg!(target_os = "macos") {
        "Needs the free atracdenc encoder. It comes inside Disc Harbor's Mac download from version 0.1.13: \
         to turn this on, download the newest version and drag it onto Applications again. \
         You can also choose an atracdenc program in Settings › Long play."
    } else {
        "Needs the free atracdenc encoder. It comes with Disc Harbor's Linux download (from version 0.1.5): to turn this on, \
         download the newest version, run install.sh in its folder again, then restart Disc Harbor. \
         You can also choose an atracdenc program in Settings › Long play."
    }
}
const HIMD_WRITTEN: &str = "Written";
/// The "Find recorders" panel while a Hi-MD Walkman is plugged in with its disc stopped.
const HIMD_RESTING: &str = "Your Hi-MD Walkman is still plugged in, with its disc stopped. Unplug it when you're ready; plug it in again to use it here.";

/// The "Add network folder" fields.
#[derive(Default)]
struct NetAdd {
    address: String,
    user: String,
    password: String,
    error: Option<String>,
}

/// A search for a track whose file moved (see `App::find_moved`).
struct Finding {
    old: PathBuf,
    title: String,
    /// Play it when found, following this list for next / previous.
    list: Vec<usize>,
    /// (old path, the track as it is now) for it and any album-mates that moved with it.
    rx: Receiver<Vec<(PathBuf, LibTrack)>>,
}

struct QueueItem {
    job: SendJob,
    state: JobState,
    /// The tab (recorder) it is being recorded to.
    dev: u64,
    /// The format shown in the list when it isn't a Net MD mode (Hi-MD: "PCM", "LP2"...).
    label: Option<&'static str>,
}

/// What a tab on the right shows.
#[derive(Clone, PartialEq)]
enum DevKind {
    /// "Find recorders": what's plugged in, drivers, the demo.
    Scout,
    /// A Net MD recorder, by its USB identity.
    NetMd(String),
    /// The pretend recorder.
    Demo,
    /// A recorder in Hi-MD mode, showing up as this drive.
    HiMd(PathBuf),
}

/// One recorder (one tab on the right) and everything going on with it.
/// The tab on screen is `App::dev`; the others wait in `App::others`.
struct Dev {
    id: u64,
    kind: DevKind,
    label: String,
    /// Its background worker (none for a Hi-MD drive).
    cmd: Option<Sender<Cmd>>,
    ev: Option<Receiver<Ev>>,
    conn: Conn,
    conn_msg: String,
    disc: Option<DiscInfo>,
    disc_sel: BTreeSet<u16>,
    disc_anchor: Option<u16>,
    play: (PlayState, u16, String),
    busy: Option<String>,
    save_progress: Option<f32>,
    /// A plugged-in recorder that still needs its USB driver: (name, instance id, known model).
    driver_needed: Option<(String, String, bool)>,
    driver_installing: bool,
    /// A Hi-MD disc showing up as a drive (recorder in Hi-MD mode).
    himd: Option<crate::himd::HimdDisc>,
    /// Progress from a batch being written to the Hi-MD disc.
    himd_ev: Option<Receiver<Ev>>,
    /// A batch is being written to the Hi-MD disc.
    himd_busy: bool,
    /// Whether the Hi-MD disc in this drive has a change the recorder hasn't
    /// confirmed (checked once per disc and after each Hi-MD job).
    himd_unfinished: Option<(std::path::PathBuf, bool)>,
    /// Where in the queue the current run of transfers starts.
    batch_start: usize,
    /// When the current run of transfers started (for the time-left estimate).
    batch_t0: Option<std::time::Instant>,
    /// A title for an untitled disc, from the music last sent to it.
    title_hint: Option<String>,
    /// A disc title to set as soon as recording has finished.
    title_after: Option<String>,
}

impl Dev {
    fn new(id: u64, kind: DevKind, label: String, chan: Option<(Sender<Cmd>, Receiver<Ev>)>) -> Self {
        let (cmd, ev) = match chan {
            Some((c, e)) => (Some(c), Some(e)),
            None => (None, None),
        };
        Self {
            id,
            kind,
            label,
            cmd,
            ev,
            conn: Conn::Disconnected,
            conn_msg: String::new(),
            disc: None,
            disc_sel: BTreeSet::new(),
            disc_anchor: None,
            play: (PlayState::Unknown, 0, "0:00".into()),
            busy: None,
            save_progress: None,
            driver_needed: None,
            driver_installing: false,
            himd: None,
            himd_ev: None,
            himd_busy: false,
            himd_unfinished: None,
            batch_start: 0,
            batch_t0: None,
            title_hint: None,
            title_after: None,
        }
    }

    /// A tab for a recorder (not the "Find recorders" one).
    fn is_recorder(&self) -> bool {
        self.kind != DevKind::Scout
    }
}

enum Confirm {
    Delete(Vec<u16>),
    EraseDisc,
}

pub struct ScreenshotPlan {
    pub path: PathBuf,
    frame: u32,
    requested: bool,
    done: Arc<AtomicBool>,
}

impl ScreenshotPlan {
    pub fn new(path: PathBuf) -> Self {
        Self { path, frame: 0, requested: false, done: Arc::new(AtomicBool::new(false)) }
    }
}

pub struct App {
    /// The tab on screen.
    dev: Dev,
    /// The other tabs (every recorder keeps working in the background).
    others: Vec<Dev>,
    next_dev: u64,
    /// The recorders on USB, as last reported: (identity, name).
    recorders: Vec<(String, String)>,
    /// Recorders seen on USB (usable yet or not), with when each appeared.
    on_usb: Vec<(String, std::time::Instant)>,
    /// When a recorder's tab was last opened.
    last_tab_added: Option<std::time::Instant>,
    /// A Hi-MD Walkman with the WinUSB driver, so it can't be a drive: (model, instance id).
    wrong_driver: Option<(String, String)>,
    /// Its driver is being put back.
    restoring_driver: bool,
    /// The Hi-MD drives plugged in, as last reported.
    himd_drives: Vec<PathBuf>,
    settings: Settings,

    library: Vec<LibTrack>,
    lib_sel: BTreeSet<usize>,
    /// Whether the selection has songs from a compilation, and for which
    /// selection (a hash of it and the library's size) that was worked out.
    sel_comp: Option<(u64, bool)>,
    /// On a Mac: the button whose release mac_right_clicks still drops.
    mac_click: Option<egui::PointerButton>,
    lib_anchor: Option<usize>,
    lib_filter: String,
    lib_sort: u8,
    scan_rx: Option<Receiver<ScanMsg>>,
    scanning: bool,
    /// Tracks from a background check, swapped in when it finishes.
    scan_buf: Vec<LibTrack>,
    /// The check shows tracks as they are found (nothing was cached).
    scan_live: bool,
    /// Tracks found since the list on screen was last brought up to date
    /// (it's done in batches, twice a second, so a big library stays smooth).
    scan_pending: Vec<LibTrack>,
    scan_shown_at: std::time::Instant,
    /// New or changed tracks have been put on screen during this check.
    scan_added: bool,
    /// How far the check has got: (music files found, read, folder being looked in).
    scan_progress: (usize, usize, String),
    /// Music folders the last check couldn't open (their tracks were kept).
    scan_unreachable: Vec<PathBuf>,
    /// Adding a folder by its network address: the window's fields.
    net_add: Option<NetAdd>,
    /// Connecting to a network folder in the background.
    net_rx: Option<Receiver<Result<(String, PathBuf), String>>>,
    /// Bumped whenever the library list changes (to regroup the Artists view).
    lib_version: u64,
    groups_cache: Option<((u64, usize, bool, library::ArtistOptions), Vec<library::ArtistGroup>)>,
    /// Tracks in albums that span more than one CD (their number shows the CD too).
    multi_disc: std::collections::HashSet<usize>,
    /// Artists opened in the Artists view (lower-case names).
    expanded: std::collections::HashSet<String>,
    /// Albums closed in the Artists view: (artist, album), lower-case.
    collapsed_albums: std::collections::HashSet<(String, String)>,
    showing_samples: bool,

    mode: RecMode,
    queue: Vec<QueueItem>,
    next_id: u64,
    /// The log at the bottom (connections, errors and other app-wide news).
    log: Vec<LogEntry>,
    /// Errors logged since the app started, and how many of them had been
    /// logged when the full log was last on screen (the rest are new).
    errors_logged: usize,
    errors_seen: usize,

    rename_disc: Option<String>,
    rename_track: Option<(u16, String)>,
    group_name: Option<(Vec<u16>, String)>,
    confirm: Option<Confirm>,
    show_help: bool,
    show_settings: bool,
    /// The Settings window's tab on show.
    settings_tab: settingsui::SettingsTab,
    /// The Help window's tab on show.
    help_tab: helpui::HelpTab,
    /// The end-of-session cards after Disconnect, one per recorder.
    farewells: Vec<farewellui::Farewell>,
    /// A Hi-MD disc has been seen since the app started (so a Sony USB device
    /// without a driver is most likely that Walkman with its disc stopped).
    himd_seen: bool,
    install: installui::InstallUi,
    update: updateui::UpdateUi,
    namer: albumname::AlbumNamer,
    jcard: jcardui::JCardUi,
    focus_dialog: bool,
    dragging: bool,
    show_usb: bool,
    usb_list: Vec<crate::usbdriver::UsbEntry>,

    himd_rx: Option<Receiver<crate::himd::HimdScan>>,
    /// A Hi-MD drive whose track list couldn't be read: (drive, why).
    himd_problem: Option<(PathBuf, String)>,
    himd_mode: crate::himd_write::HimdMode,
    /// Show the "how to make an SP disc" guide.
    show_sp_help: bool,
    /// Transfers the person cancelled (shared with the workers).
    cancels: device::Cancels,
    /// Listening to library tracks on this computer.
    player: crate::player::Player,
    /// The level meters beside the player: what each shows (left, right),
    /// and when they were last drawn.
    vu: VuMeter,
    /// "Edit tags" (from My Music's right-click menu).
    tags: tagedit::TagEditor,
    /// "Delete" (from My Music's right-click menu).
    delete: delete::DeleteWin,
    /// The library tracks shown, top to bottom (for next / previous).
    lib_visible: Vec<usize>,
    /// The order the playing track was started from.
    preview_list: Vec<usize>,
    /// "Not now" was pressed on the rescan suggestion.
    scan_nudge_dismissed: bool,
    /// Looking for a track's file that has moved, to play it once found.
    finding: Option<Finding>,
    /// My Music's tab: 0 browse and play, 1 add music (folders, files, CDs).
    lib_tab: u8,
    /// The Add tab's part: 0 from this computer, 1 rip a CD.
    add_tab: u8,
    /// Album covers for the Cover Art view.
    covers: crate::covers::Covers,
    /// The album in front in the Cover Art view (its group key).
    cover_key: Option<String>,
    /// Where the cover flow is drawn (moves smoothly towards the chosen album).
    cover_pos: f32,
    /// Mouse-wheel movement not yet turned into a step.
    cover_wheel: f32,
    /// Check the folders again once the check under way finishes (files
    /// changed while it was running).
    rescan_after: bool,
    /// The CD ripper (on the "Add" tab) and any rip in progress.
    rip: ripui::RipWin,
    rec: recui::RecWin,
    clean: cleanupui::CleanWin,

    ctx: egui::Context,
    shot: Option<ScreenshotPlan>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, shot: Option<ScreenshotPlan>) -> Self {
        setup_style(&cc.egui_ctx);
        let settings = Settings::load();
        crate::himd_write::set_mac_direct_usb(settings.mac_direct_usb);
        // The activity log (not for screenshots, which are only pictures).
        if shot.is_none() {
            crate::activity::init(crate::activity::Level::from_u8(settings.log_level));
        }
        let cancels = device::Cancels::default();
        // The "Find recorders" tab's worker watches USB for recorders (not
        // in screenshot runs, which must not touch real recorders).
        let scout_chan = shot.is_none().then(|| device::spawn(cc.egui_ctx.clone(), cancels.clone(), device::Role::Scout));
        let mut app = Self {
            dev: Dev::new(0, DevKind::Scout, "Find recorders".into(), scout_chan),
            others: Vec::new(),
            next_dev: 1,
            recorders: Vec::new(),
            on_usb: Vec::new(),
            last_tab_added: None,
            wrong_driver: None,
            restoring_driver: false,
            himd_drives: Vec::new(),
            settings,
            library: Vec::new(),
            lib_sel: BTreeSet::new(),
            sel_comp: None,
            mac_click: None,
            lib_anchor: None,
            lib_filter: String::new(),
            lib_sort: 0,
            scan_rx: None,
            scanning: false,
            scan_buf: Vec::new(),
            scan_live: false,
            scan_pending: Vec::new(),
            scan_shown_at: std::time::Instant::now(),
            scan_added: false,
            scan_progress: (0, 0, String::new()),
            scan_unreachable: Vec::new(),
            net_add: None,
            net_rx: None,
            finding: None,
            lib_tab: 0,
            add_tab: 0,
            covers: crate::covers::Covers::new(cc.egui_ctx.clone()),
            cover_key: None,
            cover_pos: 0.0,
            cover_wheel: 0.0,
            rescan_after: false,
            lib_version: 0,
            groups_cache: None,
            multi_disc: Default::default(),
            expanded: Default::default(),
            collapsed_albums: Default::default(),
            showing_samples: false,
            mode: RecMode::Sp,
            queue: Vec::new(),
            next_id: 1,
            log: Vec::new(),
            errors_logged: 0,
            errors_seen: 0,
            rename_disc: None,
            rename_track: None,
            group_name: None,
            confirm: None,
            show_help: false,
            install: Default::default(),
            update: Default::default(),
            namer: Default::default(),
            jcard: Default::default(),
            show_settings: false,
            settings_tab: Default::default(),
            help_tab: Default::default(),
            farewells: Vec::new(),
            himd_seen: false,
            focus_dialog: false,
            dragging: false,
            show_usb: false,
            usb_list: Vec::new(),
            himd_rx: None,
            himd_problem: None,
            himd_mode: crate::himd_write::HimdMode::first_choice(),
            show_sp_help: false,
            cancels,
            player: crate::player::Player::new(),
            vu: VuMeter::default(),
            tags: tagedit::TagEditor::default(),
            delete: delete::DeleteWin::default(),
            lib_visible: Vec::new(),
            preview_list: Vec::new(),
            scan_nudge_dismissed: false,
            rip: ripui::RipWin::new(),
            rec: recui::RecWin::new(),
            clean: cleanupui::CleanWin::new(),
            ctx: cc.egui_ctx.clone(),
            shot,
        };
        if let Some(v) = std::env::var_os("DISC_HARBOR_PREVIEW_TAGS").filter(|_| app.shot.is_some()) {
            // The tag editor on badly-titled tracks ("tidy": tidied).
            app.preview_tags(v == "tidy");
        }
        if std::env::var_os("DISC_HARBOR_PREVIEW_INSTALL").is_some() && app.shot.is_some() {
            // The offer to install, and its window, as on another computer.
            app.install.preview = true;
            app.install.open = true;
        }
        if let Some(v) = std::env::var("DISC_HARBOR_PREVIEW_UPDATE").ok().filter(|_| app.shot.is_some()) {
            // The "Update available" notice, as if GitHub had this version
            // ("open": with its window).
            let (v, open) = match v.strip_suffix(",open") {
                Some(v) => (v.to_string(), true),
                None => (v, false),
            };
            app.settings.update_latest = v;
            app.settings.update_skipped.clear();
            app.update.open = open;
        }
        app.update_check_on_start();
        app.note_updated();
        if app.shot.is_some() {
            // Settings open on a tab: music, disc, rip, app (or end: its bottom).
            if let Ok(v) = std::env::var("DISC_HARBOR_PREVIEW_SETTINGS") {
                app.show_settings = true;
                app.settings_tab = settingsui::SettingsTab::from_preview(&v);
            }
        }
        if app.shot.is_some() {
            // Help open on a tab: start, features, himd or support.
            if let Ok(v) = std::env::var("DISC_HARBOR_PREVIEW_HELP") {
                app.show_help = true;
                app.help_tab = helpui::HelpTab::from_preview(&v);
            }
            // The end-of-session card: saving, unplug, done or failed.
            // Several at once: a comma-separated list (e.g. "finalise,saving").
            if let Ok(v) = std::env::var("DISC_HARBOR_PREVIEW_FAREWELL") {
                for (i, s) in v.split(',').enumerate() {
                    let mut f = farewellui::preview(s.trim());
                    if i > 0 {
                        f.target = farewellui::Target::NetMd(format!("preview-{i}"));
                        f.name = "Sony MZ-NH600".into();
                    }
                    app.farewells.push(f);
                }
            }
        }
        if std::env::var_os("DISC_HARBOR_PREVIEW_DELETE").is_some() && app.shot.is_some() {
            app.preview_delete();
        }
        if app.shot.is_some() && std::env::var_os("DISC_HARBOR_PREVIEW_VU").is_some() {
            // The player's level meters lit, as if music were playing.
            app.vu = VuMeter::preview();
        }
        if app.shot.is_some() && std::env::var_os("DISC_HARBOR_PREVIEW_RECORD").is_some() {
            // Preview of recording a record: a pretend recording, cut into tracks.
            app.lib_tab = 1;
            app.add_tab = 2;
            app.preview_recording();
        }
        if app.shot.is_some() && std::env::var_os("DISC_HARBOR_PREVIEW_ADD").is_some() {
            // Preview of the "Add" tab's "Files and Folders".
            app.lib_tab = 1;
            app.add_tab = 0;
            if std::env::var_os("DISC_HARBOR_PREVIEW_NET").is_some() {
                // With "Add network folder" open, as after a refused password.
                app.net_add = Some(NetAdd {
                    address: "smb://nas/music".into(),
                    user: "rob".into(),
                    password: "secret".into(),
                    error: Some("The share didn't accept that user name and password".into()),
                });
            }
        }
        if app.shot.is_some() && std::env::var_os("DISC_HARBOR_PREVIEW_RIP").is_some() {
            // Preview of the "Add" tab, ripping a pretend disc.
            app.lib_tab = 1;
            app.add_tab = 1;
            app.open_ripper();
        }
        if app.shot.is_some() && std::env::var_os("DISC_HARBOR_PREVIEW_CLEANUP").is_some() {
            // Preview of the "Clean up library" window with made-up suggestions.
            app.clean.open = true;
            // "start": as first opened, before any scan.
            if std::env::var("DISC_HARBOR_PREVIEW_CLEANUP").as_deref() != Ok("start") {
                app.clean.preview();
            }
            if std::env::var_os("DISC_HARBOR_PREVIEW_BIN").is_some() {
                app.preview_bin();
            }
        }
        if app.shot.is_some() && std::env::var_os("DISC_HARBOR_PREVIEW_USB").is_some() {
            app.usb_list = crate::usbdriver::list_usb();
            app.show_usb = true;
        }
        if app.shot.is_some() && std::env::var_os("DISC_HARBOR_PREVIEW_DRIVER").is_some() {
            // Preview of the "needs a USB driver" screen (for checking the layout).
            app.library = library::sample_tracks();
            app.showing_samples = true;
            app.dev.driver_needed = Some(("Sony MZ-N710/NF810".into(), "USB\\VID_054C&PID_00C8\\PREVIEW".into(), true));
            app.dev.conn_msg = "Your Sony MZ-N710/NF810 is plugged in, but Windows hasn't given it a USB driver yet (it shows as \"Unknown device\"). Press \"Set up USB driver\" below - it's a one-time step and uses the driver that comes with Windows.".into();
        } else if app.shot.is_some() && std::env::var_os("DISC_HARBOR_PREVIEW_HIMD").is_some() {
            // Preview of a Hi-MD disc (for checking the layout).
            app.library = library::sample_tracks();
            app.showing_samples = true;
            app.expanded.insert("mira okafor".into());
            let mut disc = crate::himd::sample_disc();
            if std::env::var_os("DISC_HARBOR_PREVIEW_UNTITLED").is_some() {
                disc.title.clear();
            }
            let id = app.add_himd(disc);
            app.select_dev(id);
            app.lib_sel.extend([3, 4]);
            // Tracks picked on the disc, to show its track tools at work.
            if std::env::var_os("DISC_HARBOR_PREVIEW_HIMDSEL").is_some() {
                app.dev.disc_sel = [2, 3].into();
                app.dev.disc_anchor = Some(2);
            }
            app.show_sp_help = std::env::var_os("DISC_HARBOR_PREVIEW_SPHELP").is_some();
            app.jcard.preview_pending = std::env::var("DISC_HARBOR_PREVIEW_JCARD").ok();
            if std::env::var("DISC_HARBOR_PREVIEW_HIMD").is_ok_and(|v| v == "mp3") {
                app.himd_mode = crate::himd_write::HimdMode::Mp3;
            }
        } else if app.shot.is_some() {
            // The picture shows the app in use: demo recorder and sample music.
            app.library = library::sample_tracks();
            app.showing_samples = true;
            app.lib_sel.extend([3, 4]);
            app.expanded.insert("mira okafor".into());
            if std::env::var_os("DISC_HARBOR_PREVIEW_COMPILATION").is_some() {
                // A sample album tagged as a compilation, so the send column
                // offers "Artist - Title" for it.
                for t in app.library.iter_mut().filter(|t| t.album == "Static Bloom") {
                    t.compilation = true;
                }
            }
            if std::env::var_os("DISC_HARBOR_PREVIEW_TABS").is_some() {
                // Preview of several recorders in tabs (two pretend ones, one Hi-MD drive).
                let a = app.open_demo();
                if let Some(d) = app.all_devs_mut().find(|d| d.id == a) {
                    d.label = "Sony MZ-RH910".into();
                }
                app.open_demo();
                app.add_himd(crate::himd::sample_disc());
                app.select_dev(if std::env::var_os("DISC_HARBOR_PREVIEW_SCOUT").is_some() { 0 } else { a });
            } else {
                app.open_demo();
            }
            // "Name from album", filled in, once the demo disc is read.
            app.namer.preview_pending = std::env::var_os("DISC_HARBOR_PREVIEW_NAMER").is_some();
            // "Label maker..." (1, tracks, sheet, label, label-sizes
            // or label-sheet), once the demo disc is read; "album" opens it
            // for an album in My Music, as right-clicking its name does.
            app.jcard.preview_pending = std::env::var("DISC_HARBOR_PREVIEW_JCARD").ok();
            app.dev.disc_sel.insert(1);
            if std::env::var_os("DISC_HARBOR_PREVIEW_COVERS").is_some() {
                // Preview of the Cover Art view (not saved).
                app.settings.library_view = 3;
                app.cover_key = Some("album:low tide|".into());
            }
            if std::env::var_os("DISC_HARBOR_PREVIEW_LONG").is_some() {
                // Preview of very long names, to check nothing runs into the next column.
                for t in app.library.iter_mut() {
                    t.title = format!("{} (Extended Twelve-Inch Remix Featuring the Whole Orchestra and Choir)", t.title);
                    t.album = format!("{}: The Complete Sessions, Outtakes and Rarities Deluxe Anniversary Edition", t.album);
                    if t.artist == "Ana Ruiz Trio" {
                        t.artist = "Ana Ruiz Trio with the Very Long Named Harbourside Philharmonic Orchestra".into();
                    }
                    if t.artist == "Lantern Club" {
                        // A huge total, like a big Compilations entry.
                        t.secs *= 1000.0;
                    }
                }
                if let Some(v) = std::env::var("DISC_HARBOR_PREVIEW_VIEW").ok().and_then(|v| v.parse().ok()) {
                    app.settings.library_view = v;
                }
            }
            if std::env::var_os("DISC_HARBOR_PREVIEW_ALBUMS").is_some() {
                // Preview of the Albums view, with a mixed-artist album open (not saved).
                app.settings.library_view = 2;
                let n = app.library.len();
                for (k, (title, artist)) in [("Night Bus Home", "Lantern Club"), ("Salt Air", "Mira Okafor"), ("Last Orders", "The Night Ferries")].into_iter().enumerate() {
                    let mut t = app.library[k].clone();
                    t.title = title.into();
                    t.artist = artist.into();
                    t.album = "Coastal Radio Vol. 1".into();
                    t.track_no = k as u32 + 1;
                    app.library.push(t);
                }
                app.lib_sel = [n + 1].into();
                app.expanded.insert("album:coastal radio vol. 1|".into());
                app.expanded.insert("album:static bloom|".into());
            }
            if std::env::var_os("DISC_HARBOR_PREVIEW_COMPILATIONS").is_some() {
                // Preview of the Artists view with a compilation open, and
                // artists' compilation songs listed (not saved).
                app.settings.library_view = 0;
                app.settings.compilation_songs = true;
                for (k, (title, artist)) in [("Night Bus Home", "Lantern Club"), ("Salt Air", "Mira Okafor"), ("Last Orders", "The Night Ferries"), ("Neon Tide", "Harbour Lights Collective")].into_iter().enumerate() {
                    let mut t = app.library[k].clone();
                    t.title = title.into();
                    t.artist = artist.into();
                    t.album = "Coastal Radio Vol. 1".into();
                    t.track_no = k as u32 + 1;
                    app.library.push(t);
                }
                app.expanded.insert(library::COMPILATIONS_KEY.into());
                app.collapsed_albums.insert((library::COMPILATIONS_KEY.into(), "coastal radio vol. 1".into()));
                app.expanded.insert("mira okafor".into());
            }
            if std::env::var_os("DISC_HARBOR_PREVIEW_RESCAN").is_some() {
                // Preview of the "check for new music" suggestion (nothing is saved).
                app.showing_samples = false;
                if app.settings.folders.is_empty() {
                    app.settings.folders.push(PathBuf::from("Music"));
                }
                app.settings.last_scan = library::now_secs() - 12 * 86400;
            }
            if std::env::var_os("DISC_HARBOR_PREVIEW_RECORDING").is_some() {
                // Preview of a batch being recorded (for checking the layout).
                let states = [
                    JobState::Done,
                    JobState::Stage("Recording".into(), 0.61),
                    JobState::Waiting,
                    JobState::Cancelled,
                    JobState::Waiting,
                ];
                for (k, st) in states.into_iter().enumerate() {
                    let Some(t) = app.library.get(k + 2).cloned() else { continue };
                    let job = SendJob { id: 9000 + k as u64, path: None, title: t.title.clone(), secs: t.secs, mode: RecMode::Lp2, atrac: None, encoder: String::new(), run: None };
                    app.queue.push(QueueItem { job, state: st, dev: app.dev.id, label: None });
                }
                app.dev.busy = Some("Recording 5 track(s)".into());
                app.log_as("Disc Harbor", false, "Added 12 track(s) to My Music".into());
                app.log_as("Sony MZ-N710/NF810", false, "Connected to Sony MZ-N710/NF810".into());
                app.log_as("Sony MZ-N710/NF810", true, "Couldn't read the disc: the device rejected the message".into());
                app.log_as("Demo recorder", true, "Couldn't record \"Small Hours\": the disc is full".into());
                app.dev.batch_t0 = std::time::Instant::now().checked_sub(std::time::Duration::from_secs(400));
                if std::env::var_os("DISC_HARBOR_PREVIEW_LP2").is_some() {
                    app.mode = RecMode::Lp2;
                }
                // Select more than fits, to show the "only the first n fit" hint.
                app.lib_sel = (0..app.library.len()).collect();
            }
        } else {
            // Show the library saved last time straight away. The folders are
            // only checked again when there is nothing saved yet or the person
            // asked for a check on every start; otherwise a reminder appears
            // once the last check is old.
            app.library = library::load_cache();
            if app.settings.last_scan == 0 {
                app.settings.last_scan = library::cache_saved_at().unwrap_or(0);
            }
            if app.library.is_empty() || app.settings.scan_on_start {
                app.rescan(&cc.egui_ctx);
            }
            app.cmd(Cmd::Connect);
            app.himd_rx = Some(crate::himd::watch(cc.egui_ctx.clone()));
        }
        app
    }

    /// Tell the recorder on screen to do something.
    fn cmd(&self, c: Cmd) {
        if let Some(tx) = &self.dev.cmd {
            let _ = tx.send(c);
        }
    }

    /// A USB driver is being set up.
    fn installing_driver(&self) -> bool {
        std::iter::once(&self.dev).chain(self.others.iter()).any(|d| d.driver_installing)
    }

    /// Tell the "Find recorders" worker to do something, whichever tab is on screen.
    fn scout_cmd(&self, c: Cmd) {
        let scout = std::iter::once(&self.dev).chain(self.others.iter()).find(|d| d.kind == DevKind::Scout);
        if let Some(tx) = scout.and_then(|d| d.cmd.as_ref()) {
            let _ = tx.send(c);
        }
    }

    // -----------------------------------------------------------------------
    // Tabs: one per recorder, plus "Find recorders".

    fn all_devs(&self) -> impl Iterator<Item = &Dev> {
        std::iter::once(&self.dev).chain(self.others.iter())
    }

    fn all_devs_mut(&mut self) -> impl Iterator<Item = &mut Dev> {
        std::iter::once(&mut self.dev).chain(self.others.iter_mut())
    }

    fn dev_label(&self, id: u64) -> String {
        self.all_devs().find(|d| d.id == id).map(|d| d.label.clone()).unwrap_or_else(|| "(unplugged)".into())
    }

    /// How many recorder tabs there are (not counting "Find recorders").
    fn recorder_count(&self) -> usize {
        self.all_devs().filter(|d| d.is_recorder()).count()
    }

    /// Put a tab on screen.
    fn select_dev(&mut self, id: u64) {
        if self.dev.id == id {
            return;
        }
        let Some(i) = self.others.iter().position(|d| d.id == id) else { return };
        std::mem::swap(&mut self.dev, &mut self.others[i]);
        // Dialogs belong to the tab they were opened on.
        self.rename_disc = None;
        self.rename_track = None;
        self.group_name = None;
        self.confirm = None;
        self.dragging = false;
    }

    fn add_dev(&mut self, kind: DevKind, label: String) -> u64 {
        let id = self.next_dev;
        self.next_dev += 1;
        let chan = match &kind {
            DevKind::NetMd(key) => Some(device::spawn(self.ctx.clone(), self.cancels.clone(), device::Role::Recorder(key.clone()))),
            DevKind::Demo => Some(device::spawn(self.ctx.clone(), self.cancels.clone(), device::Role::Demo)),
            _ => None,
        };
        if matches!(kind, DevKind::NetMd(_) | DevKind::HiMd(_)) {
            // How long it took from the recorder appearing on USB (for the log).
            let since = self.on_usb.iter().map(|(_, t)| *t).max().filter(|t| self.last_tab_added.is_none_or(|a| *t > a));
            match since {
                Some(t) => crate::activity::info("Recorders", format!("Opened a tab for {label}, {:.0} s after it appeared on USB", t.elapsed().as_secs_f32())),
                None => crate::activity::info("Recorders", format!("Opened a tab for {label}")),
            }
            self.last_tab_added = Some(std::time::Instant::now());
        }
        self.others.push(Dev::new(id, kind, label, chan));
        id
    }

    /// Open a tab with the pretend recorder.
    fn open_demo(&mut self) -> u64 {
        let id = self.add_dev(DevKind::Demo, "Demo recorder".into());
        if let Some(tx) = self.others.iter().find(|d| d.id == id).and_then(|d| d.cmd.as_ref()) {
            let _ = tx.send(Cmd::ConnectDemo);
        }
        self.select_dev(id);
        id
    }

    fn add_himd(&mut self, disc: crate::himd::HimdDisc) -> u64 {
        let label = match &disc.device {
            Some(d) => format!("{d} (Hi-MD, {})", disc.drive_name()),
            None => format!("Hi-MD drive {}", disc.drive_name()),
        };
        let id = self.add_dev(DevKind::HiMd(disc.root.clone()), label);
        if let Some(d) = self.others.iter_mut().find(|d| d.id == id) {
            d.himd = Some(disc);
        }
        id
    }

    /// Close a tab (its worker stops when its channel is dropped).
    fn remove_dev(&mut self, id: u64) {
        if id == 0 {
            return;
        }
        if self.dev.id == id {
            // Show another recorder, or else "Find recorders".
            let next = self.others.iter().find(|d| d.is_recorder()).or_else(|| self.others.first()).map(|d| d.id);
            if let Some(n) = next {
                self.select_dev(n);
            }
        }
        self.others.retain(|d| d.id != id);
    }

    /// Something is still going on with this tab's recorder.
    fn dev_active(&self, d: &Dev) -> bool {
        d.himd_busy || d.busy.is_some() || self.queue.iter().any(|q| q.dev == d.id && q.state.active())
    }

    /// Open tabs for recorders that were plugged in and close tabs of ones
    /// that were unplugged (once nothing is going on with them).
    fn sync_tabs(&mut self) {
        if self.shot.is_some() {
            return;
        }
        let first_tab = self.recorder_count() == 0;
        let mut opened = None;
        for (key, name) in self.recorders.clone() {
            if !self.all_devs().any(|d| d.kind == DevKind::NetMd(key.clone())) {
                // Two of the same model get a number to tell them apart.
                let same = self.all_devs().filter(|d| d.label == name || d.label.starts_with(&format!("{name} #"))).count();
                let label = if same == 0 { name.clone() } else { format!("{name} #{}", same + 1) };
                let id = self.add_dev(DevKind::NetMd(key.clone()), label);
                if let Some(tx) = self.others.iter().find(|d| d.id == id).and_then(|d| d.cmd.as_ref()) {
                    let _ = tx.send(Cmd::Connect);
                }
                self.info(format!("Recorder plugged in: {name}"));
                opened = opened.or(Some(id));
            }
        }
        let gone: Vec<u64> = self
            .all_devs()
            .filter(|d| match &d.kind {
                DevKind::NetMd(k) => !self.recorders.iter().any(|(r, _)| r == k) && !matches!(d.conn, Conn::Connected { .. }),
                DevKind::HiMd(root) => !self.himd_drives.contains(root),
                _ => false,
            })
            .filter(|d| !self.dev_active(d))
            .map(|d| d.id)
            .collect();
        for id in gone {
            let label = self.dev_label(id);
            let kind = self.all_devs().find(|d| d.id == id).map(|d| d.kind.clone());
            self.remove_dev(id);
            let has_card = |t: farewellui::Target| self.farewells.iter().any(|f| f.target == t);
            match kind {
                // Its drive closed after Disconnect: the Walkman itself is
                // still plugged in until it's unplugged.
                Some(DevKind::HiMd(root)) if has_card(farewellui::Target::HiMd(root.clone())) => {
                    crate::activity::info("Hi-MD", format!("Drive {} closed after Disconnect", root.display()));
                }
                Some(DevKind::NetMd(key)) if has_card(farewellui::Target::NetMd(key.clone())) => {
                    let t = farewellui::Target::NetMd(key);
                    self.farewell_unplugged(|f| f.target == t);
                }
                _ => self.info(format!("{label} was unplugged")),
            }
        }
        // The first recorder plugged in goes on screen by itself.
        if let Some(id) = opened {
            if first_tab || self.dev.kind == DevKind::Scout {
                self.select_dev(id);
            }
        }
    }

    /// The Hi-MD drives plugged in now: update their tabs, open new ones.
    fn sync_himd(&mut self, list: crate::himd::HimdScan) {
        self.himd_problem = None;
        self.himd_drives.clear();
        let first_tab = self.recorder_count() == 0;
        let mut opened = None;
        for item in list {
            match item {
                Ok(disc) => {
                    self.himd_drives.push(disc.root.clone());
                    let root = disc.root.clone();
                    let existing = self.all_devs_mut().find(|d| d.kind == DevKind::HiMd(root.clone()));
                    match existing {
                        Some(d) => {
                            if !d.himd_busy {
                                d.himd = Some(disc);
                            }
                        }
                        None => {
                            self.himd_seen = true;
                            // Plugged in again after Disconnect: the card has done its job.
                            self.farewells.retain(|f| f.target != farewellui::Target::HiMd(disc.root.clone()));
                            self.info(format!("Hi-MD disc found in drive {} ({} tracks)", disc.drive_name(), disc.tracks.len()));
                            opened = Some(self.add_himd(disc));
                        }
                    }
                }
                Err((root, why)) => {
                    if !why.is_empty() {
                        self.himd_problem = Some((root, why));
                    }
                }
            }
        }
        if let Some(id) = opened {
            if first_tab || self.dev.kind == DevKind::Scout {
                self.select_dev(id);
            }
        }
    }

    fn info(&mut self, s: impl Into<String>) {
        self.log_as("Disc Harbor", false, s.into());
    }
    fn error(&mut self, s: impl Into<String>) {
        self.log_as("Disc Harbor", true, s.into());
    }

    /// Add a line to the log at the bottom, stamped with the time.
    fn log_as(&mut self, source: &str, err: bool, text: String) {
        if text.trim().is_empty() {
            return;
        }
        // Everything shown at the bottom goes in the activity log too.
        if err {
            crate::activity::error(source, &text);
        } else {
            crate::activity::info(source, &text);
        }
        self.log.push(LogEntry { at: chrono::Local::now(), err, source: source.to_string(), text });
        if err {
            self.errors_logged += 1;
        }
        if self.log.len() > 500 {
            self.log.drain(..100);
        }
    }

    /// Check the music folders for new, changed or removed files. New and
    /// changed tracks show on screen as they're found (with an empty list,
    /// every track does); removed ones go when the check finishes. Unchanged
    /// files are not opened again.
    fn rescan(&mut self, ctx: &egui::Context) {
        if self.settings.folders.is_empty() && self.settings.files.is_empty() {
            return;
        }
        if self.scanning {
            return;
        }
        let cached = if self.showing_samples || self.library.is_empty() { library::load_cache() } else { self.library.clone() };
        if self.showing_samples {
            self.library.clear();
            self.lib_sel.clear();
            self.showing_samples = false;
        }
        self.lib_version += 1;
        // With nothing on screen yet, show tracks as they are found.
        self.scan_live = self.library.is_empty();
        self.scan_buf.clear();
        self.scan_pending.clear();
        self.scan_added = false;
        self.scan_shown_at = std::time::Instant::now();
        let (tx, rx) = std::sync::mpsc::channel();
        self.scanning = true;
        self.scan_rx = Some(rx);
        let mut sources = self.settings.folders.clone();
        sources.extend(self.settings.files.iter().cloned());
        self.scan_progress = (0, 0, String::new());
        self.scan_unreachable.clear();
        // Network folders that aren't connected (after a restart) are
        // connected again from their address first.
        let net = self.settings.network.clone();
        let ctx = ctx.clone();
        crate::activity::info(
            "My Music",
            format!("Checking {} music folder(s) and file(s) ({} network folder(s)), {} tracks known", sources.len(), net.len(), cached.len()),
        );
        for s in &sources {
            crate::activity::debug("My Music", format!("Music folder: {}", s.display()));
        }
        std::thread::spawn(move || {
            crate::netfolder::reconnect_all(&net);
            library::scan(sources, cached, tx, ctx);
        });
    }

    /// Stop a check that is taking too long (a network share that has
    /// stopped answering): the list stays as it was, plus anything new
    /// already shown.
    fn stop_scan(&mut self) {
        if !self.scanning {
            return;
        }
        crate::activity::info("My Music", format!("Checking the music folders was stopped ({} found, {} read so far)", self.scan_progress.0, self.scan_progress.1));
        self.scanning = false;
        self.scan_rx = None;
        self.scan_buf.clear();
        self.rescan_after = false;
        // What was found but not yet on screen goes on, so nothing found is lost.
        self.show_scanned();
        self.lib_version += 1;
        if self.scan_live || self.scan_added {
            library::save_cache(&self.library);
        }
        self.info("Stopped checking the music folders; the tracks found so far are kept".to_string());
    }

    /// Put the tracks found since last time on screen: all of them while
    /// filling an empty list, else the new ones (added) and the changed ones
    /// (in their place, so positions and the selection hold).
    fn show_scanned(&mut self) {
        self.scan_shown_at = std::time::Instant::now();
        let pending = std::mem::take(&mut self.scan_pending);
        if pending.is_empty() {
            return;
        }
        if self.scan_live {
            self.library.extend(pending);
            self.lib_version += 1;
            return;
        }
        if library::merge_found(&mut self.library, pending) {
            self.scan_added = true;
            self.lib_version += 1;
        }
    }

    /// Check the folders now, or as soon as the check under way finishes
    /// (it may have passed files that have changed since).
    fn rescan_soon(&mut self, ctx: &egui::Context) {
        if self.scanning {
            self.rescan_after = true;
        } else {
            self.rescan(ctx);
        }
    }

    /// Point tracks at where a clean-up moved their files (`moves`: old
    /// path key to new path, followed one after another), and save the
    /// list, so My Music is right at once without waiting for a rescan.
    fn follow_moves(&mut self, moves: &std::collections::HashMap<String, PathBuf>) {
        if moves.is_empty() {
            return;
        }
        let mut n = 0;
        for t in self.library.iter_mut().chain(self.scan_buf.iter_mut()) {
            let Some(was) = t.path.clone() else { continue };
            let mut cur = was.clone();
            for _ in 0..16 {
                match moves.get(&crate::cleanup::path_key(&cur)) {
                    // (Only files a clean-up touched are looked at on disk.)
                    Some(next) if *next != cur && !cur.exists() => cur = next.clone(),
                    _ => break,
                }
            }
            if cur != was {
                t.path = Some(cur);
                n += 1;
            }
        }
        if n > 0 {
            self.lib_version += 1;
            library::save_cache(&self.library);
            self.info(format!("My Music updated: {n} track(s) now point to where the clean-up moved them"));
        }
    }

    /// Forget the cache and read every file again.
    fn full_rescan(&mut self, ctx: &egui::Context) {
        if self.scanning {
            return;
        }
        library::clear_cache();
        self.library.clear();
        self.lib_sel.clear();
        self.rescan(ctx);
    }

    /// Connect to the network folder typed in the "Add network folder"
    /// fields, in the background; `poll_events` adds it when it opens.
    fn connect_net_folder(&mut self) {
        let Some(n) = &mut self.net_add else { return };
        if self.net_rx.is_some() {
            return;
        }
        n.error = None;
        let (addr, user, pass) = (n.address.clone(), n.user.clone(), n.password.clone());
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(crate::netfolder::connect(&addr, &user, &pass));
            ctx.request_repaint();
        });
        self.net_rx = Some(rx);
    }

    /// A network folder has opened (or not).
    fn net_folder_connected(&mut self, res: Result<(String, PathBuf), String>) {
        match res {
            Ok((address, path)) => {
                self.net_add = None;
                self.settings.network.retain(|n| n.address != address && n.path != path);
                self.settings.network.push(library::NetFolder { address: address.clone(), path: path.clone() });
                if !self.settings.folders.contains(&path) {
                    self.settings.folders.push(path.clone());
                }
                self.settings.save();
                self.scan_unreachable.retain(|p| *p != path);
                self.info(format!("Added the network folder {address}"));
                let ctx = self.ctx.clone();
                self.rescan_soon(&ctx);
            }
            Err(e) => {
                if let Some(n) = &mut self.net_add {
                    n.error = Some(e.clone());
                }
                self.error(e);
            }
        }
    }

    fn add_folder(&mut self, ctx: &egui::Context) {
        if let Some(dir) = rfd::FileDialog::new().set_title("Choose a music folder").pick_folder() {
            if !self.settings.folders.contains(&dir) {
                self.settings.folders.push(dir);
                self.settings.save();
            }
            self.rescan(ctx);
        }
    }

    fn add_files(&mut self, paths: Vec<PathBuf>) {
        if self.showing_samples {
            self.library.clear();
            self.lib_sel.clear();
            self.showing_samples = false;
        }
        let mut added = 0;
        for p in paths {
            if p.is_dir() {
                if !self.settings.folders.contains(&p) {
                    self.settings.folders.push(p.clone());
                }
                let mut files = Vec::new();
                collect(&p, &mut files);
                for f in files {
                    if let Some(t) = library::load_file(&f) {
                        self.library.push(t);
                        added += 1;
                    }
                }
            } else if let Some(t) = library::load_file(&p) {
                if !self.library.iter().any(|x| x.path == t.path) {
                    self.library.push(t);
                    added += 1;
                }
                let inside_folder = self.settings.folders.iter().any(|f| p.starts_with(f));
                if !inside_folder && !self.settings.files.contains(&p) {
                    self.settings.files.push(p.clone());
                }
            }
        }
        self.settings.save();
        library::save_cache(&self.library);
        self.lib_version += 1;
        self.info(format!("Added {added} track(s) to My Music"));
    }

    fn poll_events(&mut self) {
        if let Some(res) = self.net_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.net_rx = None;
            self.net_folder_connected(res);
        }
        let latest = self.himd_rx.as_ref().and_then(|rx| rx.try_iter().last());
        if let Some(list) = latest {
            self.sync_himd(list);
        }
        if let Some(rx) = &self.scan_rx {
            let mut done = None;
            let mut found = Vec::new();
            let mut unreachable = Vec::new();
            while let Ok(m) = rx.try_recv() {
                match m {
                    ScanMsg::Found(t) => found.push(t),
                    ScanMsg::Done(n, reused) => done = Some((n, reused)),
                    ScanMsg::Progress { found, read, folder } => {
                        self.scan_progress.0 = found;
                        self.scan_progress.1 = read;
                        if let Some(f) = folder {
                            crate::activity::debug("My Music", format!("Looking in {f} ({found} found, {read} read)"));
                            self.scan_progress.2 = f;
                        }
                    }
                    ScanMsg::Unreachable(p) => unreachable.push(p),
                }
            }
            for p in unreachable {
                self.error(format!("Couldn't open the music folder {} (a network share that isn't connected?); its tracks are kept as they were", p.display()));
                self.scan_unreachable.push(p);
            }
            // The checked list is swapped in at the end; meanwhile what's
            // found shows on screen in batches, twice a second.
            if !self.scan_live {
                self.scan_buf.extend(found.iter().cloned());
            }
            self.scan_pending.extend(found);
            if !self.scan_pending.is_empty() {
                let wait = std::time::Duration::from_millis(500);
                if done.is_some() || self.scan_shown_at.elapsed() >= wait {
                    self.show_scanned();
                } else {
                    self.ctx.request_repaint_after(wait.saturating_sub(self.scan_shown_at.elapsed()));
                }
            }
            if done.is_some() {
                self.lib_version += 1;
            }
            if let Some((n, reused)) = done {
                self.scanning = false;
                self.scan_rx = None;
                {
                    // Swap in the checked list (in file order, as files are
                    // read several at a time), keeping the selection by file.
                    let picked: Vec<Option<PathBuf>> = self.lib_sel.iter().filter_map(|i| self.library.get(*i)).map(|t| t.path.clone()).collect();
                    if !self.scan_live {
                        self.library = std::mem::take(&mut self.scan_buf);
                    }
                    self.library.sort_by(|a, b| a.path.cmp(&b.path));
                    self.lib_sel = self
                        .library
                        .iter()
                        .enumerate()
                        .filter(|(_, t)| picked.contains(&t.path))
                        .map(|(i, _)| i)
                        .collect();
                    self.lib_anchor = None;
                }
                library::save_cache(&self.library);
                self.settings.last_scan = library::now_secs();
                self.settings.save();
                if std::mem::take(&mut self.rescan_after) {
                    let ctx = self.ctx.clone();
                    self.rescan(&ctx);
                }
                let read = n - reused;
                self.info(if read == 0 {
                    format!("My Music: {n} tracks (all from the saved library, nothing changed)")
                } else {
                    format!("My Music: {n} tracks ({reused} unchanged, {read} new or changed)")
                });
            }
        }
        // Every tab's recorder, whether it is on screen or not.
        for i in 0..self.others.len() {
            std::mem::swap(&mut self.dev, &mut self.others[i]);
            self.poll_dev_events();
            std::mem::swap(&mut self.dev, &mut self.others[i]);
        }
        self.poll_dev_events();
        self.sync_tabs();
        // Listening: carry on with the next track, report files that won't play.
        if let Some(e) = self.player.take_error() {
            let playing = self.player.track;
            let title = playing.and_then(|i| self.library.get(i)).map(|t| t.title.clone()).unwrap_or_default();
            self.player.stop();
            let gone = playing.and_then(|i| self.library.get(i)).and_then(|t| t.path.as_deref()).is_some_and(|p| !p.exists());
            match playing {
                // The file moved away while it was being opened: look for it.
                Some(i) if gone => self.find_moved(i, self.preview_list.clone()),
                _ => self.error(format!("Can't play \"{title}\": {e}")),
            }
        }
        self.poll_finding();
        // The sound output stopped taking audio (its device was unplugged,
        // slept or switched): it is opened again and playback carries on.
        match self.player.watch() {
            Some(crate::player::OutputNews::Reopened(name)) => {
                let on = if name.is_empty() { String::new() } else { format!(" ({name})") };
                self.info(format!("The sound output had stopped or changed; playing through the current one{on}"));
            }
            Some(crate::player::OutputNews::Failed(e)) => self.error(format!("Can't play: {e}")),
            None => {}
        }
        if self.player.take_ended() {
            self.preview_step(1);
        }
    }

    /// A message about the recorder in `self.dev`, named when there are several.
    fn dev_log(&mut self, err: bool, s: String) {
        let source = if self.dev.is_recorder() { self.dev.label.clone() } else { "Recorders".to_string() };
        self.log_as(&source, err, s);
    }

    /// Handle what `self.dev`'s worker (and Hi-MD writer) reported.
    fn poll_dev_events(&mut self) {
        let mut events: Vec<Ev> = self.dev.ev.as_ref().map(|rx| rx.try_iter().collect()).unwrap_or_default();
        if let Some(rx) = &self.dev.himd_ev {
            for ev in rx.try_iter() {
                if matches!(ev, Ev::Idle) {
                    self.dev.himd_busy = false;
                    self.dev.himd_unfinished = None;
                    // Show the new tracks straight away.
                    if let Some(d) = &self.dev.himd {
                        if let Ok(d) = crate::himd::open(&d.root) {
                            self.dev.himd = Some(d);
                        }
                    }
                }
                events.push(ev);
            }
        }
        for ev in events {
            match ev {
                Ev::Searching => {
                    self.dev.conn = Conn::Searching;
                    self.dev.conn_msg = "Looking for a recorder...".into();
                }
                Ev::Connected { name, demo, can_save } => {
                    self.dev.conn_msg = String::new();
                    if !demo {
                        self.dev_log(false, format!("Connected to {name}"));
                    }
                    if demo && self.library.is_empty() {
                        self.library = library::sample_tracks();
                        self.showing_samples = true;
                        self.lib_version += 1;
                    }
                    self.dev.conn = Conn::Connected { name, demo, can_save };
                }
                Ev::NotFound(m) if m == device::UNKNOWN_SONY && self.himd_context() => {
                    // The Hi-MD Walkman, still on USB with its disc stopped
                    // (after Disconnect): nothing is wrong.
                    self.dev.conn = Conn::Disconnected;
                    for f in self.farewells.iter_mut().filter(|f| matches!(f.target, farewellui::Target::HiMd(_))) {
                        if matches!(f.stage, farewellui::Stage::Saving | farewellui::Stage::Finalising | farewellui::Stage::Unplug) {
                            f.seen_on_usb = true;
                        }
                    }
                    crate::activity::info("Recorders", "The Hi-MD Walkman is still plugged in, with its disc stopped");
                    self.dev.conn_msg = HIMD_RESTING.into();
                }
                Ev::NotFound(m) => {
                    self.dev.conn = Conn::Disconnected;
                    // Nothing plugged in is just how things are, not an
                    // error: the log says so plainly, and the recorder panel
                    // keeps the full how-to.
                    let (err, line) = if m == device::NONE_PLUGGED_IN {
                        (false, "No MiniDisc player detected".to_string())
                    } else {
                        (true, m.clone())
                    };
                    if !line.is_empty() && self.log.last().map(|l| l.text != line).unwrap_or(true) {
                        self.dev_log(err, line);
                    }
                    self.dev.conn_msg = m;
                }
                Ev::Disconnected(m) => {
                    self.dev.conn = Conn::Disconnected;
                    self.dev.disc = None;
                    if !self.dev.himd_busy {
                        self.dev.busy = None;
                        // Tracks that were going to this recorder can't finish now.
                        let id = self.dev.id;
                        for q in self.queue.iter_mut().filter(|q| q.dev == id && q.state.active()) {
                            q.state = match q.state {
                                JobState::Cancelling(_) => JobState::Cancelled,
                                _ => JobState::Failed("Lost contact with the recorder".into()),
                            };
                        }
                    }
                    // Disconnect pressed on a Net MD recorder: it's free to unplug.
                    let ours = matches!(&self.dev.kind, DevKind::NetMd(k) if self.farewells.iter().any(|f| f.target == farewellui::Target::NetMd(k.clone()) && f.stage == farewellui::Stage::Saving));
                    if ours {
                        self.set_farewell_stage(farewellui::Stage::Finalising);
                        self.dev.conn_msg = "Disconnected: you can unplug the recorder once it has finished writing to the disc. Press Connect to use it again.".into();
                        self.dev_log(false, "Disconnected. The recorder may take a moment to finish writing to the disc: unplug it once its screen shows that has finished.".into());
                    } else {
                        self.dev.conn_msg = m.clone();
                        self.dev_log(false, m);
                    }
                }
                Ev::Recorders(list) => self.recorders = list,
                Ev::OnUsb(names) => {
                    let now = std::time::Instant::now();
                    self.on_usb.retain(|(n, _)| names.contains(n));
                    for n in names {
                        if !self.on_usb.iter().any(|(m, _)| *m == n) {
                            self.on_usb.push((n, now));
                        }
                    }
                }
                Ev::Disc(mut d) => {
                    if self.shot.is_some() && std::env::var_os("DISC_HARBOR_PREVIEW_EMPTYDISC").is_some() {
                        // Preview of a blank disc being recorded (nothing is changed).
                        if let Some(d) = &mut d {
                            d.left_secs += d.used_secs;
                            d.used_secs = 0.0;
                            d.tracks.clear();
                            d.groups.clear();
                        }
                    }
                    if let Some(d) = &d {
                        let n = d.tracks.len() as u16;
                        self.dev.disc_sel.retain(|i| *i < n);
                    } else {
                        self.dev.disc_sel.clear();
                    }
                    self.dev.disc = d;
                }
                Ev::Status { state, track, time } => self.dev.play = (state, track, time),
                Ev::Busy(s) => self.dev.busy = Some(s),
                Ev::Idle => {
                    self.dev.busy = None;
                    self.dev.save_progress = None;
                }
                Ev::JobStarted(id) => self.set_job(id, JobState::Stage("Starting".into(), 0.0)),
                Ev::JobStage(id, s) => {
                    if let Some(q) = self.queue.iter().find(|q| q.job.id == id) {
                        crate::activity::debug("Recording", format!("\"{}\": {s}", q.job.title));
                    }
                    self.set_job(id, JobState::Stage(s, 0.0))
                }
                Ev::JobProgress(id, f) => {
                    if id > u64::MAX - 10_000 {
                        self.dev.save_progress = Some(f);
                    } else if let Some(q) = self.queue.iter_mut().find(|q| q.job.id == id) {
                        q.state = match &q.state {
                            JobState::Stage(s, _) => JobState::Stage(s.clone(), f),
                            JobState::Cancelling(_) => JobState::Cancelling(f),
                            JobState::Cancelled => JobState::Cancelled,
                            _ => JobState::Stage("Recording".into(), f),
                        };
                    }
                }
                Ev::JobDone(id, r) => {
                    let title = self.queue.iter().find(|q| q.job.id == id).map(|q| q.job.title.clone()).unwrap_or_default();
                    let was_cancelling = self.queue.iter().any(|q| q.job.id == id && matches!(q.state, JobState::Cancelling(_)));
                    match r {
                        // Each track's progress shows in the recorder's tab;
                        // only failures go to the log too.
                        Ok(()) => self.set_job(id, JobState::Done),
                        Err(e) if e == device::CANCELLED => {
                            let _ = was_cancelling;
                            self.set_job(id, JobState::Cancelled);
                        }
                        Err(e) => {
                            self.dev_log(true, format!("Couldn't record \"{title}\": {e}"));
                            self.set_job(id, JobState::Failed(e));
                        }
                    }
                }
                Ev::Info(s) => self.dev_log(false, s),
                Ev::Error(s) => self.dev_log(true, s),
                // The Hi-MD Walkman with its disc stopped needs no driver.
                Ev::DriverNeeded(Some((_, _, false))) if self.himd_context() => self.dev.driver_needed = None,
                // Nor does one in Hi-MD mode that Windows is still setting up
                // as a drive (WinUSB would stop it ever becoming one).
                Ev::DriverNeeded(Some((_, id, _))) if crate::usbdriver::is_himd_instance(&id) => self.dev.driver_needed = None,
                Ev::DriverNeeded(d) => {
                    // The stopped Walkman has gone from USB: it was unplugged.
                    // (Nothing on USB says which Walkman went, so every Hi-MD
                    // card that saw its Walkman resting is told.)
                    let resting = |f: &farewellui::Farewell| f.seen_on_usb && matches!(f.target, farewellui::Target::HiMd(_));
                    if d.is_none() && self.farewells.iter().any(resting) {
                        if self.dev.conn_msg == HIMD_RESTING {
                            self.dev.conn_msg = String::new();
                        }
                        self.farewell_unplugged(resting);
                    }
                    self.dev.driver_needed = d
                }
                Ev::Ejected(Ok(())) => {
                    self.dev_log(false, "All saved. The recorder is now finalising the disc (its screen shows \"Accessing\"): unplug it once that has finished.".into());
                    self.set_farewell_stage(farewellui::Stage::Finalising);
                }
                Ev::Ejected(Err(e)) => {
                    self.dev_log(true, format!("Couldn't disconnect the recorder yet: {e}"));
                    self.set_farewell_stage(farewellui::Stage::Failed(e));
                }
                Ev::DriverInstalling(b) => {
                    self.dev.driver_installing = b;
                    if !b && self.show_usb {
                        self.usb_list = crate::usbdriver::list_usb();
                    }
                }
                Ev::WrongDriver(w) => self.wrong_driver = w,
                Ev::DriverRestoring(b) => {
                    self.restoring_driver = b;
                    if !b && self.show_usb {
                        self.usb_list = crate::usbdriver::list_usb();
                    }
                }
            }
        }
        // A disc title chosen during recording is set once it has finished.
        if self.dev.title_after.is_some() && !self.transferring() && self.dev.busy.is_none() {
            let t = self.dev.title_after.take().unwrap_or_default();
            self.dev.title_hint = None;
            if self.himd_active() {
                self.himd_rename(None, t);
            } else if self.connected() {
                self.cmd(Cmd::RenameDisc(t));
            }
        }
    }

    /// The disc on the right is there and has no title.
    fn untitled_disc(&self) -> bool {
        if self.himd_active() {
            self.dev.himd.as_ref().map(|d| d.title.trim().is_empty()).unwrap_or(false)
        } else {
            self.connected() && self.dev.disc.as_ref().map(|d| d.title.trim().is_empty()).unwrap_or(false)
        }
    }

    /// A title for an untitled disc: from the music selected on the left, or
    /// else from the music last sent to it.
    fn title_suggestion(&self) -> Option<String> {
        let sel: Vec<&library::LibTrack> = self.lib_sel.iter().filter_map(|i| self.library.get(*i)).collect();
        library::suggest_disc_title(&sel).or_else(|| self.dev.title_hint.clone())
    }

    /// Under an untitled disc's name: the suggested title and a button to use it.
    fn title_suggestion_row(&mut self, ui: &mut egui::Ui) {
        if !self.untitled_disc() {
            return;
        }
        if let Some(t) = self.dev.title_after.clone() {
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("Will be named \"{t}\" when recording finishes")).size(12.0).color(AMBER));
                if ui.small_button("Don't").clicked() {
                    self.dev.title_after = None;
                }
            });
            return;
        }
        let Some(t) = self.title_suggestion() else { return };
        ui.horizontal(|ui| {
            ui.label(RichText::new("Suggested title:").size(12.0).color(DIM));
            ui.label(RichText::new(format!("\"{t}\"")).size(12.0).color(AMBER));
            let rec = self.transferring();
            let tip = if rec { "Name the disc this as soon as recording has finished" } else { "Name the disc this" };
            if ui.small_button("Use this title").on_hover_text(tip).clicked() {
                if rec {
                    self.dev.title_after = Some(t.clone());
                } else if self.himd_active() {
                    self.himd_rename(None, t.clone());
                } else {
                    self.cmd(Cmd::RenameDisc(t.clone()));
                }
            }
            if !rec && ui.small_button("Edit...").on_hover_text("Change it before naming the disc").clicked() {
                self.rename_disc = Some(t.clone());
                self.focus_dialog = true;
            }
        });
    }

    fn set_job(&mut self, id: u64, s: JobState) {
        if let Some(q) = self.queue.iter_mut().find(|q| q.job.id == id) {
            // A cancelled track stays cancelled until the worker says it is done.
            q.state = match (&q.state, s) {
                (JobState::Cancelled, JobState::Stage(..) | JobState::Waiting) => JobState::Cancelled,
                (JobState::Cancelling(f), JobState::Stage(..) | JobState::Waiting) => JobState::Cancelling(*f),
                (_, s) => s,
            };
        }
    }

    /// Queue a track for recording.
    fn enqueue(&mut self, job: SendJob) {
        let dev = self.dev.id;
        if !self.queue.iter().any(|q| q.dev == dev && q.state.active()) {
            self.dev.batch_start = self.queue.len();
            self.dev.batch_t0 = Some(std::time::Instant::now());
        }
        self.queue.push(QueueItem { job, state: JobState::Waiting, dev, label: None });
    }

    /// Recording to the recorder on screen is under way, or tracks are waiting for it.
    fn transferring(&self) -> bool {
        self.dev.himd_busy || self.queue.iter().any(|q| q.dev == self.dev.id && q.state.active())
    }

    /// Stop one transfer: a waiting one is dropped at once, the one being
    /// written stops at the next safe point.
    fn cancel_job(&mut self, id: u64) {
        self.cancels.cancel(id);
        if let Some(q) = self.queue.iter().find(|q| q.job.id == id) {
            crate::activity::info("Recording", format!("Cancel asked for \"{}\" (it was: {})", q.job.title, q.state.describe()));
            if let Some(p) = &q.job.path {
                crate::audio::forget_read_ahead(p);
            }
        }
        if let Some(q) = self.queue.iter_mut().find(|q| q.job.id == id) {
            q.state = match &q.state {
                JobState::Waiting => JobState::Cancelled,
                JobState::Stage(_, f) => JobState::Cancelling(*f),
                s => s.clone(),
            };
        }
    }

    /// Listen to library track `i` on this computer; next / previous follow `list`.
    fn preview(&mut self, i: usize, list: Vec<usize>) {
        let Some(t) = self.library.get(i).cloned() else { return };
        let Some(path) = t.path.clone() else {
            self.error("The sample tracks have no sound; add your own music to listen to it here");
            return;
        };
        if t.atrac.is_some() || matches!(t.kind.to_lowercase().as_str(), "oma" | "aea" | "atrac") {
            self.error(format!("\"{}\" is already ATRAC-encoded, which can't be played here", t.title));
            return;
        }
        if !path.exists() {
            self.find_moved(i, list);
            return;
        }
        match self.player.play(i, &path, t.secs) {
            Ok(()) => self.preview_list = list,
            Err(e) => {
                self.player.stop();
                self.error(format!("Can't play \"{}\": {e}", t.title));
            }
        }
    }

    /// Track `i`'s file isn't where My Music says: look for it nearby in the
    /// background (not a whole rescan), then fix the list and play it.
    fn find_moved(&mut self, i: usize, list: Vec<usize>) {
        let Some(t) = self.library.get(i).cloned() else { return };
        let Some(old) = t.path.clone() else { return };
        if self.finding.as_ref().is_some_and(|f| f.old == old) {
            return;
        }
        self.player.stop();
        self.info(format!("\"{}\" isn't where it was; looking for it in nearby folders...", t.title));
        let known: std::collections::HashSet<PathBuf> = self.library.iter().filter_map(|x| x.path.clone()).collect();
        // Album-mates from the same folder that may have moved with it.
        let mates: Vec<LibTrack> = self
            .library
            .iter()
            .filter(|x| x.path.as_deref().is_some_and(|p| p != old && p.parent() == old.parent()))
            .cloned()
            .collect();
        let roots = self.settings.folders.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx = self.ctx.clone();
        let title = t.title.clone();
        let finding_old = old.clone();
        std::thread::spawn(move || {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(45);
            let mut out = Vec::new();
            if let Some(new) = library::find_moved(&t, &roots, &known, deadline) {
                let renew = |was: &LibTrack, at: &std::path::Path| {
                    library::load_file(at).unwrap_or_else(|| LibTrack { path: Some(at.to_path_buf()), ..was.clone() })
                };
                out.push((old.clone(), renew(&t, &new)));
                for m in &mates {
                    let Some(p) = m.path.as_deref() else { continue };
                    if p.exists() {
                        continue;
                    }
                    let beside = new.parent().zip(p.file_name()).map(|(d, n)| d.join(n)).filter(|q| q.exists() && !known.contains(q));
                    if let Some(q) = beside.or_else(|| crate::cleanup::moved_to(p)) {
                        out.push((p.to_path_buf(), renew(m, &q)));
                    }
                }
            }
            let _ = tx.send(out);
            ctx.request_repaint();
        });
        self.finding = Some(Finding { old: finding_old, title, list, rx });
    }

    /// A search started by `find_moved` finished: update My Music and play.
    fn poll_finding(&mut self) {
        let Some(f) = &self.finding else { return };
        let Ok(found) = f.rx.try_recv() else { return };
        let f = self.finding.take().unwrap();
        if found.is_empty() {
            self.error(format!(
                "Can't play \"{}\": its file isn't at {} any more and wasn't found in the folders nearby. Press Rescan to bring My Music up to date.",
                f.title,
                f.old.display()
            ));
            return;
        }
        let mut main = None;
        for (old, t) in &found {
            if let Some(j) = self.library.iter().position(|x| x.path.as_deref() == Some(old.as_path())) {
                if *old == f.old {
                    main = Some(j);
                }
                self.library[j] = t.clone();
            }
        }
        self.lib_version += 1;
        library::save_cache(&self.library);
        let new_place = found[0].1.path.as_deref().and_then(|p| p.parent()).map(|p| p.display().to_string()).unwrap_or_default();
        let others = found.len() - 1;
        self.info(if others == 0 {
            format!("Found \"{}\" in {new_place} and updated My Music", f.title)
        } else {
            format!("Found \"{}\" in {new_place} and updated My Music, with {others} other track(s) from the same folder that had moved too", f.title)
        });
        if let Some(j) = main {
            let list = if f.list.contains(&j) { f.list } else { self.lib_visible.clone() };
            self.preview(j, list);
        }
    }

    /// Play the track before (-1) or after (+1) the current one.
    fn preview_step(&mut self, delta: i32) {
        let Some(cur) = self.player.track else { return };
        let list = if self.preview_list.contains(&cur) { self.preview_list.clone() } else { self.lib_visible.clone() };
        let Some(pos) = list.iter().position(|x| *x == cur) else { return };
        let next = pos as i64 + delta as i64;
        if next < 0 || next as usize >= list.len() {
            if delta < 0 {
                self.player.seek(0.0);
            } else {
                self.player.stop();
            }
            return;
        }
        // Skip tracks that can't be played (samples, ATRAC files).
        let mut k = next as usize;
        loop {
            let t = &self.library[list[k]];
            if t.path.is_some() && t.atrac.is_none() {
                self.preview(list[k], list.clone());
                return;
            }
            let n = k as i64 + delta as i64;
            if n < 0 || n as usize >= list.len() {
                self.player.stop();
                return;
            }
            k = n as usize;
        }
    }

    /// Play / pause: the loaded track, or else the first selected (or shown) one.
    fn preview_toggle(&mut self) {
        if self.player.track.is_some() {
            self.player.toggle();
            return;
        }
        let first = self
            .lib_visible
            .iter()
            .copied()
            .find(|i| self.lib_sel.contains(i))
            .or_else(|| self.lib_sel.iter().next().copied())
            .or_else(|| self.lib_visible.first().copied());
        if let Some(i) = first {
            self.preview(i, self.lib_visible.clone());
        }
    }

    /// Cancel everything going to one recorder (Some(tab)) or to all of them.
    fn cancel_all(&mut self, dev: Option<u64>) {
        let ids: Vec<u64> = self.queue.iter().filter(|q| q.state.active() && dev.map(|d| d == q.dev).unwrap_or(true)).map(|q| q.job.id).collect();
        for id in &ids {
            self.cancel_job(*id);
        }
    }

    fn connected(&self) -> bool {
        matches!(self.dev.conn, Conn::Connected { .. })
    }

    fn pending_secs(&self) -> f64 {
        self.queue
            .iter()
            .filter(|q| q.dev == self.dev.id && matches!(q.state, JobState::Waiting | JobState::Stage(..)))
            .map(|q| q.job.secs * q.job.mode.disc_factor())
            .sum()
    }

    fn selected_secs(&self) -> f64 {
        self.lib_sel.iter().filter_map(|i| self.library.get(*i)).map(|t| t.secs).sum::<f64>() * self.mode.disc_factor()
    }

    fn lp_available(&self) -> bool {
        crate::encoder::resolve(&self.settings.encoder_path).is_some()
    }

    /// Read the Hi-MD disc's track list again.
    fn reload_himd(&mut self) {
        let Some(root) = self.dev.himd.as_ref().map(|d| d.root.clone()) else { return };
        match crate::himd::open(&root) {
            Ok(d) => self.dev.himd = Some(d),
            Err(e) => self.error(e),
        }
    }

    /// Change the Hi-MD disc in the background: `work` runs the writer and
    /// gives what to say when it's done (nothing if empty). The disc is read
    /// again afterwards.
    fn himd_task(&mut self, busy: &str, work: impl FnOnce(&std::path::Path, &dyn Fn(Ev)) -> Result<String, String> + Send + 'static) {
        if self.dev.himd_busy || self.transferring() {
            self.error("Wait for the current transfer to finish");
            return;
        }
        let Some(root) = self.dev.himd.as_ref().map(|d| d.root.clone()) else { return };
        self.dev.himd_busy = true;
        self.dev.busy = Some(busy.to_string());
        let (tx, rx) = std::sync::mpsc::channel();
        self.dev.himd_ev = Some(rx);
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let send = |e: Ev| {
                let _ = tx.send(e);
                ctx.request_repaint();
            };
            match work(&root, &send) {
                Ok(m) if !m.is_empty() => send(Ev::Info(m)),
                Ok(_) => {}
                Err(e) => send(Ev::Error(e)),
            }
            send(Ev::Idle);
        });
    }

    /// The Hi-MD disc's play-order positions of tracks in the list shown.
    fn himd_positions(&self, shown: &[u16]) -> Vec<usize> {
        let Some(d) = &self.dev.himd else { return Vec::new() };
        shown.iter().filter_map(|i| d.tracks.get(*i as usize)).map(|t| t.pos).collect()
    }

    /// Rename the Hi-MD disc (None) or one of its tracks (Some(index shown)).
    fn himd_rename(&mut self, track: Option<usize>, name: String) {
        let pos = track.map(|i| self.himd_positions(&[i as u16]).first().copied().unwrap_or(i));
        self.himd_task("Renaming", move |root, _| {
            match pos {
                None => crate::himd_write::rename_disc(root, &name),
                Some(p) => crate::himd_write::rename_track(root, p, &name),
            }
            .map_err(|e| format!("Couldn't rename: {e}"))?;
            Ok(match track {
                None if name.trim().is_empty() => "Removed the Hi-MD disc's title".to_string(),
                None => format!("Renamed the Hi-MD disc to \"{}\"", name.trim()),
                Some(i) => format!("Renamed track {} to \"{}\"", i + 1, name.trim()),
            })
        });
    }

    /// Name the Hi-MD disc and several of its tracks at once ("Name from album").
    fn himd_rename_many(&mut self, disc_title: Option<String>, names: Vec<(u16, String)>) {
        let names: Vec<(usize, String)> = names.into_iter().filter_map(|(i, n)| self.himd_positions(&[i]).first().map(|p| (*p, n))).collect();
        self.himd_task("Writing the track names", move |root, _| {
            crate::himd_write::rename_many(root, disc_title.as_deref(), &names).map_err(|e| format!("Couldn't write the names: {e}"))?;
            Ok(String::new())
        });
    }

    /// Delete tracks (indexes shown) from the Hi-MD disc.
    fn himd_delete(&mut self, shown: Vec<u16>) {
        let positions = self.himd_positions(&shown);
        let n = positions.len();
        self.dev.disc_sel.clear();
        self.himd_task(&format!("Deleting {n} track{}", if n == 1 { "" } else { "s" }), move |root, _| {
            let before = crate::himd_write::disk_space(root).map(|s| s.0);
            crate::himd_write::delete_tracks(root, &positions).map_err(|e| format!("Couldn't delete: {e}"))?;
            let freed = crate::himd_write::disk_space(root).map(|s| s.0).zip(before).map(|(a, b)| a.saturating_sub(b)).unwrap_or(0);
            let what = if n == 1 { "1 track".to_string() } else { format!("{n} tracks") };
            Ok(if freed >= 1 << 20 {
                format!("Deleted {what} from the Hi-MD disc and freed {:.0} MB", freed as f64 / 1_048_576.0)
            } else {
                format!(
                    "Deleted {what} from the Hi-MD disc. Their space comes back when the tracks after them are deleted too, or the disc is erased \
                     (the music on a Hi-MD disc sits in one file, and Disc Harbor adds new tracks at its end)"
                )
            })
        });
    }

    /// Move a Hi-MD track (indexes shown) and keep it selected.
    fn himd_move(&mut self, from: u16, to: u16) {
        let (Some(&a), Some(&b)) = (self.himd_positions(&[from]).first(), self.himd_positions(&[to]).first()) else { return };
        self.dev.disc_sel = [to].into();
        self.dev.disc_anchor = Some(to);
        self.himd_task("Moving the track", move |root, _| {
            crate::himd_write::move_track(root, a, b).map_err(|e| format!("Couldn't move the track: {e}"))?;
            Ok(String::new())
        });
    }

    /// Replace the Hi-MD disc's groups (track indexes shown).
    fn himd_set_groups(&mut self, groups: Vec<crate::himd::HimdGroup>, done: String) {
        let Some(d) = &self.dev.himd else { return };
        let list: Vec<crate::himd_write::Group> = groups
            .iter()
            .filter_map(|g| Some(crate::himd_write::Group { first: d.tracks.get(g.first)?.pos, last: d.tracks.get(g.last)?.pos, title: g.title.clone() }))
            .collect();
        self.himd_task("Saving the groups", move |root, _| {
            crate::himd_write::set_groups(root, &list).map_err(|e| format!("Couldn't change the groups: {e}"))?;
            Ok(done)
        });
    }

    /// Copy Hi-MD tracks (indexes shown) to a folder on the computer.
    fn himd_save(&mut self, shown: Vec<u16>, dir: PathBuf) {
        let Some(d) = &self.dev.himd else { return };
        let mut exports = Vec::new();
        for i in &shown {
            let Some(t) = d.tracks.get(*i as usize) else { continue };
            let file = crate::himd_write::export_file(&dir, *i as usize, &t.title, t.codec);
            // Two selected tracks can't be given the same name.
            let file = if exports.iter().any(|e: &crate::himd_write::Export| e.file == file) { file.with_file_name(format!("{} {}", i + 1, file.file_name().unwrap_or_default().to_string_lossy())) } else { file };
            exports.push(crate::himd_write::Export { pos: t.pos, file });
        }
        let n = exports.len();
        let busy = if n == 1 { "Copying the track to the computer".to_string() } else { format!("Copying track 1 of {n} to the computer") };
        self.himd_task(&busy, move |root, send| {
            let mut at = usize::MAX;
            let r = crate::himd_write::export_tracks(root, &exports, &mut |i, f| {
                if i != at && n > 1 {
                    at = i;
                    send(Ev::Busy(format!("Copying track {} of {n} to the computer", i + 1)));
                }
                send(Ev::JobProgress(u64::MAX, f));
            }, &|_| false)
            .map_err(|e| format!("Couldn't copy from the Hi-MD disc: {e}"))?;
            let mut saved = Vec::new();
            for (x, r) in exports.iter().zip(&r) {
                match r {
                    Ok(()) => saved.push(x.file.clone()),
                    Err(e) => send(Ev::Error(format!("Couldn't copy track {} to the computer: {e}", x.pos + 1))),
                }
            }
            Ok(match saved.as_slice() {
                [] => String::new(),
                [one] => format!("Saved {}", one.display()),
                many => format!("Saved {} tracks in {}", many.len(), dir.display()),
            })
        });
    }

    /// End the Hi-MD session: safely remove the recorder, so it stops its
    /// disc. Its tab goes once the drive has gone.
    fn himd_disconnect(&mut self) {
        if self.dev.himd_busy {
            self.error("Wait for the current transfer to finish");
            return;
        }
        let Some(root) = self.dev.himd.as_ref().map(|d| d.root.clone()) else { return };
        self.dev.himd_busy = true;
        self.dev.busy = Some("Finishing up: the recorder is stopping its disc".into());
        self.begin_farewell(farewellui::Target::HiMd(root.clone()));
        crate::activity::info("Hi-MD", format!("Disconnect: asking the recorder at {} to finish saving and stop its disc", root.display()));
        let (tx, rx) = std::sync::mpsc::channel();
        self.dev.himd_ev = Some(rx);
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let send = |e: Ev| {
                let _ = tx.send(e);
                ctx.request_repaint();
            };
            let timer = crate::activity::Timer::start();
            let r = crate::eject::disconnect(&root);
            crate::activity::info("Hi-MD", format!("Disconnect {} ({})", if r.is_ok() { "finished" } else { "didn't work" }, timer.took()));
            send(Ev::Ejected(r));
            send(Ev::Idle);
        });
    }

    /// Ask the recorder to confirm (sign) the Hi-MD disc as it is, finishing
    /// a change it didn't confirm last time. In the background.
    fn himd_finish(&mut self) {
        use crate::himd_write::{self as hw, BatchError};
        if self.dev.himd_busy {
            self.error("Wait for the current transfer to finish");
            return;
        }
        if cfg!(target_os = "macos") && !hw::mac_direct_usb() {
            // Finishing is signed by the recorder, which needs Direct USB on a Mac.
            self.error(
                "Finishing a Hi-MD disc needs the recorder's own signing commands, which macOS doesn't let programs send at the moment. \
                 Finish it from Windows or Linux (plug the recorder in there and press Finish the disc), or turn on the Direct USB experiment in Settings > Sending to disc.",
            );
            return;
        }
        let Some(root) = self.dev.himd.as_ref().map(|d| d.root.clone()) else { return };
        self.dev.himd_busy = true;
        self.dev.busy = Some("Finishing the Hi-MD disc".into());
        let (tx, rx) = std::sync::mpsc::channel();
        self.dev.himd_ev = Some(rx);
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let send = |e: Ev| {
                let _ = tx.send(e);
                ctx.request_repaint();
            };
            let r = match hw::finish_disc(&root) {
                Ok(()) => Ok(()),
                Err(BatchError::NeedsAdmin) => {
                    send(Ev::Info(format!("To finish the Hi-MD disc, {}", hw::ASKS)));
                    hw::finish_disc_elevated(&root)
                }
                Err(BatchError::Failed(e)) => Err(e),
            };
            match r {
                Ok(()) => send(Ev::Info("The recorder confirmed the Hi-MD disc; its tracks are ready to play. When you've finished, press Disconnect (on the recorder's tab) so the recorder stops its disc.".into())),
                Err(e) => send(Ev::Error(format!("Finishing the Hi-MD disc failed: {e}"))),
            }
            send(Ev::Idle);
        });
    }

    /// Erase every track on the Hi-MD disc, in the background.
    fn himd_wipe(&mut self) {
        use crate::himd_write::{self as hw, BatchError};
        if self.dev.himd_busy {
            self.error("Wait for the current transfer to finish");
            return;
        }
        let Some(root) = self.dev.himd.as_ref().map(|d| d.root.clone()) else { return };
        self.dev.himd_busy = true;
        self.dev.busy = Some("Erasing the Hi-MD disc".into());
        let (tx, rx) = std::sync::mpsc::channel();
        self.dev.himd_ev = Some(rx);
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let send = |e: Ev| {
                let _ = tx.send(e);
                ctx.request_repaint();
            };
            let r = match hw::wipe(&root) {
                Ok(()) => Ok(()),
                Err(BatchError::NeedsAdmin) => {
                    send(Ev::Info(format!("To erase the Hi-MD disc, {}", hw::ASKS)));
                    hw::wipe_elevated(&root)
                }
                Err(BatchError::Failed(e)) => Err(e),
            };
            match r {
                Ok(()) => send(Ev::Info("Erased the Hi-MD disc. When you've finished, press Disconnect (on the recorder's tab) so the recorder stops its disc.".into())),
                Err(e) => send(Ev::Error(format!("Erasing the Hi-MD disc failed: {e}"))),
            }
            send(Ev::Idle);
        });
    }

    /// The disc side shows a Hi-MD disc (no Net MD recorder connected).
    fn himd_active(&self) -> bool {
        !self.connected() && self.dev.himd.is_some()
    }

    /// Record the selected music onto the Hi-MD disc, in the background.
    fn send_himd(&mut self) {
        use crate::himd_write::{self as hw, BatchError};
        let Some(disc) = &self.dev.himd else { return };
        let mode = self.himd_mode;
        if !mode.writable_here() {
            if cfg!(target_os = "macos") {
                self.error(format!("{} onto Hi-MD discs isn't possible on a Mac for now. {MAC_HIMD_MP3_ONLY}", mode.short()));
            } else {
                self.error(format!("{} onto Hi-MD discs needs Windows or Linux for now. On this computer, choose \"MP3 as is\" to put MP3 files on the disc.", mode.short()));
            }
            return;
        }
        if self.dev.himd_busy {
            self.error("Wait for the current transfer to finish");
            return;
        }
        if mode.needs_encoder() && !self.lp_available() {
            self.error(format!("{} needs the atracdenc encoder (see Settings), or choose PCM", mode.short()));
            return;
        }
        let root = disc.root.clone();
        // Room left in bytes (a little kept back for the track list and block headers).
        let mut room = disc.free_bytes.map(|b| b as f64 - HIMD_SLACK_BYTES).unwrap_or(f64::MAX);
        let mut left_out: Vec<String> = Vec::new();
        let mut jobs = Vec::new();
        let mut sent_tracks: Vec<library::LibTrack> = Vec::new();
        let mut not_mp3: Vec<String> = Vec::new();
        for i in self.selected_in_order() {
            let Some(t) = self.library.get(i).cloned() else { continue };
            let Some(path) = t.path.clone() else {
                self.error(format!("\"{}\" is a sample with no file; add your own music first", t.title));
                continue;
            };
            if mode == hw::HimdMode::Mp3 && !hw::is_mp3(&path) {
                not_mp3.push(t.title.clone());
                continue;
            }
            let cost = himd_cost(&t, mode);
            if !left_out.is_empty() || cost > room {
                left_out.push(t.title.clone());
                continue;
            }
            room -= cost;
            let job = SendJob {
                id: self.next_id,
                path: Some(path.clone()),
                title: t.title.clone(),
                secs: t.secs,
                mode: RecMode::Sp,
                atrac: None,
                encoder: self.settings.encoder_path.clone(),
                run: None,
            };
            self.next_id += 1;
            self.enqueue(job.clone());
            if let Some(q) = self.queue.last_mut() {
                q.label = Some(mode.short());
            }
            jobs.push((job.id, path, t.title.clone(), t.artist.clone(), t.album.clone()));
            sent_tracks.push(t);
        }
        if !not_mp3.is_empty() {
            let names = not_mp3.iter().take(3).map(|t| format!("\"{t}\"")).collect::<Vec<_>>().join(", ");
            let more = if not_mp3.len() > 3 { format!(" and {} more", not_mp3.len() - 3) } else { String::new() };
            self.error(format!(
                "Left out {names}{more}: \"MP3 as is\" only takes MP3 files. Send the others in PCM or an ATRAC format."
            ));
        }
        self.warn_left_out(jobs.len(), &left_out);
        if jobs.is_empty() {
            return;
        }
        // Gapless albums: which tracks follow on (PCM needs nothing: its
        // frames are tiny; MP3s go on as they are).
        let runs: Vec<Option<usize>> = if self.settings.gapless && !matches!(mode, hw::HimdMode::Pcm | hw::HimdMode::Mp3) {
            library::gapless_runs(&sent_tracks.iter().collect::<Vec<_>>())
        } else {
            vec![None; jobs.len()]
        };
        self.dev.busy = Some("Writing to the Hi-MD disc".into());
        self.dev.himd_busy = true;
        let (tx, rx) = std::sync::mpsc::channel();
        self.dev.himd_ev = Some(rx);
        let encoder = self.settings.encoder_path.clone();
        let ctx = self.ctx.clone();
        let cancels = self.cancels.clone();
        crate::activity::info(
            "Hi-MD",
            format!("Sending {} track(s) to the Hi-MD disc at {} in {}{}", jobs.len(), root.display(), mode.short(), if mode.needs_encoder() { format!(", encoder: {}", crate::encoder::resolve(&encoder).map(|s| s.describe()).unwrap_or_else(|| "none found".into())) } else { String::new() }),
        );
        std::thread::spawn(move || {
            // However this ends (even by something going badly wrong), the
            // recorder is marked free again, so Disconnect works.
            struct IdleAtEnd(std::sync::mpsc::Sender<Ev>, egui::Context);
            impl Drop for IdleAtEnd {
                fn drop(&mut self) {
                    if std::thread::panicking() {
                        crate::activity::error("Hi-MD", "Sending to the Hi-MD disc stopped unexpectedly (see crash.log)");
                        let _ = self.0.send(Ev::Error("Sending to the Hi-MD disc stopped unexpectedly. The activity log has the details.".into()));
                    }
                    let _ = self.0.send(Ev::Idle);
                    self.1.request_repaint();
                }
            }
            let _idle = IdleAtEnd(tx.clone(), ctx.clone());
            // The music is read in the background, a track or two ahead, so
            // a slow network folder doesn't hold up each conversion.
            crate::audio::read_ahead(jobs.iter().map(|j| j.1.clone()).collect());
            let send = |e: Ev| {
                let _ = tx.send(e);
                ctx.request_repaint();
            };
            let mut prepared = Vec::new();
            let mut ids = Vec::new();
            let mut k = 0;
            while k < jobs.len() {
                // A gapless run: this track and those that follow on from it.
                let end = match runs[k] {
                    Some(r) => (k..jobs.len()).take_while(|&j| runs[j] == Some(r)).last().unwrap_or(k) + 1,
                    None => k + 1,
                };
                let group: Vec<_> = jobs[k..end].iter().filter(|j| !cancels.is(j.0)).cloned().collect();
                for j in &jobs[k..end] {
                    if cancels.is(j.0) {
                        send(Ev::JobDone(j.0, Err(device::CANCELLED.into())));
                    }
                }
                k = end;
                if group.is_empty() {
                    continue;
                }
                let first = group[0].0;
                for j in &group {
                    send(Ev::JobStarted(j.0));
                }
                // Converting happens on a thread of its own, so a cancel takes
                // effect at once: the encoder is stopped and anything it still
                // produces is thrown away.
                let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
                let (done_tx, done_rx) = std::sync::mpsc::channel();
                {
                    let (group, encoder, stop, tx, ctx) = (group.clone(), encoder.clone(), stop.clone(), tx.clone(), ctx.clone());
                    std::thread::spawn(move || {
                        let send = |e: Ev| {
                            let _ = tx.send(e);
                            ctx.request_repaint();
                        };
                        let r = crate::encoder::stoppable(stop, || {
                            if group.len() == 1 {
                                let (_, path, title, artist, album) = &group[0];
                                send(Ev::JobStage(first, format!("Converting to {}", mode.short())));
                                hw::prepare(path, mode, title, artist, album, &encoder, &mut |s| send(Ev::JobStage(first, s.to_string())), &mut |f| {
                                    send(Ev::JobProgress(first, f))
                                })
                                .map(|p| vec![p])
                            } else {
                                send(Ev::JobStage(first, format!("Encoding {} tracks in {} as one (gapless)", group.len(), mode.short())));
                                let tracks: Vec<_> = group.iter().map(|(_, p, t, ar, al)| (p.clone(), t.clone(), ar.clone(), al.clone())).collect();
                                let n = tracks.len() as f32;
                                hw::prepare_album(&tracks, mode, &encoder, &mut |i| send(Ev::JobProgress(first, i as f32 / n)))
                            }
                        });
                        // Nobody's waiting any more (cancelled): tidy up.
                        if let Err(std::sync::mpsc::SendError(Ok(ps))) = done_tx.send(r) {
                            for p in ps {
                                let _ = std::fs::remove_file(&p.data_file);
                            }
                        }
                    });
                }
                let timer = crate::activity::Timer::start();
                let mut said_slow = false;
                let result = loop {
                    match done_rx.recv_timeout(std::time::Duration::from_millis(250)) {
                        Ok(r) => break r,
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                            if group.iter().all(|j| cancels.is(j.0)) {
                                stop.store(true, std::sync::atomic::Ordering::Relaxed);
                                crate::activity::info("Hi-MD", format!("Conversion cancelled after {}", timer.took().trim_start_matches("took ")));
                                break Err(device::CANCELLED.to_string());
                            }
                            if !said_slow && timer.elapsed() > std::time::Duration::from_secs(60) {
                                said_slow = true;
                                crate::activity::warn("Hi-MD", "Converting has taken over a minute so far");
                            }
                        }
                        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                            crate::activity::error("Hi-MD", "Converting stopped unexpectedly (see crash.log)");
                            break Err("Converting stopped unexpectedly".to_string());
                        }
                    }
                };
                match result {
                    Ok(ps) => {
                        for (j, p) in group.iter().zip(ps) {
                            send(Ev::JobStage(j.0, "Ready to write".into()));
                            prepared.push(p);
                            ids.push(j.0);
                        }
                    }
                    Err(e) => {
                        for j in &group {
                            send(Ev::JobDone(j.0, Err(e.clone())));
                        }
                    }
                }
            }
            if !prepared.is_empty() {
                for id in &ids {
                    send(Ev::JobStage(*id, HIMD_QUEUED.into()));
                }
                let cancelled = |i: usize| cancels.is(ids[i]);
                // Each track shows "Writing" in turn, then "Written" until the
                // batch is signed at the end.
                let mut current = usize::MAX;
                let mut progress = |i: usize, f: f32| {
                    // (Finishing the disc shows once every track says "Written".)
                    if i == hw::FINISHING || i >= ids.len() {
                        return;
                    }
                    if i != current {
                        current = i;
                        send(Ev::JobStage(ids[i], "Writing".into()));
                    }
                    if f >= 1.0 {
                        send(Ev::JobStage(ids[i], HIMD_WRITTEN.into()));
                    }
                    send(Ev::JobProgress(ids[i], f));
                };
                let results = match hw::write_batch(&root, &prepared, &mut progress, &cancelled) {
                    Ok(v) => Ok(v),
                    Err(BatchError::NeedsAdmin) => {
                        for id in &ids {
                            send(Ev::JobStage(*id, format!("Writing ({})", hw::ASKS)));
                        }
                        hw::write_batch_elevated(&root, &prepared, &mut progress, &cancelled)
                    }
                    Err(BatchError::Failed(e)) => Err(e),
                };
                match results {
                    Ok(v) => {
                        let all_ok = v.iter().all(|r| r.is_ok());
                        for (id, r) in ids.iter().zip(v) {
                            send(Ev::JobDone(*id, r));
                        }
                        if all_ok {
                            send(Ev::Info("Finished writing to the Hi-MD disc. When you've finished, press Disconnect (on the recorder's tab) so the recorder stops its disc.".into()));
                        }
                    }
                    Err(e) => {
                        send(Ev::Error(format!("Hi-MD: {e}")));
                        for id in &ids {
                            send(Ev::JobDone(*id, Err(e.clone())));
                        }
                    }
                }
                for p in &prepared {
                    let _ = std::fs::remove_file(&p.data_file);
                }
            }
            crate::activity::info("Hi-MD", "Finished sending to the Hi-MD disc");
        });
    }

    fn send_selected(&mut self) {
        // Remember a title for an untitled disc from what's being sent.
        if self.untitled_disc() && self.dev.title_after.is_none() {
            let sel: Vec<&library::LibTrack> = self.lib_sel.iter().filter_map(|i| self.library.get(*i)).collect();
            if let Some(t) = library::suggest_disc_title(&sel) {
                self.dev.title_hint = Some(t);
            }
        }
        if self.himd_active() {
            self.send_himd();
            return;
        }
        if !self.connected() {
            self.error("Connect a recorder first");
            return;
        }
        let Some(disc) = &self.dev.disc else {
            self.error("Insert a disc in the recorder first");
            return;
        };
        if disc.write_protected {
            self.error("The disc is write-protected (slide the tab on the disc to record)");
            return;
        }
        let demo = matches!(self.dev.conn, Conn::Connected { demo: true, .. });
        // Room left on the disc (in SP seconds), less what's already queued.
        let mut room = disc.left_secs - self.pending_secs();
        let ids = self.selected_in_order();
        let mut left_out: Vec<String> = Vec::new();
        // Collected first, so tracks that follow on in an album can be marked
        // to go gapless before any is sent.
        let mut ready: Vec<(library::LibTrack, SendJob)> = Vec::new();
        let comps = library::compilation_picks(&self.library, &ids);
        for (i, from_comp) in ids.into_iter().zip(comps) {
            let Some(t) = self.library.get(i).cloned() else { continue };
            // Once one track doesn't fit, the rest are left out too, so the
            // disc keeps the order they were picked in.
            let cost = t.secs * self.mode.disc_factor() + TRACK_SLACK_SECS;
            if !left_out.is_empty() || cost > room {
                left_out.push(t.title.clone());
                continue;
            }
            if t.path.is_none() && !demo {
                self.error(format!("\"{}\" is a sample with no file; add your own music first", t.title));
                continue;
            }
            let mode_ok = match (self.mode, t.atrac) {
                (RecMode::Sp, Some(_)) => false,
                (RecMode::Lp2, Some(AtracKind::Lp4)) | (RecMode::Lp4, Some(AtracKind::Lp2)) => false,
                (RecMode::Sp, None) => true,
                (_, Some(_)) => true,
                (_, None) => demo || self.lp_available(),
            };
            if !mode_ok {
                self.error(format!(
                    "\"{}\" can't be recorded in {} (see Settings for LP2/LP4)",
                    t.title,
                    self.mode.short()
                ));
                continue;
            }
            let title = library::disc_title(&t, self.settings.disc_titles, from_comp);
            let job = SendJob {
                id: self.next_id,
                path: t.path.clone(),
                title,
                secs: t.secs,
                mode: self.mode,
                atrac: t.atrac,
                encoder: self.settings.encoder_path.clone(),
                run: None,
            };
            self.next_id += 1;
            ready.push((t, job));
            room -= cost;
        }
        self.mark_gapless(&mut ready);
        let sent = ready.len();
        for (_, job) in ready {
            self.cmd(Cmd::Send(job.clone()));
            self.enqueue(job);
        }
        self.warn_left_out(sent, &left_out);
    }

    /// Gapless albums (if on in the send column): give tracks that follow on
    /// from each other in an album the same run, so they're sent without a gap.
    fn mark_gapless(&self, ready: &mut [(library::LibTrack, SendJob)]) {
        if !self.settings.gapless {
            return;
        }
        let runs = library::gapless_runs(&ready.iter().map(|(t, _)| t).collect::<Vec<_>>());
        let firsts: Vec<u64> = ready.iter().map(|(_, j)| j.id).collect();
        for ((_, job), run) in ready.iter_mut().zip(runs) {
            job.run = run.map(|first| firsts[first]);
        }
    }

    /// The selected library tracks in the order shown on screen.
    fn selected_in_order(&self) -> Vec<usize> {
        let mut out: Vec<usize> = self.lib_visible.iter().copied().filter(|i| self.lib_sel.contains(i)).collect();
        for i in &self.lib_sel {
            if !out.contains(i) {
                out.push(*i);
            }
        }
        out
    }

    /// How many of the selected tracks (in order) would fit on the disc on screen.
    fn fitting_count(&self) -> Option<usize> {
        let order = self.selected_in_order();
        let (mut room, cost): (f64, Box<dyn Fn(f64) -> f64>) = if self.himd_active() {
            let free = self.dev.himd.as_ref()?.free_bytes? as f64 - HIMD_SLACK_BYTES;
            let mode = self.himd_mode;
            (free, Box::new(move |s| himd_track_bytes(s, mode)))
        } else {
            let d = self.dev.disc.as_ref()?;
            let f = self.mode.disc_factor();
            (d.left_secs - self.pending_secs(), Box::new(move |s| s * f + TRACK_SLACK_SECS))
        };
        let mut n = 0;
        for i in order {
            let c = cost(self.library.get(i)?.secs);
            if c > room {
                break;
            }
            room -= c;
            n += 1;
        }
        Some(n)
    }

    /// "only 4 of 6 fit" under the Send button.
    fn fit_hint(&self, ui: &mut egui::Ui) {
        let n = self.lib_sel.len();
        if let Some(fit) = self.fitting_count() {
            if fit < n {
                let text = if fit == 0 { "none of these fit".to_string() } else { format!("only the first {fit} of {n} fit") };
                ui.label(RichText::new(text).size(12.0).color(RED))
                    .on_hover_text("Send adds the tracks that fit, in the order shown, and leaves the rest out");
            }
        }
    }

    /// Say which selected tracks didn't fit on the disc.
    fn warn_left_out(&mut self, sent: usize, left_out: &[String]) {
        if left_out.is_empty() {
            return;
        }
        let names = left_out.iter().take(3).map(|t| format!("\"{t}\"")).collect::<Vec<_>>().join(", ");
        let more = if left_out.len() > 3 { format!(" and {} more", left_out.len() - 3) } else { String::new() };
        let msg = if sent == 0 {
            format!("None of the selected tracks fit on the disc ({names}{more} too long for the space left)")
        } else {
            format!("Not all of the selection fits on the disc: {sent} track(s) added, {} left out ({names}{more})", left_out.len())
        };
        self.error(msg);
    }

    // -----------------------------------------------------------------------
    // Drawing

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        egui::Panel::top("top")
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(glass::GLASS_BAR).inner_margin(Margin::symmetric(16, 10)))
            .show(ui, |ui| {
                // A hairline of light along the bar's bottom edge.
                let bar = ui.max_rect().expand2(Vec2::new(16.0, 10.0));
                ui.painter().hline(bar.x_range(), bar.bottom() - 0.5, Stroke::new(1.0, glass::GLASS_EDGE));
                ui.horizontal(|ui| {
                    // The app's own recorder logo, glowing softly.
                    let (logo_rect, _) = ui.allocate_exact_size(Vec2::splat(40.0), Sense::hover());
                    glass::glow(ui.painter(), logo_rect.center(), 46.0, ACCENT, 70);
                    let logo = app_logo(ui.ctx());
                    egui::Image::new(&logo).paint_at(ui, logo_rect);
                    ui.add_space(6.0);
                    ui.vertical(|ui| {
                        ui.add_space(1.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 5.0;
                            ui.label(RichText::new("Disc").size(20.0).strong().color(TEXT));
                            ui.label(RichText::new("Harbor").size(20.0).strong().color(ACCENT));
                        });
                        ui.label(RichText::new("MINIDISC MUSIC MANAGER").size(9.5).extra_letter_spacing(1.6).color(DIM));
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.add(IconButton::bare(Icon::Help)).on_hover_text("Help").clicked() {
                            self.show_help = true;
                        }
                        if ui.add(IconButton::bare(Icon::Settings)).on_hover_text("Settings").clicked() {
                            self.show_settings = true;
                        }
                        self.update_notice(ui);
                        self.install_offer(ui);
                        ui.add_space(10.0);
                        // Each recorder has its own tab on the right; here just how many there are.
                        let ready = self
                            .all_devs()
                            .filter(|d| d.is_recorder() && (matches!(d.conn, Conn::Connected { .. }) || d.himd.is_some()))
                            .count();
                        let busy = self.all_devs().filter(|d| d.is_recorder() && self.dev_active(d)).count();
                        let (txt, col) = match (ready, busy) {
                            (0, _) => ("No recorder connected".to_string(), DIM),
                            (1, 0) => {
                                let name = self.all_devs().find(|d| d.is_recorder() && (matches!(d.conn, Conn::Connected { .. }) || d.himd.is_some())).map(|d| d.label.clone()).unwrap_or_default();
                                (format!("{name} connected"), GREEN)
                            }
                            (n, 0) => (format!("{n} recorders connected"), GREEN),
                            (n, b) => (format!("{n} recorder{} connected, {b} busy", if n == 1 { "" } else { "s" }), AMBER),
                        };
                        pill(ui, &txt, col);
                    });
                });
            });
    }

    /// The log is shown in full (else folded to one summary line): as last
    /// chosen, or, until then, open on a tall window and folded on a short one.
    fn log_open(&self, ui: &egui::Ui) -> bool {
        self.settings.log_open.unwrap_or_else(|| ui.ctx().content_rect().height() >= 800.0)
    }

    fn set_log_open(&mut self, open: bool) {
        self.settings.log_open = Some(open);
        if self.shot.is_none() {
            self.settings.save();
        }
    }

    fn bottom_bar(&mut self, ui: &mut egui::Ui) {
        if self.shot.is_some() {
            // For screenshots: DISC_HARBOR_PREVIEW_LOG=folded (or open), with
            // an error to show.
            if let Ok(v) = std::env::var("DISC_HARBOR_PREVIEW_LOG") {
                if self.settings.log_open.is_none() {
                    self.settings.log_open = Some(v == "open");
                    self.info("Demo recorder connected");
                    self.error("Couldn't open the music folder \\\\nas\\music (a network share that isn't connected?); its tracks are kept as they were");
                }
            }
        }
        if self.log_open(ui) {
            self.errors_seen = self.errors_logged;
            self.log_full(ui);
        } else {
            self.log_summary(ui);
        }
    }

    /// The log folded to one line: the latest news, and any errors not
    /// seen yet in red, so nothing that needs attention is missed.
    fn log_summary(&mut self, ui: &mut egui::Ui) {
        let new_errors = self.errors_logged.saturating_sub(self.errors_seen);
        let mut open = false;
        egui::Panel::bottom("bottom-folded")
            .resizable(false)
            .exact_size(42.0)
            .show_separator_line(false)
            .frame(glass::floating(glass::GLASS_PANEL, 10, 10).outer_margin(Margin { left: 10, right: 10, top: 0, bottom: 10 }).inner_margin(Margin::symmetric(12, 4)))
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    if ui
                        .add(ibtn(Icon::List, RichText::new("LOG").size(11.0).strong().extra_letter_spacing(1.2).color(DIM)).small().frame(false))
                        .on_hover_text("Show the whole log")
                        .clicked()
                    {
                        open = true;
                    }
                    if new_errors > 0 {
                        let pill = egui::Button::new(RichText::new(format!("{new_errors} new error{}", if new_errors == 1 { "" } else { "s" })).size(11.0).strong().color(Color32::WHITE))
                            .fill(RED)
                            .corner_radius(8.0)
                            .small();
                        if ui.add(pill).on_hover_text("Show the log to read them").clicked() {
                            open = true;
                        }
                    }
                    // The latest error not yet seen, else the latest news.
                    let latest = if new_errors > 0 { self.log.iter().rev().find(|l| l.err) } else { self.log.last() };
                    let room = (ui.available_width() - 110.0).max(60.0);
                    let (text, col) = match latest {
                        Some(l) => (format!("{}  {}", l.at.format("%H:%M"), l.text), if new_errors > 0 { RED } else { DIM }),
                        None => ("Recorders connecting and disconnecting, errors and other news appear here.".to_string(), DIM),
                    };
                    // On the left, cut short with "…" where it doesn't fit.
                    let r = ui
                        .allocate_ui_with_layout(Vec2::new(room, 18.0), Layout::left_to_right(Align::Center), |ui| {
                            ui.set_width(room);
                            ui.add(egui::Label::new(RichText::new(text).size(12.0).color(col)).truncate().sense(Sense::click()))
                        })
                        .inner;
                    if r.on_hover_text("Click to show the whole log").clicked() {
                        open = true;
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.add(ibtn(Icon::Up, "Show log").small()).on_hover_text("Show the whole log (it stays open until you hide it)").clicked() {
                            open = true;
                        }
                    });
                });
            });
        if open {
            self.set_log_open(true);
        }
    }

    fn log_full(&mut self, ui: &mut egui::Ui) {
        let mut hide = false;
        egui::Panel::bottom("bottom")
            .resizable(true)
            .default_size(150.0)
            .min_size(70.0)
            .show_separator_line(false)
            .frame(glass::floating(glass::GLASS_PANEL, 10, 10).outer_margin(Margin { left: 10, right: 10, top: 0, bottom: 10 }).inner_margin(Margin::symmetric(14, 8)))
            .show(ui, |ui| {
                // App-wide news only: recorders coming and going, errors and
                // the like. Recording progress lives in each recorder's tab.
                ui.horizontal(|ui| {
                    if ui
                        .add(ibtn(Icon::List, RichText::new("LOG").size(11.0).strong().extra_letter_spacing(1.2).color(DIM)).small().frame(false))
                        .on_hover_text("Fold the log to one line, for more room")
                        .clicked()
                    {
                        hide = true;
                    }
                    let errors = self.log.iter().filter(|l| l.err).count();
                    if errors > 0 {
                        ui.label(RichText::new(format!("{errors} error(s)")).size(11.0).color(RED));
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.add(ibtn(Icon::Down, "Hide").small()).on_hover_text("Fold the log to one line, for more room; new errors still show on it").clicked() {
                            hide = true;
                        }
                        if ui.add_enabled(!self.log.is_empty(), ibtn(Icon::Delete, "Clear").small()).clicked() {
                            self.log.clear();
                        }
                        if ui
                            .add_enabled(!self.log.is_empty(), ibtn(Icon::Copy, "Copy").small())
                            .on_hover_text("Copy the whole log, to paste into a message")
                            .clicked()
                        {
                            let text: String = self.log.iter().map(|l| l.line() + "\n").collect();
                            ui.ctx().copy_text(text);
                        }
                    });
                });
                ui.add_space(4.0);
                egui::ScrollArea::vertical().id_salt("log").auto_shrink([false, false]).stick_to_bottom(true).show(ui, |ui| {
                    if self.log.is_empty() {
                        ui.label(RichText::new("Recorders connecting and disconnecting, errors and other news appear here.").color(DIM));
                    }
                    // Same columns on every line: time, level, source, message.
                    let source_w = self.log.iter().map(|l| l.source.chars().count()).max().unwrap_or(0).clamp(8, 28) as f32 * 7.0;
                    for l in &self.log {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 10.0;
                            ui.add_sized([58.0, 16.0], egui::Label::new(RichText::new(l.at.format("%H:%M:%S").to_string()).size(12.0).monospace().color(DIM)))
                                .on_hover_text(l.at.format("%A %e %B %Y, %H:%M:%S").to_string());
                            let (tag, col) = if l.err { ("ERROR", RED) } else { ("INFO", ACCENT) };
                            ui.add_sized([44.0, 16.0], egui::Label::new(RichText::new(tag).size(11.0).monospace().strong().color(col)));
                            ui.allocate_ui_with_layout(Vec2::new(source_w, 16.0), Layout::left_to_right(Align::Center), |ui| {
                                ui.set_width(source_w);
                                ui.add(egui::Label::new(RichText::new(&l.source).size(12.0).color(AMBER)).truncate());
                            });
                            ui.add(egui::Label::new(RichText::new(&l.text).size(12.0).color(if l.err { RED } else { TEXT })).wrap());
                        });
                    }
                });
            });
        if hide {
            self.set_log_open(false);
        }
    }

    fn library_panel(&mut self, ui: &mut egui::Ui) {
        let width = (ui.available_width() * 0.46).max(360.0);
        egui::Panel::left("library")
            .resizable(true)
            .default_size(width)
            .min_size(320.0)
            .show_separator_line(false)
            .frame(glass::floating(glass::GLASS_PANEL, 10, 4))
            .show(ui, |ui| {
                glass::panel_sheen(ui);
                // The listening controls belong with browsing (music already
                // playing carries on while the Add tab is open).
                if self.lib_tab == 0 {
                    egui::Panel::bottom("listen")
                        .resizable(false)
                        .frame(egui::Frame::new().inner_margin(Margin { left: 0, right: 0, top: 8, bottom: 0 }))
                        .show(ui, |ui| self.preview_bar(ui));
                }
                ui.horizontal(|ui| {
                    glass::badge(ui, Icon::Music, 30.0, ACCENT);
                    ui.add_space(2.0);
                    ui.label(RichText::new("My Music").size(18.0).strong().color(TEXT));
                    ui.label(RichText::new(format!("{} tracks", self.library.len())).color(DIM));
                    if self.scanning {
                        ui.add(egui::Spinner::new().size(14.0));
                        let (found, read, folder) = &self.scan_progress;
                        let what = if *found == 0 && folder.is_empty() {
                            if self.scan_live { "looking for music".to_string() } else { "checking for changes".to_string() }
                        } else if read < found || !folder.is_empty() {
                            format!("{} {read} of {found} music files found so far", if self.scan_live { "read" } else { "checked" })
                        } else {
                            format!("{read} music files")
                        };
                        let shown = ui.label(RichText::new(what).size(11.0).color(DIM));
                        if !folder.is_empty() {
                            shown.on_hover_text(format!("Looking in {folder}"));
                        }
                        if ui.small_button("Stop").on_hover_text("Stop checking (if a network share has stopped answering); the tracks found so far are kept").clicked() {
                            self.stop_scan();
                        }
                    }
                });
                ui.add_space(4.0);
                // Two tabs: browsing and listening, and adding music (folders,
                // files, ripping CDs). A rip carries on whichever is showing.
                // On the right, once there is music, the tools that keep it
                // up to date and tidy.
                ui.horizontal(|ui| {
                    let add_label = match (self.rip_progress(), self.rec_status()) {
                        (_, Some(rec)) => format!("Add  ·  {rec}"),
                        (Some((done, n)), None) => format!("Add  ·  ripping {done}/{n}"),
                        (None, None) => "Add".to_string(),
                    };
                    let first = self.settings.folders.is_empty() && self.settings.files.is_empty();
                    for (t, icon, label, tip) in [
                        (0u8, Icon::Headphones, "Browse".to_string(), "Look through your music, listen to it and send it to a MiniDisc"),
                        (1u8, Icon::Add, add_label, "Add a music folder or single files, rip a CD, or record a record or tape"),
                    ] {
                        let on = self.lib_tab == t;
                        let mut text = RichText::new(label).size(14.0);
                        text = if on { text.strong().color(TEXT) } else { text.color(DIM) };
                        // Until there is music, "Add" is where to start.
                        let button = if t == 1 && first && !on {
                            ibtn(icon, text.color(BG).strong()).primary()
                        } else {
                            ibtn(icon, text).selected(on).frame(on)
                        };
                        if ui.add(button).on_hover_text(tip).clicked() && !on {
                            self.lib_tab = t;
                            if t == 1 && self.add_tab == 1 {
                                self.open_ripper();
                            }
                        }
                    }
                    let has_sources = !self.settings.folders.is_empty() || !self.settings.files.is_empty();
                    if has_sources {
                        // Laid out from the right edge: added last to first.
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            self.clean_button(ui);
                            let tip = match self.settings.last_scan {
                                0 => "Look for new, changed or removed music files".to_string(),
                                t => format!("Look for new, changed or removed music files\nLast checked {}", library::ago(library::now_secs().saturating_sub(t))),
                            };
                            if ui.add_enabled(!self.scanning, ibtn(Icon::Refresh, "Rescan")).on_hover_text(tip).clicked() {
                                let ctx = ui.ctx().clone();
                                self.rescan(&ctx);
                            }
                        });
                    }
                });
                ui.separator();
                if self.lib_tab == 1 {
                    self.add_music_tab(ui);
                    return;
                }
                if self.showing_samples {
                    ui.label(RichText::new("Sample tracks for the demo. Add a folder to see your own music.").size(11.0).color(AMBER));
                }
                self.rescan_reminder(ui);
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let tree = self.settings.library_view != 1;
                    let w = ui.available_width() - if tree { 375.0 } else { 505.0 };
                    if self.shot.is_some() && self.lib_filter.is_empty() {
                        // Screenshots can show the box with a search typed in.
                        if let Ok(s) = std::env::var("DISC_HARBOR_PREVIEW_SEARCH") {
                            self.lib_filter = s;
                        }
                    }
                    let edit = ui.add(
                        egui::TextEdit::singleline(&mut self.lib_filter)
                            .hint_text("Search title, artist or album")
                            .margin(Margin { left: 26, right: 24, top: 4, bottom: 4 })
                            .desired_width(w.max(120.0)),
                    );
                    Icon::Search.paint(ui.painter(), Rect::from_center_size(egui::pos2(edit.rect.left() + 14.0, edit.rect.center().y), Vec2::splat(13.0)), DIM);
                    if (edit.has_focus() || edit.lost_focus()) && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                        self.lib_filter.clear();
                    }
                    // A clear button inside the right end of the box.
                    if !self.lib_filter.is_empty() {
                        let c = egui::pos2(edit.rect.right() - 12.0, edit.rect.center().y);
                        let hit = Rect::from_center_size(c, Vec2::splat(18.0));
                        let x = ui.interact(hit, ui.scope_id().with("clear_search"), Sense::click()).on_hover_text("Clear the search");
                        let colour = if x.hovered() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                            ui.painter().circle_filled(c, 8.0, LINE);
                            TEXT
                        } else {
                            DIM
                        };
                        let d = 3.5;
                        let stroke = egui::Stroke::new(1.6, colour);
                        ui.painter().line_segment([c + Vec2::new(-d, -d), c + Vec2::new(d, d)], stroke);
                        ui.painter().line_segment([c + Vec2::new(-d, d), c + Vec2::new(d, -d)], stroke);
                        if x.clicked() {
                            self.lib_filter.clear();
                            edit.request_focus();
                        }
                    }
                    if !tree {
                        egui::ComboBox::from_id_salt("sort")
                            .width(120.0)
                            .selected_text(["Sort: Artist", "Sort: Title", "Sort: Album", "Sort: Length"][self.lib_sort as usize])
                            .show_ui(ui, |ui| {
                                for (i, n) in ["Artist", "Title", "Album", "Length"].iter().enumerate() {
                                    ui.selectable_value(&mut self.lib_sort, i as u8, *n);
                                }
                            });
                    }
                    // View switch: artists, albums (folders) or one flat list.
                    for (v, icon, label, tip) in [
                        (0u8, Icon::Artist, "Artists", "Group by artist, then album"),
                        (2u8, Icon::Album, "Albums", "Group by album (good for albums with many artists)"),
                        (3u8, Icon::Grid, "Cover Art", "Browse albums by their covers, with the chosen album's tracks beside them"),
                        (1u8, Icon::List, "All tracks", "One list of every track"),
                    ] {
                        let on = self.settings.library_view == v;
                        if ui.add(ibtn(icon, label).small().selected(on).frame(on)).on_hover_text(tip).clicked() && !on {
                            self.settings.library_view = v;
                            self.settings.save();
                        }
                    }
                });
                ui.add_space(6.0);

                if self.library.is_empty() && !self.scanning {
                    ui.add_space(30.0);
                    ui.vertical_centered(|ui| {
                        ui.label(RichText::new("Your music library is empty").size(15.0).color(TEXT));
                        ui.label(RichText::new("Add a folder of MP3, FLAC, WAV, OGG or M4A files,\nor drag files onto this window.").color(DIM));
                        ui.add_space(8.0);
                        if ui.add(egui::Button::new(RichText::new("Add music folder").color(BG).strong()).fill(ACCENT)).clicked() {
                            let ctx = ui.ctx().clone();
                            self.add_folder(&ctx);
                        }
                    });
                    return;
                }
                if self.settings.library_view == 3 {
                    self.cover_view(ui);
                    return;
                }
                if self.settings.library_view != 1 {
                    self.artist_tree(ui);
                    return;
                }

                let mut order: Vec<usize> = (0..self.library.len()).collect();
                let f = self.lib_filter.to_lowercase();
                if !f.is_empty() {
                    order.retain(|i| {
                        let t = &self.library[*i];
                        t.title.to_lowercase().contains(&f) || t.artist.to_lowercase().contains(&f) || t.album.to_lowercase().contains(&f)
                    });
                }
                let lib = &self.library;
                match self.lib_sort {
                    1 => order.sort_by(|a, b| lib[*a].title.to_lowercase().cmp(&lib[*b].title.to_lowercase())),
                    2 => order.sort_by(|a, b| lib[*a].album.to_lowercase().cmp(&lib[*b].album.to_lowercase()).then_with(|| lib[*a].play_cmp(&lib[*b]))),
                    3 => order.sort_by(|a, b| lib[*a].secs.total_cmp(&lib[*b].secs)),
                    _ => order.sort_by(|a, b| {
                        (lib[*a].artist.to_lowercase(), lib[*a].album.to_lowercase())
                            .cmp(&(lib[*b].artist.to_lowercase(), lib[*b].album.to_lowercase()))
                            .then_with(|| lib[*a].play_cmp(&lib[*b]))
                    }),
                }

                let cols = [0.36, 0.24, 0.22, 0.09, 0.09];
                header_row(ui, &["Title", "Artist", "Album", "Time", "Type"], &cols);
                if self.library.is_empty() && !self.scanning {
                    ui.add_space(30.0);
                    ui.vertical_centered(|ui| {
                        ui.label(RichText::new("Your music library is empty").size(15.0).color(TEXT));
                        ui.label(RichText::new("Add a folder of MP3, FLAC, WAV, OGG or M4A files,\nor drag files onto this window.").color(DIM));
                        ui.add_space(8.0);
                        if ui.add(egui::Button::new(RichText::new("Add music folder").color(BG).strong()).fill(ACCENT)).clicked() {
                            let ctx = ui.ctx().clone();
                            self.add_folder(&ctx);
                        }
                    });
                    return;
                }
                let mods = ui.input(|i| i.modifiers);
                let mut clicked: Option<(usize, usize)> = None;
                let mut dbl: Option<usize> = None;
                let mut drag_start = false;
                let mut listen: Option<usize> = None;
                egui::ScrollArea::vertical().id_salt("lib").auto_shrink([false, false]).show_rows(ui, 24.0, order.len(), |ui, range| {
                    for pos in range {
                        let i = order[pos];
                        let t = &self.library[i];
                        let cells = [
                            t.title.clone(),
                            t.artist.clone(),
                            t.album.clone(),
                            fmt_time(t.secs),
                            t.kind.clone(),
                        ];
                        let this = self.player.track == Some(i);
                        let resp = table_row(ui, &cells, &cols, self.lib_sel.contains(&i), pos % 2 == 1, this.then_some(GREEN), 0);
                        if resp.clicked() {
                            clicked = Some((pos, i));
                        }
                        resp.context_menu(|ui| {
                            let playing_this = this && self.player.is_playing();
                            if ui.button(if playing_this { "Pause" } else { "Listen" }).clicked() {
                                listen = Some(i);
                                ui.close();
                            }
                            if ui.button("Send to the disc").clicked() {
                                dbl = Some(i);
                                ui.close();
                            }
                            tag_menu(ui, &self.library, menu_tracks(&self.lib_sel, i), self.library[i].path.clone());
                        });
                        if resp.double_clicked() {
                            dbl = Some(i);
                        }
                        if resp.drag_started() {
                            if !self.lib_sel.contains(&i) {
                                clicked = Some((pos, i));
                            }
                            drag_start = true;
                        }
                    }
                });
                if let Some((pos, i)) = clicked {
                    if mods.shift {
                        if let Some(a) = self.lib_anchor.and_then(|a| order.iter().position(|x| *x == a)) {
                            let (lo, hi) = if a < pos { (a, pos) } else { (pos, a) };
                            if !mods.command {
                                self.lib_sel.clear();
                            }
                            self.lib_sel.extend(order[lo..=hi].iter().copied());
                        }
                    } else if mods.command {
                        if !self.lib_sel.remove(&i) {
                            self.lib_sel.insert(i);
                        }
                        self.lib_anchor = Some(i);
                    } else {
                        self.lib_sel.clear();
                        self.lib_sel.insert(i);
                        self.lib_anchor = Some(i);
                    }
                }
                if let Some(i) = dbl {
                    self.lib_sel.clear();
                    self.lib_sel.insert(i);
                    self.send_selected();
                }
                if drag_start {
                    self.dragging = true;
                }
                if ui.input(|i| i.modifiers.command && i.key_pressed(Key::A)) && !ui.ctx().egui_wants_keyboard_input() {
                    self.lib_sel.extend(order.iter().copied());
                }
                if let Some(i) = listen {
                    if self.player.track == Some(i) {
                        self.player.toggle();
                    } else {
                        self.preview(i, order.clone());
                    }
                }
                self.lib_visible = order;
            });
    }

    /// A gentle suggestion to look for new music when the last check is old
    /// (the folders are never read by themselves on start, unless asked for in Settings).
    fn rescan_reminder(&mut self, ui: &mut egui::Ui) {
        let has_sources = !self.settings.folders.is_empty() || !self.settings.files.is_empty();
        if !has_sources || self.scanning || self.showing_samples || self.scan_nudge_dismissed {
            return;
        }
        let since = library::now_secs().saturating_sub(self.settings.last_scan);
        let due = self.settings.last_scan == 0 || since > self.settings.scan_reminder_days.max(1) as u64 * 86400;
        if !due {
            return;
        }
        let when = if self.settings.last_scan == 0 { "a while ago".to_string() } else { library::ago(since) };
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("Your music folders were last checked {when}.")).size(11.5).color(AMBER));
            if ui.small_button("Rescan now").on_hover_text("Look for new, changed or removed music files").clicked() {
                let ctx = ui.ctx().clone();
                self.rescan(&ctx);
            }
            if ui.small_button("Not now").on_hover_text("Hide this until the app is opened again").clicked() {
                self.scan_nudge_dismissed = true;
            }
        });
    }

    /// Under the library: play / pause, stop, previous / next, a seek bar and
    /// volume, for listening to music on this computer before sending it.
    fn preview_bar(&mut self, ui: &mut egui::Ui) {
        let playing = self.player.is_playing();
        if playing || self.vu.moving() {
            // Often enough for the level meters to move smoothly.
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
        } else if self.player.track.is_some() {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
        }
        // Space plays / pauses when nothing else wants the keyboard.
        let no_dialog = self.rename_track.is_none() && self.rename_disc.is_none() && self.group_name.is_none() && self.confirm.is_none();
        if no_dialog && !ui.ctx().egui_wants_keyboard_input() && ui.input(|i| i.key_pressed(Key::Space)) {
            self.preview_toggle();
        }
        let loaded = self.player.track.and_then(|i| self.library.get(i)).cloned();
        let mut act: Option<&str> = None;
        egui::Frame::new()
            .fill(PANEL2)
            .corner_radius(CornerRadius::same(6))
            .inner_margin(Margin::symmetric(10, 8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let button = |ui: &mut egui::Ui, g: Glyph, tip: &str, on: bool, big: bool| -> bool {
                        let size = if big { Vec2::new(34.0, 30.0) } else { Vec2::new(28.0, 26.0) };
                        let (r, resp) = ui.allocate_exact_size(size, if on { Sense::click() } else { Sense::hover() });
                        let bg = if big { ACCENT } else if resp.hovered() && on { glass::GLASS_BUTTON_HOT } else { PANEL };
                        ui.painter().rect_filled(r, CornerRadius::same(if big { 15 } else { 4 }), if on { bg } else { bg.gamma_multiply(0.5) });
                        let col = if big { BG } else if on { TEXT } else { DIM.gamma_multiply(0.5) };
                        draw_glyph(ui.painter(), r.center() + if g == Glyph::Play { Vec2::new(1.0, 0.0) } else { Vec2::ZERO }, g, col);
                        resp.on_hover_text(tip).clicked() && on
                    };
                    let has = loaded.is_some();
                    if button(ui, Glyph::Prev, "Previous track", has, false) {
                        act = Some("prev");
                    }
                    let (g, tip) = if playing { (Glyph::Pause, "Pause (Space)") } else { (Glyph::Play, "Listen on this computer (Space)") };
                    if button(ui, g, tip, !self.library.is_empty(), true) {
                        act = Some("toggle");
                    }
                    if button(ui, Glyph::Stop, "Stop", has, false) {
                        act = Some("stop");
                    }
                    if button(ui, Glyph::Next, "Next track", has, false) {
                        act = Some("next");
                    }
                    ui.add_space(6.0);
                    // Volume on the right, what's playing in between.
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let mut v = self.player.volume();
                        let (r, resp) = ui.allocate_exact_size(Vec2::new(70.0, 16.0), Sense::click_and_drag());
                        if let Some(pt) = resp.interact_pointer_pos() {
                            if resp.clicked() || resp.dragged() {
                                v = ((pt.x - r.left()) / r.width()).clamp(0.0, 1.0);
                                self.player.set_volume(v);
                            }
                        }
                        let bar = Rect::from_center_size(r.center(), Vec2::new(r.width(), 4.0));
                        ui.painter().rect_filled(bar, CornerRadius::same(2), PANEL);
                        ui.painter().rect_filled(Rect::from_min_size(bar.min, Vec2::new(bar.width() * v, bar.height())), CornerRadius::same(2), ACCENT);
                        ui.painter().circle_filled(Pos2::new(bar.left() + bar.width() * v, bar.center().y), if resp.hovered() || resp.dragged() { 6.0 } else { 4.5 }, TEXT);
                        resp.on_hover_text(format!("Volume {:.0}%", v * 100.0));
                        let (r, _) = ui.allocate_exact_size(Vec2::new(16.0, 16.0), Sense::hover());
                        draw_speaker(ui.painter(), r.center(), v, DIM);
                        ui.add_space(8.0);
                        let levels = self.player.take_levels();
                        self.vu.update(levels, playing);
                        self.vu.draw(ui);
                        ui.add_space(6.0);
                        ui.vertical(|ui| match &loaded {
                            Some(t) => {
                                ui.add(egui::Label::new(RichText::new(&t.title).size(13.0).color(if playing { GREEN } else { TEXT })).truncate());
                                let sub = [t.artist.as_str(), t.album.as_str()].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join("  ·  ");
                                ui.add(egui::Label::new(RichText::new(sub).size(11.0).color(DIM)).truncate());
                            }
                            None => {
                                ui.add(egui::Label::new(RichText::new("Listen before you send").size(13.0).color(TEXT)).truncate());
                                ui.add(
                                    egui::Label::new(RichText::new("Select a track and press play or Space, or click the play button on a track").size(11.0).color(DIM))
                                        .truncate(),
                                );
                            }
                        });
                    });
                });
                if loaded.is_some() {
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        let pos = self.player.position();
                        let dur = self.player.duration().max(0.1);
                        ui.label(RichText::new(fmt_time(pos)).size(11.0).monospace().color(DIM));
                        let w = (ui.available_width() - 48.0).max(60.0);
                        let (r, resp) = ui.allocate_exact_size(Vec2::new(w, 14.0), Sense::click_and_drag());
                        let p = ui.painter();
                        let bar = Rect::from_center_size(r.center(), Vec2::new(r.width(), 5.0));
                        p.rect_filled(bar, CornerRadius::same(2), PANEL);
                        let ready = (self.player.decoded_secs() / dur).clamp(0.0, 1.0) as f32;
                        p.rect_filled(Rect::from_min_size(bar.min, Vec2::new(bar.width() * ready, bar.height())), CornerRadius::same(2), Color32::from_rgb(0x33, 0x3d, 0x4a));
                        let frac = (pos / dur).clamp(0.0, 1.0) as f32;
                        p.rect_filled(Rect::from_min_size(bar.min, Vec2::new(bar.width() * frac, bar.height())), CornerRadius::same(2), if playing { GREEN } else { ACCENT });
                        let knob = Pos2::new(bar.left() + bar.width() * frac, bar.center().y);
                        if resp.hovered() || resp.dragged() {
                            p.circle_filled(knob, 6.0, TEXT);
                        }
                        if let Some(pt) = resp.interact_pointer_pos() {
                            if resp.clicked() || resp.dragged() {
                                let f = ((pt.x - bar.left()) / bar.width()).clamp(0.0, 1.0) as f64;
                                self.player.seek(f * dur);
                            }
                        }
                        resp.on_hover_text("Click or drag to jump");
                        ui.label(RichText::new(fmt_time(dur)).size(11.0).monospace().color(DIM));
                    });
                }
            });
        match act {
            Some("prev") => {
                if self.player.position() > 3.0 {
                    self.player.seek(0.0);
                } else {
                    self.preview_step(-1);
                }
            }
            Some("toggle") => self.preview_toggle(),
            Some("stop") => self.player.stop(),
            Some("next") => self.preview_step(1),
            _ => {}
        }
    }

    /// The library grouped by artist, or by album (`by_album`), regrouped
    /// only when the library changes. Hand it back with `groups_cache = Some(..)`.
    fn take_groups(&mut self, by_album: bool) -> ((u64, usize, bool, library::ArtistOptions), Vec<library::ArtistGroup>) {
        let opts = library::ArtistOptions { hide_compilations: self.settings.hide_compilations, compilation_songs: self.settings.compilation_songs };
        let key = (self.lib_version, self.library.len(), by_album, opts);
        if self.groups_cache.as_ref().map(|c| c.0) != Some(key) {
            let groups = if by_album { library::group_by_album(&self.library) } else { library::group_by_artist(&self.library, opts) };
            self.multi_disc = groups
                .iter()
                .flat_map(|g| g.albums.iter())
                .filter(|a| a.tracks.iter().any(|i| self.library[*i].disc_no != self.library[a.tracks[0]].disc_no))
                .flat_map(|a| a.tracks.iter().copied())
                .collect();
            self.groups_cache = Some((key, groups));
        }
        self.groups_cache.take().unwrap()
    }

    /// My Music grouped like folders: artists A-Z, each opening into albums
    /// and tracks; or (Albums view) albums A-Z, each opening into its tracks.
    fn artist_tree(&mut self, ui: &mut egui::Ui) {
        const ROW_H: f32 = 24.0;
        let by_album = self.settings.library_view == 2;
        let (key, groups) = self.take_groups(by_album);

        // Search: only matching tracks, everything opened.
        let f = self.lib_filter.trim().to_lowercase();
        let searching = !f.is_empty();
        let matches = |i: usize| {
            let t = &self.library[i];
            !searching || t.title.to_lowercase().contains(&f) || t.artist.to_lowercase().contains(&f) || t.album.to_lowercase().contains(&f)
        };

        // The rows currently visible, top to bottom.
        enum Row {
            Artist(usize),
            Album(usize, usize),
            /// A track, and what shows after its title (its artist on a
            /// compilation, its album among an artist's compilation songs).
            Track(usize, library::TrackNote),
        }
        // Inside "Compilations" the albums start closed (there are many),
        // elsewhere open: the set holds the ones switched from that.
        fn album_open(set: &std::collections::HashSet<(String, String)>, g: &library::ArtistGroup, a: &library::AlbumGroup) -> bool {
            let switched = set.contains(&(g.key.clone(), a.name.to_lowercase()));
            if g.key == library::COMPILATIONS_KEY { switched } else { !switched }
        }
        let mut rows: Vec<Row> = Vec::new();
        let mut letters: Vec<(char, usize)> = Vec::new();
        let mut track_order: Vec<usize> = Vec::new();
        for (gi, g) in groups.iter().enumerate() {
            let any = !searching || g.albums.iter().any(|a| a.tracks.iter().any(|i| matches(*i)));
            if !any {
                continue;
            }
            if letters.last().map(|l| l.0) != Some(g.letter) {
                letters.push((g.letter, rows.len()));
            }
            rows.push(Row::Artist(gi));
            if !(searching || self.expanded.contains(&g.key)) {
                continue;
            }
            for (ai, a) in g.albums.iter().enumerate() {
                if searching && !a.tracks.iter().any(|i| matches(*i)) {
                    continue;
                }
                // The Albums view has no album rows: the group is the album.
                if !by_album {
                    rows.push(Row::Album(gi, ai));
                    if !searching && !album_open(&self.collapsed_albums, g, a) {
                        continue;
                    }
                }
                for i in &a.tracks {
                    if matches(*i) {
                        rows.push(Row::Track(*i, a.note));
                        track_order.push(*i);
                    }
                }
            }
        }

        // A-Z bar and expand/collapse all.
        let mut jump: Option<usize> = None;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            for (c, row) in &letters {
                let r = ui.add(egui::Button::new(RichText::new(c.to_string()).size(11.0).monospace()).min_size(Vec2::new(18.0, 18.0)).frame(false));
                if r.on_hover_text(format!("Jump to {c}")).clicked() {
                    jump = Some(*row);
                }
            }
            ui.add_space(8.0);
            if ui.small_button("Open all").clicked() {
                self.expanded.extend(groups.iter().map(|g| g.key.clone()));
                self.collapsed_albums.clear();
            }
            if ui.small_button("Close all").clicked() {
                self.expanded.clear();
            }
            // How the Artists view shows compilations (albums by several artists).
            if !by_album {
                ui.add_space(12.0);
                let hide = ui
                    .checkbox(&mut self.settings.hide_compilations, "Hide compilations")
                    .on_hover_text("Leave out the \"Compilations\" entry at the top, so the list is only artists with albums of their own. Compilations are still in the Albums and Cover Art views.");
                let songs = ui
                    .checkbox(&mut self.settings.compilation_songs, "Songs on compilations")
                    .on_hover_text("Also list each artist's songs on compilations, under \"On compilations\" below their own albums. Off: an artist with only a song or two on compilations isn't listed.");
                if hide.changed() || songs.changed() {
                    self.settings.save();
                }
            }
        });
        ui.add_space(2.0);
        let heading = if by_album { "Album / track" } else { "Artist / album / track" };
        {
            let hw = ui.available_width().max(1.0);
            let (cx, tx, kx) = tree_cols(hw);
            header_row(ui, &[heading, "", "Time", "Type"], &[(cx - 8.0).max(0.0) / hw, (tx - cx) / hw, (kx - tx) / hw, (hw - kx) / hw]);
        }

        let mods = ui.input(|i| i.modifiers);
        let mut toggle_artist: Option<String> = None;
        let mut toggle_album: Option<(String, String)> = None;
        let mut select_group: Option<(Vec<usize>, bool)> = None; // (tracks, add to selection)
        let mut send_group: Option<Vec<usize>> = None;
        // "Label maker for this album...": the album's tracks and its name.
        let mut label_album: Option<(Vec<usize>, String)> = None;
        let mut clicked: Option<usize> = None;
        let mut dbl: Option<usize> = None;
        let mut drag_start = false;
        let mut listen: Option<usize> = None;
        let now = ui.input(|i| i.time) as f32;
        if self.player.is_playing() {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(60));
        }

        let mut area = egui::ScrollArea::vertical().id_salt("lib-tree").auto_shrink([false, false]);
        if let Some(r) = jump {
            area = area.vertical_scroll_offset(r as f32 * (ROW_H + ui.spacing().item_spacing.y));
        }
        area.show_rows(ui, ROW_H, rows.len(), |ui, range| {
            for pos in range {
                let w = ui.available_width();
                let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, ROW_H), Sense::click_and_drag());
                let p = ui.painter();
                let hover = resp.hovered();
                let y = rect.center().y;
                let (count_x, time_x, kind_x) = tree_cols(w);
                // A text in its column, cut short with "…" rather than running into the next.
                let cell = |text: &str, from: f32, to: f32, color: Color32| {
                    fit_text(p, Pos2::new(rect.left() + from, y), text, FontId::proportional(12.5), color, to - from - 10.0);
                };
                let count = |text: String, color: Color32| cell(&text, count_x, time_x, color);
                let time = |secs: f64, color: Color32| {
                    let (short, full) = fmt_total(secs);
                    let painted = fit_text(p, Pos2::new(rect.left() + time_x, y), &short, FontId::proportional(12.5), color, kind_x - time_x - 10.0);
                    if let Some(full) = full {
                        hover_tip(p, painted, &full);
                    }
                };
                // A name (and, after it, a dimmer note) from `from` up to `to`; the
                // note gives way first when both don't fit.
                let name = |from: f32, to: f32, text: &str, size: f32, color: Color32, note: &str, note_color: Color32| {
                    let room = to - from - 10.0;
                    let note_w = if note.is_empty() { 0.0 } else { text_width(p, note, FontId::proportional(size - 1.0)) + 10.0 };
                    let name_room = if note.is_empty() { room } else { (room - note_w).max(room * 0.6) };
                    let painted = fit_text(p, Pos2::new(rect.left() + from, y), text, FontId::proportional(size), color, name_room);
                    if !note.is_empty() {
                        let at = painted.right().max(rect.left() + from) + 10.0;
                        fit_text(p, Pos2::new(at, y), note, FontId::proportional(size - 1.0), note_color, rect.left() + to - 10.0 - at);
                    }
                };
                match &rows[pos] {
                    Row::Artist(gi) => {
                        let g = &groups[*gi];
                        let open = searching || self.expanded.contains(&g.key);
                        let all: Vec<usize> = g.albums.iter().flat_map(|a| a.tracks.iter().copied()).collect();
                        let sel = !all.is_empty() && all.iter().all(|i| self.lib_sel.contains(i));
                        p.rect_filled(rect, CornerRadius::ZERO, if sel { glass::GLASS_SELECTED } else if hover { glass::GLASS_HOVER } else { ROW_ALT });
                        draw_arrow(p, Pos2::new(rect.left() + 12.0, y), open, ACCENT);
                        let albums = g.albums.len();
                        let plural = |n: usize| if n == 1 { "" } else { "s" };
                        // In the Albums view: the album's artist (or "Compilation") after its name.
                        let artist = if by_album { g.albums.first().map(|a| a.name.as_str()).unwrap_or("") } else { "" };
                        let main = if sel { Color32::WHITE } else { TEXT };
                        name(26.0, count_x, &g.name, 14.0, main, artist, if sel { Color32::WHITE } else { DIM });
                        if by_album {
                            count(format!("{} track{}", g.count, plural(g.count)), DIM);
                        } else {
                            count(format!("{} track{}, {} album{}", g.count, plural(g.count), albums, plural(albums)), DIM);
                        }
                        time(g.secs, DIM);
                        if resp.clicked() {
                            if mods.command || mods.shift {
                                select_group = Some((all.clone(), true));
                            } else {
                                toggle_artist = Some(g.key.clone());
                            }
                        }
                        if resp.double_clicked() {
                            select_group = Some((all.clone(), false));
                        }
                        if resp.drag_started() {
                            select_group = Some((all.clone(), false));
                            drag_start = true;
                        }
                        resp.context_menu(|ui| {
                            if ui.button(if by_album { "Select album" } else { "Select all tracks" }).clicked() {
                                select_group = Some((all.clone(), false));
                                ui.close();
                            }
                            if ui.button(if by_album { "Send album to the disc" } else { "Send all to the disc" }).clicked() {
                                send_group = Some(all.clone());
                                ui.close();
                            }
                            if by_album
                                && ui
                                    .button("Label maker for this album...")
                                    .on_hover_text("Make a J-card and disc labels for this album, filled in from its tags: the album, artist, track list, times and cover")
                                    .clicked()
                            {
                                label_album = Some((all.clone(), g.name.clone()));
                                ui.close();
                            }
                            let folder = all.first().and_then(|i| self.library[*i].path.clone());
                            tag_menu(ui, &self.library, all.clone(), folder);
                        });
                    }
                    Row::Album(gi, ai) => {
                        let g = &groups[*gi];
                        let a = &g.albums[*ai];
                        let open = searching || album_open(&self.collapsed_albums, g, a);
                        let sel = !a.tracks.is_empty() && a.tracks.iter().all(|i| self.lib_sel.contains(i));
                        p.rect_filled(rect, CornerRadius::ZERO, if sel { glass::GLASS_SELECTED } else if hover { glass::GLASS_HOVER } else { Color32::TRANSPARENT });
                        draw_arrow(p, Pos2::new(rect.left() + 32.0, y), open, AMBER);
                        name(46.0, count_x, &a.name, 13.0, if sel { Color32::WHITE } else { AMBER }, "", DIM);
                        count(format!("{} track{}", a.tracks.len(), if a.tracks.len() == 1 { "" } else { "s" }), DIM);
                        time(a.secs, DIM);
                        if resp.clicked() {
                            if mods.command || mods.shift {
                                select_group = Some((a.tracks.clone(), true));
                            } else {
                                toggle_album = Some((g.key.clone(), a.name.to_lowercase()));
                            }
                        }
                        if resp.double_clicked() {
                            select_group = Some((a.tracks.clone(), false));
                        }
                        if resp.drag_started() {
                            select_group = Some((a.tracks.clone(), false));
                            drag_start = true;
                        }
                        resp.context_menu(|ui| {
                            if ui.button("Select album").clicked() {
                                select_group = Some((a.tracks.clone(), false));
                                ui.close();
                            }
                            if ui.button("Send album to the disc").clicked() {
                                send_group = Some(a.tracks.clone());
                                ui.close();
                            }
                            // "On compilations" is songs from several albums, not one album.
                            if a.name != library::ON_COMPILATIONS
                                && ui
                                    .button("Label maker for this album...")
                                    .on_hover_text("Make a J-card and disc labels for this album, filled in from its tags: the album, artist, track list, times and cover")
                                    .clicked()
                            {
                                label_album = Some((a.tracks.clone(), a.name.clone()));
                                ui.close();
                            }
                            let folder = a.tracks.first().and_then(|i| self.library[*i].path.clone());
                            tag_menu(ui, &self.library, a.tracks.clone(), folder);
                        });
                    }
                    Row::Track(i, note) => {
                        let t = &self.library[*i];
                        let sel = self.lib_sel.contains(i);
                        p.rect_filled(rect, CornerRadius::ZERO, if sel { glass::GLASS_SELECTED } else if hover { glass::GLASS_HOVER } else { Color32::TRANSPARENT });
                        // The track number turns into a play button on hover, and bars while it plays.
                        let spot = Rect::from_min_max(Pos2::new(rect.left() + 42.0, rect.top()), Pos2::new(rect.left() + 70.0, rect.bottom()));
                        let on_spot = resp.hover_pos().map(|pt| spot.contains(pt)).unwrap_or(false);
                        let this = self.player.track == Some(*i);
                        if this && !on_spot {
                            draw_playing_bars(p, Pos2::new(spot.center().x - 2.0, y), now, self.player.is_playing(), GREEN);
                        } else if hover {
                            let g = if this && self.player.is_playing() { Glyph::Pause } else { Glyph::Play };
                            if on_spot {
                                p.circle_filled(Pos2::new(spot.center().x - 2.0, y), 10.0, ACCENT);
                            }
                            draw_glyph(p, Pos2::new(spot.center().x - 2.0, y), g, if on_spot { BG } else { ACCENT });
                        } else {
                            let multi = t.disc_no > 0 && self.multi_disc.contains(i);
                            let no = match (multi, t.track_no) {
                                (true, n) if n > 0 => format!("{}-{:02}", t.disc_no, n),
                                (_, n) if n > 0 => format!("{n:02}"),
                                _ => "  ".into(),
                            };
                            // "CD-track" is wider, so it starts a little further left.
                            let (x, size) = if multi { (rect.left() + 40.0, 10.5) } else { (rect.left() + 50.0, 11.5) };
                            p.text(Pos2::new(x, y), Align2::LEFT_CENTER, no, FontId::monospace(size), DIM);
                        }
                        let title_col = if sel { Color32::WHITE } else if this { GREEN } else { TEXT };
                        let extra = match note {
                            library::TrackNote::Artist => t.artist.trim(),
                            library::TrackNote::Album => t.album.trim(),
                            library::TrackNote::None => "",
                        };
                        // Tracks have no count, so their names can use that column too.
                        name(74.0, time_x, &t.title, 13.0, title_col, extra, if sel { Color32::WHITE } else { DIM });
                        time(t.secs, if sel { Color32::WHITE } else { DIM });
                        cell(&t.kind, kind_x, w, DIM);
                        let on_spot_click = resp.interact_pointer_pos().map(|pt| spot.contains(pt)).unwrap_or(false);
                        if resp.clicked() && on_spot_click {
                            listen = Some(*i);
                        } else if resp.clicked() {
                            clicked = Some(*i);
                        }
                        let i2 = *i;
                        resp.context_menu(|ui| {
                            let playing_this = this && self.player.is_playing();
                            if ui.button(if playing_this { "Pause" } else { "Listen" }).clicked() {
                                listen = Some(i2);
                                ui.close();
                            }
                            if ui.button("Send to the disc").clicked() {
                                send_group = Some(vec![i2]);
                                ui.close();
                            }
                            tag_menu(ui, &self.library, menu_tracks(&self.lib_sel, i2), self.library[i2].path.clone());
                        });
                        if resp.double_clicked() && !on_spot_click {
                            dbl = Some(*i);
                        }
                        if resp.drag_started() {
                            if !self.lib_sel.contains(i) {
                                clicked = Some(*i);
                            }
                            drag_start = true;
                        }
                    }
                }
            }
        });
        self.groups_cache = Some((key, groups));
        if let Some(i) = listen {
            if self.player.track == Some(i) {
                self.player.toggle();
            } else {
                self.preview(i, track_order.clone());
            }
        }
        self.lib_visible = track_order.clone();

        if let Some(k) = toggle_artist {
            if !self.expanded.remove(&k) {
                self.expanded.insert(k);
            }
        }
        if let Some(k) = toggle_album {
            if !self.collapsed_albums.remove(&k) {
                self.collapsed_albums.insert(k);
            }
        }
        if let Some((tracks, add)) = select_group {
            if !add {
                self.lib_sel.clear();
            }
            self.lib_sel.extend(tracks);
            self.lib_anchor = None;
        }
        if let Some(tracks) = send_group {
            self.lib_sel = tracks.into_iter().collect();
            self.send_selected();
        }
        if let Some((tracks, name)) = label_album {
            self.open_jcard_for_album(&tracks, &name);
        }
        if let Some(i) = clicked {
            if mods.shift {
                if let (Some(a), Some(b)) = (
                    self.lib_anchor.and_then(|a| track_order.iter().position(|x| *x == a)),
                    track_order.iter().position(|x| *x == i),
                ) {
                    let (lo, hi) = if a < b { (a, b) } else { (b, a) };
                    if !mods.command {
                        self.lib_sel.clear();
                    }
                    self.lib_sel.extend(track_order[lo..=hi].iter().copied());
                }
            } else if mods.command {
                if !self.lib_sel.remove(&i) {
                    self.lib_sel.insert(i);
                }
                self.lib_anchor = Some(i);
            } else {
                self.lib_sel = [i].into();
                self.lib_anchor = Some(i);
            }
        }
        if let Some(i) = dbl {
            self.lib_sel = [i].into();
            self.send_selected();
        }
        if drag_start {
            self.dragging = true;
        }
        if ui.input(|i| i.modifiers.command && i.key_pressed(Key::A)) && !ui.ctx().egui_wants_keyboard_input() {
            self.lib_sel.extend(track_order.iter().copied());
        }
    }

    /// The middle column while a Hi-MD disc is shown.
    fn himd_send_column(&mut self, ui: &mut egui::Ui) {
        use crate::himd_write::HimdMode;
        let enc_ok = self.lp_available();
        egui::ComboBox::from_id_salt("himd-mode")
            .width(128.0)
            .selected_text(self.himd_mode.short())
            .show_ui(ui, |ui| {
                for m in HimdMode::ALL {
                    let ok = (!m.needs_encoder() || enc_ok) && m.writable_here();
                    let r = ui.add_enabled(ok, egui::Button::selectable(self.himd_mode == m, m.label()));
                    if r.clicked() {
                        self.himd_mode = m;
                    }
                    r.on_disabled_hover_text(if m.writable_here() {
                        encoder_help()
                    } else if cfg!(target_os = "macos") {
                        MAC_HIMD_MP3_ONLY
                    } else {
                        "Windows and Linux only for now: this format is signed with the recorder's own commands, which Disc Harbor can send there. MP3s need no signing, so \"MP3 as is\" works here."
                    });
                }
                ui.separator();
                let r = ui.add(egui::Button::selectable(false, RichText::new("SP / LP2 / LP4 for any MD player...").color(DIM)));
                if r.on_hover_text("Standard MiniDisc formats need the disc in MD format - see how").clicked() {
                    self.show_sp_help = true;
                }
            });
        if self.himd_mode == HimdMode::Mp3 {
            ui.label(RichText::new("MP3 plays on newer Hi-MD recorders only").size(10.5).color(AMBER)).on_hover_text(
                "Only Hi-MD recorders from about 2005 on (such as the MZ-RH10, MZ-NH1 and MZ-RH1) play MP3. \
                 Older ones, like the MZ-NH700, list MP3 tracks but can't play them: send to those in PCM or an ATRAC format.",
            );
        } else {
            ui.label(RichText::new("Hi-MD format: plays on Hi-MD players only").size(10.5).color(AMBER));
        }
        let note = ui.add(egui::Label::new(RichText::new(self.himd_mode.note()).size(11.0).color(DIM)).wrap());
        if self.himd_mode == HimdMode::Mp3 {
            note.on_hover_text(
                "MP3 files are copied onto the disc as they are, with no conversion, so nothing is lost and it's quick. \
                 On Windows no administrator permission is needed. Other kinds of file are left out: send them in PCM or an ATRAC format.",
            );
        }
        if HimdMode::Lp2.writable_here() {
            self.encoder_tip(ui, "ATRAC3plus, LP2 and LP4");
        }
        // PCM and MP3 tracks already follow on without a gap.
        if !matches!(self.himd_mode, HimdMode::Pcm | HimdMode::Mp3) {
            self.gapless_toggle(ui);
        }
        ui.add_space(12.0);
        let n = self.lib_sel.len();
        let can = crate::himd_write::available() && self.himd_mode.writable_here() && !self.dev.himd_busy;
        let enabled = n > 0 && can;
        let btn = ibtn(Icon::Send, RichText::new("Send").size(16.0).strong())
            .fill(if enabled { AMBER } else { PANEL2 })
            .color(if enabled { BG } else { DIM })
            .min_width(128.0)
            .tall();
        let tip = if !crate::himd_write::available() {
            "Disc Harbor's Hi-MD writer (disc-harbor-himd) is missing from the program's folder. Download Disc Harbor again and keep all its files together."
        } else if !self.himd_mode.writable_here() {
            if cfg!(target_os = "macos") {
                MAC_HIMD_MP3_ONLY
            } else {
                "This format needs Windows or Linux for now; choose \"MP3 as is\" to put MP3 files on the disc"
            }
        } else if self.dev.himd_busy {
            "Wait for the current transfer to finish"
        } else if n == 0 {
            "Select music on the left first"
        } else {
            "Record the selected music onto the Hi-MD disc"
        };
        if ui.add_enabled(enabled, btn).on_hover_text(tip).on_disabled_hover_text(tip).clicked() {
            self.send_himd();
        }
        ui.add_space(8.0);
        let sel: Vec<&library::LibTrack> = self.lib_sel.iter().filter_map(|i| self.library.get(*i)).collect();
        let mp3_mode = self.himd_mode == HimdMode::Mp3;
        let is_mp3 = |t: &library::LibTrack| t.path.as_deref().is_some_and(crate::himd_write::is_mp3);
        let need: f64 = if mp3_mode {
            sel.iter().filter(|t| is_mp3(t)).map(|t| himd_cost(t, HimdMode::Mp3)).fold(0.0, |a, b| a + b)
        } else {
            sel.iter().map(|t| t.secs).sum::<f64>() * self.himd_mode.bytes_per_sec()
        };
        let others = sel.iter().filter(|t| !is_mp3(t)).count();
        self.selected_line(ui, n);
        if mp3_mode {
            if others > 0 {
                ui.label(RichText::new(format!("{others} not MP3 (left out)")).size(11.0).color(AMBER))
                    .on_hover_text("\"MP3 as is\" only takes MP3 files. Send the others in PCM or an ATRAC format.");
            }
        }
        ui.label(RichText::new(format!("needs {}", fmt_mb(need))).size(12.0).color(DIM));
        if let Some(free) = self.dev.himd.as_ref().and_then(|d| d.free_bytes) {
            let col = if need > free as f64 { RED } else { GREEN };
            ui.label(RichText::new(format!("free {}", fmt_mb(free as f64))).size(12.0).color(col));
            let left = free as f64 / self.himd_mode.bytes_per_sec();
            let what = if mp3_mode { "320 kbps MP3".to_string() } else { self.himd_mode.short().to_string() };
            ui.label(RichText::new(format!("about {} of {what}", fmt_time(left))).size(11.0).color(DIM));
        }
        self.fit_hint(ui);
        ui.add_space(16.0);
        ui.label(RichText::new("Tip: drag tracks onto the disc, or double-click one to send it.").size(10.5).color(DIM));
    }

    /// The send column's "Gapless albums" switch.
    fn gapless_toggle(&mut self, ui: &mut egui::Ui) {
        ui.add_space(4.0);
        let tip = "Tracks that follow on in an album (track 3, 4, 5...) are sent so the music runs straight on, with no gap or click between them: \
                   for live albums, DJ mixes and albums whose songs flow together. In LP2 and LP4 the album is encoded as one piece first, so \
                   its first track takes longer to start. Off: every track is sent on its own.";
        if ui.checkbox(&mut self.settings.gapless, RichText::new("Gapless albums").size(12.0)).on_hover_text(tip).changed() {
            self.settings.save();
        }
    }

    /// Whether the selected music has songs from a compilation (worked out
    /// again only when the selection or the library changes).
    fn selection_has_compilation(&mut self) -> bool {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.lib_sel.hash(&mut h);
        self.library.len().hash(&mut h);
        let key = h.finish();
        if let Some((k, v)) = self.sel_comp {
            if k == key {
                return v;
            }
        }
        let picked: Vec<usize> = self.lib_sel.iter().copied().collect();
        let v = library::compilation_picks(&self.library, &picked).into_iter().any(|c| c);
        self.sel_comp = Some((key, v));
        v
    }

    /// "N selected", centred in the send column, with a small x that clears
    /// the selection (only when something is selected).
    fn selected_line(&mut self, ui: &mut egui::Ui, n: usize) {
        let text = RichText::new(format!("{n} selected")).color(TEXT);
        if n == 0 {
            ui.label(text);
            return;
        }
        let galley = egui::WidgetText::from(text.clone()).into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, egui::TextStyle::Body);
        let btn = 20.0;
        let gap = 4.0;
        let total = galley.size().x + gap + btn;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            ui.add_space(((ui.available_width() - total) / 2.0).max(0.0));
            ui.label(text);
            let (rect, r) = ui.allocate_exact_size(Vec2::splat(btn), Sense::click());
            let r = r.on_hover_text("Clear the selection").on_hover_cursor(egui::CursorIcon::PointingHand);
            let p = ui.painter();
            if r.hovered() {
                p.circle_filled(rect.center(), 9.5, glass::GLASS_HOVER);
            }
            Icon::Close.paint(p, Rect::from_center_size(rect.center(), Vec2::splat(11.0)), if r.hovered() { TEXT } else { DIM });
            if r.clicked() {
                self.lib_sel.clear();
                self.lib_anchor = None;
            }
        });
    }

    /// The send column's "Artist - Title" switch, shown when the selection
    /// has songs from a compilation (and the titles aren't set to always
    /// have the artist).
    fn compilation_toggle(&mut self, ui: &mut egui::Ui) {
        if self.lib_sel.is_empty() {
            return;
        }
        if self.settings.disc_titles == library::TITLES_ARTIST || !self.selection_has_compilation() {
            return;
        }
        let tip = "Some of the selected songs are from a compilation (an album by various artists). Ticked: they're titled \
                   \"Artist - Title\" on the disc, so you can see who sings each one. Songs from other albums keep just their name. \
                   Settings › Sending to disc has more choices.";
        let mut on = self.settings.disc_titles == library::TITLES_COMPILATIONS;
        if ui.checkbox(&mut on, RichText::new("Artist - Title for compilation songs").size(12.0)).on_hover_text(tip).changed() {
            self.settings.disc_titles = if on { library::TITLES_COMPILATIONS } else { library::TITLES_NAME };
            self.settings.save();
        }
    }

    /// Under the record mode, when there's no encoder: a short line saying
    /// how to turn on the formats that need it (Linux and Mac; Windows has it built in).
    fn encoder_tip(&self, ui: &mut egui::Ui, formats: &str) {
        if self.lp_available() || cfg!(target_os = "windows") {
            return;
        }
        ui.add_space(4.0);
        let tip = encoder_help();
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            recui::info_icon(ui, ACCENT).on_hover_text(tip);
            ui.add(egui::Label::new(RichText::new(format!("How to turn on {formats}")).size(10.5).color(ACCENT)).sense(egui::Sense::hover()))
                .on_hover_text(tip);
        });
    }

    /// A music badge, three chevrons and a disc badge, stacked down the send
    /// column: "your music goes onto the disc".
    fn send_emblem(&self, ui: &mut egui::Ui, moving: bool) {
        let w = ui.available_width();
        let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 82.0), Sense::hover());
        let p = ui.painter();
        let cx = rect.center().x;
        let hi = if self.himd_active() { AMBER } else { ACCENT };
        glass::paint_badge(p, Rect::from_center_size(Pos2::new(cx - 40.0, rect.center().y), Vec2::splat(32.0)), Icon::Music, ACCENT);
        glass::paint_badge(p, Rect::from_center_size(Pos2::new(cx + 40.0, rect.center().y), Vec2::splat(32.0)), Icon::Disc, hi);
        let t = ui.input(|i| i.time) as f32;
        for k in 0..3 {
            let x = cx - 7.0 + k as f32 * 7.0;
            let a = if moving { 0.25 + 0.75 * (((t * 3.0) - k as f32 * 0.6).sin() * 0.5 + 0.5) } else { 0.35 + 0.2 * k as f32 };
            let c = hi.gamma_multiply(a);
            let y = rect.center().y;
            p.line_segment([Pos2::new(x - 3.0, y - 5.0), Pos2::new(x + 2.0, y)], Stroke::new(2.0, c));
            p.line_segment([Pos2::new(x + 2.0, y), Pos2::new(x - 3.0, y + 5.0)], Stroke::new(2.0, c));
        }
        if moving {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(40));
        }
    }

    fn send_column(&mut self, ui: &mut egui::Ui) {
        egui::Panel::left("send")
            .resizable(false)
            .exact_size(162.0)
            .show_separator_line(false)
            .frame(glass::floating(glass::GLASS_PANEL_LIGHT, 4, 4).inner_margin(Margin::symmetric(10, 14)))
            .show(ui, |ui| {
                glass::panel_sheen(ui);
                // Music flowing onto a disc: the column's emblem (the arrows
                // run while a recording is going on).
                let room = ui.available_height();
                if room > 420.0 {
                    ui.add_space((room * 0.30 - 96.0).max(6.0));
                    let moving = self.transferring();
                    self.send_emblem(ui, moving);
                    ui.add_space(14.0);
                } else {
                    ui.add_space((room * 0.30).max(10.0));
                }
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new("RECORD MODE").size(10.0).strong().extra_letter_spacing(1.2).color(DIM));
                    if self.himd_active() {
                        self.himd_send_column(ui);
                        return;
                    }
                    let lp_ok = self.lp_available() || matches!(self.dev.conn, Conn::Connected { demo: true, .. });
                    egui::ComboBox::from_id_salt("mode")
                        .width(128.0)
                        .selected_text(self.mode.short())
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut self.mode, RecMode::Sp, RecMode::Sp.label());
                            for m in [RecMode::Lp2, RecMode::Lp4] {
                                let r = ui.add_enabled(lp_ok, egui::Button::selectable(self.mode == m, m.label()));
                                if r.clicked() {
                                    self.mode = m;
                                }
                                r.on_disabled_hover_text(format!("{} Files that are already ATRAC LP2/LP4 can still be sent.", encoder_help()));
                            }
                        });
                    if !matches!(self.dev.conn, Conn::Connected { demo: true, .. }) {
                        self.encoder_tip(ui, "LP2 and LP4");
                    }
                    ui.label(
                        RichText::new(match self.mode {
                            RecMode::Sp => "Best quality",
                            RecMode::Lp2 => "2x the time, good quality",
                            RecMode::Lp4 => "4x the time, lower quality",
                        })
                        .size(11.0)
                        .color(DIM),
                    );
                    self.gapless_toggle(ui);
                    self.compilation_toggle(ui);
                    ui.add_space(12.0);
                    let n = self.lib_sel.len();
                    let enabled = n > 0 && self.connected() && self.dev.disc.is_some();
                    let btn = ibtn(Icon::Send, RichText::new("Send").size(16.0).strong())
                        .fill(if enabled { ACCENT } else { PANEL2 })
                        .color(if enabled { BG } else { DIM })
                        .min_width(128.0)
                        .tall();
                    if ui.add_enabled(enabled, btn).on_hover_text("Record the selected music onto the disc").clicked() {
                        self.send_selected();
                    }
                    ui.add_space(8.0);
                    // In the chosen mode's playing time, so switching modes updates it.
                    let f = self.mode.disc_factor();
                    let need = self.selected_secs() / f;
                    self.selected_line(ui, n);
                    ui.label(RichText::new(format!("needs {}", fmt_time(need))).size(12.0).color(DIM));
                    if let Some(d) = &self.dev.disc {
                        let free = (d.left_secs - self.pending_secs()) / f;
                        let col = if need > free { RED } else { GREEN };
                        ui.label(RichText::new(format!("free {} in {}", fmt_time(free.max(0.0)), self.mode.short())).size(12.0).color(col));
                        if n > 0 && need <= free {
                            ui.label(RichText::new(format!("{} left after", fmt_time(free - need))).size(11.0).color(DIM));
                        }
                    }
                    self.fit_hint(ui);
                    ui.add_space(16.0);
                    ui.label(RichText::new("Tip: drag tracks onto the disc, or double-click one to send it.").size(10.5).color(DIM));
                });
            });
    }

    fn disc_panel(&mut self, ui: &mut egui::Ui) {
        let resp = egui::CentralPanel::default()
            .frame(glass::floating(glass::GLASS_PANEL, 4, 10))
            .show(ui, |ui| {
                glass::panel_sheen(ui);
                self.device_tabs(ui);
                if !self.connected() {
                    if let Some(disc) = self.dev.himd.clone() {
                        self.himd_view(ui, &disc);
                    } else {
                        self.no_recorder(ui);
                    }
                    return;
                }
                let Some(disc) = self.dev.disc.clone() else {
                    ui.add_space(40.0);
                    ui.vertical_centered(|ui| {
                        ui.label(RichText::new(match self.dev.play.0 {
                            PlayState::NoDisc => "No disc in the recorder",
                            _ => "Reading the disc...",
                        }).size(16.0).color(TEXT));
                        let hint = match self.dev.play.0 {
                            PlayState::NoDisc => "Insert a disc and it loads by itself.",
                            _ => "The recorder is reading its disc. It shows here by itself in a moment.",
                        };
                        ui.label(RichText::new(hint).color(DIM));
                    });
                    return;
                };
                self.disc_header(ui, &disc);
                ui.add_space(8.0);
                self.busy_strip(ui);
                if self.transfer_banner(ui) {
                    ui.add_space(8.0);
                }
                self.last_session_line(ui);
                let pulse = self.transferring().then(|| ui.input(|i| i.time) as f32);
                capacity_bar(ui, &disc, self.pending_secs(), self.selected_secs(), self.mode, pulse);
                ui.add_space(8.0);
                self.disc_actions(ui, &disc);
                ui.add_space(6.0);
                self.disc_table(ui, &disc);
            });
        // Dropping dragged library tracks onto the disc side.
        if self.dragging {
            let pointer = ui.ctx().pointer_latest_pos();
            if let Some(p) = pointer {
                let painter = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("dragtip")));
                let txt = format!("{} track(s)", self.lib_sel.len());
                let r = Rect::from_min_size(p + Vec2::new(12.0, 8.0), Vec2::new(110.0, 24.0));
                painter.rect_filled(r, CornerRadius::same(4), ACCENT);
                painter.text(r.center(), Align2::CENTER_CENTER, txt, FontId::proportional(12.0), BG);
                if resp.response.rect.contains(p) {
                    painter.rect_stroke(resp.response.rect.shrink(3.0), CornerRadius::same(6), Stroke::new(2.0, ACCENT), StrokeKind::Inside);
                }
            }
            if ui.input(|i| i.pointer.any_released()) {
                self.dragging = false;
                if pointer.map(|p| resp.response.rect.contains(p)).unwrap_or(false) {
                    self.send_selected();
                }
            }
        }
    }

    /// One tab per recorder along the top of the right side, plus "Find
    /// recorders", then a row with the on-screen recorder's own buttons.
    fn device_tabs(&mut self, ui: &mut egui::Ui) {
        if self.recorder_count() == 0 {
            return;
        }
        let t = ui.input(|i| i.time) as f32;
        struct TabInfo {
            id: u64,
            label: String,
            status: String,
            col: Color32,
            active: bool,
            frac: Option<f32>,
            scout: bool,
        }
        let mut order: Vec<&Dev> = self.all_devs().collect();
        order.sort_by_key(|d| (d.kind == DevKind::Scout, d.id));
        let tabs: Vec<TabInfo> = order
            .iter()
            .map(|d| {
                let active = d.is_recorder() && self.dev_active(d);
                let mut frac = None;
                let (status, col) = if d.kind == DevKind::Scout {
                    match &d.driver_needed {
                        Some(_) => ("A recorder needs a driver".to_string(), AMBER),
                        None => ("Add another recorder".to_string(), DIM),
                    }
                } else if active {
                    let items: Vec<&QueueItem> = self.queue.iter().filter(|q| q.dev == d.id).skip_while(|q| !q.state.active()).collect();
                    let left = items.iter().filter(|q| q.state.active()).count();
                    if left == 0 {
                        (d.busy.clone().unwrap_or_else(|| "Busy".into()), AMBER)
                    } else {
                        let total = items.len().max(1);
                        frac = Some(items.iter().map(|q| q.state.fraction()).sum::<f32>() / total as f32);
                        (format!("Recording  ·  {left} to go"), AMBER)
                    }
                } else if d.himd.is_some() {
                    ("Hi-MD mode  ·  ready".to_string(), GREEN)
                } else {
                    match &d.conn {
                        Conn::Connected { .. } => ("Ready".to_string(), GREEN),
                        Conn::Searching => ("Connecting...".to_string(), AMBER),
                        Conn::Disconnected => ("Not connected".to_string(), DIM),
                    }
                };
                let label = if d.kind == DevKind::Scout { "+  Find recorders".to_string() } else { d.label.clone() };
                TabInfo { id: d.id, label, status, col, active, frac, scout: d.kind == DevKind::Scout }
            })
            .collect();
        if tabs.iter().any(|x| x.active) {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(60));
        }
        let mut pick = None;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
            for tab in &tabs {
                let sel = tab.id == self.dev.id;
                let w = if tab.scout { 150.0 } else { 186.0 };
                let (r, resp) = ui.allocate_exact_size(Vec2::new(w, 42.0), Sense::click());
                let p = ui.painter();
                let bg = if sel {
                    PANEL2
                } else if resp.hovered() {
                    Color32::from_rgb(0x1b, 0x20, 0x27)
                } else {
                    PANEL
                };
                p.rect_filled(r, CornerRadius { nw: 6, ne: 6, sw: 0, se: 0 }, bg);
                if sel {
                    p.rect_filled(Rect::from_min_size(Pos2::new(r.left(), r.bottom() - 2.5), Vec2::new(r.width(), 2.5)), CornerRadius::ZERO, ACCENT);
                }
                // Status light: steady when ready, pulsing while recording.
                let dot = Pos2::new(r.left() + 13.0, r.top() + 14.0);
                let a = if tab.active { 0.45 + 0.55 * (0.5 + 0.5 * (t * 5.0).sin()) } else { 1.0 };
                if tab.scout {
                    p.text(dot, Align2::CENTER_CENTER, "+", FontId::proportional(15.0), if tab.col == AMBER { AMBER } else { ACCENT });
                } else {
                    p.circle_filled(dot, 4.5, tab.col.gamma_multiply(a));
                }
                let clip = Rect::from_min_max(r.min, Pos2::new(r.right() - 6.0, r.bottom()));
                let label = if tab.scout { tab.label.trim_start_matches("+  ").to_string() } else { tab.label.clone() };
                p.with_clip_rect(clip).text(Pos2::new(r.left() + 24.0, r.top() + 14.0), Align2::LEFT_CENTER, label, FontId::proportional(13.0), if sel { TEXT } else { DIM });
                p.with_clip_rect(clip).text(Pos2::new(r.left() + 24.0, r.top() + 30.0), Align2::LEFT_CENTER, &tab.status, FontId::proportional(10.5), tab.col.gamma_multiply(0.9));
                if let Some(f) = tab.frac {
                    let track = Rect::from_min_size(Pos2::new(r.left() + 6.0, r.bottom() - 6.0), Vec2::new(r.width() - 12.0, 2.0));
                    p.rect_filled(track, CornerRadius::ZERO, LINE);
                    p.rect_filled(Rect::from_min_size(track.min, Vec2::new(track.width() * f.clamp(0.0, 1.0), 2.0)), CornerRadius::ZERO, AMBER);
                }
                if resp.on_hover_text(&tab.label).clicked() {
                    pick = Some(tab.id);
                }
            }
        });
        if let Some(id) = pick {
            self.select_dev(id);
        }
        // The buttons for the recorder on screen.
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let kind = self.dev.kind.clone();
            match &kind {
                DevKind::Scout => {
                    ui.label(RichText::new("Every recorder plugged in gets its own tab.").size(12.0).color(DIM));
                }
                DevKind::HiMd(root) => {
                    let txt = self.dev.himd.as_ref().map(|d| d.status_name()).unwrap_or_else(|| format!("Drive {}", root.display()));
                    // Leave room for the buttons on the right (cut short with "…").
                    let room = (ui.available_width() - 330.0).max(80.0);
                    ui.allocate_ui_with_layout(Vec2::new(room, 18.0), Layout::left_to_right(Align::Center), |ui| {
                        ui.set_max_width(room);
                        ui.add(egui::Label::new(RichText::new(&txt).size(12.0).color(DIM)).truncate()).on_hover_text(&txt);
                    });
                }
                _ => {
                    let txt = match &self.dev.conn {
                        Conn::Connected { name, .. } => name.clone(),
                        _ => self.dev.label.clone(),
                    };
                    ui.label(RichText::new(txt).size(12.0).color(DIM));
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| match &kind {
                DevKind::Scout => {
                    if ui.add(ibtn(Icon::Disc, "Try demo disc").small()).clicked() {
                        self.open_demo();
                    }
                    if ui.add(ibtn(Icon::Search, "Look for recorders").small()).clicked() {
                        self.cmd(Cmd::Connect);
                    }
                }
                DevKind::HiMd(root) => {
                    if ui
                        .add_enabled(!self.dev.himd_busy, ibtn(Icon::Plug, "Disconnect").small())
                        .on_hover_text("End the session: the recorder finishes saving and stops its disc, ready to unplug (like \"Safely remove\" in Windows)")
                        .on_disabled_hover_text("Wait for the current transfer to finish")
                        .clicked()
                    {
                        self.himd_disconnect();
                    }
                    if ui.add(ibtn(Icon::Folder, "Open drive").small()).on_hover_text("Show the disc's drive in the file browser").clicked() {
                        crate::himd::open_in_file_browser(root);
                    }
                    if ui.add_enabled(!self.dev.himd_busy, ibtn(Icon::Refresh, "Reload disc").small()).clicked() {
                        self.reload_himd();
                    }
                }
                DevKind::Demo => {
                    if ui.add(ibtn(Icon::Close, "Close demo").small()).clicked() {
                        let id = self.dev.id;
                        self.remove_dev(id);
                    }
                    if ui.add(ibtn(Icon::Refresh, "Reload disc").small()).clicked() {
                        self.cmd(Cmd::Refresh);
                    }
                }
                DevKind::NetMd(_) => match self.dev.conn.clone() {
                    Conn::Connected { .. } => {
                        let busy = self.transferring() || self.dev.busy.is_some();
                        if ui.add_enabled(!busy, ibtn(Icon::Plug, "Disconnect").small()).on_disabled_hover_text("Wait for recording to finish").clicked() {
                            if let DevKind::NetMd(key) = &kind {
                                self.begin_farewell(farewellui::Target::NetMd(key.clone()));
                            }
                            self.cmd(Cmd::Disconnect);
                        }
                        if ui.add_enabled(!busy, ibtn(Icon::Refresh, "Reload disc").small()).clicked() {
                            self.cmd(Cmd::Refresh);
                        }
                    }
                    Conn::Searching => {
                        ui.add(egui::Spinner::new().size(14.0));
                    }
                    Conn::Disconnected => {
                        if ui.small_button("Connect").clicked() {
                            self.cmd(Cmd::Connect);
                        }
                    }
                },
            });
        });
        ui.add_space(6.0);
    }

    /// A recorder that has appeared on USB but hasn't got its tab yet (it's
    /// still reading its disc, or its drive is being set up): name and when.
    fn arriving(&self) -> Option<(String, std::time::Instant)> {
        // A Walkman resting after Disconnect stays on USB: not a new arrival.
        if self.himd_farewell() {
            return None;
        }
        if self.shot.is_some() {
            if let Ok(name) = std::env::var("DISC_HARBOR_PREVIEW_ARRIVING") {
                let at = std::time::Instant::now().checked_sub(std::time::Duration::from_secs(12)).unwrap_or_else(std::time::Instant::now);
                return (!name.is_empty()).then_some((name, at));
            }
        }
        self.on_usb
            .iter()
            .filter(|(_, t)| self.last_tab_added.is_none_or(|a| *t > a) && t.elapsed() < std::time::Duration::from_secs(90))
            .max_by_key(|(_, t)| *t)
            .cloned()
    }

    /// On "Find recorders": that it's watching, how long a recorder takes to
    /// show up, and a recorder on its way once it's on USB.
    fn arrival_card(&mut self, ui: &mut egui::Ui) {
        let t = ui.input(|i| i.time);
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
        let w = 460.0f32.min(ui.available_width() - 40.0).max(200.0);
        let mut wrong = self.wrong_driver.clone();
        if self.shot.is_some() {
            if let Ok(m) = std::env::var("DISC_HARBOR_PREVIEW_WRONGDRIVER") {
                wrong = Some((m, "USB\\VID_054C&PID_0185\\PREVIEW".into()));
            }
        }
        if let Some((model, id)) = wrong {
            egui::Frame::new()
                .fill(PANEL2)
                .stroke(Stroke::new(1.0, AMBER.gamma_multiply(0.7)))
                .corner_radius(CornerRadius::same(6))
                .inner_margin(Margin::symmetric(12, 10))
                .show(ui, |ui| {
                    ui.set_width(w);
                    ui.label(RichText::new(format!("{model} (Hi-MD mode) can't show up as a drive")).strong().color(AMBER));
                    ui.add_space(2.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(
                                "On this USB socket, Windows has given it the Net MD driver (WinUSB) instead of its own USB storage driver, so it never becomes a drive and its tab can't open. Press the button to put its own driver back (Windows asks for permission once), or plug it into a different USB socket.",
                            )
                            .size(12.0)
                            .color(DIM),
                        )
                        .wrap(),
                    );
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        let busy = self.restoring_driver;
                        let b = egui::Button::new(RichText::new("Put its own driver back").color(BG)).fill(AMBER);
                        if ui.add_enabled(!busy, b).clicked() {
                            crate::activity::info("Recorders", format!("Putting the USB storage driver back on {model} ({id})"));
                            self.scout_cmd(Cmd::RestoreDriver(id.clone()));
                        }
                        if busy {
                            ui.add(egui::Spinner::new());
                            ui.label(RichText::new("Choose Yes when Windows asks...").color(DIM));
                        }
                    });
                });
        } else if let Some((name, since)) = self.arriving() {
            egui::Frame::new()
                .fill(PANEL2)
                .stroke(Stroke::new(1.0, AMBER.gamma_multiply(0.5)))
                .corner_radius(CornerRadius::same(6))
                .inner_margin(Margin::symmetric(12, 8))
                .show(ui, |ui| {
                    ui.set_width(w);
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new().size(14.0).color(AMBER));
                        ui.label(RichText::new(format!("{name} is plugged in and getting ready")).strong().color(TEXT));
                        let s = since.elapsed().as_secs();
                        ui.label(RichText::new(format!("{}:{:02}", s / 60, s % 60)).monospace().color(DIM));
                    });
                    let what = if name.contains("Hi-MD") {
                        "It's reading its disc, then the computer sets it up as a drive. Its tab opens by itself, usually within 30 seconds."
                    } else {
                        "It's reading its disc. Its tab opens by itself in a moment."
                    };
                    ui.add(egui::Label::new(RichText::new(what).size(12.0).color(DIM)).wrap());
                });
        } else {
            // Centred lines, led by a slowly pulsing dot: it's watching.
            let a = 0.45 + 0.4 * (t * 2.5).sin().abs() as f32;
            let mut job = egui::text::LayoutJob::default();
            job.halign = Align::Center;
            let font = egui::FontId::proportional(12.0);
            job.append("●  ", 0.0, egui::TextFormat { font_id: font.clone(), color: GREEN.gamma_multiply(a), ..Default::default() });
            job.append(
                "Watching for recorders. After you plug one in, give it up to 30 seconds: it reads its disc before the computer can see it. There's no need to press anything.",
                0.0,
                egui::TextFormat { font_id: font, color: DIM, ..Default::default() },
            );
            ui.scope(|ui| {
                ui.set_max_width(w);
                ui.add(egui::Label::new(job).wrap());
            });
        }
    }

    fn no_recorder(&mut self, ui: &mut egui::Ui) {
        ui.add_space(40.0);
        ui.vertical_centered(|ui| {
            // The app's recorder with a disc on its way in, glowing (amber
            // while looking for recorders).
            let searching = self.dev.conn == Conn::Searching;
            let (r, _) = ui.allocate_exact_size(Vec2::new(190.0, 130.0), Sense::hover());
            let glow_col = if searching { AMBER } else { ACCENT };
            let p = ui.painter();
            glass::glow(p, r.center(), 120.0, glow_col, 60);
            for k in 0..3 {
                p.circle_stroke(r.center(), 58.0 + 16.0 * k as f32, Stroke::new(1.0, glass_rgba(255, 255, 255, 14 - 4 * k as u8)));
            }
            let logo = app_logo(ui.ctx());
            let lr = Rect::from_center_size(r.center() + Vec2::new(-18.0, 4.0), Vec2::splat(104.0));
            egui::Image::new(&logo).paint_at(ui, lr);
            let t = ui.input(|i| i.time) as f32;
            let bob = if searching { (t * 3.0).sin() * 3.0 } else { 0.0 };
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(if searching { 33 } else { 1000 }));
            let dr = Rect::from_center_size(r.center() + Vec2::new(52.0, -26.0 + bob), Vec2::splat(54.0));
            draw_disc_icon(ui.painter(), dr, glow_col);
            ui.add_space(8.0);
            let scout = self.dev.kind == DevKind::Scout;
            let heading = if self.dev.conn == Conn::Searching {
                "Looking for recorders...".to_string()
            } else if !scout {
                format!("{} isn't connected", self.dev.label)
            } else if self.recorder_count() > 0 {
                "Add another recorder".to_string()
            } else {
                "No recorder connected".to_string()
            };
            ui.label(RichText::new(heading).size(18.0).color(TEXT));
            ui.add_space(4.0);
            if !self.dev.conn_msg.is_empty() {
                let calm = self.dev.conn == Conn::Searching || self.dev.conn_msg == HIMD_RESTING || self.dev.conn_msg.starts_with("Disconnected: you can unplug");
                let col = if calm { DIM } else { AMBER };
                ui.add(egui::Label::new(RichText::new(&self.dev.conn_msg).color(col)).wrap());
            } else if scout {
                ui.add(
                    egui::Label::new(
                        RichText::new("Plug in a recorder with a disc inserted and it gets its own tab. Several recorders can record at the same time.").color(DIM),
                    )
                    .wrap(),
                );
            }
            if scout && self.dev.conn != Conn::Searching {
                ui.add_space(10.0);
                self.arrival_card(ui);
            }
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                let w = 480.0;
                ui.add_space(((ui.available_width() - w) / 2.0).max(0.0));
                let connect = if scout { "Look for recorders" } else { "Connect" };
                if ui.add(ibtn(Icon::Search, RichText::new(connect).strong()).primary()).clicked() {
                    self.cmd(Cmd::Connect);
                }
                if ui.add(ibtn(Icon::Disc, "Try demo disc")).clicked() {
                    self.open_demo();
                }
                if ui.add(ibtn(Icon::Usb, "USB devices")).on_hover_text("See every USB device Windows can see, and set up drivers").clicked() {
                    self.usb_list = crate::usbdriver::list_usb();
                    self.show_usb = true;
                }
                if ui.add(ibtn(Icon::Help, "Help")).clicked() {
                    self.show_help = true;
                }
            });
            ui.add_space(20.0);
            if let Some((name, id, known)) = self.dev.driver_needed.clone() {
                self.driver_card(ui, &name, &id, known);
                ui.add_space(14.0);
            }
            if let Some((root, why)) = self.himd_problem.clone() {
                ui.label(RichText::new(format!("Hi-MD disc in drive {}: {why}", root.display())).size(12.0).color(AMBER));
                ui.add_space(8.0);
            }
            ui.label(RichText::new("Works with Net MD recorders and decks (Sony, Sharp, Aiwa, Kenwood, Panasonic),\nincluding Hi-MD Walkmans in either mode. Each recorder plugged in gets its own tab.").size(12.0).color(DIM));
        });
    }

    /// When the recorder didn't confirm the disc's last change: say so, with a
    /// button that asks it again.
    fn himd_unfinished_card(&mut self, ui: &mut egui::Ui, root: &std::path::Path) {
        let fresh = matches!(&self.dev.himd_unfinished, Some((r, _)) if r.as_path() == root);
        if !fresh && !self.dev.himd_busy {
            let preview = self.shot.is_some() && std::env::var_os("DISC_HARBOR_PREVIEW_UNFINISHED").is_some();
            let unfinished = preview || crate::himd_write::needs_finishing(root);
            self.dev.himd_unfinished = Some((root.to_path_buf(), unfinished));
        }
        if !matches!(&self.dev.himd_unfinished, Some((r, true)) if r.as_path() == root) {
            return;
        }
        egui::Frame::new()
            .fill(PANEL2)
            .stroke(Stroke::new(1.0, AMBER.gamma_multiply(0.6)))
            .corner_radius(CornerRadius::same(6))
            .inner_margin(Margin::same(10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.add(
                    egui::Label::new(
                        RichText::new(
                            "The recorder was busy and didn't confirm the last change to this disc, so the newest tracks may not play yet. \
                             Leave it plugged in and press Finish the disc.",
                        )
                        .size(12.0)
                        .color(TEXT),
                    )
                    .wrap(),
                );
                ui.add_space(4.0);
                let busy = self.dev.himd_busy;
                if ui
                    .add_enabled(!busy, egui::Button::new(RichText::new("Finish the disc").color(BG).strong()).fill(AMBER))
                    .on_hover_text("Ask the recorder to confirm the disc as it is now (Windows asks for permission)")
                    .clicked()
                {
                    self.himd_finish();
                }
            });
        ui.add_space(6.0);
    }

    /// A Hi-MD disc (recorder in Hi-MD mode, showing up as a drive): what's on it.
    fn himd_view(&mut self, ui: &mut egui::Ui, disc: &crate::himd::HimdDisc) {
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(Vec2::splat(48.0), Sense::hover());
            draw_disc_icon(ui.painter(), r, AMBER);
            ui.add_space(6.0);
            ui.vertical(|ui| {
                ui.horizontal_wrapped(|ui| {
                    let title = if disc.title.is_empty() { "(untitled Hi-MD disc)".to_string() } else { disc.title.clone() };
                    let r = ui.add(egui::Label::new(RichText::new(title).size(20.0).strong().color(TEXT)).sense(Sense::click()));
                    if r.on_hover_text("Click to rename the disc").clicked() && !self.dev.himd_busy {
                        let start = if disc.title.trim().is_empty() { self.title_suggestion().unwrap_or_default() } else { disc.title.clone() };
                        self.rename_disc = Some(start);
                        self.focus_dialog = true;
                    }
                    tag_pill(ui, "HI-MD MODE", AMBER);
                    match disc.disc_kind() {
                        crate::himd::DiscKind::HiMd1Gb => tag_pill(ui, "1 GB HI-MD DISC", ACCENT),
                        crate::himd::DiscKind::StandardAsHiMd => tag_pill(ui, "STANDARD MD, HI-MD FORMAT", ACCENT),
                        crate::himd::DiscKind::Unknown => {}
                    }
                });
                let mut info = String::new();
                if let Some(d) = &disc.device {
                    info.push_str(&format!("{d}  ·  "));
                }
                info.push_str(&format!(
                    "Drive {}  ·  {} tracks  ·  {} of music",
                    disc.drive_name(),
                    disc.tracks.len(),
                    fmt_time(disc.total_secs())
                ));
                if let Some(free) = disc.free_bytes {
                    info.push_str(&format!("  ·  {} free", fmt_mb(free as f64)));
                }
                ui.label(RichText::new(info).color(DIM));
                self.title_suggestion_row(ui);
            });
        });
        ui.add_space(8.0);
        self.busy_strip(ui);
        if self.transfer_banner(ui) {
            ui.add_space(8.0);
        }
        self.last_session_line(ui);
        self.himd_unfinished_card(ui, &disc.root);
        // What can be done with the disc in this mode, and why it's in it: one fold-out.
        egui::CollapsingHeader::new(RichText::new("Your recorder is in Hi-MD mode: what that means").size(12.0).color(DIM))
            .id_salt("about-himd-mode")
            .show(ui, |ui| {
                let text = if !crate::himd_write::available() {
                    "Disc Harbor can show what's on this disc, but its Hi-MD writer (disc-harbor-himd) is missing from the program's folder, so it can't write to it. \
                     Download Disc Harbor again and keep all its files together."
                } else if cfg!(target_os = "windows") {
                    "Select music on the left, pick a format in the middle and press Send: \
                     Disc Harbor's Hi-MD writer encrypts and signs the tracks the way the recorder expects (based on the open-source himd-js library). \
                     Hi-MD writing is new and hasn't been tried on every recorder yet, so try it first with a disc whose music you have elsewhere."
                } else if cfg!(target_os = "linux") {
                    "Select music on the left, pick a format in the middle and press Send: \
                     Disc Harbor's Hi-MD writer encrypts and signs the tracks the way the recorder expects (based on the open-source himd-js library). \
                     Linux may ask for your password the first time, unless you added the USB permission rule when installing (run install.sh again to add it). \
                     Hi-MD writing on Linux is new, so try it first with a disc whose music you have elsewhere."
                } else if cfg!(target_os = "macos") && crate::himd_write::mac_direct_usb() {
                    "Direct USB experiment on: PCM and the ATRAC formats are offered. For those macOS asks for an administrator's password, and the disc disappears \
                     from Finder for a few seconds while Disc Harbor tries to talk to the recorder directly. On macOS 26 this doesn't work yet (macOS refuses the \
                     connection); it's here for trying on other macOS versions. \"MP3 as is\" works as usual. Turn the experiment off in Settings > Sending to disc."
                } else if cfg!(target_os = "macos") {
                    "Disc Harbor can show what's on this disc, rename it and its tracks, copy them back to the Mac, and put MP3 files on it as they are (\"MP3 as is\"). \
                     PCM and the ATRAC formats need the recorder's own signing commands, which macOS doesn't let programs send over USB at the moment, \
                     so write those from Windows or Linux. A standard MiniDisc (not formatted as Hi-MD) puts the recorder in Net MD mode, which works on a Mac too."
                } else {
                    "Disc Harbor can show what's on this disc, rename it and its tracks, and put MP3 files on it as they are (\"MP3 as is\"). \
                     PCM and the ATRAC formats are signed with the recorder's own commands, which Disc Harbor sends on Windows and Linux, so those need one of those for now. \
                     A standard MiniDisc (not formatted as Hi-MD) puts the recorder in Net MD mode, which works everywhere."
                };
                ui.add(egui::Label::new(RichText::new(text).size(12.0).color(TEXT)).wrap());
                ui.add(
                    egui::Label::new(
                        RichText::new("When you've finished, press Disconnect (top right) so the recorder stops its disc and can be unplugged.").size(12.0).color(TEXT),
                    )
                    .wrap(),
                );
                ui.add_space(6.0);
                ui.label(RichText::new("Why is this disc in Hi-MD mode?").size(12.0).strong().color(TEXT));
                let size = disc.total_bytes.map(|t| format!(" ({} in Hi-MD format)", fmt_mb(t as f64))).unwrap_or_default();
                let kind = match disc.disc_kind() {
                    crate::himd::DiscKind::HiMd1Gb => format!(
                        "This is a 1 GB Hi-MD disc{size}. These discs only work in Hi-MD mode, so the recorder always connects in Hi-MD mode with one in it."
                    ),
                    crate::himd::DiscKind::StandardAsHiMd => format!(
                        "This is a standard MiniDisc{size} that has been formatted as Hi-MD (a Hi-MD recorder formats a blank standard disc this way when its \"Disc Mode\" menu setting is Hi-MD). \
                         To use it as a normal MiniDisc instead - SP, LP2 or LP4, playable in any MiniDisc player - set the recorder's Disc Mode to MD and format (erase) the disc on the recorder; see its manual. \
                         It then connects in Net MD mode."
                    ),
                    crate::himd::DiscKind::Unknown => "Disc Harbor couldn't tell the disc's size.".to_string(),
                };
                ui.add(
                    egui::Label::new(
                        RichText::new(format!(
                            "{kind}\n\nDisc Harbor doesn't choose the mode: the recorder decides when a disc goes in and shows up on USB either as a Net MD device \
                             (standard discs in MD format) or as a Hi-MD drive (1 GB Hi-MD discs, and standard discs formatted as Hi-MD)."
                        ))
                        .size(12.0)
                        .color(TEXT),
                    )
                    .wrap(),
                );
            });
        ui.add_space(6.0);
        self.himd_actions(ui, disc);
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let busy = self.dev.himd_busy;
            if ui.add_enabled(!busy, ibtn(Icon::Rename, "Rename disc")).clicked() {
                let start = if disc.title.trim().is_empty() { self.title_suggestion().unwrap_or_default() } else { disc.title.clone() };
                self.rename_disc = Some(start);
                self.focus_dialog = true;
            }
            ui.separator();
            if ui.add(ibtn(Icon::Disc, "Make an SP disc...")).on_hover_text("How to record SP, LP2 or LP4 for any MiniDisc player").clicked() {
                self.show_sp_help = true;
            }
            if ui
                .add(ibtn(Icon::Search, "Look for a Net MD recorder"))
                .on_hover_text("For a standard (non-Hi-MD) disc: the recorder then switches to Net MD mode")
                .clicked()
            {
                self.scout_cmd(Cmd::Connect);
            }
        });
        ui.add_space(6.0);
        let cols = [0.06, 0.31, 0.19, 0.19, 0.1, 0.15];
        header_row(ui, &["#", "Title", "Artist", "Album", "Time", "Format"], &cols);
        let session = self.session_rows();
        let mut cancel_track: Option<u64> = None;
        if disc.tracks.is_empty() && !session.is_empty() {
            egui::ScrollArea::vertical().id_salt("himd").auto_shrink([false, false]).show(ui, |ui| {
                cancel_track = session_section(ui, &session, 0, &cols, 3);
            });
            if let Some(id) = cancel_track {
                self.cancel_job(id);
            }
            return;
        }
        if disc.tracks.is_empty() {
            ui.add_space(30.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new("No music on this Hi-MD disc").size(15.0).color(TEXT));
            });
            return;
        }
        let n = disc.tracks.len() as u16;
        self.dev.disc_sel.retain(|i| *i < n);
        let busy = self.dev.himd_busy || self.transferring();
        let mods = ui.input(|i| i.modifiers);
        let mut clicked = None;
        egui::ScrollArea::vertical().id_salt("himd").auto_shrink([false, false]).show(ui, |ui| {
            let mut last_group: Option<usize> = None;
            for (i, t) in disc.tracks.iter().enumerate() {
                // A group's name above its first track.
                let group = disc.groups.iter().position(|g| (g.first..=g.last).contains(&i));
                if group != last_group {
                    if let Some(g) = group {
                        let name = &disc.groups[g].title;
                        ui.add_space(2.0);
                        ui.label(RichText::new(if name.is_empty() { "(unnamed group)" } else { name }).size(12.0).strong().color(AMBER));
                    }
                    last_group = group;
                }
                let or_dash = |s: &str| if s.is_empty() { "-".to_string() } else { s.to_string() };
                let cells = [
                    format!("{:02}", i + 1),
                    if t.title.is_empty() { "(no title)".into() } else { t.title.clone() },
                    or_dash(&t.artist),
                    or_dash(&t.album),
                    fmt_time(t.secs),
                    t.format(),
                ];
                let r = table_row(ui, &cells, &cols, self.dev.disc_sel.contains(&(i as u16)), i % 2 == 1, None, 1);
                if r.clicked() {
                    clicked = Some(i as u16);
                }
                if r.double_clicked() && !busy {
                    self.rename_track = Some((i as u16, t.title.clone()));
                    self.focus_dialog = true;
                }
                r.context_menu(|ui| {
                    if ui.add_enabled(!busy, ibtn(Icon::Rename, "Rename...")).clicked() {
                        self.rename_track = Some((i as u16, t.title.clone()));
                        self.focus_dialog = true;
                        ui.close();
                    }
                    if ui.add_enabled(!busy, ibtn(Icon::Save, "Save to PC...")).clicked() {
                        self.himd_pick_save_folder(vec![i as u16]);
                        ui.close();
                    }
                    if ui.add_enabled(!busy, ibtn(Icon::Delete, "Delete")).clicked() {
                        self.confirm = Some(Confirm::Delete(vec![i as u16]));
                        ui.close();
                    }
                });
                let mut tip = String::new();
                if let Some(d) = &t.date {
                    tip.push_str(&format!("Recorded {d}\n"));
                }
                tip.push_str(&format!("{} kbps", t.kbps));
                if t.protected {
                    tip.push_str(" - encrypted on the disc");
                }
                r.on_hover_text(tip);
            }
            cancel_track = session_section(ui, &session, disc.tracks.len(), &cols, 3);
        });
        if let Some(id) = cancel_track {
            self.cancel_job(id);
        }
        if let Some(i) = clicked {
            self.select_disc_track(i, mods);
        }
        let no_dialog = self.rename_track.is_none() && self.rename_disc.is_none() && self.group_name.is_none() && self.confirm.is_none();
        if no_dialog && !busy && !ui.ctx().egui_wants_keyboard_input() {
            if ui.input(|i| i.key_pressed(Key::Delete)) && !self.dev.disc_sel.is_empty() {
                self.confirm = Some(Confirm::Delete(self.dev.disc_sel.iter().copied().collect()));
            }
            if ui.input(|i| i.key_pressed(Key::F2)) && self.dev.disc_sel.len() == 1 {
                let i = *self.dev.disc_sel.iter().next().unwrap();
                self.rename_track = Some((i, disc.tracks[i as usize].title.clone()));
                self.focus_dialog = true;
            }
        }
    }

    /// A click on a track in the disc's list: select it (Ctrl adds or takes
    /// away one, Shift a run from the last one clicked).
    fn select_disc_track(&mut self, i: u16, mods: egui::Modifiers) {
        if mods.shift {
            if let Some(a) = self.dev.disc_anchor {
                let (lo, hi) = if a < i { (a, i) } else { (i, a) };
                if !mods.command {
                    self.dev.disc_sel.clear();
                }
                self.dev.disc_sel.extend(lo..=hi);
                return;
            }
        }
        if mods.command {
            if !self.dev.disc_sel.remove(&i) {
                self.dev.disc_sel.insert(i);
            }
        } else {
            self.dev.disc_sel = [i].into();
        }
        self.dev.disc_anchor = Some(i);
    }

    /// Ask where to save Hi-MD tracks, then copy them there.
    fn himd_pick_save_folder(&mut self, tracks: Vec<u16>) {
        let start = self.settings.save_folder.clone().or_else(dirs::audio_dir);
        let mut dlg = rfd::FileDialog::new().set_title(if tracks.len() == 1 { "Save the track in..." } else { "Save the tracks in..." });
        if let Some(s) = start {
            dlg = dlg.set_directory(s);
        }
        if let Some(dir) = dlg.pick_folder() {
            self.settings.save_folder = Some(dir.clone());
            self.settings.save();
            self.himd_save(tracks, dir);
        }
    }

    /// The Hi-MD disc's track tools, the same as for a Net MD disc.
    fn himd_actions(&mut self, ui: &mut egui::Ui, disc: &crate::himd::HimdDisc) {
        let sel: Vec<u16> = self.dev.disc_sel.iter().copied().filter(|i| (*i as usize) < disc.tracks.len()).collect();
        let n = disc.tracks.len() as u16;
        let busy = self.dev.himd_busy || self.transferring();
        let writer = crate::himd_write::available();
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let one = sel.len() == 1;
            let edit = !busy && writer;
            if ui.add_enabled(one && edit, ibtn(Icon::Rename, "Rename").small()).on_hover_text("Rename the selected track (F2)").clicked() {
                let i = sel[0];
                self.rename_track = Some((i, disc.tracks[i as usize].title.clone()));
                self.focus_dialog = true;
            }
            if ui
                .add_enabled(n > 0 && edit, ibtn(Icon::Magic, "Name from album...").small())
                .on_hover_text("Say which album is on the disc: its track names are looked up on MusicBrainz, checked against the track lengths, and can be corrected before they're written")
                .clicked()
            {
                self.open_album_namer();
            }
            if ui.add_enabled(one && edit && sel[0] > 0, IconButton::bare(Icon::Up).small()).on_hover_text("Move the selected track up").clicked() {
                self.himd_move(sel[0], sel[0] - 1);
            }
            if ui.add_enabled(one && edit && sel[0] + 1 < n, IconButton::bare(Icon::Down).small()).on_hover_text("Move the selected track down").clicked() {
                self.himd_move(sel[0], sel[0] + 1);
            }
            if ui
                .add_enabled(!sel.is_empty() && edit, ibtn(Icon::Delete, "Delete").small().color(if sel.is_empty() { DIM } else { RED }))
                .on_hover_text("Delete the selected tracks from the disc (Del)")
                .clicked()
            {
                self.confirm = Some(Confirm::Delete(sel.clone()));
            }
            ui.separator();
            let contiguous = !sel.is_empty() && sel.windows(2).all(|w| w[1] == w[0] + 1);
            if ui.add_enabled(contiguous && edit, ibtn(Icon::Group, "Make group").small()).on_hover_text("Put the selected tracks (next to each other) into a named group").clicked() {
                self.group_name = Some((sel.clone(), String::new()));
                self.focus_dialog = true;
            }
            let in_group = sel.iter().any(|i| disc.group_of(*i as usize).is_some());
            if ui.add_enabled(in_group && edit, ibtn(Icon::Ungroup, "Ungroup").small()).on_hover_text("Take the selected tracks' groups away (the tracks stay)").clicked() {
                let groups: Vec<crate::himd::HimdGroup> = disc.groups.iter().filter(|g| !sel.iter().any(|t| (g.first..=g.last).contains(&(*t as usize)))).cloned().collect();
                let k = disc.groups.len() - groups.len();
                self.himd_set_groups(groups, format!("Removed {k} group{}", if k == 1 { "" } else { "s" }));
            }
            ui.separator();
            if ui
                .add_enabled(!sel.is_empty() && edit, ibtn(Icon::Save, "Save to PC").small())
                .on_hover_text("Copy the selected tracks to this computer: PCM as WAV, LP2/LP4 as ATRAC3 WAV, ATRAC3plus as OMA, MP3 as it is")
                .clicked()
            {
                self.himd_pick_save_folder(sel.clone());
            }
            self.jcard_button(ui, n > 0);
            if ui
                .add_enabled(!busy && cfg!(target_os = "windows") && writer, ibtn(Icon::Erase, "Erase disc").small().color(RED))
                .on_hover_text("Erase every track on this Hi-MD disc (other files stored on it are kept)")
                .clicked()
            {
                self.confirm = Some(Confirm::EraseDisc);
            }
        });
    }

    /// The tracks of the recording session on screen, in order (cancelled and
    /// failed ones left out). Empty when nothing is being recorded.
    fn session_rows(&self) -> Vec<SessionRow> {
        if !self.transferring() {
            return Vec::new();
        }
        let start = self.dev.batch_start.min(self.queue.len());
        self.queue[start..]
            .iter()
            .filter(|q| q.dev == self.dev.id)
            .map(|q| SessionRow {
                id: q.job.id,
                title: q.job.title.clone(),
                secs: q.job.secs,
                mode: q.label.unwrap_or(q.job.mode.short()),
                state: q.state.clone(),
                himd: q.label.is_some(),
            })
            .collect()
    }

    /// After a recording session: one line saying how it went (the tracks
    /// themselves are now in the disc's list), with any problems on hover.
    fn last_session_line(&mut self, ui: &mut egui::Ui) {
        if self.transferring() {
            return;
        }
        let start = self.dev.batch_start.min(self.queue.len());
        let me = self.dev.id;
        let batch: Vec<&QueueItem> = self.queue[start..].iter().filter(|q| q.dev == me).collect();
        if batch.is_empty() {
            return;
        }
        let done = batch.iter().filter(|q| q.state == JobState::Done).count();
        let failed: Vec<String> = batch.iter().filter_map(|q| if let JobState::Failed(e) = &q.state { Some(format!("{}: {e}", q.job.title)) } else { None }).collect();
        let cancelled = batch.iter().filter(|q| q.state == JobState::Cancelled).count();
        let mut parts = vec![format!("{done} recorded")];
        if !failed.is_empty() {
            parts.push(format!("{} failed", failed.len()));
        }
        if cancelled > 0 {
            parts.push(format!("{cancelled} cancelled"));
        }
        let mut dismiss = false;
        ui.horizontal(|ui| {
            let col = if failed.is_empty() { GREEN } else { RED };
            let r = ui.label(RichText::new(format!("Last recording session: {}", parts.join(" · "))).size(12.0).color(col));
            if !failed.is_empty() {
                r.on_hover_text(failed.join("\n"));
            }
            if ui.small_button("Dismiss").clicked() {
                dismiss = true;
            }
        });
        if dismiss {
            self.dev.batch_start = self.queue.len();
        }
    }

    /// Something the recorder on screen is busy with, other than recording
    /// (saving a track to the computer, erasing...).
    fn busy_strip(&mut self, ui: &mut egui::Ui) {
        if self.transferring() {
            return;
        }
        let Some(b) = self.dev.busy.clone() else { return };
        ui.horizontal(|ui| {
            ui.add(egui::Spinner::new().size(13.0));
            ui.label(RichText::new(b).size(12.0).color(AMBER));
            if let Some(p) = self.dev.save_progress {
                ui.add(egui::ProgressBar::new(p).desired_width(160.0).show_percentage());
            }
        });
        ui.add_space(4.0);
    }

    /// Shown when a recorder is plugged in but Windows has no driver for it.
    fn driver_card(&mut self, ui: &mut egui::Ui, name: &str, id: &str, known: bool) {
        egui::Frame::new()
            .fill(PANEL2)
            .stroke(Stroke::new(1.0, AMBER.gamma_multiply(0.6)))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::same(14))
            .show(ui, |ui| {
                ui.set_max_width(460.0);
                ui.vertical(|ui| {
                    let head = if known { format!("{name} found - needs a USB driver") } else { format!("{name} found") };
                    ui.label(RichText::new(head).size(15.0).strong().color(AMBER));
                    ui.add_space(4.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(
                                "Windows shows it as \"Unknown device\" because the old Sony driver isn't installed. \
                                 Disc Harbor can attach WinUSB, the generic USB driver built into Windows. \
                                 It's a one-time step: Windows will ask for permission, choose Yes.",
                            )
                            .size(12.0)
                            .color(TEXT),
                        )
                        .wrap(),
                    );
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        let label = if self.installing_driver() { "Setting up..." } else { "Set up USB driver" };
                        let btn = egui::Button::new(RichText::new(label).color(BG).strong()).fill(AMBER).min_size(Vec2::new(160.0, 30.0));
                        if ui.add_enabled(!self.installing_driver(), btn).clicked() {
                            self.scout_cmd(Cmd::InstallDriver(id.to_string()));
                        }
                        if self.installing_driver() {
                            ui.add(egui::Spinner::new());
                        }
                    });
                    ui.add_space(6.0);
                    egui::CollapsingHeader::new(RichText::new("Or do it by hand in Device Manager").size(12.0).color(DIM))
                        .id_salt("manual-driver")
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(
                                    "1. Find \"Unknown device\" under Other devices.\n\
                                     2. Right-click it > Update driver > Browse my computer for drivers.\n\
                                     3. Let me pick from a list of available drivers on my computer.\n\
                                     4. Choose \"Universal Serial Bus devices\" > Next.\n\
                                     5. Pick \"WinUsb Device\" on both sides > Next > Yes.\n\
                                     6. Come back here: it connects by itself.",
                                )
                                .size(12.0)
                                .color(TEXT),
                            );
                            if ui.button("Open Device Manager").clicked() {
                                crate::usbdriver::open_device_manager();
                            }
                        });
                });
            });
    }

    /// While recording: an animated banner with what's being written and a
    /// Cancel all button. Returns whether it was shown.
    fn transfer_banner(&mut self, ui: &mut egui::Ui) -> bool {
        if !self.transferring() {
            return false;
        }
        let t = ui.input(|i| i.time) as f32;
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
        let start = self.dev.batch_start.min(self.queue.len());
        let me = self.dev.id;
        let batch: Vec<&QueueItem> = self.queue[start..].iter().filter(|q| q.dev == me).collect();
        let total = batch.len();
        // The track being worked on (Hi-MD tracks that are written, or still
        // waiting their turn, don't count).
        let current = batch.iter().position(|q| match &q.state {
            JobState::Stage(s, _) => s != HIMD_QUEUED && s != HIMD_WRITTEN,
            JobState::Cancelling(_) => true,
            _ => false,
        });
        // Progress weighted by length, and the time left at the pace so far.
        let weight = |q: &QueueItem| q.job.secs.max(1.0);
        let total_w: f64 = batch.iter().map(|q| weight(q)).sum();
        let done_w: f64 = batch.iter().map(|q| weight(q) * q.state.fraction() as f64).sum();
        let overall = if total_w > 0.0 { (done_w / total_w) as f32 } else { 0.0 };
        let elapsed = self.dev.batch_t0.map(|t0| t0.elapsed().as_secs_f64()).unwrap_or(0.0);
        let eta = (elapsed > 20.0 && overall > 0.02).then(|| elapsed * (total_w - done_w) / done_w.max(1e-6));
        let eta_text = match eta {
            None => "working out the time left".to_string(),
            Some(s) => format!("{} left · {} so far", fmt_span(s), fmt_span(elapsed)),
        };
        let waiting = batch.iter().filter(|q| q.state == JobState::Waiting || matches!(&q.state, JobState::Stage(s, _) if s == HIMD_QUEUED)).count();
        let all_written = total > 0 && batch.iter().all(|q| !matches!(&q.state, JobState::Waiting) && !matches!(&q.state, JobState::Stage(s, _) if s == HIMD_QUEUED));
        let (line, stage) = match current.map(|i| (i, &batch[i])) {
            Some((i, q)) => (
                format!("Track {} of {}  ·  {}", i + 1, total, q.job.title),
                match &q.state {
                    JobState::Stage(s, f) => format!("{s} {:.0}%", f * 100.0),
                    _ => "Cancelling...".to_string(),
                },
            ),
            None if all_written && self.himd_active() => ("Finishing the disc".to_string(), "The recorder is saving the music onto the disc, then signing it. This can take half a minute.".to_string()),
            None if total > 0 => (format!("{total} track(s) queued"), "Getting ready".to_string()),
            None => ("Working on the disc".to_string(), String::new()),
        };
        let heading = if self.himd_active() { "WRITING TO THE HI-MD DISC" } else { "RECORDING TO DISC" };
        let mut cancel_all = false;
        egui::Frame::new()
            .fill(Color32::from_rgb(0x2a, 0x24, 0x1a))
            .stroke(Stroke::new(1.0, AMBER.gamma_multiply(0.55 + 0.25 * (t * 3.0).sin())))
            .corner_radius(CornerRadius::same(6))
            .inner_margin(Margin::same(10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(52.0), Sense::hover());
                    draw_spinning_disc(ui.painter(), r, t * 2.4, t);
                    ui.add_space(8.0);
                    // The button goes on the right first so the text never runs under it.
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let any = self.queue.iter().any(|q| q.dev == me && matches!(q.state, JobState::Waiting | JobState::Stage(..)));
                        if ui
                            .add_enabled(any, egui::Button::new(RichText::new("Cancel all").color(if any { RED } else { DIM })).min_size(Vec2::new(90.0, 28.0)))
                            .on_hover_text("Stop the track being recorded to this recorder and drop every track still waiting for it.\nSingle tracks can be cancelled with the x in the list below.")
                            .clicked()
                        {
                            cancel_all = true;
                        }
                        ui.add_space(8.0);
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            // Blinking record light.
                            let (dot, _) = ui.allocate_exact_size(Vec2::splat(12.0), Sense::hover());
                            let on = 0.35 + 0.65 * (0.5 + 0.5 * (t * 5.0).sin());
                            ui.painter().circle_filled(dot.center(), 4.5, RED.gamma_multiply(on));
                            ui.label(RichText::new(heading).size(12.0).strong().color(AMBER));
                            if waiting > 0 {
                                ui.label(RichText::new(format!("·  {waiting} waiting")).size(12.0).color(DIM));
                            }
                        });
                        ui.add(egui::Label::new(RichText::new(&line).size(14.0).color(TEXT)).truncate());
                        ui.horizontal(|ui| {
                            let w = (ui.available_width() - 110.0).max(120.0);
                            let (r, _) = ui.allocate_exact_size(Vec2::new(w, 10.0), Sense::hover());
                            draw_moving_bar(ui.painter(), r, overall, t);
                            ui.label(RichText::new(format!("{:.0}% overall", overall * 100.0)).size(11.0).color(DIM));
                        });
                        ui.label(RichText::new(&eta_text).size(12.0).color(TEXT)).on_hover_text("Estimated from how fast this session has gone so far");
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(stage).size(11.0).color(AMBER.gamma_multiply(0.85)));
                            ui.add(egui::Label::new(RichText::new("·  Playback and disc editing are paused until recording finishes").size(11.0).color(DIM)).truncate());
                        });
                    });
                    });
                });
            });
        if cancel_all {
            self.cancel_all(Some(me));
        }
        true
    }

    fn disc_header(&mut self, ui: &mut egui::Ui, disc: &DiscInfo) {
        let rec = self.transferring();
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(Vec2::splat(48.0), Sense::hover());
            draw_disc_icon(ui.painter(), r, ACCENT);
            ui.add_space(6.0);
            ui.vertical(|ui| {
                let title = if disc.title.is_empty() { "(untitled disc)".to_string() } else { disc.title.clone() };
                let r = ui.add(egui::Label::new(RichText::new(title).size(20.0).strong().color(TEXT)).sense(Sense::click()));
                if r.on_hover_text(if rec { "The disc can be renamed when recording has finished" } else { "Click to rename the disc" }).clicked() && !rec {
                    let start = if disc.title.trim().is_empty() { self.title_suggestion().unwrap_or_default() } else { disc.title.clone() };
                    self.rename_disc = Some(start);
                    self.focus_dialog = true;
                }
                let mut info = format!("{} tracks  ·  {} used", disc.tracks.len(), fmt_time(disc.used_secs));
                if !disc.groups.is_empty() {
                    info.push_str(&format!("  ·  {} groups", disc.groups.len()));
                }
                if disc.write_protected {
                    info.push_str("  ·  write-protected");
                }
                ui.label(RichText::new(info).color(DIM));
                self.title_suggestion_row(ui);
            });
        });
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let st = match self.dev.play.0 {
                PlayState::Playing => "Playing",
                PlayState::Paused => "Paused",
                PlayState::Seeking => "Seeking",
                PlayState::NoDisc => "No disc",
                PlayState::Reading => "Reading",
                PlayState::Stopped => "Stopped",
                PlayState::Unknown => "",
            };
            egui::Frame::new().fill(PANEL2).corner_radius(CornerRadius::same(4)).inner_margin(Margin::symmetric(10, 5)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.add(egui::Label::new(RichText::new(format!("{:02}", self.dev.play.1 + 1)).monospace().size(15.0).color(ACCENT)).extend());
                    ui.add(egui::Label::new(RichText::new(&self.dev.play.2).monospace().size(15.0).color(ACCENT)).extend());
                    ui.add_sized([56.0, 18.0], egui::Label::new(RichText::new(st).size(11.0).color(DIM)));
                });
            });
            ui.add_space(4.0);
            // Transport controls, drawn as shapes so they look the same everywhere.
            // While recording they are greyed out: the recorder can't play and record at once.
            let icon = |ui: &mut egui::Ui, kind: Glyph, tip: &str| -> bool {
                let (r, resp) = ui.allocate_exact_size(Vec2::new(36.0, 30.0), if rec { Sense::hover() } else { Sense::click() });
                let bg = if resp.hovered() && !rec { glass::GLASS_BUTTON_HOT } else { PANEL2 };
                ui.painter().rect_filled(r, CornerRadius::same(4), if rec { PANEL2.gamma_multiply(0.6) } else { bg });
                draw_glyph(ui.painter(), r.center(), kind, if rec { DIM.gamma_multiply(0.45) } else { TEXT });
                if rec {
                    resp.on_hover_text("Not available while recording");
                    return false;
                }
                resp.on_hover_text(tip).clicked()
            };
            if icon(ui, Glyph::Prev, "Previous track") {
                self.cmd(Cmd::Prev);
            }
            let playing = self.dev.play.0 == PlayState::Playing;
            if icon(ui, if playing { Glyph::Pause } else { Glyph::Play }, if playing { "Pause" } else { "Play" }) {
                self.cmd(if playing { Cmd::Pause } else { Cmd::Play });
            }
            if icon(ui, Glyph::Stop, "Stop") {
                self.cmd(Cmd::Stop);
            }
            if icon(ui, Glyph::Next, "Next track") {
                self.cmd(Cmd::Next);
            }
            ui.add_space(6.0);
            if icon(ui, Glyph::Eject, "Eject the disc") {
                self.cmd(Cmd::Eject);
            }
            if let Some(t) = disc.tracks.get(self.dev.play.1 as usize) {
                if matches!(self.dev.play.0, PlayState::Playing | PlayState::Paused) {
                    ui.add_space(6.0);
                    ui.add(egui::Label::new(RichText::new(&t.title).color(GREEN)).truncate());
                }
            }
        });
    }

    fn disc_actions(&mut self, ui: &mut egui::Ui, disc: &DiscInfo) {
        let sel: Vec<u16> = self.dev.disc_sel.iter().copied().collect();
        let n = disc.tracks.len() as u16;
        let busy = self.dev.busy.is_some() || self.transferring();
        let can_save = matches!(self.dev.conn, Conn::Connected { can_save: true, .. });
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let one = sel.len() == 1;
            if ui.add_enabled(one && !busy, ibtn(Icon::Rename, "Rename").small()).on_hover_text("Rename the selected track (F2)").clicked() {
                let i = sel[0];
                self.rename_track = Some((i, disc.tracks[i as usize].title.clone()));
                self.focus_dialog = true;
            }
            if ui
                .add_enabled(n > 0 && !busy, ibtn(Icon::Magic, "Name from album...").small())
                .on_hover_text("Say which album is on the disc: its track names are looked up on MusicBrainz, checked against the track lengths, and can be corrected before they're written")
                .clicked()
            {
                self.open_album_namer();
            }
            if ui.add_enabled(one && !busy && sel[0] > 0, IconButton::bare(Icon::Up).small()).on_hover_text("Move the selected track up").clicked() {
                self.cmd(Cmd::Move(sel[0], sel[0] - 1));
                self.dev.disc_sel = [sel[0] - 1].into();
            }
            if ui.add_enabled(one && !busy && sel[0] + 1 < n, IconButton::bare(Icon::Down).small()).on_hover_text("Move the selected track down").clicked() {
                self.cmd(Cmd::Move(sel[0], sel[0] + 1));
                self.dev.disc_sel = [sel[0] + 1].into();
            }
            if ui.add_enabled(!sel.is_empty() && !busy, ibtn(Icon::Delete, "Delete").small().color(if sel.is_empty() { DIM } else { RED }))
                .on_hover_text("Delete the selected tracks from the disc (Del)")
                .clicked()
            {
                self.confirm = Some(Confirm::Delete(sel.clone()));
            }
            ui.separator();
            let contiguous = !sel.is_empty() && sel.windows(2).all(|w| w[1] == w[0] + 1);
            if ui.add_enabled(contiguous && !busy, ibtn(Icon::Group, "Make group").small()).on_hover_text("Put the selected tracks (next to each other) into a named group").clicked() {
                self.group_name = Some((sel.clone(), String::new()));
                self.focus_dialog = true;
            }
            let in_group = sel.iter().any(|i| disc.group_of(*i).is_some());
            if ui.add_enabled(in_group && !busy, ibtn(Icon::Ungroup, "Ungroup").small()).clicked() {
                let groups: Vec<DiscGroup> = disc
                    .groups
                    .iter()
                    .filter(|g| !g.tracks.iter().any(|t| sel.contains(t)))
                    .cloned()
                    .collect();
                self.cmd(Cmd::SetGroups(groups));
            }
            ui.separator();
            if ui
                .add_enabled(one && !busy && can_save, ibtn(Icon::Save, "Save to PC").small())
                .on_hover_text("Copy the track back to this computer")
                .on_disabled_hover_text("Copying tracks back to the computer only works with the Sony MZ-RH1")
                .clicked()
            {
                let start = self.settings.save_folder.clone().or_else(dirs::audio_dir);
                let mut dlg = rfd::FileDialog::new().set_title("Save the track in...");
                if let Some(s) = start {
                    dlg = dlg.set_directory(s);
                }
                if let Some(dir) = dlg.pick_folder() {
                    self.settings.save_folder = Some(dir.clone());
                    self.settings.save();
                    self.cmd(Cmd::SaveToPc(sel[0], dir));
                }
            }
            self.jcard_button(ui, n > 0);
            if ui.add_enabled(!busy && n > 0, ibtn(Icon::Erase, "Erase disc").small().color(RED)).clicked() {
                self.confirm = Some(Confirm::EraseDisc);
            }
        });
    }

    fn disc_table(&mut self, ui: &mut egui::Ui, disc: &DiscInfo) {
        let cols = [0.07, 0.49, 0.2, 0.12, 0.12];
        header_row(ui, &["#", "Title", "Group", "Time", "Mode"], &cols);
        let session = self.session_rows();
        let mut cancel_track: Option<u64> = None;
        if disc.tracks.is_empty() && !session.is_empty() {
            // Nothing on the disc yet: just the tracks being recorded.
            egui::ScrollArea::vertical().id_salt("disc").auto_shrink([false, false]).show(ui, |ui| {
                cancel_track = session_section(ui, &session, 0, &cols, 2);
            });
            if let Some(id) = cancel_track {
                self.cancel_job(id);
            }
            return;
        }
        if disc.tracks.is_empty() {
            ui.add_space(30.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new("This disc is empty").size(15.0).color(TEXT));
                ui.label(RichText::new("Select music on the left and press Send to record it here.").color(DIM));
            });
            return;
        }
        let mods = ui.input(|i| i.modifiers);
        let mut clicked = None;
        let mut dbl = None;
        let playing_track = if matches!(self.dev.play.0, PlayState::Playing | PlayState::Paused) { Some(self.dev.play.1) } else { None };
        let rec = self.transferring();
        egui::ScrollArea::vertical().id_salt("disc").auto_shrink([false, false]).show(ui, |ui| {
            let mut last_group: Option<String> = None;
            for (i, t) in disc.tracks.iter().enumerate() {
                let i = i as u16;
                let group = disc.group_of(i).map(|g| g.title.clone());
                if group != last_group {
                    if let Some(g) = &group {
                        ui.add_space(2.0);
                        ui.label(RichText::new(format!("{g}")).size(12.0).strong().color(AMBER));
                    }
                    last_group = group.clone();
                }
                let mode = if t.stereo { t.mode.to_string() } else { format!("{} mono", t.mode) };
                let cells = [
                    format!("{:02}", i + 1),
                    if t.title.is_empty() { "(no title)".into() } else { t.title.clone() },
                    group.unwrap_or_default(),
                    fmt_time(t.secs),
                    if t.protected { format!("{mode} (locked)") } else { mode },
                ];
                let accent = if playing_track == Some(i) { Some(GREEN) } else { None };
                let r = table_row(ui, &cells, &cols, self.dev.disc_sel.contains(&i), i % 2 == 1, accent, 1);
                if r.clicked() {
                    clicked = Some(i);
                }
                if r.double_clicked() {
                    dbl = Some(i);
                }
                r.context_menu(|ui| {
                    if rec {
                        ui.label(RichText::new("Not available while recording").size(12.0).color(DIM));
                    }
                    if ui.add_enabled(!rec, egui::Button::new("Play from here")).clicked() {
                        self.cmd(Cmd::GoTo(i));
                        ui.close();
                    }
                    if ui.add_enabled(!rec, ibtn(Icon::Rename, "Rename...")).clicked() {
                        self.rename_track = Some((i, t.title.clone()));
                        self.focus_dialog = true;
                        ui.close();
                    }
                    if ui.add_enabled(!rec, ibtn(Icon::Delete, "Delete")).clicked() {
                        self.confirm = Some(Confirm::Delete(vec![i]));
                        ui.close();
                    }
                });
            }
            cancel_track = session_section(ui, &session, disc.tracks.len(), &cols, 2);
        });
        if let Some(id) = cancel_track {
            self.cancel_job(id);
        }
        if let Some(i) = clicked {
            if mods.shift {
                if let Some(a) = self.dev.disc_anchor {
                    let (lo, hi) = if a < i { (a, i) } else { (i, a) };
                    if !mods.command {
                        self.dev.disc_sel.clear();
                    }
                    self.dev.disc_sel.extend(lo..=hi);
                }
            } else if mods.command {
                if !self.dev.disc_sel.remove(&i) {
                    self.dev.disc_sel.insert(i);
                }
                self.dev.disc_anchor = Some(i);
            } else {
                self.dev.disc_sel = [i].into();
                self.dev.disc_anchor = Some(i);
            }
        }
        if let Some(i) = dbl.filter(|_| !rec) {
            self.rename_track = Some((i, disc.tracks[i as usize].title.clone()));
            self.focus_dialog = true;
        }
        let no_dialog = self.rename_track.is_none() && self.rename_disc.is_none() && self.group_name.is_none() && self.confirm.is_none();
        if no_dialog && !rec && !ui.ctx().egui_wants_keyboard_input() {
            if ui.input(|i| i.key_pressed(Key::Delete)) && !self.dev.disc_sel.is_empty() {
                self.confirm = Some(Confirm::Delete(self.dev.disc_sel.iter().copied().collect()));
            }
            if ui.input(|i| i.key_pressed(Key::F2)) && self.dev.disc_sel.len() == 1 {
                let i = *self.dev.disc_sel.iter().next().unwrap();
                self.rename_track = Some((i, disc.tracks[i as usize].title.clone()));
                self.focus_dialog = true;
            }
        }
    }

    /// Every USB device Windows can see, with its driver state.
    fn usb_window(&mut self, ctx: &egui::Context) {
        if !self.show_usb {
            return;
        }
        let mut open = true;
        let mut refresh = false;
        let shown = egui::Window::new("USB devices").open(&mut open).collapsible(false).default_width(720.0).show(ctx, |ui| {
            ui.label(RichText::new(
                "Everything plugged in over USB, as Windows sees it. A MiniDisc recorder without a driver shows as \"Unknown device\" \
                 with problem code 28. Unplug and replug the recorder to see which line it is.",
            ).size(12.0).color(DIM));
            ui.horizontal(|ui| {
                if ui.button("Refresh").clicked() {
                    refresh = true;
                }
                if ui.button("Copy list").on_hover_text("Copy this list, to paste into a message").clicked() {
                    let text: String = self
                        .usb_list
                        .iter()
                        .map(|e| format!("{} | {} | driver: {} | problem: {} | {}\n", e.name, e.ids(), e.service.as_deref().unwrap_or("none"), e.problem, e.instance_id))
                        .collect();
                    ui.ctx().copy_text(text);
                }
                if self.installing_driver() {
                    ui.add(egui::Spinner::new());
                    ui.label(RichText::new("Setting up a driver - choose Yes when Windows asks").color(AMBER));
                }
            });
            ui.add_space(4.0);
            let cols = [0.36, 0.12, 0.16, 0.14, 0.22];
            header_row(ui, &["Device", "USB id", "Driver", "Status", ""], &cols);
            egui::ScrollArea::vertical().max_height(380.0).auto_shrink([false, true]).show(ui, |ui| {
                for (i, e) in self.usb_list.clone().iter().enumerate() {
                    let w = ui.available_width();
                    ui.horizontal(|ui| {
                        let name = match e.known {
                            Some(k) => format!("{} ({k})", e.name),
                            None => e.name.clone(),
                        };
                        let col = if e.md_candidate() || e.known.is_some() { AMBER } else if e.has_driver() { DIM } else { TEXT };
                        let cell = |ui: &mut egui::Ui, width: f32, text: RichText| {
                            ui.allocate_ui_with_layout(Vec2::new(width, 22.0), Layout::left_to_right(Align::Center), |ui| {
                                ui.set_width(width);
                                ui.add(egui::Label::new(text).truncate());
                            });
                        };
                        cell(ui, w * cols[0] - 8.0, RichText::new(name).color(col));
                        cell(ui, w * cols[1] - 8.0, RichText::new(e.ids()).monospace().color(DIM));
                        cell(ui, w * cols[2] - 8.0, RichText::new(e.service.as_deref().unwrap_or("none")).color(DIM));
                        let status = if e.problem == 0 && e.service.is_some() {
                            RichText::new("Working").color(GREEN)
                        } else if e.problem == 28 || e.service.is_none() {
                            RichText::new("No driver").color(RED)
                        } else {
                            RichText::new(format!("Problem {}", e.problem)).color(RED)
                        };
                        cell(ui, w * cols[3] - 8.0, status);
                        let himd = e.vid.zip(e.pid).is_some_and(|(v, p)| crate::usbdriver::is_himd_ids(v, p));
                        if himd && e.is_winusb() {
                            // WinUSB stops a Walkman in Hi-MD mode being a drive.
                            if ui.add_enabled(!self.restoring_driver, egui::Button::new("Put its own driver back")).on_hover_text("Give the Walkman Windows' USB storage driver again, so it shows up as a drive").clicked() {
                                self.scout_cmd(Cmd::RestoreDriver(e.instance_id.clone()));
                            }
                        } else if himd {
                            // Windows sets it up as a drive by itself.
                        } else if !e.has_driver() && !e.instance_id.to_uppercase().contains("&MI_") {
                            let b = egui::Button::new(RichText::new("Set up driver").color(BG)).fill(AMBER);
                            if ui.add_enabled(!self.installing_driver(), b).on_hover_text("Attach the WinUSB driver that comes with Windows").clicked() {
                                self.scout_cmd(Cmd::InstallDriver(e.instance_id.clone()));
                            }
                        } else if e.is_winusb() && e.known.is_some() {
                            if ui.button("Connect").clicked() {
                                self.scout_cmd(Cmd::Connect);
                            }
                        }
                    });
                    let _ = i;
                }
                if self.usb_list.is_empty() {
                    ui.label(RichText::new("No USB devices found.").color(DIM));
                }
            });
            ui.add_space(6.0);
            ui.label(RichText::new(
                "Only set up a driver for your recorder: it replaces whatever Windows uses for that device. \
                 If the recorder's line says \"unreadable\", Windows couldn't talk to it at all - try another cable or USB port.",
            ).size(11.0).color(DIM));
        });
        glass::title_icon(ctx, &shown, Icon::Usb, ACCENT);
        if refresh {
            self.usb_list = crate::usbdriver::list_usb();
        }
        self.show_usb = open;
    }

    /// How to get a disc the recorder will take SP (standard MD format) on.
    fn sp_help_window(&mut self, ctx: &egui::Context) {
        if !self.show_sp_help {
            return;
        }
        let mut open = true;
        let one_gb = self.dev.himd.as_ref().map(|d| d.disc_kind() == crate::himd::DiscKind::HiMd1Gb).unwrap_or(false);
        let shown = egui::Window::new("Making an SP disc")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(520.0)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.set_max_width(520.0);
                let text = |ui: &mut egui::Ui, s: &str, c: Color32| {
                    ui.add(egui::Label::new(RichText::new(s).size(12.5).color(c)).wrap());
                };
                text(
                    ui,
                    "SP, LP2 and LP4 are the standard MiniDisc formats that play in any MiniDisc player. They only exist on discs in MD format. \
                     A disc formatted as Hi-MD can only hold Hi-MD formats (PCM, ATRAC3plus, and Hi-MD's own LP2/LP4), so the SP option appears once the disc is in MD format.",
                    TEXT,
                );
                ui.add_space(6.0);
                if one_gb {
                    text(ui, "The disc in your recorder now is a 1 GB Hi-MD disc, which can't be used in MD format. Use a standard 60, 74 or 80-minute disc for SP.", AMBER);
                    ui.add_space(6.0);
                }
                ui.label(RichText::new("On a Hi-MD recorder:").strong().color(TEXT));
                text(
                    ui,
                    "1. Put a standard 60, 74 or 80-minute MiniDisc in the recorder.\n\
                     2. In the recorder's menu, set \"Disc Mode\" to MD (the name and place of this setting vary by model; see its manual).\n\
                     3. If the disc was already formatted as Hi-MD, erase or format it on the recorder so it goes back to MD format. This deletes everything on the disc.\n\
                     4. Plug the recorder in. It now connects in Net MD mode, Disc Harbor shows the normal disc view, and you can choose SP, LP2 or LP4 in the middle column.",
                    TEXT,
                );
                ui.add_space(6.0);
                text(
                    ui,
                    "Disc Harbor can't switch a disc back to MD format itself: in Hi-MD mode the recorder only accepts Hi-MD commands, and formatting to MD is done on the recorder.",
                    DIM,
                );
                ui.add_space(8.0);
                if ui.button("Look for a Net MD recorder now").clicked() {
                    self.scout_cmd(Cmd::Connect);
                    self.show_sp_help = false;
                }
            });
        glass::title_icon(ctx, &shown, Icon::Disc, AMBER);
        if !open {
            self.show_sp_help = false;
        }
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        self.sp_help_window(ctx);
        self.usb_window(ctx);
        self.album_namer_window(ctx);
        // Rename disc / track / new group: one text box each.
        let text_dialog = |title: &str, value: &mut String, focus: &mut bool| -> Option<bool> {
            let mut result = None;
            let icon = if title.starts_with("Name the new group") { Icon::Group } else { Icon::Rename };
            let shown = egui::Window::new(title)
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.add_space(4.0);
                    let r = ui.add(egui::TextEdit::singleline(value).desired_width(340.0).margin(Margin::symmetric(8, 6)));
                    if *focus {
                        r.request_focus();
                        *focus = false;
                    }
                    ui.label(RichText::new("Letters, numbers and basic punctuation. Accents are simplified.").size(11.0).color(DIM));
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        if ui.add(ibtn(Icon::Check, RichText::new("OK").strong()).primary().min_width(90.0)).clicked() || (r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))) {
                            result = Some(true);
                        }
                        if ui.add(ibtn(Icon::Close, "Cancel")).clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
                            result = Some(false);
                        }
                    });
                });
            glass::title_icon(ctx, &shown, icon, ACCENT);
            result
        };

        if let Some(mut v) = self.rename_disc.take() {
            match text_dialog("Rename disc", &mut v, &mut self.focus_dialog) {
                Some(true) if self.himd_active() => self.himd_rename(None, v),
                Some(true) => self.cmd(Cmd::RenameDisc(v)),
                Some(false) => {}
                None => self.rename_disc = Some(v),
            }
        }
        if let Some((i, mut v)) = self.rename_track.take() {
            match text_dialog(&format!("Rename track {}", i + 1), &mut v, &mut self.focus_dialog) {
                Some(true) if self.himd_active() => self.himd_rename(Some(i as usize), v),
                Some(true) => self.cmd(Cmd::RenameTrack(i, v)),
                Some(false) => {}
                None => self.rename_track = Some((i, v)),
            }
        }
        if let Some((tracks, mut v)) = self.group_name.take() {
            match text_dialog("Name the new group", &mut v, &mut self.focus_dialog) {
                Some(true) if self.himd_active() => {
                    if let Some(d) = &self.dev.himd {
                        let (lo, hi) = (*tracks.iter().min().unwrap_or(&0) as usize, *tracks.iter().max().unwrap_or(&0) as usize);
                        // Groups the new one takes tracks from keep the longer part left over.
                        let mut groups: Vec<crate::himd::HimdGroup> = d
                            .groups
                            .iter()
                            .filter_map(|g| {
                                let before = (g.first < lo).then(|| (g.first, g.last.min(lo - 1)));
                                let after = (g.last > hi).then(|| (g.first.max(hi + 1), g.last));
                                let (first, last) = match (before, after) {
                                    (Some(b), Some(a)) => if b.1 - b.0 >= a.1 - a.0 { b } else { a },
                                    (Some(x), None) | (None, Some(x)) => x,
                                    (None, None) => return None,
                                };
                                Some(crate::himd::HimdGroup { title: g.title.clone(), first, last })
                            })
                            .collect();
                        let title = if v.trim().is_empty() { "Group".to_string() } else { v.trim().to_string() };
                        groups.push(crate::himd::HimdGroup { title: title.clone(), first: lo, last: hi });
                        groups.sort_by_key(|g| g.first);
                        self.himd_set_groups(groups, format!("Made the group \"{title}\""));
                    }
                }
                Some(true) => {
                    if let Some(d) = &self.dev.disc {
                        let mut groups: Vec<DiscGroup> = d
                            .groups
                            .iter()
                            .map(|g| DiscGroup { title: g.title.clone(), tracks: g.tracks.iter().filter(|t| !tracks.contains(t)).copied().collect() })
                            .filter(|g| !g.tracks.is_empty())
                            .collect();
                        groups.push(DiscGroup { title: if v.trim().is_empty() { "Group".into() } else { v }, tracks });
                        if self.transferring() {
                            // The recorder can't change the disc mid-session.
                            self.dev_log(false, "The new group will be saved when this recording session finishes".into());
                        }
                        self.cmd(Cmd::SetGroups(groups));
                    }
                }
                Some(false) => {}
                None => self.group_name = Some((tracks, v)),
            }
        }

        if let Some(c) = self.confirm.take() {
            let (title, body) = match &c {
                Confirm::Delete(l) if self.himd_active() => (
                    "Delete tracks",
                    format!("Delete {} track(s) from the Hi-MD disc? This can't be undone, so use Save to PC first for anything you want to keep.", l.len()),
                ),
                Confirm::Delete(l) => ("Delete tracks", format!("Delete {} track(s) from the disc? This can't be undone.", l.len())),
                Confirm::EraseDisc if self.himd_active() => (
                    "Erase disc",
                    "Erase every track and the title on this Hi-MD disc? Other files stored on the disc are kept. This can't be undone.".to_string(),
                ),
                Confirm::EraseDisc => ("Erase disc", "Erase every track on this disc? This can't be undone.".to_string()),
            };
            let mut keep = true;
            let icon = if matches!(c, Confirm::Delete(_)) { Icon::Delete } else { Icon::Erase };
            let shown = egui::Window::new(title).collapsible(false).resizable(false).anchor(Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
                ui.set_max_width(400.0);
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    glass::badge(ui, Icon::Warning, 44.0, RED);
                    ui.add_space(6.0);
                    ui.add(egui::Label::new(RichText::new(body).size(13.5)).wrap());
                });
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui.add(ibtn(icon, RichText::new(title).strong()).fill(RED).color(Color32::WHITE)).clicked() {
                        match &c {
                            Confirm::Delete(l) if self.himd_active() => self.himd_delete(l.clone()),
                            Confirm::Delete(l) => self.cmd(Cmd::Delete(l.clone())),
                            Confirm::EraseDisc if self.himd_active() => self.himd_wipe(),
                            Confirm::EraseDisc => self.cmd(Cmd::EraseDisc),
                        }
                        self.dev.disc_sel.clear();
                        keep = false;
                    }
                    if ui.add(ibtn(Icon::Close, "Cancel")).clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
                        keep = false;
                    }
                });
            });
            glass::title_icon(ctx, &shown, icon, RED);
            if keep {
                self.confirm = Some(c);
            }
        }

        self.settings_window(ctx);
        self.install_window(ctx);
        self.jcard_window(ctx);
        self.poll_self_update(ctx);
        self.update_window(ctx);

        self.help_window(ctx);
        self.farewell_window(ctx);
    }

    fn handle_screenshot(&mut self, ctx: &egui::Context) {
        let Some(shot) = &mut self.shot else { return };
        ctx.request_repaint();
        shot.frame += 1;
        if shot.done.load(Ordering::SeqCst) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        if shot.frame >= 120 && !shot.requested {
            shot.requested = true;
            let path = shot.path.clone();
            let done = shot.done.clone();
            let c2 = ctx.clone();
            ctx.request_screenshot(move |img| {
                let [w, h] = img.resolution();
                let mut buf = Vec::with_capacity(w * h * 4);
                for p in img.pixels() {
                    buf.extend_from_slice(&[p.r(), p.g(), p.b(), 255]);
                }
                if let Some(dir) = path.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                match image::save_buffer(&path, &buf, w as u32, h as u32, image::ColorType::Rgba8) {
                    Ok(()) => eprintln!("Saved screenshot to {}", path.display()),
                    Err(e) => eprintln!("Couldn't save the screenshot: {e}"),
                }
                done.store(true, Ordering::SeqCst);
                c2.request_repaint();
            });
        }
        if shot.frame > 900 {
            eprintln!("Screenshot timed out");
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

/// Right-clicks as a Mac makes them. Control-click (a one-button mouse, or
/// a trackpad without "Secondary click") counts as a right-click. And a
/// right-click counts as soon as the button goes down: its release is sent
/// straight after the press, and the real release (whenever it comes, if it
/// does) is dropped, so a menu opens even when the Mac doesn't pass the
/// release on. `swallow` is the button whose release is still to be dropped.
fn mac_right_clicks(events: &mut Vec<egui::Event>, swallow: &mut Option<egui::PointerButton>) {
    use egui::PointerButton::{Primary, Secondary};
    let mut out = Vec::with_capacity(events.len() + 1);
    for mut e in events.drain(..) {
        if let egui::Event::PointerButton { pos, button, pressed, modifiers } = &mut e {
            let control_click = *button == Primary && modifiers.ctrl && !modifiers.mac_cmd && !modifiers.command;
            if *pressed && (*button == Secondary || control_click) {
                *swallow = Some(*button);
                *button = Secondary;
                modifiers.ctrl = false;
                let release = egui::Event::PointerButton { pos: *pos, button: Secondary, pressed: false, modifiers: *modifiers };
                out.push(e);
                out.push(release);
                continue;
            }
            if !*pressed && *swallow == Some(*button) {
                *swallow = None;
                continue;
            }
        }
        out.push(e);
    }
    *events = out;
}

impl eframe::App for App {
    /// On a Mac, right-clicks and Control-clicks open the menus (see
    /// mac_right_clicks). For screenshots: `DISC_HARBOR_PREVIEW_POINTER=x,y`
    /// puts the mouse there (to check what hovering shows).
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        if cfg!(target_os = "macos") {
            mac_right_clicks(&mut raw_input.events, &mut self.mac_click);
        }
        if self.shot.is_none() {
            return;
        }
        if let Some(v) = std::env::var_os("DISC_HARBOR_PREVIEW_POINTER") {
            let v = v.to_string_lossy().to_string();
            if let Some((x, y)) = v.split_once(',').and_then(|(x, y)| Some((x.trim().parse::<f32>().ok()?, y.trim().parse::<f32>().ok()?))) {
                raw_input.events.push(egui::Event::PointerMoved(Pos2::new(x, y)));
                ctx.all_styles_mut(|s| {
                    s.interaction.tooltip_delay = 0.0;
                    s.interaction.show_tooltips_only_when_still = false;
                });
            }
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll_events();
        self.poll_rip();
        self.poll_rec();
        self.poll_clean();
        self.poll_update();
        self.tag_editor(&ctx);
        // Files dropped onto the window go into My Music.
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty()).collect());
        if !dropped.is_empty() {
            self.add_files(dropped);
        }
        // Keep the clock ticking while something is happening.
        if self.dev.busy.is_some() || self.dev.play.0 == PlayState::Playing || self.scanning {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }

        glass::paint_backdrop(&ctx);
        self.top_bar(ui);
        self.bottom_bar(ui);
        self.library_panel(ui);
        self.send_column(ui);
        self.disc_panel(ui);
        self.dialogs(&ctx);

        self.clean_window(&ctx);
        self.handle_screenshot(&ctx);
    }
}

fn collect(dir: &std::path::Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            collect(&p, out);
        } else if p
            .extension()
            .map(|x| crate::audio::AUDIO_EXTENSIONS.contains(&x.to_string_lossy().to_lowercase().as_str()))
            .unwrap_or(false)
        {
            out.push(p);
        }
    }
}

// ---------------------------------------------------------------------------
// Drawing helpers

/// "about 12 min", "about 1 h 05 min", "under a minute".
fn fmt_span(secs: f64) -> String {
    let m = (secs / 60.0).round() as u64;
    match m {
        0 => "under a minute".into(),
        1..=59 => format!("about {m} min"),
        _ => format!("about {} h {:02} min", m / 60, m % 60),
    }
}

fn fmt_mb(bytes: f64) -> String {
    if bytes >= 1e9 {
        format!("{:.2} GB", bytes / 1e9)
    } else {
        format!("{:.0} MB", bytes / 1e6)
    }
}

/// Fonts from the computer used where the built-in font has no character:
/// typographic dashes and quotes (MusicBrainz writes "19‐2000" with a
/// special hyphen), symbols, and Japanese, Chinese and Korean titles.
/// Missing files are skipped. (file, index inside a font collection)
const FALLBACK_FONTS: &[(&str, u32)] = &[
    // Windows
    ("C:/Windows/Fonts/segoeui.ttf", 0),
    ("C:/Windows/Fonts/seguisym.ttf", 0),
    ("C:/Windows/Fonts/YuGothR.ttc", 0),
    ("C:/Windows/Fonts/msgothic.ttc", 0),
    ("C:/Windows/Fonts/msyh.ttc", 0),
    ("C:/Windows/Fonts/malgun.ttf", 0),
    // macOS
    ("/System/Library/Fonts/Helvetica.ttc", 0),
    ("/System/Library/Fonts/Hiragino Sans GB.ttc", 0),
    ("/System/Library/Fonts/AppleSDGothicNeo.ttc", 0),
    // Linux
    ("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf", 0),
    ("/usr/share/fonts/TTF/DejaVuSans.ttf", 0),
    ("/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc", 0),
    ("/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc", 0),
];

fn add_fallback_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let mut added = 0;
    let mut have_japanese = false;
    for (path, index) in FALLBACK_FONTS {
        // One Japanese font is enough (Yu Gothic, else MS Gothic).
        if path.ends_with("msgothic.ttc") && have_japanese {
            continue;
        }
        let Ok(bytes) = std::fs::read(path) else { continue };
        have_japanese |= path.ends_with("YuGothR.ttc");
        let name = format!("fallback-{added}");
        let mut data = egui::FontData::from_owned(bytes);
        data.index = *index;
        fonts.font_data.insert(name.clone(), std::sync::Arc::new(data));
        // After the built-in fonts, so normal text looks exactly as before.
        for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
            fonts.families.entry(family).or_default().push(name.clone());
        }
        added += 1;
    }
    if added > 0 {
        ctx.set_fonts(fonts);
    }
}

fn setup_style(ctx: &egui::Context) {
    add_fallback_fonts(ctx);
    let mut v = egui::Visuals::dark();
    v.panel_fill = BG;
    v.window_fill = PANEL2;
    v.extreme_bg_color = Color32::from_rgb(0x0c, 0x0e, 0x12);
    v.faint_bg_color = ROW_ALT;
    v.window_stroke = Stroke::new(1.0, LINE);
    v.selection.bg_fill = ACCENT_DIM;
    v.selection.stroke = Stroke::new(1.0, ACCENT);
    v.hyperlink_color = ACCENT;
    v.override_text_color = Some(TEXT);
    v.widgets.inactive.weak_bg_fill = PANEL2;
    v.widgets.inactive.bg_fill = PANEL2;
    v.widgets.hovered.weak_bg_fill = glass::GLASS_BUTTON_HOT;
    v.widgets.active.weak_bg_fill = ACCENT_DIM;
    // Frosted glass: see-through panels, windows and buttons over the backdrop.
    glass::style_visuals(&mut v);
    v.panel_fill = glass::GLASS_BODY;
    // Disc Harbor has one (dark) look. egui otherwise follows the computer's
    // light/dark setting and these colours only replace the dark style, so on a
    // computer in light mode (typical on a Mac) windows, text boxes and faint
    // text came out in the light style, half light and half dark with little
    // contrast. Fix the theme to dark, and give both styles the same colours in
    // case anything still asks for the light one.
    ctx.set_theme(egui::ThemePreference::Dark);
    ctx.set_visuals_of(egui::Theme::Dark, v.clone());
    ctx.set_visuals_of(egui::Theme::Light, v);
    ctx.all_styles_mut(|s| {
        s.spacing.item_spacing = Vec2::new(8.0, 6.0);
        s.spacing.button_padding = Vec2::new(10.0, 5.0);
    });
}

/// A small tinted tag ("HI-MD MODE").
fn tag_pill(ui: &mut egui::Ui, text: &str, color: Color32) {
    let [r, g, b, _] = color.to_array();
    egui::Frame::new()
        .fill(glass_rgba(r, g, b, 30))
        .stroke(Stroke::new(1.0, glass_rgba(r, g, b, 110)))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(8, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(10.5).strong().extra_letter_spacing(0.6).color(color));
        });
}

fn pill(ui: &mut egui::Ui, text: &str, color: Color32) {
    let r = egui::Frame::new()
        .fill(glass::GLASS_CARD)
        .stroke(Stroke::new(1.0, glass::GLASS_EDGE))
        .corner_radius(CornerRadius::same(14))
        .inner_margin(Margin::symmetric(11, 5))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                // A glowing status light.
                let (r, _) = ui.allocate_exact_size(Vec2::splat(12.0), Sense::hover());
                glass::glow(ui.painter(), r.center(), 11.0, color, 110);
                ui.painter().circle_filled(r.center(), 3.6, color);
                ui.label(RichText::new(text).size(12.0).color(TEXT));
            });
        });
    glass::sheen(ui.painter(), r.response.rect, 14.0);
}

/// A loudspeaker with as many sound waves as the volume asks for.
fn draw_speaker(p: &egui::Painter, c: Pos2, volume: f32, col: Color32) {
    p.rect_filled(Rect::from_center_size(c + Vec2::new(-4.5, 0.0), Vec2::new(3.0, 5.0)), CornerRadius::ZERO, col);
    tri(p, [c + Vec2::new(-3.5, -2.5), c + Vec2::new(0.5, -6.0), c + Vec2::new(0.5, 6.0)], col);
    tri(p, [c + Vec2::new(-3.5, -2.5), c + Vec2::new(0.5, 6.0), c + Vec2::new(-3.5, 2.5)], col);
    let waves = if volume <= 0.01 { 0 } else if volume < 0.5 { 1 } else { 2 };
    for k in 0..waves {
        let rad = 3.5 + 3.0 * k as f32;
        let pts: Vec<Pos2> = (-4..=4).map(|j| {
            let a = j as f32 * 0.18;
            c + Vec2::new(1.5 + rad * a.cos(), rad * a.sin())
        }).collect();
        p.add(egui::Shape::line(pts, Stroke::new(1.3, col)));
    }
}

/// Three bouncing bars: this track is playing.
fn draw_playing_bars(p: &egui::Painter, c: Pos2, t: f32, moving: bool, col: Color32) {
    for k in 0..3 {
        let h = if moving { 3.0 + 7.0 * (0.5 + 0.5 * (t * 7.0 + k as f32 * 1.9).sin()) } else { 4.0 + k as f32 * 2.0 };
        let x = c.x - 5.0 + k as f32 * 4.5;
        p.rect_filled(Rect::from_min_max(Pos2::new(x, c.y + 5.0 - h), Pos2::new(x + 3.0, c.y + 5.0)), CornerRadius::ZERO, col);
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Glyph {
    Play,
    Pause,
    Stop,
    Prev,
    Next,
    Eject,
}

/// A small folder arrow: pointing right when closed, down when open.
fn draw_arrow(p: &egui::Painter, c: Pos2, open: bool, col: Color32) {
    let s = 4.5;
    if open {
        tri(p, [c + Vec2::new(-s, -s * 0.6), c + Vec2::new(s, -s * 0.6), c + Vec2::new(0.0, s * 0.8)], col);
    } else {
        tri(p, [c + Vec2::new(-s * 0.6, -s), c + Vec2::new(s * 0.8, 0.0), c + Vec2::new(-s * 0.6, s)], col);
    }
}

fn tri(p: &egui::Painter, pts: [Pos2; 3], c: Color32) {
    p.add(egui::Shape::convex_polygon(pts.to_vec(), c, Stroke::NONE));
}

fn draw_glyph(p: &egui::Painter, c: Pos2, g: Glyph, col: Color32) {
    let s = 6.0;
    match g {
        Glyph::Play => tri(p, [c + Vec2::new(-s * 0.7, -s), c + Vec2::new(s, 0.0), c + Vec2::new(-s * 0.7, s)], col),
        Glyph::Pause => {
            p.rect_filled(Rect::from_center_size(c + Vec2::new(-3.0, 0.0), Vec2::new(3.5, 2.0 * s)), CornerRadius::ZERO, col);
            p.rect_filled(Rect::from_center_size(c + Vec2::new(3.0, 0.0), Vec2::new(3.5, 2.0 * s)), CornerRadius::ZERO, col);
        }
        Glyph::Stop => {
            p.rect_filled(Rect::from_center_size(c, Vec2::splat(1.7 * s)), CornerRadius::same(1), col);
        }
        Glyph::Next => {
            tri(p, [c + Vec2::new(-s, -s * 0.8), c + Vec2::new(s * 0.4, 0.0), c + Vec2::new(-s, s * 0.8)], col);
            p.rect_filled(Rect::from_min_max(c + Vec2::new(s * 0.5, -s * 0.8), c + Vec2::new(s * 0.9, s * 0.8)), CornerRadius::ZERO, col);
        }
        Glyph::Prev => {
            tri(p, [c + Vec2::new(s, -s * 0.8), c + Vec2::new(-s * 0.4, 0.0), c + Vec2::new(s, s * 0.8)], col);
            p.rect_filled(Rect::from_min_max(c + Vec2::new(-s * 0.9, -s * 0.8), c + Vec2::new(-s * 0.5, s * 0.8)), CornerRadius::ZERO, col);
        }
        Glyph::Eject => {
            tri(p, [c + Vec2::new(-s, s * 0.2), c + Vec2::new(0.0, -s), c + Vec2::new(s, s * 0.2)], col);
            p.rect_filled(Rect::from_min_max(c + Vec2::new(-s, s * 0.5), c + Vec2::new(s, s * 0.9)), CornerRadius::ZERO, col);
        }
    }
}

/// An original MiniDisc-style cartridge icon: rounded square, shutter, hub.
fn draw_disc_icon(p: &egui::Painter, r: Rect, accent: Color32) {
    // A glassy cartridge glowing in the accent colour: a smoky see-through
    // case, a brushed metal shutter with the disc's window in it, the hub
    // showing through below and an arrow showing which way it goes in.
    let s = r.width().min(r.height());
    let rect = Rect::from_center_size(r.center(), Vec2::splat(s * 0.90));
    let rad = (s * 0.13) as u8;
    let [ar, ag, ab, _] = accent.to_array();
    glass::glow(p, rect.center(), s * 0.85, accent, 40);
    p.rect_filled(rect, CornerRadius::same(rad), glass_rgba(30, 37, 48, 235));
    p.rect_filled(rect, CornerRadius::same(rad), glass_rgba(ar, ag, ab, 22));
    glass::sheen(p, rect, rad as f32);
    p.rect_stroke(rect, CornerRadius::same(rad), Stroke::new((s * 0.03).max(1.0), glass_rgba(ar, ag, ab, 200)), StrokeKind::Inside);
    // The hub and the disc's edge, seen through the case.
    let hub = Pos2::new(rect.center().x + s * 0.06, rect.top() + s * 0.64);
    p.circle_stroke(hub, s * 0.27, Stroke::new((s * 0.012).max(0.6), glass_rgba(ar, ag, ab, 70)));
    p.circle_filled(hub, s * 0.13, accent);
    p.circle_filled(hub, s * 0.075, glass_rgba(20, 25, 32, 255));
    p.circle_filled(hub, s * 0.025, accent);
    // The metal shutter across the upper part, with its window.
    let sh = Rect::from_min_max(Pos2::new(rect.left() + s * 0.14, rect.top() + s * 0.08), Pos2::new(rect.right() - s * 0.26, rect.top() + s * 0.44));
    p.rect_filled(sh, CornerRadius::same((s * 0.03) as u8), Color32::from_rgb(0x7d, 0x89, 0x99));
    let half = Rect::from_min_max(sh.min, Pos2::new(sh.right(), sh.center().y));
    p.rect_filled(half, CornerRadius::same((s * 0.03) as u8), glass_rgba(255, 255, 255, 40));
    let window = Rect::from_center_size(Pos2::new(sh.center().x, sh.center().y + s * 0.02), Vec2::new(sh.width() * 0.34, sh.height() * 0.6));
    p.rect_filled(window, CornerRadius::same((s * 0.02) as u8), Color32::from_rgb(0x2a, 0x31, 0x3c));
    // The label tab and the arrow.
    let lab = Rect::from_min_max(Pos2::new(rect.right() - s * 0.20, rect.top() + s * 0.10), Pos2::new(rect.right() - s * 0.08, rect.top() + s * 0.18));
    p.rect_filled(lab, CornerRadius::same(1), accent.gamma_multiply(0.75));
    let a = Pos2::new(rect.left() + s * 0.16, rect.bottom() - s * 0.14);
    tri(p, [a + Vec2::new(0.0, -s * 0.06), a + Vec2::new(s * 0.05, 0.0), a + Vec2::new(-s * 0.05, 0.0)], glass_rgba(ar, ag, ab, 160));
}

/// A disc turning under the recording head, for the "recording" banner.
fn draw_spinning_disc(p: &egui::Painter, r: Rect, angle: f32, t: f32) {
    let c = r.center();
    let rad = r.width().min(r.height()) * 0.48;
    p.circle_filled(c, rad, Color32::from_rgb(0x1b, 0x20, 0x27));
    p.circle_stroke(c, rad, Stroke::new(1.5, AMBER.gamma_multiply(0.8)));
    for k in [0.82, 0.66, 0.5] {
        p.circle_stroke(c, rad * k, Stroke::new(1.0, Color32::from_rgb(0x2c, 0x34, 0x3f)));
    }
    // Two bright sweeps that turn with the disc.
    for half in [0.0, std::f32::consts::PI] {
        let pts: Vec<Pos2> = (0..=14)
            .map(|k| {
                let a = angle + half + k as f32 * 0.08;
                c + Vec2::new(a.cos(), a.sin()) * rad * 0.74
            })
            .collect();
        p.add(egui::Shape::line(pts, Stroke::new(3.0, AMBER.gamma_multiply(0.85))));
    }
    p.circle_filled(c, rad * 0.24, AMBER);
    p.circle_filled(c, rad * 0.09, Color32::from_rgb(0x1b, 0x20, 0x27));
    // The recording head, glowing as it writes.
    let head = c + Vec2::new(rad * 0.62, -rad * 0.62);
    p.circle_filled(head, rad * 0.16, RED.gamma_multiply(0.45 + 0.4 * (0.5 + 0.5 * (t * 6.0).sin())));
    p.circle_stroke(head, rad * 0.16, Stroke::new(1.0, Color32::from_rgb(0x55, 0x60, 0x6e)));
}

/// A progress bar with a light sweeping across the filled part.
fn draw_moving_bar(p: &egui::Painter, r: Rect, frac: f32, t: f32) {
    p.rect_filled(r, CornerRadius::same(4), PANEL2);
    let fill = Rect::from_min_size(r.min, Vec2::new(r.width() * frac.clamp(0.0, 1.0), r.height()));
    p.rect_filled(fill, CornerRadius::same(4), AMBER.gamma_multiply(0.8));
    // The shine runs across the whole bar so it moves even before progress starts.
    let w = 60.0;
    let x = r.left() - w + ((t * 0.6).fract()) * (r.width() + w);
    let shine = Rect::from_min_max(Pos2::new(x.max(r.left()), r.top()), Pos2::new((x + w).min(r.right()), r.bottom()));
    if shine.width() > 0.0 {
        p.rect_filled(shine, CornerRadius::same(4), Color32::from_rgba_unmultiplied(255, 255, 255, 38));
    }
    p.rect_stroke(r, CornerRadius::same(4), Stroke::new(1.0, LINE), StrokeKind::Inside);
}

/// Paint one line of text starting at `pos` (left edge, middle), no wider
/// than `max_w`: text that doesn't fit ends in "…" instead of running into
/// the next column. Gives where it was painted (empty when there's no room).
fn fit_text(p: &egui::Painter, pos: Pos2, text: &str, font: FontId, color: Color32, max_w: f32) -> Rect {
    if max_w < 10.0 || text.is_empty() {
        return Rect::from_min_size(pos, Vec2::ZERO);
    }
    let mut job = egui::text::LayoutJob::single_section(text.to_owned(), egui::TextFormat::simple(font, color));
    job.wrap = egui::text::TextWrapping { max_width: max_w, max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
    let galley = p.layout_job(job);
    let elided = galley.elided;
    let rect = Align2::LEFT_CENTER.anchor_size(pos, galley.size());
    p.galley(rect.min, galley, color);
    if elided {
        // Cut short: the whole text when the mouse is over it.
        hover_tip(p, rect, text);
    }
    rect
}

/// Show `text` in a tooltip while the mouse is over `rect` (painted text,
/// which has no widget of its own to carry one).
fn hover_tip(p: &egui::Painter, rect: Rect, text: &str) {
    let ctx = p.ctx();
    let Some(at) = ctx.pointer_hover_pos() else { return };
    let over = rect.expand2(Vec2::new(2.0, 3.0));
    // Only where it can be seen: not scrolled away or under a window.
    if !over.contains(at) || !p.clip_rect().contains(at) || ctx.layer_id_at(at) != Some(p.layer_id()) || ctx.input(|i| i.pointer.any_down()) {
        return;
    }
    let id = egui::Id::unique(("cut-text", p.layer_id(), rect.min.x as i32, rect.min.y as i32));
    egui::Tooltip::always_open(ctx.clone(), p.layer_id(), id, egui::PopupAnchor::Pointer).show(|ui| {
        ui.label(text);
    });
}

/// A total playing time for the My Music tree: "12:48", "3:05:10", and from
/// ten hours "265 h", which fits the Time column. The second part is the
/// full length for a tooltip when it's been shortened.
fn fmt_total(secs: f64) -> (String, Option<String>) {
    let s = secs.max(0.0).round() as u64;
    if s < 10 * 3600 {
        return (fmt_time(secs), None);
    }
    let (h, m) = (s / 3600, (s / 60) % 60);
    let days = s as f64 / 86400.0;
    let full = if days >= 2.0 { format!("{h} hours {m} minutes (about {days:.0} days)") } else { format!("{h} hours {m} minutes") };
    (format!("{h} h"), Some(full))
}

/// Where the My Music tree's columns start, from the row's left edge, for a
/// row `w` wide: (count, time, type). Time and type keep their width at the
/// right; the "12 tracks, 3 albums" column gets up to 170 px and is left out
/// when there isn't room for it. Names get everything to the left.
fn tree_cols(w: f32) -> (f32, f32, f32) {
    let kind_x = (w - 58.0).max(0.0);
    let time_x = (kind_x - 64.0).max(0.0);
    let count_w = (time_x * 0.3).min(170.0);
    let count_x = if count_w < 90.0 { time_x } else { time_x - count_w };
    (count_x, time_x, kind_x)
}

/// How wide a line of text is, unwrapped.
fn text_width(p: &egui::Painter, text: &str, font: FontId) -> f32 {
    p.layout_no_wrap(text.to_owned(), font, Color32::WHITE).size().x
}

fn header_row(ui: &mut egui::Ui, names: &[&str], cols: &[f32]) {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 22.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(3), PANEL2);
    let mut x = rect.left() + 8.0;
    for (n, c) in names.iter().zip(cols) {
        let room = (c * w - 8.0).min(rect.right() - x - 4.0);
        fit_text(p, Pos2::new(x, rect.center().y), &n.to_uppercase(), FontId::proportional(10.5), DIM, room);
        x += c * w;
    }
}

/// One table row; `main` is the column drawn brighter (the title).
/// A line of the log at the bottom of the window.
struct LogEntry {
    at: chrono::DateTime<chrono::Local>,
    err: bool,
    /// What it's about: a recorder's name, or "Disc Harbor" for the app.
    source: String,
    text: String,
}

impl LogEntry {
    /// "14:02:31  ERROR  Sony MZ-N710  Couldn't read the disc", for copying.
    fn line(&self) -> String {
        format!("{}  {:<5}  {}  {}", self.at.format("%Y-%m-%d %H:%M:%S"), if self.err { "ERROR" } else { "INFO" }, self.source, self.text)
    }
}

/// A track of the recording under way, for the disc's track list.
struct SessionRow {
    id: u64,
    title: String,
    secs: f64,
    mode: &'static str,
    state: JobState,
    himd: bool,
}

/// The session's tracks under the disc's own, numbered on from them:
/// recorded ones in full colour, the one being recorded with its progress
/// behind it, waiting ones dimmed. `status_col` is the column that says which.
/// Returns the track to cancel, if its x was clicked.
fn session_section(ui: &mut egui::Ui, rows: &[SessionRow], first: usize, cols: &[f32], status_col: usize) -> Option<u64> {
    if rows.is_empty() {
        return None;
    }
    let mut cancel = None;
    ui.add_space(2.0);
    ui.label(RichText::new("This recording session").size(12.0).strong().color(AMBER));
    // Cancelled and failed tracks aren't numbered: they won't be on the disc.
    let mut number = first;
    for (k, r) in rows.iter().enumerate() {
        let (status, color, frac) = match &r.state {
            JobState::Done => ("recorded".to_string(), GREEN, None),
            JobState::Stage(s, _) if s == HIMD_WRITTEN => ("written - kept at the end".to_string(), GREEN, None),
            JobState::Stage(s, _) if s == HIMD_QUEUED => ("waiting".to_string(), DIM, None),
            JobState::Stage(s, f) => (format!("{} {:.0}%", s.to_lowercase(), f * 100.0), AMBER, Some(*f)),
            JobState::Cancelling(_) => ("cancelling".to_string(), RED, None),
            JobState::Cancelled => ("cancelled".to_string(), DIM, None),
            JobState::Failed(_) => ("failed".to_string(), RED, None),
            JobState::Waiting => ("waiting".to_string(), DIM, None),
        };
        let on_disc = !matches!(r.state, JobState::Cancelled | JobState::Failed(_));
        if on_disc {
            number += 1;
        }
        let w = ui.available_width();
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 24.0), Sense::hover());
        if let JobState::Failed(e) = &r.state {
            resp.on_hover_text(e.as_str());
        }
        // The x that cancels this track (waiting or being recorded).
        let can = matches!(r.state, JobState::Waiting | JobState::Stage(..)) && !matches!(&r.state, JobState::Stage(s, _) if s == HIMD_WRITTEN);
        let x_rect = Rect::from_center_size(Pos2::new(rect.right() - 14.0, rect.center().y), Vec2::splat(18.0));
        let x_resp = can.then(|| ui.interact(x_rect, ui.scope_id().with(("cancel-track", r.id)), Sense::click()));
        let p = ui.painter();
        p.rect_filled(rect, CornerRadius::same(6), if k % 2 == 1 { ROW_ALT } else { Color32::TRANSPARENT });
        if let Some(f) = frac {
            p.rect_filled(Rect::from_min_size(rect.min, Vec2::new(w * f.clamp(0.0, 1.0), rect.height())), CornerRadius::ZERO, AMBER.gamma_multiply(0.12));
        }
        p.rect_filled(Rect::from_min_size(rect.min, Vec2::new(3.0, rect.height())), CornerRadius::ZERO, color);
        let title_col = if color == DIM { DIM } else { TEXT };
        if let Some(xr) = x_resp {
            let hot = xr.hovered();
            if hot {
                p.rect_filled(x_rect, CornerRadius::same(3), Color32::from_rgb(0x3a, 0x24, 0x28));
            }
            let c = x_rect.center();
            let s = 4.0;
            let col = if hot { RED } else { DIM };
            p.line_segment([c + Vec2::new(-s, -s), c + Vec2::new(s, s)], Stroke::new(1.6, col));
            p.line_segment([c + Vec2::new(-s, s), c + Vec2::new(s, -s)], Stroke::new(1.6, col));
            let tip = match (&r.state, r.himd) {
                (JobState::Waiting, _) => "Don't record this track",
                (JobState::Stage(s, _), _) if s == HIMD_QUEUED => "Don't record this track",
                (_, true) => "Stop writing this track; what was written so far is removed",
                _ => "Stop this track. The recorder can't stop part-way, so it finishes and is then removed from the disc",
            };
            if xr.on_hover_text(tip).clicked() {
                cancel = Some(r.id);
            }
        }
        let mut x = rect.left() + 8.0;
        for (i, c) in cols.iter().enumerate() {
            let cw = c * w;
            let (text, col) = match i {
                0 => (if on_disc { format!("{:02}", number) } else { "-".into() }, DIM),
                1 => (r.title.clone(), title_col),
                _ if i == status_col => (status.clone(), color),
                _ if i == cols.len() - 2 => (fmt_time(r.secs), DIM),
                _ if i == cols.len() - 1 => (r.mode.to_string(), DIM),
                _ => (String::new(), DIM),
            };
            let room = (cw - 10.0).min(rect.right() - 28.0 - x);
            fit_text(p, Pos2::new(x, rect.center().y), &text, FontId::proportional(13.0), col, room);
            x += cw;
        }
    }
    cancel
}

fn table_row(ui: &mut egui::Ui, cells: &[String], cols: &[f32], selected: bool, alt: bool, accent: Option<Color32>, main: usize) -> egui::Response {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 24.0), Sense::click_and_drag());
    let p = ui.painter();
    let bg = if selected {
        glass::GLASS_SELECTED
    } else if resp.hovered() {
        glass::GLASS_HOVER
    } else if alt {
        ROW_ALT
    } else {
        Color32::TRANSPARENT
    };
    p.rect_filled(rect, CornerRadius::same(6), bg);
    if selected {
        p.rect_stroke(rect, CornerRadius::same(6), Stroke::new(1.0, glass_rgba(57, 181, 224, 90)), StrokeKind::Inside);
    }
    if let Some(a) = accent {
        p.rect_filled(Rect::from_min_size(rect.min + Vec2::new(1.0, 5.0), Vec2::new(3.0, rect.height() - 10.0)), CornerRadius::same(2), a);
    }
    let mut x = rect.left() + 8.0;
    for (i, (cell, c)) in cells.iter().zip(cols).enumerate() {
        let cw = c * w;
        let room = (cw - 10.0).min(rect.right() - x - 4.0);
        let color = if selected {
            Color32::WHITE
        } else if i == main {
            if accent.is_some() { GREEN } else { TEXT }
        } else {
            DIM
        };
        fit_text(p, Pos2::new(x, rect.center().y), cell, FontId::proportional(13.0), color, room);
        x += cw;
    }
    resp
}

/// `pulse` (the clock, while recording) makes the part being recorded throb.
/// `pending` and `selected` are disc space in SP seconds (the bar); the
/// labels are in the chosen record mode's playing time.
fn capacity_bar(ui: &mut egui::Ui, disc: &DiscInfo, pending: f64, selected: f64, mode: RecMode, pulse: Option<f32>) {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 16.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(4), PANEL2);
    let total = disc.total_secs.max(1.0);
    let used = (disc.used_secs / total).clamp(0.0, 1.0) as f32;
    let pend = (pending / total).clamp(0.0, 1.0 - used as f64) as f32;
    let sel = (selected / total).clamp(0.0, (1.0 - used - pend) as f64) as f32;
    let seg = |from: f32, len: f32, c: Color32| {
        if len > 0.0 {
            let r = Rect::from_min_size(Pos2::new(rect.left() + from * w, rect.top()), Vec2::new(len * w, rect.height()));
            p.rect_filled(r, CornerRadius::same(4), c);
        }
    };
    seg(0.0, used, ACCENT);
    match pulse {
        Some(t) => seg(used, pend, AMBER.gamma_multiply(0.65 + 0.35 * (t * 4.0).sin())),
        None => seg(used, pend, AMBER),
    }
    seg(used + pend, sel, AMBER.gamma_multiply(0.45));
    p.rect_stroke(rect, CornerRadius::same(4), Stroke::new(1.0, LINE), StrokeKind::Inside);
    ui.horizontal(|ui| {
        ui.label(RichText::new(format!("Used {}", fmt_time(disc.used_secs))).size(12.0).color(ACCENT));
        if pending > 0.0 {
            ui.label(RichText::new(format!("Recording {}", fmt_time(pending / mode.disc_factor()))).size(12.0).color(AMBER));
        }
        // Times in the chosen mode: LP2 fits twice as much music in the same space.
        let f = mode.disc_factor();
        let m = mode.short();
        let free = (disc.left_secs - pending).max(0.0) / f;
        if selected > 0.0 {
            ui.label(RichText::new(format!("Selected {}", fmt_time(selected / f))).size(12.0).color(AMBER.gamma_multiply(0.8)));
        }
        ui.label(RichText::new(format!("Free {} in {m}", fmt_time(free))).size(12.0).color(DIM));
        if selected > 0.0 {
            let after = (disc.left_secs - pending - selected) / f;
            if after >= 0.0 {
                ui.label(RichText::new(format!("· {} left after these", fmt_time(after))).size(12.0).color(GREEN));
            } else {
                ui.label(RichText::new(format!("· {} too much", fmt_time(-after))).size(12.0).color(RED));
            }
        }
        // The other modes on the right if there's room, else left out (it's only a hint).
        let others: Vec<String> = [RecMode::Sp, RecMode::Lp2, RecMode::Lp4]
            .into_iter()
            .filter(|o| *o != mode)
            .map(|o| format!("{} in {}", fmt_time((disc.left_secs - pending).max(0.0) / o.disc_factor()), o.short()))
            .collect();
        let lp = RichText::new(format!("or {}", others.join(" / "))).size(12.0).color(DIM);
        let need = ui.fonts_mut(|f| f.layout_no_wrap(lp.text().to_string(), FontId::proportional(12.0), DIM).size().x);
        if ui.available_width() > need + 8.0 {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(lp);
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::fmt_total;

    #[test]
    fn mac_right_clicks_and_control_clicks_open_menus() {
        use eframe::egui::{Event, Modifiers, PointerButton as B, Pos2};
        let ev = |button, pressed, modifiers| Event::PointerButton { pos: Pos2::new(5.0, 5.0), button, pressed, modifiers };
        let buttons = |v: &[Event]| -> Vec<(B, bool)> {
            v.iter().filter_map(|e| if let Event::PointerButton { button, pressed, .. } = e { Some((*button, *pressed)) } else { None }).collect()
        };
        let mut swallow = None;
        // A right press is a whole right-click at once; the later release is dropped.
        let mut v = vec![ev(B::Secondary, true, Modifiers::NONE)];
        super::mac_right_clicks(&mut v, &mut swallow);
        assert_eq!(buttons(&v), [(B::Secondary, true), (B::Secondary, false)]);
        let mut v = vec![ev(B::Secondary, false, Modifiers::NONE)];
        super::mac_right_clicks(&mut v, &mut swallow);
        assert!(v.is_empty());
        // Control-click is a right-click, even if Control is let go first.
        let mut v = vec![ev(B::Primary, true, Modifiers::CTRL)];
        super::mac_right_clicks(&mut v, &mut swallow);
        assert_eq!(buttons(&v), [(B::Secondary, true), (B::Secondary, false)]);
        let mut v = vec![ev(B::Primary, false, Modifiers::NONE)];
        super::mac_right_clicks(&mut v, &mut swallow);
        assert!(v.is_empty());
        // Plain and Command clicks are left alone.
        for m in [Modifiers::NONE, Modifiers::MAC_CMD | Modifiers::COMMAND] {
            let mut v = vec![ev(B::Primary, true, m), ev(B::Primary, false, m)];
            super::mac_right_clicks(&mut v, &mut swallow);
            assert_eq!(buttons(&v), [(B::Primary, true), (B::Primary, false)]);
        }
    }

    #[test]
    fn long_totals_fit_the_time_column() {
        assert_eq!(fmt_total(768.0), ("12:48".to_string(), None));
        assert_eq!(fmt_total(3.0 * 3600.0 + 310.0).0, "3:05:10");
        let (short, full) = fmt_total(265.0 * 3600.0 + 57.0 * 60.0 + 12.0);
        assert_eq!(short, "265 h");
        assert_eq!(full.as_deref(), Some("265 hours 57 minutes (about 11 days)"));
    }
}
