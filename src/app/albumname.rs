//! "Name from album": a disc recorded without titles gets its name and
//! track names from the album on it. The person types the album (and
//! artist); MusicBrainz is searched, the likeliest editions are checked
//! against the disc's track lengths, and the best one fills an editable
//! list, so the names can be put right before they're written.

use super::*;
use crate::lineup::{self, Pick};
use crate::lookup::{self, FoundRelease, ReleaseInfo};

/// How many editions are checked against the track lengths by themselves.
const CHECK_MOST: usize = 6;

enum NameEv {
    Waiting(String),
    Found(Result<Vec<FoundRelease>, String>),
    /// Checking the editions: (checked so far, of).
    Checking(usize, usize),
    /// How many of the disc's tracks edition `i` explains.
    Checked(usize, usize),
    /// An edition's tracks (`Some(i)`: it's found[i]).
    Details(Option<usize>, Result<ReleaseInfo, String>),
}

/// One disc track's new name.
struct Row {
    title: String,
    artist: String,
    /// The album's length for it ("—": none).
    album_time: String,
    /// The lengths agree.
    fits: bool,
    /// What it is on the album, for its hover text.
    about: String,
}

#[derive(Default)]
pub(super) struct AlbumNamer {
    open: bool,
    focus: bool,
    album: String,
    artist: String,
    busy: Option<String>,
    note: Option<(Color32, String)>,
    found: Vec<FoundRelease>,
    picked: Option<usize>,
    release: Option<ReleaseInfo>,
    /// How many disc tracks each checked edition explains.
    fits: Vec<Option<usize>>,
    /// Lined up by the best guess from the lengths (else in order).
    guess: bool,
    /// In order: which album track goes on disc track 1 (from 0).
    offset: usize,
    disc_title: String,
    rows: Vec<Row>,
    /// "Artist - Title" in each track's name.
    with_artist: bool,
    rx: Option<Receiver<NameEv>>,
    tx: Option<Sender<NameEv>>,
    /// For screenshots: open filled in once the demo disc is there.
    pub(super) preview_pending: bool,
}

/// How well an edition explains the disc: (in order from the best first
/// track, and how many agree; how many agree by the best guess).
fn how_well(disc: &[f64], album: &[f64]) -> ((usize, usize), usize) {
    (lineup::best_offset(disc, album), lineup::fits(&lineup::best_guess(disc, album)))
}

/// The most disc tracks an edition explains, either way.
fn score(disc: &[f64], album: &[f64]) -> usize {
    let ((_, a), b) = how_well(disc, album);
    a.max(b)
}

/// The tracks have different artists (a compilation).
fn various(r: &ReleaseInfo) -> bool {
    r.tracks.iter().any(|t| !t.artist.is_empty() && t.artist != r.artist)
}

impl App {
    /// Open "Name from album" for the disc on the right.
    pub(super) fn open_album_namer(&mut self) {
        let title = self.namer_disc().map(|d| d.title.trim().to_string()).unwrap_or_default();
        let (artist, album) = title.split_once(" - ").map(|(a, b)| (a.trim().to_string(), b.trim().to_string())).unwrap_or((String::new(), title));
        let (tx, rx) = std::sync::mpsc::channel();
        self.namer = AlbumNamer { open: true, focus: true, album, artist, tx: Some(tx), rx: Some(rx), ..Default::default() };
    }

    /// For screenshots: the window filled in as if Face Value-like album
    /// had been found for the demo disc.
    pub(super) fn preview_album_namer(&mut self) {
        self.open_album_namer();
        let n = &mut self.namer;
        n.album = "Harbour Lights".into();
        n.artist = "The Night Ferries".into();
        n.focus = false;
        let songs = [("Morning Static", 456.0), ("Cassette Weather", 188.4), ("Neon Rain", 311.0), ("Late Bus", 240.0), ("Quiet Machines", 276.6), ("Shoreline Tape", 243.0)];
        let r = ReleaseInfo {
            id: "preview".into(),
            title: "Harbour Lights".into(),
            artist: "The Night Ferries".into(),
            date: "1981-02-13".into(),
            format: "CD".into(),
            discs: 1,
            tracks: songs
                .iter()
                .enumerate()
                .map(|(i, (t, s))| lookup::RelTrack { number: (i + 1).to_string(), title: t.to_string(), artist: "The Night Ferries".into(), secs: *s, disc: 1, position: i as u32 + 1, recording: String::new() })
                .collect(),
            has_cover: false,
        };
        n.found = vec![
            FoundRelease { id: "preview".into(), title: r.title.clone(), artist: r.artist.clone(), date: r.date.clone(), country: "GB".into(), format: "CD".into(), tracks: 6 },
            FoundRelease { id: "other".into(), title: r.title.clone(), artist: r.artist.clone(), date: "1981".into(), country: "GB".into(), format: "12\" Vinyl".into(), tracks: 7 },
        ];
        n.picked = Some(0);
        self.namer_use_release(r);
    }

    fn namer_send(&self) -> Option<(Sender<NameEv>, egui::Context)> {
        self.namer.tx.clone().map(|t| (t, self.ctx.clone()))
    }

    /// Search MusicBrainz, then check the likeliest editions' track lengths.
    fn namer_search(&mut self) {
        let Some((tx, ctx)) = self.namer_send() else { return };
        if self.namer.album.trim().is_empty() {
            self.namer.note = Some((AMBER, "Type the album's name first".into()));
            return;
        }
        let disc: Vec<f64> = self.namer_disc_lens();
        let (album, artist) = (self.namer.album.clone(), self.namer.artist.clone());
        self.namer.busy = Some("Searching MusicBrainz...".into());
        self.namer.note = None;
        self.namer.found.clear();
        self.namer.picked = None;
        self.namer.release = None;
        self.namer.rows.clear();
        std::thread::spawn(move || {
            let send = |e: NameEv| {
                let _ = tx.send(e);
                ctx.request_repaint();
            };
            let waiting = |m: String| send(NameEv::Waiting(m));
            let found = match lookup::search_releases(&album, &artist, &waiting) {
                Ok(f) => f,
                Err(e) => return send(NameEv::Found(Err(e))),
            };
            // Same number of tracks as the disc first.
            let mut found = found;
            let n = disc.len();
            found.sort_by_key(|f| f.tracks.abs_diff(n));
            send(NameEv::Found(Ok(found.clone())));
            // The editions with the closest number of tracks, checked
            // against the disc's lengths: the best fit is shown.
            let check: Vec<usize> = (0..found.len()).take(CHECK_MOST).collect();
            let mut best: Option<(usize, usize, ReleaseInfo)> = None;
            for (k, &i) in check.iter().enumerate() {
                send(NameEv::Checking(k, check.len()));
                let Ok(r) = lookup::release_details(&found[i].id, &waiting) else { continue };
                let lens: Vec<f64> = r.tracks.iter().map(|t| t.secs).collect();
                let fit = score(&disc, &lens);
                send(NameEv::Checked(i, fit));
                if best.as_ref().is_none_or(|b| fit > b.1) {
                    let all = fit == n;
                    best = Some((i, fit, r));
                    if all {
                        break;
                    }
                }
            }
            match best {
                Some((i, _, r)) => send(NameEv::Details(Some(i), Ok(r))),
                None => send(NameEv::Details(None, Err("Couldn't read the album's tracks from MusicBrainz".into()))),
            }
        });
    }

    /// Show another edition.
    fn namer_pick(&mut self, i: usize) {
        let Some((tx, ctx)) = self.namer_send() else { return };
        let Some(id) = self.namer.found.get(i).map(|f| f.id.clone()) else { return };
        self.namer.picked = Some(i);
        self.namer.busy = Some("Reading the album's tracks...".into());
        std::thread::spawn(move || {
            let waiting = |m: String| {
                let _ = tx.send(NameEv::Waiting(m));
                ctx.request_repaint();
            };
            let _ = tx.send(NameEv::Details(Some(i), lookup::release_details(&id, &waiting)));
            ctx.request_repaint();
        });
    }

    fn namer_poll(&mut self) {
        let Some(rx) = &self.namer.rx else { return };
        let got: Vec<NameEv> = rx.try_iter().collect();
        for e in got {
            match e {
                NameEv::Waiting(m) => self.namer.busy = Some(m),
                NameEv::Found(Ok(f)) if f.is_empty() => {
                    self.namer.busy = None;
                    self.namer.note = Some((AMBER, "MusicBrainz doesn't know that album. Check the spelling, or try without the artist.".into()));
                }
                NameEv::Found(Ok(f)) => {
                    self.namer.fits = vec![None; f.len()];
                    self.namer.found = f;
                }
                NameEv::Checked(i, fit) => {
                    if let Some(s) = self.namer.fits.get_mut(i) {
                        *s = Some(fit);
                    }
                }
                NameEv::Found(Err(e)) => {
                    self.namer.busy = None;
                    self.namer.note = Some((RED, e));
                }
                NameEv::Checking(k, n) => self.namer.busy = Some(format!("Comparing the editions with the disc's track lengths ({} of {n})...", k + 1)),
                NameEv::Details(i, Ok(r)) => {
                    self.namer.busy = None;
                    self.namer.picked = i;
                    self.namer_use_release(r);
                }
                NameEv::Details(_, Err(e)) => {
                    self.namer.busy = None;
                    self.namer.note = Some((RED, e));
                }
            }
        }
    }

    fn namer_disc_lens(&self) -> Vec<f64> {
        self.namer_disc().map(|d| d.tracks.iter().map(|t| t.secs).collect()).unwrap_or_default()
    }

    /// The disc being named: the Net MD disc, or the Hi-MD disc shown.
    fn namer_disc(&self) -> Option<DiscInfo> {
        if self.connected() {
            return self.dev.disc.clone();
        }
        let h = self.dev.himd.as_ref().filter(|_| self.himd_active())?;
        Some(DiscInfo {
            title: h.title.clone(),
            tracks: h
                .tracks
                .iter()
                .map(|t| crate::device::DiscTrack { title: t.title.clone(), secs: t.secs, mode: "", stereo: true, protected: t.protected })
                .collect(),
            ..Default::default()
        })
    }

    /// The name as the disc will keep it: a Net MD disc simplifies accents,
    /// a Hi-MD disc keeps them.
    fn namer_as_stored(&self, name: &str) -> String {
        if self.himd_active() { name.trim().to_string() } else { crate::audio::md_safe_title(name) }
    }

    /// Fill the list from an edition, lined up the way it fits best: in
    /// order, or by the best guess when that explains more of the disc.
    fn namer_use_release(&mut self, r: ReleaseInfo) {
        let disc = self.namer_disc_lens();
        let lens: Vec<f64> = r.tracks.iter().map(|t| t.secs).collect();
        let ((offset, in_order), guessed) = how_well(&disc, &lens);
        self.namer.offset = offset;
        self.namer.guess = guessed > in_order;
        if let Some(s) = self.namer.picked.and_then(|i| self.namer.fits.get_mut(i)) {
            *s = Some(in_order.max(guessed));
        }
        self.namer.with_artist = various(&r);
        self.namer.disc_title = if r.artist.is_empty() { r.title.clone() } else { format!("{} - {}", r.artist, r.title) };
        self.namer.release = Some(r);
        self.namer.note = None;
        self.namer_fill_rows();
    }

    /// A name for each disc track: in order from `offset`, or by the best
    /// guess (split songs as parts, joined ones together).
    fn namer_fill_rows(&mut self) {
        let disc = self.namer_disc_lens();
        let Some(r) = &self.namer.release else { return };
        let lens: Vec<f64> = r.tracks.iter().map(|t| t.secs).collect();
        let placed = if self.namer.guess { lineup::best_guess(&disc, &lens) } else { lineup::in_order(&disc, &lens, self.namer.offset) };
        let time = |s: f64| if s > 0.0 { fmt_time(s) } else { "—".to_string() };
        self.namer.rows = placed
            .iter()
            .map(|p| {
                let (title, artist, album_time, about) = match p.pick {
                    Pick::Whole(j) => {
                        let t = &r.tracks[j];
                        (t.title.clone(), t.artist.clone(), time(t.secs), format!("Album track {}", t.number))
                    }
                    Pick::Part { j, k, of } => {
                        let t = &r.tracks[j];
                        (
                            format!("{} (part {})", t.title, k + 1),
                            t.artist.clone(),
                            format!("{} {}/{of}", time(t.secs), k + 1),
                            format!("Part {} of {of} of album track {} ({}): the song is split over {of} tracks on the disc, which together are as long as it", k + 1, t.number, time(t.secs)),
                        )
                    }
                    Pick::Joined { from, to } => {
                        let ts = &r.tracks[from..=to];
                        (
                            ts.iter().map(|t| t.title.as_str()).collect::<Vec<_>>().join(" / "),
                            ts[0].artist.clone(),
                            time(ts.iter().map(|t| t.secs).sum()),
                            format!("Album tracks {} to {} run together in one track on the disc", ts[0].number, ts[ts.len() - 1].number),
                        )
                    }
                    Pick::Unknown => (String::new(), String::new(), "—".to_string(), "No song on the album has this length: left empty, the track keeps its name".to_string()),
                };
                Row { title, artist, album_time, fits: p.fits, about }
            })
            .collect();
    }

    /// The name a row gives its track.
    fn namer_row_name(&self, row: &Row) -> String {
        let (t, a) = (row.title.trim(), row.artist.trim());
        if self.namer.with_artist && !a.is_empty() && !t.is_empty() { format!("{a} - {t}") } else { t.to_string() }
    }

    /// Write the names to the disc: (disc title, (track, name) for each changed one).
    fn namer_changes(&self) -> (Option<String>, Vec<(u16, String)>) {
        let Some(disc) = self.namer_disc() else { return (None, Vec::new()) };
        let title = self.namer.disc_title.trim().to_string();
        let disc_title = (!title.is_empty() && self.namer_as_stored(&title) != disc.title).then_some(title);
        let tracks = self
            .namer
            .rows
            .iter()
            .enumerate()
            .filter_map(|(i, row)| {
                let name = self.namer_row_name(row);
                let now = disc.tracks.get(i)?;
                (!name.is_empty() && self.namer_as_stored(&name) != now.title).then(|| (i as u16, name))
            })
            .collect();
        (disc_title, tracks)
    }

    pub(super) fn album_namer_window(&mut self, ctx: &egui::Context) {
        if self.namer.preview_pending && self.connected() && self.dev.disc.is_some() {
            self.preview_album_namer();
        }
        if !self.namer.open {
            return;
        }
        self.namer_poll();
        let Some(disc) = self.namer_disc() else {
            self.namer = AlbumNamer::default();
            return;
        };
        if self.namer.release.is_some() && self.namer.rows.len() != disc.tracks.len() {
            self.namer_fill_rows();
        }
        let mut open = true;
        let mut write = false;
        let mut close = false;
        let shown = egui::Window::new("Name the disc from an album")
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_width(780.0)
            .anchor(Align2::CENTER_CENTER, [0.0, -20.0])
            .show(ctx, |ui| {
                ui.label(RichText::new(format!(
                    "Which album is on this disc? Its track names are looked up on MusicBrainz and lined up with the disc's {} tracks by their lengths. Check and correct them, then write them to the disc.",
                    disc.tracks.len()
                )).size(12.0).color(DIM));
                ui.add_space(4.0);
                let searching = self.namer.busy.is_some();
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Album").color(DIM));
                    let r = ui.add(egui::TextEdit::singleline(&mut self.namer.album).desired_width(260.0).hint_text("e.g. Face Value"));
                    if self.namer.focus {
                        r.request_focus();
                        self.namer.focus = false;
                    }
                    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    ui.label(RichText::new("Artist").color(DIM));
                    let r2 = ui.add(egui::TextEdit::singleline(&mut self.namer.artist).desired_width(200.0).hint_text("e.g. Phil Collins"));
                    let enter = enter || (r2.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)));
                    if (ui.add_enabled(!searching, egui::Button::new("Search").fill(ACCENT_DIM)).clicked() || enter) && !searching {
                        self.namer_search();
                    }
                });
                if let Some(m) = &self.namer.busy {
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new().size(14.0));
                        ui.label(RichText::new(m).size(12.0).color(DIM));
                    });
                }
                if let Some((c, m)) = &self.namer.note {
                    ui.label(RichText::new(m).size(12.0).color(*c));
                }
                if !self.namer.found.is_empty() {
                    let mut pick = None;
                    let n = disc.tracks.len();
                    // "... — fits 13 of 13" once an edition has been checked.
                    let label = |i: usize| {
                        let f = &self.namer.found[i];
                        match self.namer.fits.get(i).copied().flatten() {
                            Some(k) if k == n => format!("✔ {}  — fits all {n} tracks", f.label()),
                            Some(k) => format!("{}  — fits {k} of {n}", f.label()),
                            None => f.label(),
                        }
                    };
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Edition").color(DIM));
                        let shown = self.namer.picked.filter(|i| *i < self.namer.found.len()).map(label).unwrap_or_else(|| "Choose one...".into());
                        egui::ComboBox::from_id_salt("namer-edition").width(600.0).selected_text(shown).show_ui(ui, |ui| {
                            for i in 0..self.namer.found.len() {
                                if ui.selectable_label(self.namer.picked == Some(i), label(i)).clicked() {
                                    pick = Some(i);
                                }
                            }
                        });
                    })
                    .response
                    .on_hover_text("The likeliest editions are compared with the disc's track lengths, and the one that fits best is chosen. Pick another to compare it too.");
                    if let Some(i) = pick.filter(|_| !searching) {
                        self.namer_pick(i);
                    }
                }
                if self.namer.release.is_some() {
                    ui.add_space(4.0);
                    self.namer_table(ui, &disc);
                    ui.add_space(6.0);
                }
                let (dt, tracks) = self.namer_changes();
                let n = tracks.len() + dt.is_some() as usize;
                let busy = self.dev.busy.is_some() || self.transferring() || self.dev.himd_busy;
                ui.horizontal(|ui| {
                    let label = match (dt.is_some(), tracks.len()) {
                        (_, 0) if n == 0 => "Write to the disc".to_string(),
                        (true, 0) => "Write the disc's name".to_string(),
                        (false, k) => format!("Write {k} track name{}", if k == 1 { "" } else { "s" }),
                        (true, k) => format!("Write the disc's name and {k} track name{}", if k == 1 { "" } else { "s" }),
                    };
                    if ui
                        .add_enabled(n > 0 && !busy && !searching, egui::Button::new(RichText::new(label).strong()).fill(ACCENT_DIM))
                        .on_disabled_hover_text(if busy { "Wait for the recorder to finish" } else { "Nothing to change yet" })
                        .clicked()
                    {
                        write = true;
                    }
                    if ui.button("Cancel").clicked() {
                        close = true;
                    }
                    if !self.himd_active() {
                        ui.label(RichText::new("Accents are simplified on the disc.").size(11.0).color(DIM));
                    }
                });
            });
        glass::title_icon(ctx, &shown, Icon::Magic, ACCENT);
        if write {
            let (dt, tracks) = self.namer_changes();
            if self.himd_active() {
                self.himd_rename_many(dt.clone(), tracks.clone());
            } else {
                if let Some(t) = &dt {
                    self.cmd(Cmd::RenameDisc(t.clone()));
                }
                for (i, name) in &tracks {
                    self.cmd(Cmd::RenameTrack(*i, name.clone()));
                }
            }
            let album = self.namer.release.as_ref().map(|r| r.title.clone()).unwrap_or_default();
            self.info(format!("Naming the disc from \"{album}\": {} track name{}{}", tracks.len(), if tracks.len() == 1 { "" } else { "s" }, if dt.is_some() { " and the disc's name" } else { "" }));
            close = true;
        }
        if close || !open {
            self.namer = AlbumNamer::default();
        }
    }

    /// The editable list: the disc's name, then each track's.
    fn namer_table(&mut self, ui: &mut egui::Ui, disc: &DiscInfo) {
        let Some(r) = self.namer.release.clone() else { return };
        let disc_lens: Vec<f64> = disc.tracks.iter().map(|t| t.secs).collect();
        let fit = self.namer.rows.iter().filter(|row| row.fits).count();
        let n = disc.tracks.len();
        let pieces = self.namer.rows.iter().filter(|row| row.about.starts_with("Part") || row.about.contains("run together")).count();
        let unknown = self.namer.rows.iter().filter(|row| row.album_time == "—").count();
        let (col, verdict) = if n > 0 && fit == n && pieces == 0 {
            (GREEN, format!("A good match: all {n} track lengths agree."))
        } else if n > 0 && fit == n {
            (GREEN, format!("A good match: all {n} tracks agree, counting songs split over two tracks or run together (marked in the Album column)."))
        } else if fit * 2 >= n {
            let extra = if unknown > 0 { format!(" {unknown} track{} not on the album {}.", if unknown == 1 { "" } else { "s" }, if unknown == 1 { "is" } else { "are" }) } else { String::new() };
            (AMBER, format!("{fit} of {n} tracks agree.{extra} Check the ones in amber, or try another edition."))
        } else {
            (RED, format!("Only {fit} of {n} track lengths agree: this is probably a different edition, or the disc holds something else."))
        };
        ui.label(RichText::new(verdict).size(12.0).color(col));
        ui.horizontal(|ui| {
            ui.label(RichText::new("Line up").color(DIM));
            let mut changed = ui
                .radio_value(&mut self.namer.guess, false, "In order")
                .on_hover_text("Disc track 1 is the album's first song (or the one chosen), and so on")
                .changed();
            changed |= ui
                .radio_value(&mut self.namer.guess, true, "Best guess from the lengths")
                .on_hover_text("Finds each disc track's song by its length: a song split over two tracks, songs run together, tracks that aren't on the album, songs missing from the disc")
                .changed();
            if !self.namer.guess && (r.tracks.len() > n || self.namer.offset > 0) {
                ui.label(RichText::new("· disc track 1 is album track").color(DIM));
                let most = r.tracks.len().saturating_sub(1);
                let mut first = self.namer.offset + 1;
                if ui.add(egui::DragValue::new(&mut first).range(1..=most + 1)).on_hover_text("For a disc holding part of the album").changed() {
                    self.namer.offset = first - 1;
                    changed = true;
                }
            }
            if changed {
                self.namer_fill_rows();
            }
        });
        ui.horizontal(|ui| {
            ui.label(RichText::new("Disc name").color(DIM));
            ui.add(egui::TextEdit::singleline(&mut self.namer.disc_title).desired_width(420.0));
        });
        ui.checkbox(&mut self.namer.with_artist, "Put the artist in each track's name (\"Artist - Title\")")
            .on_hover_text("Useful for compilations; for one artist's album the disc's name already says who it is");
        let gap = ui.spacing().item_spacing.x;
        const ALBUM_W: f64 = 74.0;
        let album_w = ALBUM_W as f32;
        let spare = (ui.available_width() - 28.0 - 48.0 - album_w - 4.0 * gap - 16.0).max(260.0);
        let (title_w, artist_w) = (spare * 0.62, spare * 0.38);
        ui.horizontal(|ui| {
            for (w, h) in [(28.0, "#"), (48.0, "Disc"), (album_w, "Album"), (title_w, "Title"), (artist_w, "Artist")] {
                ui.add_sized([w, 14.0], egui::Label::new(RichText::new(h).size(11.0).color(DIM)));
            }
        });
        egui::ScrollArea::vertical().max_height(340.0).auto_shrink([false, true]).show(ui, |ui| {
            for (i, row) in self.namer.rows.iter_mut().enumerate() {
                let d = disc_lens.get(i).copied().unwrap_or(0.0);
                let ok = row.fits;
                ui.horizontal(|ui| {
                    ui.add_sized([28.0, 20.0], egui::Label::new(RichText::new(format!("{:02}", i + 1)).color(DIM).monospace()));
                    ui.add_sized([48.0, 20.0], egui::Label::new(RichText::new(fmt_time(d)).color(TEXT)));
                    let tip = format!("{}.\n{}", row.about, if ok { "Its length agrees with the disc's track." } else { "Its length doesn't agree with the disc's track." });
                    ui.add_sized([album_w, 20.0], egui::Label::new(RichText::new(&row.album_time).color(if ok { GREEN } else { AMBER }))).on_hover_text(&tip);
                    let hint = if row.album_time == "—" { "(not on the album: leave empty to keep its name)" } else { "" };
                    ui.add_sized([title_w, 20.0], egui::TextEdit::singleline(&mut row.title).text_color(if ok { TEXT } else { AMBER }).hint_text(hint));
                    ui.add_sized([artist_w, 20.0], egui::TextEdit::singleline(&mut row.artist).text_color(DIM));
                });
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editions_are_scored_by_the_better_line_up() {
        // Face Value-like: 12 tracks, the disc recorded a second or two off.
        let album = [337.0, 237.0, 235.0, 198.0, 170.0, 322.0, 226.0, 153.0, 254.0, 155.0, 296.0, 287.0];
        let disc: Vec<f64> = album.iter().map(|s| s + 1.5).collect();
        assert_eq!(how_well(&disc, &album), ((0, 12), 12));
        // The first song split in two: in order hardly fits, the guess does.
        let mut split = vec![200.0, 137.0];
        split.extend(&disc[1..]);
        let ((_, in_order), guessed) = how_well(&split, &album);
        assert!(in_order <= 2 && guessed == 13);
        assert_eq!(score(&split, &album), 13);
        // A different album hardly fits either way (sums can agree by chance).
        let other = [100.0, 400.0, 120.0, 500.0, 90.0, 610.0];
        assert!(score(&disc[..6], &other) <= 3);
    }

    /// Asks the real MusicBrainz for the album on the person's disc (track
    /// lengths read off its screenshot) and prints how each edition fits.
    #[test]
    #[ignore]
    fn finds_a_real_album_for_a_disc() {
        let face_value: &[(u32, u32)] = &[(5, 37), (3, 57), (3, 55), (3, 18), (2, 50), (5, 22), (3, 46), (2, 33), (4, 14), (2, 35), (4, 56), (4, 47)];
        // The first ten of the 13 tracks the picture shows.
        let let_it_rain: &[(u32, u32)] = &[(2, 21), (1, 19), (3, 11), (3, 7), (5, 2), (3, 53), (3, 37), (2, 11), (4, 25), (3, 59)];
        for (album, artist, lens) in [("Face Value", "Phil Collins", face_value), ("Let It Rain", "Tracy Chapman", let_it_rain)] {
            let disc: Vec<f64> = lens.iter().map(|(m, s)| (m * 60 + s) as f64).collect();
            let mut found = lookup::search_releases(album, artist, &|m| println!("{m}")).unwrap();
            found.sort_by_key(|f| f.tracks.abs_diff(disc.len()));
            for f in found.iter().take(CHECK_MOST) {
                let r = lookup::release_details(&f.id, &|m| println!("{m}")).unwrap();
                let lens: Vec<f64> = r.tracks.iter().map(|t| t.secs).collect();
                let g = lineup::best_guess(&disc, &lens);
                println!("{} -> fit {:?}; guess {:?}", f.label(), how_well(&disc, &lens), g.iter().take(4).map(|p| p.pick).collect::<Vec<_>>());
            }
        }
    }
}
