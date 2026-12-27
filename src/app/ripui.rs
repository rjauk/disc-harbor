//! The CD ripper on My Music's "Add" tab: read a CD, look up its titles, edit them, and
//! save the tracks as tagged FLAC or WAV files in My Music (and optionally
//! send them straight to the recorder on screen).

use super::*;
use crate::cd::{self, CdDrive, CdText, Toc};
use crate::library::{rip_path, RipFields};
use crate::lookup::Release;
use crate::rip::{self, Plan, PlanTrack, RipEv};

/// What "Files and Folders" does (a tip on the tab and its ⓘ).
const FILES_INTRO: &str = "Add the folder your music is in (for example your music drive): everything in it shows in My Music and is kept up to date. Single files from elsewhere can be added too.";

/// What "Add network folder" does.
const NET_TIP: &str = "Add music from a NAS or another computer by typing its address, e.g. smb://nas/music or \\\\nas\\music. Disc Harbor connects to it (with a user name and password if the share asks for them) and connects again after a restart.";

/// Examples of addresses, for this computer.
const NET_HINT: &str = if cfg!(windows) { "\\\\nas\\music  or  smb://nas/music" } else { "smb://nas/music  or  \\\\nas\\music" };

impl App {
    /// The "Add network folder" fields, while they are open.
    fn net_add_panel(&mut self, ui: &mut egui::Ui) {
        if self.net_add.is_none() {
            return;
        }
        let busy = self.net_rx.is_some();
        let mut connect = false;
        let mut close = false;
        egui::Frame::new().fill(ROW_ALT).corner_radius(6.0).inner_margin(10.0).show(ui, |ui| {
            let Some(n) = &mut self.net_add else { return };
            ui.label(RichText::new("Add a network folder").strong().color(TEXT));
            ui.label(RichText::new(NET_TIP).size(11.5).color(DIM));
            ui.add_space(4.0);
            egui::Grid::new("net-add").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
                ui.label(RichText::new("Address").color(DIM));
                let r = ui.add_enabled(!busy, egui::TextEdit::singleline(&mut n.address).desired_width(340.0).hint_text(NET_HINT));
                if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                    connect = true;
                }
                ui.end_row();
                ui.label(RichText::new("User name").color(DIM));
                ui.add_enabled(!busy, egui::TextEdit::singleline(&mut n.user).desired_width(200.0).hint_text("if the share asks for one"));
                ui.end_row();
                ui.label(RichText::new("Password").color(DIM));
                let r = ui.add_enabled(!busy, egui::TextEdit::singleline(&mut n.password).password(true).desired_width(200.0));
                if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                    connect = true;
                }
                ui.end_row();
            });
            ui.label(
                RichText::new("The password is only used to connect; Disc Harbor doesn't save it (after a restart it connects again if your computer remembers the share's password).")
                    .size(11.0)
                    .color(DIM),
            );
            ui.horizontal(|ui| {
                let can = !busy && !n.address.trim().is_empty();
                let b = egui::Button::new(RichText::new("Connect").color(BG).strong()).fill(ACCENT);
                if ui.add_enabled(can, b).clicked() {
                    connect = true;
                }
                if ui.add_enabled(!busy, egui::Button::new("Cancel")).clicked() {
                    close = true;
                }
                if busy {
                    ui.add(egui::Spinner::new().size(14.0));
                    ui.label(RichText::new("Connecting...").size(12.0).color(DIM));
                }
            });
            if let Some(e) = &n.error {
                ui.label(RichText::new(e).size(12.0).color(RED));
            }
        });
        ui.add_space(6.0);
        if close {
            self.net_add = None;
        } else if connect && !busy && self.net_add.as_ref().is_some_and(|n| !n.address.trim().is_empty()) {
            self.connect_net_folder();
        }
    }
}

/// What "Rip a CD" does (a tip on the tab and beside "CD drive").
const RIP_INTRO: &str = "Copy a music CD into My Music, with titles and cover looked up online.";

#[derive(Clone, Debug, PartialEq)]
pub(super) enum RowState {
    Idle,
    Waiting,
    Working(String, f32),
    /// Saved; sectors that never read the same way twice.
    Saved(u32),
    Failed,
}

pub(super) struct RipRow {
    number: u8,
    start: u32,
    sectors: u32,
    on: bool,
    title: String,
    artist: String,
    state: RowState,
}

pub(super) struct Ripping {
    cancel: Arc<AtomicBool>,
    /// Rows being ripped, in order (indexes into `rows`).
    order: Vec<usize>,
    saved: Vec<PathBuf>,
    /// Send the tracks to this recorder tab when done.
    send_to: Option<u64>,
}

pub(super) struct RipWin {
    pub(super) open: bool,
    drives: Vec<CdDrive>,
    drive: usize,
    tx: Sender<RipEv>,
    rx: Receiver<RipEv>,
    reading: bool,
    /// Looking for CD drives (on the CD worker).
    listing: bool,
    /// Read the disc once the drives are known.
    read_after_listing: bool,
    /// How many of the files a rip would write exist already, for the
    /// paths with this hash; and the hash last asked about.
    existing: (u64, usize),
    existing_asked: u64,
    looking_up: bool,
    toc: Option<Toc>,
    note: Option<(Color32, String)>,
    releases: Vec<Release>,
    release: usize,
    cdtext: Option<CdText>,
    album: String,
    album_artist: String,
    year: String,
    disc_no: u32,
    rows: Vec<RipRow>,
    cover: Option<Vec<u8>>,
    cover_for: String,
    cover_tex: Option<egui::TextureHandle>,
    pub(super) ripping: Option<Ripping>,
    /// "Rip and send" is waiting for the files to be added to My Music.
    preview: bool,
}

impl RipWin {
    pub(super) fn new() -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        Self {
            open: false,
            drives: Vec::new(),
            drive: 0,
            tx,
            rx,
            reading: false,
            listing: false,
            read_after_listing: false,
            existing: (0, 0),
            existing_asked: 0,
            looking_up: false,
            toc: None,
            note: None,
            releases: Vec::new(),
            release: 0,
            cdtext: None,
            album: String::new(),
            album_artist: String::new(),
            year: String::new(),
            disc_no: 1,
            rows: Vec::new(),
            cover: None,
            cover_for: String::new(),
            cover_tex: None,
            ripping: None,
            preview: false,
        }
    }

    fn letter(&self) -> Option<String> {
        self.drives.get(self.drive).map(|d| d.letter.clone())
    }

    fn total_tracks(&self) -> u32 {
        self.rows.len() as u32
    }

    fn fields(&self, row: &RipRow) -> RipFields {
        let artist = if row.artist.trim().is_empty() { self.album_artist.clone() } else { row.artist.clone() };
        RipFields {
            album_artist: if self.album_artist.trim().is_empty() { artist.clone() } else { self.album_artist.clone() },
            artist,
            album: self.album.clone(),
            title: if row.title.trim().is_empty() { format!("Track {}", row.number) } else { row.title.clone() },
            year: self.year.clone(),
            track: row.number as u32,
            disc: self.disc_no,
        }
    }

    /// Fill in titles from a MusicBrainz release.
    fn apply_release(&mut self, i: usize) {
        let Some(r) = self.releases.get(i).cloned() else { return };
        self.release = i;
        self.album = r.title.clone();
        self.album_artist = r.artist.clone();
        self.year = r.year();
        self.disc_no = r.disc.max(1);
        for (k, row) in self.rows.iter_mut().enumerate() {
            if let Some((title, artist)) = r.tracks.get(k) {
                row.title = title.clone();
                row.artist = if *artist == r.artist { String::new() } else { artist.clone() };
            }
        }
    }

    fn apply_cd_text(&mut self) {
        let Some(t) = self.cdtext.clone() else { return };
        self.album = t.album.clone();
        self.album_artist = t.album_artist.clone();
        for row in &mut self.rows {
            let n = row.number as usize;
            row.title = t.titles.get(n).cloned().unwrap_or_default();
            let a = t.artists.get(n).cloned().unwrap_or_default();
            row.artist = if a == t.album_artist { String::new() } else { a };
        }
    }

    fn set_disc(&mut self, toc: Toc) {
        self.rows = toc
            .audio_tracks()
            .iter()
            .filter_map(|t| {
                let (start, sectors) = toc.span(t.number)?;
                Some(RipRow { number: t.number, start, sectors, on: true, title: String::new(), artist: String::new(), state: RowState::Idle })
            })
            .collect();
        self.toc = Some(toc);
        self.album.clear();
        self.album_artist.clear();
        self.year.clear();
        self.disc_no = 1;
        self.releases.clear();
        self.release = 0;
        self.cover = None;
        self.cover_for.clear();
        self.cover_tex = None;
    }

    fn clear_disc(&mut self) {
        self.toc = None;
        self.rows.clear();
        self.releases.clear();
        self.cdtext = None;
        self.cover = None;
        self.cover_tex = None;
        self.cover_for.clear();
    }

    /// A pretend disc for the screenshot preview.
    fn sample(&mut self) {
        let lengths = [212u32, 187, 245, 199, 263, 174, 228, 301, 192, 240];
        let mut start = 0;
        let tracks = lengths
            .iter()
            .enumerate()
            .map(|(i, secs)| {
                let t = cd::TocTrack { number: i as u8 + 1, start, audio: true };
                start += secs * 75;
                t
            })
            .collect();
        self.drives = vec![CdDrive { letter: "J:".into(), name: "USB CD/DVD writer (J:)".into() }];
        self.set_disc(Toc { tracks, leadout: start });
        // Typographic dashes, quotes and Japanese as MusicBrainz writes them.
        let titles = ["Harbour Lights", "Slow Tide (12″ mix)", "Paper Lanterns (港の灯り)", "North Window", "Signal Fires 19‐99", "Undertow", "Glasshouse", "The Long Way Home", "Coastline", "Last Ferry"];
        self.releases = vec![
            Release {
                id: "sample".into(),
                title: "Coastline Sessions".into(),
                artist: "Mira Okafor".into(),
                date: "2019-04-12".into(),
                country: "GB".into(),
                disc: 1,
                discs: 1,
                tracks: titles.iter().map(|t| (t.to_string(), "Mira Okafor".to_string())).collect(),
                has_cover: false,
            },
            Release { id: "sample2".into(), title: "Coastline Sessions (Deluxe)".into(), artist: "Mira Okafor".into(), date: "2020".into(), country: "US".into(), disc: 1, discs: 2, ..Default::default() },
        ];
        self.apply_release(0);
        self.rows[3].on = false;
        self.note = Some((GREEN, "Found on MusicBrainz.".into()));
        if std::env::var_os("DISC_HARBOR_PREVIEW_RIPPING").is_some() {
            for (i, row) in self.rows.iter_mut().enumerate() {
                row.state = match i {
                    0 | 1 => RowState::Saved(0),
                    2 => RowState::Working("Checking".into(), 0.72),
                    3 => RowState::Idle,
                    _ => RowState::Waiting,
                };
            }
            self.ripping = Some(Ripping { cancel: Arc::default(), order: vec![0, 1, 2, 4, 5, 6, 7, 8, 9], saved: Vec::new(), send_to: None });
        }
        self.preview = true;
    }
}

impl App {
    /// The "Add" tab was opened: read the CD in the drive, if one
    /// hasn't been read yet (nothing happens while a rip or a read is going on).
    pub(super) fn open_ripper(&mut self) {
        self.rip.open = true;
        if self.rip.ripping.is_some() || self.rip.reading || self.rip.looking_up || self.rip.listing {
            return;
        }
        if self.shot.is_some() {
            if !self.rip.rows.is_empty() {
                return;
            }
            self.rip.sample();
            return;
        }
        if self.rip.toc.is_none() {
            self.look_for_drives();
        }
    }

    /// Find the CD drives on the CD worker (a drive spinning up a disc can
    /// take seconds to say what it is), then read the disc in the chosen one.
    fn look_for_drives(&mut self) {
        self.rip.listing = true;
        self.rip.read_after_listing = true;
        rip::list_drives(self.rip.tx.clone(), self.ctx.clone());
    }

    fn read_cd(&mut self) {
        let Some(letter) = self.rip.letter() else {
            self.rip.note = Some((AMBER, if crate::cd::SUPPORTED { "No CD drive found. Plug in a CD drive and press Look again." } else { "Ripping CDs works on Windows and Linux for now." }.into()));
            return;
        };
        self.rip.clear_disc();
        self.rip.reading = true;
        self.rip.note = None;
        rip::read_disc(letter, self.rip.tx.clone(), self.ctx.clone());
    }

    /// Handle what the ripping jobs report (called every frame).
    pub(super) fn poll_rip(&mut self) {
        let events: Vec<RipEv> = self.rip.rx.try_iter().collect();
        for ev in events {
            match ev {
                RipEv::Drives(list) => {
                    self.rip.listing = false;
                    // Keep the same drive chosen if it's still there.
                    let was = self.rip.letter();
                    self.rip.drives = list;
                    self.rip.drive = was.and_then(|l| self.rip.drives.iter().position(|d| d.letter == l)).unwrap_or(0);
                    if std::mem::take(&mut self.rip.read_after_listing) && self.rip.ripping.is_none() {
                        self.read_cd();
                    }
                }
                RipEv::Existing(hash, n) => self.rip.existing = (hash, n),
                RipEv::Disc(letter, res) => {
                    if Some(&letter) != self.rip.letter().as_ref() {
                        continue;
                    }
                    self.rip.reading = false;
                    match res {
                        Ok((toc, text)) => {
                            self.rip.set_disc(toc);
                            self.rip.cdtext = text;
                            self.rip.apply_cd_text();
                            self.rip.looking_up = true;
                            self.rip.note = Some((DIM, "Looking up the titles on MusicBrainz...".into()));
                        }
                        Err(e) => self.rip.note = Some((AMBER, e)),
                    }
                }
                RipEv::Waiting(letter, msg) => {
                    if Some(&letter) == self.rip.letter().as_ref() {
                        self.rip.note = Some((DIM, msg));
                    }
                }
                RipEv::Releases(letter, res) => {
                    if Some(&letter) != self.rip.letter().as_ref() {
                        continue;
                    }
                    self.rip.looking_up = false;
                    let has_text = self.rip.cdtext.is_some();
                    match res {
                        Ok(list) if !list.is_empty() => {
                            let n = list.len();
                            self.rip.releases = list;
                            self.rip.apply_release(0);
                            let msg = if n > 1 { format!("Found {n} editions on MusicBrainz; pick the one that matches your CD.") } else { "Found on MusicBrainz.".to_string() };
                            self.rip.note = Some((GREEN, msg));
                        }
                        Ok(_) if has_text => self.rip.note = Some((DIM, "Not on MusicBrainz; the titles come from the CD itself (CD-Text).".into())),
                        Ok(_) => self.rip.note = Some((AMBER, "This CD isn't on MusicBrainz and has no titles of its own. Type them in below.".into())),
                        Err(e) => self.rip.note = Some((AMBER, format!("{e}. You can still type the titles in below."))),
                    }
                }
                RipEv::Cover(id, img) => {
                    let wanted = self.rip.releases.get(self.rip.release).map(|r| r.id.clone()).unwrap_or_default();
                    if id == wanted {
                        self.set_rip_cover(img, id);
                    }
                }
                RipEv::Progress(i, stage, f) => {
                    if let Some(row) = self.rip.ripping.as_ref().and_then(|r| r.order.get(i).copied()).and_then(|k| self.rip.rows.get_mut(k)) {
                        row.state = RowState::Working(stage, f);
                    }
                }
                RipEv::Saved(i, path, report) => {
                    if let Some(r) = &mut self.rip.ripping {
                        r.saved.push(path);
                        if let Some(row) = r.order.get(i).and_then(|k| self.rip.rows.get_mut(*k)) {
                            row.state = RowState::Saved(report.unsure);
                        }
                    }
                }
                RipEv::Done(res) => {
                    let Some(r) = self.rip.ripping.take() else { continue };
                    for row in &mut self.rip.rows {
                        match row.state {
                            RowState::Working(..) => row.state = if res.is_ok() { RowState::Idle } else { RowState::Failed },
                            RowState::Waiting => row.state = RowState::Idle,
                            _ => {}
                        }
                    }
                    let unsure: u32 = self.rip.rows.iter().map(|r| if let RowState::Saved(u) = r.state { u } else { 0 }).sum();
                    let n = r.saved.len();
                    if !r.saved.is_empty() {
                        self.add_ripped(&r.saved);
                    }
                    match res {
                        Ok(()) => {
                            let mut msg = format!("Ripped {n} track(s) into My Music.");
                            if unsure > 0 {
                                msg.push_str(&format!(" {unsure} sector(s) never read the same way twice; the CD may be scratched, so listen for clicks."));
                            }
                            self.rip.note = Some((if unsure > 0 { AMBER } else { GREEN }, msg.clone()));
                            self.info(msg);
                            if let Some(dev) = r.send_to {
                                self.send_ripped(dev, &r.saved);
                            }
                        }
                        Err(e) if e == device::CANCELLED => {
                            self.rip.note = Some((AMBER, format!("Stopped. {n} track(s) were saved and added to My Music.")));
                        }
                        Err(e) => {
                            self.rip.note = Some((RED, format!("{e}. {n} track(s) were saved before it stopped.")));
                            self.error(e);
                        }
                    }
                }
                RipEv::Ejected(res) => match res {
                    Ok(()) => {
                        self.rip.clear_disc();
                        self.rip.note = Some((DIM, "The CD was ejected. Put in the next one and press Read CD.".into()));
                    }
                    Err(e) => self.rip.note = Some((AMBER, e)),
                },
            }
        }
    }

    fn set_rip_cover(&mut self, img: Option<Vec<u8>>, id: String) {
        self.rip.cover_for = id;
        self.rip.cover_tex = None;
        self.rip.cover = img;
        let Some(bytes) = &self.rip.cover else { return };
        if let Ok(im) = image::load_from_memory(bytes) {
            let im = im.thumbnail(256, 256).to_rgba8();
            let ci = egui::ColorImage::from_rgba_unmultiplied([im.width() as usize, im.height() as usize], im.as_raw());
            self.rip.cover_tex = Some(self.ctx.load_texture("rip-cover", ci, Default::default()));
        } else {
            self.rip.cover = None;
        }
    }

    /// Put the new files in My Music.
    pub(super) fn add_ripped(&mut self, paths: &[PathBuf]) {
        let root = self.settings.rip_root();
        let covered = self.settings.folders.iter().any(|f| root.starts_with(f));
        if !covered && self.settings.folders.len() < 64 {
            // The rip folder becomes one of the music folders.
            self.settings.folders.push(root);
        }
        self.add_files(paths.to_vec());
    }

    /// Select the ripped tracks and send them to a recorder tab.
    fn send_ripped(&mut self, dev: u64, paths: &[PathBuf]) {
        if !self.all_devs().any(|d| d.id == dev) {
            self.error("The recorder was unplugged; the tracks are in My Music to send later");
            return;
        }
        self.select_dev(dev);
        self.lib_sel = self.library.iter().enumerate().filter(|(_, t)| t.path.as_ref().is_some_and(|p| paths.contains(p))).map(|(i, _)| i).collect();
        self.send_selected();
    }

    /// The recorder on screen can take tracks now: (tab id, its name).
    fn rip_send_target(&self) -> Option<(u64, String)> {
        let ready = (self.connected() && self.dev.disc.is_some()) || self.himd_active();
        ready.then(|| (self.dev.id, self.dev.label.clone()))
    }

    fn start_rip(&mut self, send_to: Option<u64>) {
        let Some(letter) = self.rip.letter() else { return };
        let flac = self.settings.rip_format == 0;
        let ext = if flac { "flac" } else { "wav" };
        let root = self.settings.rip_root();
        let pattern = self.settings.rip_pattern.clone();
        let mut order = Vec::new();
        let mut tracks = Vec::new();
        for (k, row) in self.rip.rows.iter().enumerate() {
            if !row.on {
                continue;
            }
            let fields = self.rip.fields(row);
            let path = rip_path(&root, &pattern, &fields, ext);
            tracks.push(PlanTrack { start: row.start, sectors: row.sectors, fields, path });
            order.push(k);
        }
        if tracks.is_empty() {
            self.rip.note = Some((AMBER, "Tick at least one track to rip.".into()));
            return;
        }
        for &k in &order {
            self.rip.rows[k].state = RowState::Waiting;
        }
        for row in &mut self.rip.rows {
            if !row.on {
                row.state = RowState::Idle;
            }
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let plan = Plan {
            letter,
            tracks,
            flac,
            verify: self.settings.rip_verify,
            cover: self.rip.cover.clone(),
            cover_file: self.settings.rip_cover_file,
            eject: self.settings.rip_eject,
            total_tracks: self.rip.total_tracks(),
        };
        self.rip.note = None;
        self.rip.ripping = Some(Ripping { cancel: cancel.clone(), order, saved: Vec::new(), send_to });
        rip::run(plan, cancel, self.rip.tx.clone(), self.ctx.clone());
    }

    /// While a CD is being ripped: (the track being ripped, how many).
    pub(super) fn rip_progress(&self) -> Option<(usize, usize)> {
        let r = self.rip.ripping.as_ref()?;
        let done = r.order.iter().filter(|k| matches!(self.rip.rows[**k].state, RowState::Saved(_))).count();
        Some(((done + 1).min(r.order.len()), r.order.len()))
    }

    /// The "Add" tab of My Music: music folders and single files from
    /// this computer, and ripping a CD. Everything here carries on in the
    /// background while you browse and listen on the other tab.
    pub(super) fn add_music_tab(&mut self, ui: &mut egui::Ui) {
        // Three parts, one at a time: music already on this computer, CDs,
        // and records or tapes played into the computer.
        ui.horizontal(|ui| {
            let ripping = self.rip_progress().map(|(d, n)| format!("Rip a CD  ·  {d}/{n}"));
            let recording = self.rec_status().map(|s| format!("Line in  ·  {s}"));
            for (t, label, tip) in [
                (0u8, "Files and Folders".to_string(), FILES_INTRO),
                (1u8, ripping.unwrap_or_else(|| "Rip a CD".to_string()), RIP_INTRO),
                (2u8, recording.unwrap_or_else(|| "Line in".to_string()), super::recui::INTRO),
            ] {
                let on = self.add_tab == t;
                let text = RichText::new(label).size(13.0);
                let text = if on { text.color(ACCENT).strong() } else { text.color(DIM) };
                let r = ui.add(egui::Button::new(text).frame(false)).on_hover_text(tip);
                if on {
                    // Underlined, like a tab.
                    let y = r.rect.bottom() + 1.0;
                    ui.painter().line_segment([Pos2::new(r.rect.left(), y), Pos2::new(r.rect.right(), y)], egui::Stroke::new(2.0, ACCENT));
                }
                if r.clicked() && !on {
                    self.add_tab = t;
                    if t == 1 {
                        self.open_ripper();
                    }
                }
                ui.add_space(10.0);
            }
        });
        ui.add_space(6.0);
        if self.add_tab == 2 {
            let mut area = egui::ScrollArea::vertical().id_salt("add-record").auto_shrink([false, false]);
            if let Some(y) = std::env::var("DISC_HARBOR_PREVIEW_SCROLL").ok().and_then(|v| v.parse::<f32>().ok()).filter(|_| self.shot.is_some()) {
                // For screenshots of the lower part.
                area = area.vertical_scroll_offset(y);
            }
            area.show(ui, |ui| {
                self.record_panel(ui);
            });
            return;
        }
        if self.add_tab == 1 {
            egui::ScrollArea::vertical().id_salt("add-rip").auto_shrink([false, false]).show(ui, |ui| {
                self.rip_panel(ui);
            });
            return;
        }
        egui::ScrollArea::vertical().id_salt("add-music").auto_shrink([false, false]).show(ui, |ui| {
            ui.horizontal(|ui| {
                // The first step: stands out until there is a music folder.
                let first = self.settings.folders.is_empty();
                let add_folder = if first { egui::Button::new(RichText::new("Add folder").color(BG).strong()).fill(ACCENT) } else { egui::Button::new("Add folder") };
                if ui.add(add_folder).on_hover_text("Choose a folder of music; everything in it (and in the folders inside it) is added").clicked() {
                    let ctx = ui.ctx().clone();
                    self.add_folder(&ctx);
                }
                if ui.button("Add files").on_hover_text("Add single music files that aren't in a music folder").clicked() {
                    if let Some(files) = rfd::FileDialog::new().add_filter("Music", crate::audio::AUDIO_EXTENSIONS).pick_files() {
                        self.add_files(files);
                    }
                }
                if ui.add_enabled(self.net_add.is_none(), egui::Button::new("Add network folder")).on_hover_text(NET_TIP).clicked() {
                    self.net_add = Some(super::NetAdd::default());
                }
                super::recui::info(ui, FILES_INTRO);
            });
            self.net_add_panel(ui);
            let mut remove = None;
            let mut reconnect = None;
            for (i, f) in self.settings.folders.iter().enumerate() {
                let net = self.settings.network.iter().find(|n| n.path == *f);
                let missing = self.scan_unreachable.contains(f);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(if net.is_some() { "Network" } else { "Folder" }).size(11.5).color(DIM));
                    let shown = net.map(|n| n.address.clone()).unwrap_or_else(|| f.display().to_string());
                    let l = ui.label(RichText::new(shown).size(12.5).color(TEXT));
                    if net.is_some() {
                        l.on_hover_text(format!("Opened as {}", f.display()));
                    }
                    if missing {
                        ui.label(RichText::new("not connected").size(11.5).color(AMBER))
                            .on_hover_text("This folder couldn't be opened at the last check, so its tracks were kept as they were");
                        if ui.small_button("Connect").on_hover_text("Connect to it again").clicked() {
                            reconnect = Some(net.map(|n| n.address.clone()).unwrap_or_else(|| f.display().to_string()));
                        }
                    }
                    if ui.small_button("Remove").on_hover_text("Stop showing this folder in My Music (nothing is deleted)").clicked() {
                        remove = Some(i);
                    }
                });
            }
            if !self.settings.files.is_empty() {
                ui.label(RichText::new(format!("Plus {} single file(s) added by hand.", self.settings.files.len())).size(12.0).color(DIM));
            }
            if let Some(address) = reconnect {
                self.net_add = Some(super::NetAdd { address, ..Default::default() });
                self.connect_net_folder();
            }
            if let Some(i) = remove {
                let gone = self.settings.folders.remove(i);
                self.settings.network.retain(|n| n.path != gone);
                self.scan_unreachable.retain(|p| *p != gone);
                self.settings.save();
                let ctx = ui.ctx().clone();
                self.rescan(&ctx);
            }
        });
    }

    /// The CD ripper (drive, titles, tracks, where to save).
    fn rip_panel(&mut self, ui: &mut egui::Ui) {
        let busy = self.rip.ripping.is_some();
        {
            {
                // Drive and disc.
                ui.horizontal_wrapped(|ui| {
                    let tip = if busy { format!("{RIP_INTRO}\n\nRipping carries on in the background: you can browse and listen meanwhile.") } else { RIP_INTRO.to_string() };
                    ui.label(RichText::new("CD drive").color(DIM)).on_hover_text(&tip);
                    super::recui::info(ui, &tip);
                    let names: Vec<String> = self.rip.drives.iter().map(|d| d.name.clone()).collect();
                    let current = names.get(self.rip.drive).cloned().unwrap_or_else(|| "No CD drive found".into());
                    let mut pick = self.rip.drive;
                    ui.add_enabled_ui(!busy && names.len() > 1, |ui| {
                        egui::ComboBox::from_id_salt("rip-drive").width(220.0).selected_text(current).show_ui(ui, |ui| {
                            for (i, n) in names.iter().enumerate() {
                                ui.selectable_value(&mut pick, i, n);
                            }
                        });
                    });
                    if pick != self.rip.drive {
                        self.rip.drive = pick;
                        self.read_cd();
                    }
                    if self.rip.drives.is_empty() {
                        if ui.add_enabled(!busy && !self.rip.listing, egui::Button::new("Look again")).clicked() && !self.rip.preview {
                            self.look_for_drives();
                        }
                    } else {
                        if ui.add_enabled(!busy && !self.rip.reading, egui::Button::new("Read CD")).on_hover_text("Read the CD in the drive again").clicked() && !self.rip.preview {
                            self.read_cd();
                        }
                        if ui.add_enabled(!busy, egui::Button::new("Eject")).clicked() && !self.rip.preview {
                            if let Some(l) = self.rip.letter() {
                                rip::eject(l, self.rip.tx.clone(), self.ctx.clone());
                            }
                        }
                    }
                    if self.rip.listing || self.rip.reading || self.rip.looking_up {
                        ui.add(egui::Spinner::new().size(14.0));
                        let what = if self.rip.listing {
                            "Looking for CD drives..."
                        } else if self.rip.reading {
                            "Reading the CD..."
                        } else {
                            "Looking up titles..."
                        };
                        ui.label(RichText::new(what).size(12.0).color(DIM));
                    }
                });
                if let Some((color, text)) = &self.rip.note {
                    ui.label(RichText::new(text).size(12.0).color(*color));
                }
                if self.rip.rows.is_empty() {
                    ui.add_space(8.0);
                    return;
                }
                ui.separator();
                self.rip_album_section(ui, busy);
                ui.separator();
                self.rip_track_list(ui, busy);
                ui.separator();
                self.rip_save_section(ui, busy);
            }
        }
    }

    fn rip_album_section(&mut self, ui: &mut egui::Ui, busy: bool) {
        ui.horizontal_top(|ui| {
            // Cover.
            let (rect, resp) = ui.allocate_exact_size(Vec2::splat(112.0), Sense::click());
            let painter = ui.painter_at(rect);
            match &self.rip.cover_tex {
                Some(tex) => {
                    painter.image(tex.id(), rect, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
                }
                None => {
                    painter.rect_filled(rect, CornerRadius::same(6), PANEL);
                    draw_disc_icon(&painter, rect.shrink(30.0), LINE);
                    painter.text(rect.center_bottom() - Vec2::new(0.0, 8.0), Align2::CENTER_BOTTOM, "No cover", FontId::proportional(11.0), DIM);
                }
            }
            if resp.on_hover_text("Click to choose a cover picture from your computer").clicked() && !busy {
                if let Some(f) = rfd::FileDialog::new().add_filter("Pictures", &["jpg", "jpeg", "png"]).pick_file() {
                    match std::fs::read(&f) {
                        Ok(bytes) => self.set_rip_cover(Some(bytes), "file".into()),
                        Err(e) => self.error(format!("Couldn't read that picture ({e})")),
                    }
                }
            }
            ui.add_space(10.0);
            ui.vertical(|ui| {
                if self.rip.releases.len() > 1 {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Edition").color(DIM));
                        let labels: Vec<String> = self.rip.releases.iter().map(|r| r.label()).collect();
                        let mut pick = self.rip.release;
                        ui.add_enabled_ui(!busy, |ui| {
                            egui::ComboBox::from_id_salt("rip-release").width((ui.available_width() - 8.0).clamp(140.0, 420.0)).selected_text(labels[self.rip.release].clone()).show_ui(ui, |ui| {
                                for (i, l) in labels.iter().enumerate() {
                                    ui.selectable_value(&mut pick, i, l);
                                }
                            });
                        });
                        if pick != self.rip.release {
                            self.rip.apply_release(pick);
                            let r = &self.rip.releases[pick];
                            if r.has_cover && r.id != self.rip.cover_for && !self.rip.preview {
                                rip::fetch_cover(r.id.clone(), self.rip.tx.clone(), self.ctx.clone());
                            }
                        }
                    });
                }
                // The boxes fill the room there is (up to 400 px).
                let box_w = (ui.available_width() - 56.0).clamp(120.0, 400.0);
                egui::Grid::new("rip-album").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
                    ui.label(RichText::new("Album").color(DIM));
                    ui.add_enabled(!busy, egui::TextEdit::singleline(&mut self.rip.album).hint_text("Album title").desired_width(box_w));
                    ui.end_row();
                    ui.label(RichText::new("Artist").color(DIM));
                    ui.add_enabled(!busy, egui::TextEdit::singleline(&mut self.rip.album_artist).hint_text("Album artist").desired_width(box_w));
                    ui.end_row();
                    ui.label(RichText::new("Year").color(DIM));
                    ui.horizontal(|ui| {
                        ui.add_enabled(!busy, egui::TextEdit::singleline(&mut self.rip.year).desired_width(60.0));
                        ui.label(RichText::new("Disc").color(DIM));
                        ui.add_enabled(!busy, egui::DragValue::new(&mut self.rip.disc_no).range(1..=99));
                    });
                    ui.end_row();
                });
            });
        });
    }

    fn rip_track_list(&mut self, ui: &mut egui::Ui, busy: bool) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Tracks").strong());
            let on = self.rip.rows.iter().filter(|r| r.on).count();
            let secs: f64 = self.rip.rows.iter().filter(|r| r.on).map(|r| r.sectors as f64 / 75.0).sum();
            ui.label(RichText::new(format!("{on} of {} ticked, {}", self.rip.rows.len(), fmt_time(secs))).size(12.0).color(DIM));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add_enabled(!busy, egui::Button::new("None").small()).clicked() {
                    self.rip.rows.iter_mut().for_each(|r| r.on = false);
                }
                if ui.add_enabled(!busy, egui::Button::new("All").small()).clicked() {
                    self.rip.rows.iter_mut().for_each(|r| r.on = true);
                }
            });
        });
        let album_artist = self.rip.album_artist.clone();
        // Column widths (tick, #, title, artist, length): title and artist
        // share what's left after the rest and the progress column.
        let spare = (ui.available_width() - 22.0 - 24.0 - 44.0 - 96.0 - 6.0 * ui.spacing().item_spacing.x).max(200.0);
        let w: [f32; 5] = [22.0, 24.0, (spare * 0.6).min(270.0), (spare * 0.4).min(170.0), 44.0];
        egui::ScrollArea::vertical().id_salt("rip-tracks").max_height(250.0).auto_shrink([false, true]).show(ui, |ui| {
            #[allow(non_snake_case)]
            let W = w;
            let small = |ui: &mut egui::Ui, w: f32, text: RichText| {
                ui.add_sized([w, 18.0], egui::Label::new(text));
            };
            ui.horizontal(|ui| {
                small(ui, W[0], RichText::new(""));
                small(ui, W[1], RichText::new("#").size(11.0).color(DIM));
                ui.add_sized([W[2], 18.0], egui::Label::new(RichText::new("Title").size(11.0).color(DIM)));
                ui.add_sized([W[3], 18.0], egui::Label::new(RichText::new("Artist (if not the album's)").size(11.0).color(DIM)));
                small(ui, W[4], RichText::new("Length").size(11.0).color(DIM));
            });
            for row in &mut self.rip.rows {
                ui.horizontal(|ui| {
                    ui.add_enabled_ui(!busy, |ui| {
                        ui.add_sized([W[0], 20.0], egui::Checkbox::without_text(&mut row.on));
                    });
                    small(ui, W[1], RichText::new(format!("{:02}", row.number)).color(DIM));
                    let hint = format!("Track {}", row.number);
                    ui.add_enabled_ui(!busy, |ui| {
                        ui.add_sized([W[2], 20.0], egui::TextEdit::singleline(&mut row.title).hint_text(hint));
                        ui.add_sized([W[3], 20.0], egui::TextEdit::singleline(&mut row.artist).hint_text(album_artist.as_str()));
                    });
                    small(ui, W[4], RichText::new(fmt_time(row.sectors as f64 / 75.0)).color(DIM));
                    match &row.state {
                        RowState::Idle => {
                            ui.label("");
                        }
                        RowState::Waiting => {
                            ui.label(RichText::new("waiting").size(11.0).color(DIM));
                        }
                        RowState::Working(stage, f) => {
                            ui.add(egui::ProgressBar::new(*f).desired_width(90.0).desired_height(14.0).text(RichText::new(stage.as_str()).size(10.0)).fill(ACCENT_DIM));
                        }
                        RowState::Saved(0) => {
                            ui.label(RichText::new("saved").size(11.0).color(GREEN));
                        }
                        RowState::Saved(n) => {
                            ui.label(RichText::new("saved, may click").size(11.0).color(AMBER)).on_hover_text(format!("{n} sector(s) never read the same way twice"));
                        }
                        RowState::Failed => {
                            ui.label(RichText::new("not saved").size(11.0).color(RED));
                        }
                    }
                });
            }
        });
    }

    fn rip_save_section(&mut self, ui: &mut egui::Ui, busy: bool) {
        let mut changed = false;
        egui::Grid::new("rip-save").num_columns(2).spacing([8.0, 5.0]).show(ui, |ui| {
            ui.label(RichText::new("Format").color(DIM));
            ui.horizontal(|ui| {
                ui.add_enabled_ui(!busy, |ui| {
                    changed |= ui.radio_value(&mut self.settings.rip_format, 0, "FLAC").on_hover_text("Lossless: exactly the CD's sound in about half the space, with titles and cover inside the file").changed();
                    changed |= ui.radio_value(&mut self.settings.rip_format, 1, "WAV").on_hover_text("Uncompressed: exactly the CD's sound, larger files, titles only in the file names").changed();
                    ui.add_space(12.0);
                    changed |= ui.checkbox(&mut self.settings.rip_verify, "Read twice to check").on_hover_text("Reads every part of the CD twice and compares, re-reading anything that differs. Slower, but catches scratches.").changed();
                    changed |= ui.checkbox(&mut self.settings.rip_eject, "Eject when done").changed();
                });
            });
            ui.end_row();
            ui.label(RichText::new("Save in").color(DIM));
            ui.horizontal(|ui| {
                let root = self.settings.rip_root();
                ui.label(RichText::new(root.display().to_string()).color(TEXT));
                if ui.add_enabled(!busy, egui::Button::new("Change...").small()).clicked() {
                    if let Some(dir) = rfd::FileDialog::new().set_title("Where should ripped CDs go?").set_directory(&root).pick_folder() {
                        self.settings.rip_folder = Some(dir);
                        changed = true;
                    }
                }
            });
            ui.end_row();
            ui.label(RichText::new("File names").color(DIM));
            ui.horizontal(|ui| {
                let pw = (ui.available_width() - 90.0).clamp(160.0, 330.0);
                changed |= ui.add_enabled(!busy, egui::TextEdit::singleline(&mut self.settings.rip_pattern).desired_width(pw)).changed();
                ui.label(RichText::new("?").color(ACCENT)).on_hover_text(
                    "Use / for folders. You can use:\n{albumartist}  {artist}  {album}  {title}\n{tracknumber}  {year}  {discnumber}",
                );
                if self.settings.rip_pattern != library::DEFAULT_RIP_PATTERN && ui.add_enabled(!busy, egui::Button::new("Default").small()).clicked() {
                    self.settings.rip_pattern = library::DEFAULT_RIP_PATTERN.to_string();
                    changed = true;
                }
            });
            ui.end_row();
            // An example of where the first ticked track goes.
            let ext = if self.settings.rip_format == 0 { "flac" } else { "wav" };
            let root = self.settings.rip_root();
            let paths: Vec<PathBuf> = self.rip.rows.iter().filter(|r| r.on).map(|r| rip_path(&root, &self.settings.rip_pattern, &self.rip.fields(r), ext)).collect();
            if let Some(first) = paths.first() {
                ui.label("");
                let shown = first.strip_prefix(&root).unwrap_or(first).display().to_string();
                ui.vertical(|ui| {
                    ui.label(RichText::new(format!("e.g. {shown}")).size(12.0).color(DIM));
                    // Checked away from the window (the rip folder is often on a
                    // network drive), again only when the names change.
                    let existing = if self.rip.preview || busy {
                        0
                    } else {
                        use std::hash::{Hash, Hasher};
                        let mut h = std::collections::hash_map::DefaultHasher::new();
                        paths.hash(&mut h);
                        let hash = h.finish();
                        if self.rip.existing_asked != hash {
                            self.rip.existing_asked = hash;
                            rip::count_existing(hash, paths.clone(), self.rip.tx.clone(), self.ctx.clone());
                        }
                        if self.rip.existing.0 == hash { self.rip.existing.1 } else { 0 }
                    };
                    if existing > 0 {
                        ui.label(RichText::new(format!("{existing} of these files already exist and will be replaced.")).size(12.0).color(AMBER));
                    }
                });
                ui.end_row();
            }
        });
        if changed {
            self.settings.save();
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if let Some(r) = &self.rip.ripping {
                let n = r.order.len();
                let done: f32 = r.order.iter().map(|k| match &self.rip.rows[*k].state {
                    RowState::Saved(_) => 1.0,
                    RowState::Working(_, f) => *f,
                    _ => 0.0,
                }).sum();
                let to = r.send_to.map(|d| format!(", then sending to {}", self.dev_label(d))).unwrap_or_default();
                ui.add(egui::ProgressBar::new(done / n.max(1) as f32).desired_width((ui.available_width() - 60.0).clamp(160.0, 360.0)).text(format!("Ripping {} of {}{to}", (r.order.iter().filter(|k| matches!(self.rip.rows[**k].state, RowState::Saved(_))).count() + 1).min(n), n)).fill(ACCENT_DIM));
                if ui.button("Stop").on_hover_text("Stop after keeping the tracks already saved").clicked() {
                    r.cancel.store(true, Ordering::Relaxed);
                }
                return;
            }
            let any = self.rip.rows.iter().any(|r| r.on);
            if ui.add_enabled(any, egui::Button::new(RichText::new("Rip to My Music").strong()).fill(ACCENT_DIM)).clicked() && !self.rip.preview {
                self.start_rip(None);
            }
            match self.rip_send_target() {
                Some((id, name)) => {
                    if ui.add_enabled(any, egui::Button::new(format!("Rip and send to {name}"))).on_hover_text("When ripping is done, the tracks are recorded onto the disc in that recorder").clicked() && !self.rip.preview {
                        self.start_rip(Some(id));
                    }
                }
                None => {
                    ui.add_enabled(false, egui::Button::new("Rip and send to MiniDisc")).on_disabled_hover_text("Connect a recorder with a disc in it (the tab on screen) to send straight after ripping");
                }
            }
        });
    }
}
