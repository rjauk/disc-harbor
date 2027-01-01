//! The "Clean up library" window: scan, review and tick fixes, apply, undo.

use super::*;
use crate::cleanup::{self, CleanEv, Fix, Kind, Options};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq)]
enum Job {
    Scan,
    Apply,
    Undo,
}

pub(super) struct CleanWin {
    pub open: bool,
    opts: Options,
    fixes: Vec<Fix>,
    /// What happened to each fix when applied.
    done: Vec<Option<Result<(), String>>>,
    kind: Kind,
    job: Option<(Job, Arc<AtomicBool>)>,
    progress: (String, f32),
    pub(super) note: Option<(Color32, String)>,
    /// "Empty Recycle Bin": counting, asking or emptying.
    pub(super) bin: super::binui::Bin,
    /// Covers still being looked up slowly after the scan: what's happening.
    background: Option<String>,
    /// Stops the last scan, and the cover lookups that carry on after it.
    scan_cancel: Option<Arc<AtomicBool>>,
    scanned: bool,
    can_undo: bool,
    /// The log an undo under way is putting back.
    undoing: Option<std::path::PathBuf>,
    tx: std::sync::mpsc::Sender<CleanEv>,
    rx: std::sync::mpsc::Receiver<CleanEv>,
}

impl CleanWin {
    /// Changing files (applying fixes, or undoing them).
    pub(super) fn working(&self) -> bool {
        matches!(self.job, Some((Job::Apply | Job::Undo, _))) || self.undoing.is_some()
    }

    pub fn new() -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        CleanWin {
            open: false,
            opts: Options { musicbrainz: true, find_albums: true, empty_folders: true, reorganise: false, covers: true },
            fixes: Vec::new(),
            done: Vec::new(),
            kind: Kind::Garbled,
            job: None,
            progress: (String::new(), 0.0),
            note: None,
            bin: Default::default(),
            background: None,
            scan_cancel: None,
            scanned: false,
            can_undo: false,
            undoing: None,
            tx,
            rx,
        }
    }

    fn count(&self, k: Kind) -> (usize, usize) {
        let list: Vec<usize> = (0..self.fixes.len()).filter(|i| self.fixes[*i].kind == k && self.done[*i].is_none()).collect();
        (list.iter().filter(|i| self.fixes[**i].on).count(), list.len())
    }

    fn ticked(&self) -> usize {
        (0..self.fixes.len()).filter(|i| self.fixes[*i].on && self.done[*i].is_none()).count()
    }

    fn set_found(&mut self, fixes: Vec<Fix>) {
        self.done = vec![None; fixes.len()];
        self.fixes = fixes;
        self.scanned = true;
        // Show the first kind that has something.
        if let Some(k) = Kind::ALL.iter().find(|k| self.fixes.iter().any(|f| f.kind == **k)) {
            self.kind = *k;
        }
    }

    /// Made-up suggestions for the screenshot preview (nothing on disk is read).
    pub(super) fn preview(&mut self) {
        let t = |artist: &str, title: &str, album: &str, path: &str, no: u32| library::LibTrack {
            path: Some(PathBuf::from(path)),
            title: title.into(),
            artist: artist.into(),
            album: album.into(),
            disc_no: 0,
            track_no: no,
            secs: 200.0,
            kind: "MP3".into(),
            atrac: None,
            size: 4_000_000,
            mtime: 0,
            album_artist: String::new(),
            compilation: false,
            tags_v: library::TAGS_VERSION,
        };
        let lib = vec![
            t("Aaliyah", "Donâ€™t Know What To Tell Ya", "Ultimate Aaliyah", "M:\\Aaliyah\\Ultimate\\14.mp3", 14),
            t("Laylo &amp; Bushwacka", "Love Story", "The Annual 2004", "M:\\MOS\\09.mp3", 9),
            t("*NSYNC", "Bye Bye Bye", "No Strings Attached", "M:\\NSYNC\\01.mp3", 1),
            t("07. Mumford & Sons", "Little Lion Man", "Live", "M:\\Mumford\\07.mp3", 0),
            t("Blink 182", "All the Small Things", "Enema of the State", "M:\\Blink 182\\Enema\\08.mp3", 8),
            t("Blink 182", "Dammit", "Dude Ranch", "M:\\Blink 182\\Dude Ranch\\02.mp3", 2),
            t("blink-182", "I Miss You", "blink-182", "M:\\blink-182\\03.mp3", 3),
            t("Bob Marley & The Wailers", "One Love", "Legend", "M:\\Bob Marley\\Legend\\11.mp3", 11),
            t("Bob Marley and The Wailers", "Jamming", "Exodus", "M:\\Bob Marley\\Exodus\\06.mp3", 6),
            t("Billy Joel", "05_The_Stranger", "The Stranger", "M:\\Billy Joel\\05_The_Stranger.mp3", 0),
            t("Amy Winehouse", "Back To Black", "Back To Black", "M:\\Amy Winehouse\\Back To Black\\05 Back To Black.mp3", 5),
            t("Amy Winehouse", "Back To Black", "Back To Black", "M:\\Amy Winehouse\\Back To Black\\05 Back To Black 1.mp3", 5),
            t("Norah Jones", "Don't Know Why", "Come Away With Me", "M:\\Norah Jones\\Come Away With Me\\01.mp3", 1),
            t("Norah Jones", "Turn Me On", "Come Away With Me (Disc 2)", "M:\\Norah Jones\\Come Away With Me (Disc 2)\\01.mp3", 1),
            t("Various", "Breathe", "Clubbers Guide 2005 [Disc 2]", "M:\\Various Artists\\Clubbers Guide 2005\\01.mp3", 1),
            t("Cee-Lo Green", "Bright Lights Bigger City", "Cee-Lo.Green-The.Lady.Killer-(Retail)-2010-[NoFS]", "M:\\Cee-Lo Green\\The Lady Killer\\02.mp3", 2),
            t("Gat Decor", "Passion", "Anthems: 90s", "M:\\Various Artists\\Anthems 90s\\01.mp3", 1),
            t("Robin S", "Show Me Love", "Anthems 90s", "M:\\Various Artists\\Anthems 90s\\02.mp3", 2),
            t("Ministry of Sound", "Continuous Mix 1", "Anthems 90s", "M:\\Various Artists\\Anthems 90s\\61.mp3", 61),
            t("Jinny", "Keep Warm", "Anthems 90s", "M:\\Jinny\\Keep Warm.mp3", 28),
        ];
        let mut fixes = cleanup::tag_fixes(&lib, &[PathBuf::from("M:\\")], &mut |c| c[0].0.clone());
        let mut song = t("", "Everclear - father of mine", "", "M:\\Unknown Artist\\Unknown Album\\Everclear - father of mine.mp3", 0);
        song.secs = 233.0;
        for s in cleanup::songs_without_album(&[song]) {
            let m = crate::lookup::AlbumMatch {
                album: "So Much for the Afterglow".into(),
                artist: "Everclear".into(),
                title: "Father of Mine".into(),
                track: 8,
                year: "1997".into(),
                secs: 233.4,
                release_id: "cd77c3be-fff6-458b-a22d-a527d471da66".into(),
            };
            fixes.push(cleanup::album_fix(&s, &m));
        }
        let w = cleanup::CoverWant {
            album: "Enema of the State".into(),
            artist: "Blink 182".into(),
            various: false,
            track: PathBuf::from("M:\\Blink 182\\Enema\\08.mp3"),
        };
        let m = crate::lookup::CoverMatch { group_id: "sample".into(), title: "Enema of the State".into(), artist: "blink‐182".into(), year: "1999".into() };
        fixes.push(cleanup::cover_fix(&w, &m));
        for p in ["M:\\New folder", "M:\\MISC\\Downloads\\5", "M:\\Android\\data\\com.android.gallery3d\\cache"] {
            fixes.push(Fix { kind: Kind::EmptyFolder, summary: p.into(), detail: p.into(), action: cleanup::Action::RemoveFolders(vec![PathBuf::from(p)]), on: true });
        }
        self.set_found(fixes);
        self.note = Some((GREEN, format!("Found {} suggestions. Nothing has been changed yet: tick what you want and press Apply.", self.fixes.len())));
        self.kind = match std::env::var("DISC_HARBOR_PREVIEW_CLEANUP").as_deref() {
            Ok("discs") => Kind::DiscInAlbum,
            Ok("split") => Kind::SplitAlbum,
            Ok("covers") => Kind::Cover,
            _ => Kind::ArtistSpelling,
        };
        if self.kind == Kind::Cover {
            self.note = Some((
                GREEN,
                format!(
                    "Found {} suggestions. Nothing has been changed yet: tick what you want and press Apply. Covers: 1 new, 14 found before, 37 not on MusicBrainz, 412 albums known to have one weren't looked at again. MusicBrainz was busy for 12: they're being tried again slowly in the background and added to the list as they're found.",
                    self.fixes.len()
                ),
            ));
            self.background = Some("Album covers, slowly in the background so MusicBrainz isn't overloaded: 3 of 12 (Dido - Life for Rent); 1 found".into());
        }
    }
}

impl App {
    /// "Clean up library" in the My Music header.
    pub(super) fn clean_button(&mut self, ui: &mut egui::Ui) {
        let label = match &self.clean.job {
            Some((Job::Scan, _)) => "Checking library...",
            Some(_) => "Cleaning up...",
            None => "Clean up library",
        };
        if ui.add(ibtn(Icon::Broom, label)).on_hover_text("Find untidy tags, duplicates and empty folders, and fix the ones you choose").clicked() {
            self.clean.open = true;
            self.clean.can_undo = cleanup::last_log().is_some();
            if self.shot.is_some() && !self.clean.scanned {
                self.clean.preview();
            }
        }
    }

    pub(super) fn poll_clean(&mut self) {
        let events: Vec<CleanEv> = self.clean.rx.try_iter().collect();
        for ev in events {
            match ev {
                CleanEv::Progress(text, f) => self.clean.progress = (text, f),
                CleanEv::Found(f) => self.clean.set_found(f),
                CleanEv::More(f) => {
                    // Covers found in the background join the list (and
                    // can be applied like the rest).
                    self.clean.done.extend(f.iter().map(|_| None));
                    self.clean.fixes.extend(f);
                    self.clean.scanned = true;
                }
                CleanEv::Background(s) => {
                    if s.is_none() {
                        let n = self.clean.fixes.iter().filter(|f| f.kind == Kind::Cover).count();
                        self.log_as("Clean up", false, format!("Finished looking up album covers in the background ({n} cover{} in the list)", if n == 1 { "" } else { "s" }));
                    }
                    self.clean.background = s;
                }
                CleanEv::Applied(i, r) => {
                    if let Some(d) = self.clean.done.get_mut(i) {
                        *d = Some(r);
                    }
                }
                CleanEv::Done(msg) => {
                    let job = self.clean.job.take().map(|(j, _)| j);
                    let failed = self.clean.done.iter().any(|d| matches!(d, Some(Err(_))));
                    self.clean.note = Some((if failed { AMBER } else { GREEN }, msg.clone()));
                    self.clean.can_undo = cleanup::last_log().is_some();
                    if matches!(job, Some(Job::Apply) | Some(Job::Undo)) {
                        self.log_as("Clean up", failed, msg);
                        // Point My Music at where files went straight away,
                        // then read the changed files again for their new tags.
                        let moves = match (&job, self.clean.undoing.take()) {
                            (Some(Job::Undo), Some(log)) => cleanup::undone_moves(&log),
                            (Some(Job::Undo), None) => Default::default(),
                            _ => cleanup::applied_moves(),
                        };
                        self.follow_moves(&moves);
                        // Covers it added (or took away) show in the Cover Art view.
                        self.covers.refresh();
                        let ctx = self.ctx.clone();
                        self.rescan_soon(&ctx);
                    }
                    if job == Some(Job::Undo) {
                        // What was suggested may no longer apply.
                        self.clean.fixes.clear();
                        self.clean.done.clear();
                        self.clean.scanned = false;
                    }
                }
            }
        }
        if self.clean.job.is_some() {
            self.ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }
    }

    /// Stop the cover lookups still going from the last scan.
    fn stop_background(&mut self) {
        if let Some(c) = self.clean.scan_cancel.take() {
            c.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        self.clean.background = None;
    }

    fn start_clean_scan(&mut self) {
        if self.clean.job.is_some() {
            return;
        }
        self.stop_background();
        let cancel = Arc::new(AtomicBool::new(false));
        self.clean.scan_cancel = Some(cancel.clone());
        self.clean.job = Some((Job::Scan, cancel.clone()));
        self.clean.note = None;
        self.clean.fixes.clear();
        self.clean.done.clear();
        self.clean.progress = ("Starting".into(), 0.0);
        cleanup::scan(self.library.clone(), self.settings.folders.clone(), self.clean.opts.clone(), cancel, self.clean.tx.clone(), self.ctx.clone());
    }

    fn start_clean_apply(&mut self) {
        let list: Vec<(usize, Fix)> = (0..self.clean.fixes.len())
            .filter(|i| self.clean.fixes[*i].on && self.clean.done[*i].is_none())
            .map(|i| (i, self.clean.fixes[i].clone()))
            .collect();
        if list.is_empty() || self.clean.job.is_some() {
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.clean.job = Some((Job::Apply, cancel.clone()));
        self.clean.note = None;
        self.clean.progress = ("Starting".into(), 0.0);
        cleanup::apply(list, cancel, self.clean.tx.clone(), self.ctx.clone());
    }


    pub(super) fn clean_window(&mut self, ctx: &egui::Context) {
        if !self.clean.open {
            // Emptying carries on with the window closed.
            self.poll_bin();
            return;
        }
        let busy = self.clean.job.is_some() || self.bin_busy();
        let screen = ctx.content_rect();
        let w = (screen.width() - 80.0).clamp(560.0, 1000.0);
        let h = (screen.height() - 80.0).clamp(440.0, 700.0);
        let resp = egui::Modal::new(egui::Id::unique("clean-up-library")).frame(glass::modal_frame()).show(ctx, |ui| {
            ui.set_width(w);
            ui.set_height(h);
            // Soft light behind the heading.
            let top = ui.max_rect();
            glass::glow(ui.painter(), top.left_top() + Vec2::new(22.0, 22.0), 150.0, ACCENT, 38);
            glass::glow(ui.painter(), top.right_bottom(), 220.0, glass::INDIGO, 30);

            // The heading.
            ui.horizontal(|ui| {
                glass::badge(ui, Icon::Broom, 46.0, ACCENT);
                ui.add_space(6.0);
                ui.vertical(|ui| {
                    ui.add_space(2.0);
                    ui.label(RichText::new("Clean up library").size(21.0).strong().color(TEXT));
                    ui.label(RichText::new("Tidy tags, find missing albums and covers, and clear out duplicates and empty folders").size(12.0).color(DIM));
                });
                ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                    if ui.add_enabled(!busy, IconButton::bare(Icon::Close)).on_hover_text("Close").clicked() {
                        self.clean.open = false;
                    }
                });
            });
            ui.add_space(10.0);
            // How it keeps your music safe.
            egui::Frame::new()
                .fill(glass_rgba(90, 196, 122, 16))
                .stroke(Stroke::new(1.0, glass_rgba(90, 196, 122, 60)))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin::symmetric(10, 7))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                        Icon::Lock.paint(ui.painter(), r, GREEN);
                        ui.add(
                            egui::Label::new(
                                RichText::new("Nothing changes until you press Apply. Changed tags are checked on a copy before the file is replaced, duplicates are moved to Disc Harbor's Recycle Bin (a folder in your music folder, because network drives have no Windows Recycle Bin) instead of being deleted, and everything can be undone.")
                                    .size(11.5)
                                    .color(DIM),
                            )
                            .wrap(),
                        );
                    });
                });
            ui.add_space(12.0);

            // What to look for: a tile each, lit up when chosen.
            ui.label(RichText::new("LOOK FOR").size(10.0).strong().extra_letter_spacing(1.4).color(DIM));
            ui.add_space(2.0);
            ui.add_enabled_ui(!busy, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let tw = ((ui.available_width() - 4.0 * 8.0) / 5.0).floor();
                    let o = &mut self.clean.opts;
                    option_tile(ui, &mut o.musicbrainz, Icon::Artist, "Artist spellings", "Checked on MusicBrainz", tw)
                        .on_hover_text("For artists written in several ways, ask MusicBrainz how the name is officially spelled. One question a second, only for those artists.");
                    option_tile(ui, &mut o.find_albums, Icon::Album, "Missing albums", "Found on MusicBrainz", tw)
                        .on_hover_text("For songs with no album, ask MusicBrainz which album each comes from. One question a second, so a few minutes for a hundred songs.");
                    option_tile(ui, &mut o.covers, Icon::Grid, "Album covers", "From the Cover Art Archive", tw)
                        .on_hover_text("For albums with no cover picture, ask MusicBrainz for the album and fetch its cover from the Cover Art Archive. Checking which albums have a cover reads one track per album, and the lookups go about one a second, so this takes a while on a big library.");
                    option_tile(ui, &mut o.empty_folders, Icon::Folder, "Empty folders", "Slow on a network drive", tw)
                        .on_hover_text("Reads every folder in your music folders. This is slow on a network drive (a few minutes); you can stop it at any time.");
                    option_tile(ui, &mut o.reorganise, Icon::List, "Sort into folders", "Artist \\ Album \\ 01 - Title", tw)
                        .on_hover_text("Plans moving each album into Artist \\ Album \\ 01 - Title. Compilations go together into Compilation Albums. Not ticked until you choose.");
                });
            });
            ui.add_space(10.0);

            // Scan (or how far it has got).
            ui.horizontal(|ui| {
                if let Some((job, cancel)) = &self.clean.job {
                    ui.add(egui::Spinner::new().size(16.0).color(ACCENT));
                    progress_line(ui, self.clean.progress.1, 200.0);
                    ui.label(RichText::new(&self.clean.progress.0).size(12.0).color(DIM));
                    if *job != Job::Undo && ui.add(ibtn(Icon::Stop, "Stop").small()).on_hover_text("Stop after the current step").clicked() {
                        cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                    }
                } else {
                    let label = if self.clean.scanned { "Scan again" } else { "Scan library" };
                    let icon = if self.clean.scanned { Icon::Refresh } else { Icon::Search };
                    if ui.add_enabled(!self.library.is_empty() && !self.showing_samples, ibtn(icon, RichText::new(label).strong()).primary()).clicked() {
                        self.start_clean_scan();
                    }
                    if self.showing_samples || self.library.is_empty() {
                        ui.label(RichText::new("Add your music folder first.").size(12.0).color(DIM));
                    } else if !self.clean.scanned {
                        ui.label(RichText::new(format!("Checks the {} tracks in My Music.", self.library.len())).size(12.0).color(DIM));
                    }
                }
            });
            if let Some((c, text)) = &self.clean.note {
                ui.add_space(2.0);
                ui.horizontal(|ui| {
                    let icon = if *c == GREEN { Icon::Check } else if *c == DIM { Icon::Info } else { Icon::Warning };
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(15.0), Sense::hover());
                    icon.paint(ui.painter(), r, *c);
                    ui.add(egui::Label::new(RichText::new(text).size(12.0).color(*c)).wrap());
                });
            }
            if let Some(text) = self.clean.background.clone() {
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new().size(12.0));
                    let room = (ui.available_width() - 80.0).max(80.0);
                    ui.allocate_ui_with_layout(Vec2::new(room, 18.0), Layout::left_to_right(Align::Center), |ui| {
                        ui.set_max_width(room);
                        ui.add(egui::Label::new(RichText::new(text).size(12.0).color(DIM)).truncate()).on_hover_text(
                            "MusicBrainz turns lookups away when it's busy, so these are asked about one every few seconds, with a minute's rest between rounds. Covers found join the list as they come; you can apply the others meanwhile, close this window, or stop. What's learned is remembered, so the next clean-up doesn't ask again.",
                        );
                    });
                    if ui.add(ibtn(Icon::Stop, "Stop").small()).clicked() {
                        self.stop_background();
                    }
                });
            }
            ui.add_space(8.0);

            let footer_h = 46.0;
            let body_h = (ui.available_height() - footer_h).max(140.0);
            if self.clean.fixes.is_empty() {
                let scanning = matches!(self.clean.job, Some((Job::Scan, _)));
                let scanned = self.clean.scanned;
                ui.allocate_ui_with_layout(Vec2::new(ui.available_width(), body_h), Layout::top_down(Align::Center), |ui| {
                    ui.set_min_size(Vec2::new(ui.available_width(), body_h));
                    clean_empty_state(ui, scanning, scanned, body_h);
                });
            } else {
                ui.horizontal_top(|ui| {
                    ui.set_height(body_h);
                    // The kinds found, each with a tick box for "all of these".
                    list_card().show(ui, |ui| ui.vertical(|ui| {
                        ui.set_width(290.0);
                        ui.set_height(body_h - 16.0);
                        ui.label(RichText::new("FOUND").size(10.0).strong().extra_letter_spacing(1.4).color(DIM));
                        ui.add_space(2.0);
                        egui::ScrollArea::vertical().id_salt("clean-kinds").auto_shrink([false, false]).show(ui, |ui| {
                            for k in Kind::ALL {
                                let (on, total) = self.clean.count(k);
                                let applied = self.clean.fixes.iter().zip(&self.clean.done).filter(|(f, d)| f.kind == k && matches!(d, Some(Ok(())))).count();
                                if total == 0 && applied == 0 {
                                    continue;
                                }
                                let (changed, all, picked) = kind_row(ui, k, self.clean.kind == k, on, total, applied, !busy);
                                if changed {
                                    for (f, d) in self.clean.fixes.iter_mut().zip(&self.clean.done) {
                                        if f.kind == k && d.is_none() {
                                            f.on = all;
                                        }
                                    }
                                }
                                if picked {
                                    self.clean.kind = k;
                                }
                            }
                        });
                    }));
                    // The fixes of the chosen kind, one by one.
                    list_card().show(ui, |ui| ui.vertical(|ui| {
                        ui.set_width(ui.available_width());
                        ui.set_height(body_h - 16.0);
                        let k = self.clean.kind;
                        ui.horizontal(|ui| {
                            glass::badge(ui, kind_icon(k), 28.0, ACCENT);
                            ui.add_space(2.0);
                            ui.vertical(|ui| {
                                ui.label(RichText::new(k.label()).size(14.5).strong().color(TEXT));
                                ui.add(egui::Label::new(RichText::new(k.help()).size(11.5).color(DIM)).wrap());
                            });
                        });
                        ui.add_space(6.0);
                        let rows: Vec<usize> = (0..self.clean.fixes.len()).filter(|i| self.clean.fixes[*i].kind == k).collect();
                        let row_h = 26.0;
                        ui.spacing_mut().item_spacing.y = 0.0;
                        egui::ScrollArea::vertical().id_salt("clean-rows").auto_shrink([false, false]).show_rows(ui, row_h, rows.len(), |ui, range| {
                            let start = range.start;
                            for (n, &i) in rows[range].iter().enumerate() {
                                let bg = Rect::from_min_size(ui.cursor().min, Vec2::new(ui.available_width(), row_h));
                                if (start + n) % 2 == 1 {
                                    ui.painter().rect_filled(bg, CornerRadius::same(6), ROW_ALT);
                                }
                                ui.horizontal(|ui| {
                                    ui.set_height(row_h);
                                    ui.add_space(6.0);
                                    let done = self.clean.done[i].clone();
                                    match &done {
                                        Some(Ok(())) => {
                                            let (r, resp) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
                                            ui.painter().circle_filled(r.center(), 8.5, glass_rgba(90, 196, 122, 50));
                                            Icon::Check.paint(ui.painter(), r.shrink(3.5), GREEN);
                                            resp.on_hover_text("Done");
                                        }
                                        Some(Err(e)) => {
                                            let (r, resp) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
                                            ui.painter().circle_filled(r.center(), 8.5, glass_rgba(224, 90, 90, 50));
                                            Icon::Close.paint(ui.painter(), r.shrink(4.0), RED);
                                            resp.on_hover_text(e);
                                        }
                                        None => {
                                            let f = &mut self.clean.fixes[i];
                                            ui.add_enabled(!busy, egui::Checkbox::without_text(&mut f.on));
                                        }
                                    }
                                    let f = &self.clean.fixes[i];
                                    let color = match &done {
                                        Some(Ok(())) => DIM,
                                        Some(Err(_)) => RED,
                                        None if f.on => TEXT,
                                        None => DIM,
                                    };
                                    let mut hover = f.detail.clone();
                                    if let Some(Err(e)) = &done {
                                        hover = format!("Couldn't be done: {e}\n\n{hover}");
                                    }
                                    ui.add(egui::Label::new(RichText::new(&f.summary).size(12.5).color(color)).truncate()).on_hover_text(hover);
                                });
                            }
                        });
                    }));
                });
            }

            // The actions along the bottom.
            ui.add_space(6.0);
            let line = ui.cursor().min.y;
            ui.painter().hline(ui.max_rect().x_range(), line, Stroke::new(1.0, glass::GLASS_EDGE));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let n = self.clean.ticked();
                let text = if n == 1 { "Apply 1 fix".to_string() } else { format!("Apply {n} fixes") };
                if ui
                    .add_enabled(n > 0 && !busy, ibtn(Icon::Magic, RichText::new(text).strong()).primary())
                    .on_hover_text("Make the ticked changes. Tags first, then duplicates, moves and empty folders.")
                    .clicked()
                {
                    self.start_clean_apply();
                }
                if ui
                    .add_enabled(self.clean.can_undo && !busy, ibtn(Icon::Refresh, "Undo last clean-up"))
                    .on_hover_text("Put back every change the last clean-up made")
                    .clicked()
                {
                    self.clean.job = Some((Job::Undo, Arc::new(AtomicBool::new(false))));
                    self.clean.note = None;
                    self.clean.undoing = cleanup::last_log();
                    cleanup::undo_last(self.clean.tx.clone(), self.ctx.clone());
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    self.bin_button(ui, self.clean.job.is_none());
                    if let Some(dir) = cleanup::log_dir() {
                        if ui.add(ibtn(Icon::File, "Clean-up logs").small()).on_hover_text("Open the folder of clean-up logs: what each clean-up changed").clicked() {
                            let _ = std::fs::create_dir_all(&dir);
                            crate::himd::open_in_file_browser(&dir);
                        }
                    }
                    if !self.settings.folders.is_empty()
                        && ui
                            .add(ibtn(Icon::Folder, "Open the Recycle Bin").small())
                            .on_hover_text(format!(
                                "Disc Harbor's Recycle Bin (the \"{}\" folder in your music folder): extra copies the clean-up moved out of the way, and tracks deleted from My Music. My Music leaves them out. Once you're happy nothing is missing, Empty Recycle Bin deletes them for good.",
                                cleanup::SET_ASIDE
                            ))
                            .clicked()
                    {
                        // Checked only when asked: each look at a network drive takes a moment.
                        match self.settings.folders.iter().map(|f| f.join(cleanup::SET_ASIDE)).find(|d| d.is_dir()) {
                            Some(d) => crate::himd::open_in_file_browser(&d),
                            None => self.clean.note = Some((DIM, "The Recycle Bin is empty: nothing has been put in it yet.".into())),
                        }
                    }
                });
            });
        });
        if resp.should_close() && !busy && matches!(self.clean.bin, super::binui::Bin::Idle) {
            self.clean.open = false;
        }
        // Over the window: the warning before emptying the Recycle Bin.
        self.bin_window(ctx);
    }
}

/// Each kind of fix's icon.
fn kind_icon(k: Kind) -> Icon {
    match k {
        Kind::Garbled => Icon::Magic,
        Kind::ArtistJunk => Icon::Broom,
        Kind::ArtistSpelling => Icon::Artist,
        Kind::FileNameTitle => Icon::File,
        Kind::DiscInAlbum => Icon::Cd,
        Kind::AlbumName => Icon::Label,
        Kind::SplitAlbum => Icon::Ungroup,
        Kind::AlbumFound => Icon::Search,
        Kind::PutBack => Icon::Download,
        Kind::MixedUp => Icon::Group,
        Kind::Duplicate => Icon::Copy,
        Kind::EmptyFolder => Icon::Folder,
        Kind::Reorganise => Icon::List,
        Kind::Cover => Icon::Album,
    }
}

/// A frosted panel for one of the two lists.
fn list_card() -> egui::Frame {
    egui::Frame::new()
        .fill(glass::GLASS_CARD)
        .stroke(Stroke::new(1.0, glass::GLASS_EDGE))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::same(8))
}

/// A tile that turns one kind of check on or off: an icon, a name and a
/// line about it, lit in the accent colour while chosen.
fn option_tile(ui: &mut egui::Ui, on: &mut bool, icon: Icon, title: &str, sub: &str, w: f32) -> egui::Response {
    let (rect, mut resp) = ui.allocate_exact_size(Vec2::new(w, 78.0), Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let checked = *on;
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, ui.is_enabled(), checked, title));
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    let p = ui.painter();
    let hot = resp.hovered();
    let (fill, edge) = if checked {
        (glass_rgba(57, 181, 224, if hot { 46 } else { 32 }), glass_rgba(57, 181, 224, 150))
    } else {
        (if hot { glass::GLASS_HOVER } else { glass::GLASS_CARD }, if hot { glass_rgba(255, 255, 255, 50) } else { glass::GLASS_EDGE })
    };
    if checked {
        glass::glow(p, rect.center(), w * 0.7, ACCENT, 22);
    }
    p.rect(rect, CornerRadius::same(12), fill, Stroke::new(1.0, edge), StrokeKind::Inside);
    glass::sheen(p, rect, 12.0);
    let col = if checked { ACCENT } else { DIM };
    glass::paint_badge(p, Rect::from_min_size(rect.min + Vec2::new(10.0, 10.0), Vec2::splat(28.0)), icon, col);
    // The tick in the corner.
    let c = Pos2::new(rect.right() - 17.0, rect.top() + 17.0);
    if checked {
        p.circle_filled(c, 8.0, ACCENT);
        Icon::Check.paint(p, Rect::from_center_size(c, Vec2::splat(11.0)), BG);
    } else {
        p.circle_stroke(c, 7.5, Stroke::new(1.3, glass_rgba(255, 255, 255, 70)));
    }
    let room = w - 20.0;
    let t = p.layout(title.to_string(), FontId::proportional(13.0), if checked { TEXT } else { TEXT.gamma_multiply(0.85) }, room);
    let s = p.layout(sub.to_string(), FontId::proportional(10.5), DIM, room);
    let y = rect.top() + 44.0;
    p.galley(Pos2::new(rect.left() + 10.0, y), t.clone(), TEXT);
    p.galley(Pos2::new(rect.left() + 10.0, y + t.size().y + 1.0), s, DIM);
    resp
}

/// One kind of fix in the list on the left: tick box (all of them), icon,
/// name and how many are ticked. Returns (tick box changed, its value, picked).
fn kind_row(ui: &mut egui::Ui, k: Kind, selected: bool, on: usize, total: usize, applied: usize, enabled: bool) -> (bool, bool, bool) {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 32.0), Sense::click());
    let hot = resp.hovered();
    let p = ui.painter().clone();
    if selected {
        p.rect(rect, CornerRadius::same(8), glass::GLASS_SELECTED, Stroke::new(1.0, glass_rgba(57, 181, 224, 110)), StrokeKind::Inside);
    } else if hot {
        p.rect_filled(rect, CornerRadius::same(8), glass::GLASS_HOVER);
    }
    let mut all = total > 0 && on == total;
    let boxr = Rect::from_center_size(Pos2::new(rect.left() + 15.0, rect.center().y), Vec2::splat(18.0));
    let changed = ui
        .put(boxr, egui::Checkbox::without_text(&mut all).indeterminate(on > 0 && on < total))
        .on_hover_text("Tick or untick all of these")
        .changed()
        && enabled
        && total > 0;
    let col = if selected { ACCENT } else { DIM };
    kind_icon(k).paint(&p, Rect::from_center_size(Pos2::new(rect.left() + 40.0, rect.center().y), Vec2::splat(15.0)), col);
    // The count on the right, in a small pill.
    let (count, count_col) = if applied > 0 && total == 0 { ("done".to_string(), GREEN) } else { (format!("{on}/{total}"), if on > 0 { ACCENT } else { DIM }) };
    let cg = p.layout_no_wrap(count, FontId::proportional(11.0), count_col);
    let pill = Rect::from_min_size(Pos2::new(rect.right() - cg.size().x - 20.0, rect.center().y - 9.0), Vec2::new(cg.size().x + 14.0, 18.0));
    let [r, g, b, _] = count_col.to_array();
    p.rect_filled(pill, CornerRadius::same(9), glass_rgba(r, g, b, 34));
    p.galley(Pos2::new(pill.left() + 7.0, pill.center().y - cg.size().y / 2.0), cg, count_col);
    let room = pill.left() - (rect.left() + 56.0) - 6.0;
    fit_text(&p, Pos2::new(rect.left() + 56.0, rect.center().y), k.label(), FontId::proportional(13.0), if selected { Color32::WHITE } else { TEXT }, room);
    (changed, all, resp.clicked())
}

/// A slim glowing progress bar.
fn progress_line(ui: &mut egui::Ui, frac: f32, w: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 8.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(4), PANEL);
    let f = frac.clamp(0.0, 1.0);
    if f > 0.0 {
        let done = Rect::from_min_size(rect.min, Vec2::new((w * f).max(8.0), rect.height()));
        glass::glow(p, done.right_center(), 14.0, ACCENT, 90);
        p.rect_filled(done, CornerRadius::same(4), ACCENT);
    }
}

/// Before anything has been found: what the clean-up does, in three steps
/// (or, while scanning, a broom sweeping round; after, "all tidy").
fn clean_empty_state(ui: &mut egui::Ui, scanning: bool, scanned: bool, h: f32) {
    ui.add_space((h * 0.5 - 120.0).max(8.0));
    let (r, _) = ui.allocate_exact_size(Vec2::new(160.0, 96.0), Sense::hover());
    let p = ui.painter();
    let c = r.center();
    let (icon, col) = if scanned && !scanning { (Icon::Check, GREEN) } else { (Icon::Broom, ACCENT) };
    glass::glow(p, c, 110.0, col, 46);
    for k in 0..3 {
        p.circle_stroke(c, 40.0 + 14.0 * k as f32, Stroke::new(1.0, glass_rgba(255, 255, 255, 16 - 5 * k as u8)));
    }
    if scanning {
        // A bright arc sweeping round the rings.
        let t = ui.input(|i| i.time) as f32 * 2.2;
        let pts: Vec<Pos2> = (0..=20).map(|j| {
            let a = t + j as f32 * 0.06;
            c + Vec2::new(a.cos(), a.sin()) * 54.0
        }).collect();
        p.add(egui::Shape::line(pts, Stroke::new(2.5, ACCENT)));
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(30));
    }
    glass::paint_badge(p, Rect::from_center_size(c, Vec2::splat(58.0)), icon, col);
    ui.add_space(12.0);
    let (title, sub) = if scanning {
        ("Looking through your music...", "Suggestions appear here when the scan finishes. Nothing is changed.")
    } else if scanned {
        ("All tidy", "Nothing to fix was found with the checks chosen above.")
    } else {
        ("Tidy up your music", "Choose what to look for above, then scan. You see every suggestion before anything changes.")
    };
    ui.label(RichText::new(title).size(17.0).strong().color(TEXT));
    ui.label(RichText::new(sub).size(12.0).color(DIM));
    if !scanning && !scanned {
        ui.add_space(14.0);
        // Scan, tick, apply.
        let steps = [(Icon::Search, "1", "Scan"), (Icon::Check, "2", "Tick what you want"), (Icon::Magic, "3", "Apply")];
        let gap = 34.0;
        let widths: Vec<f32> = steps.iter().map(|(_, _, t)| ui.painter().layout_no_wrap(t.to_string(), FontId::proportional(12.5), TEXT).size().x + 58.0).collect();
        let total = widths.iter().sum::<f32>() + gap * 2.0;
        let (row, _) = ui.allocate_exact_size(Vec2::new(total, 34.0), Sense::hover());
        let p = ui.painter();
        let mut x = row.left();
        for (k, ((icon, no, text), sw)) in steps.iter().zip(&widths).enumerate() {
            let chip = Rect::from_min_size(Pos2::new(x, row.top()), Vec2::new(*sw, 34.0));
            p.rect(chip, CornerRadius::same(17), glass::GLASS_CARD, Stroke::new(1.0, glass::GLASS_EDGE), StrokeKind::Inside);
            glass::sheen(p, chip, 17.0);
            let dot = Pos2::new(chip.left() + 17.0, chip.center().y);
            p.circle_filled(dot, 11.0, glass_rgba(57, 181, 224, 50));
            icon.paint(p, Rect::from_center_size(dot, Vec2::splat(12.0)), ACCENT);
            p.text(Pos2::new(chip.left() + 34.0, chip.center().y), Align2::LEFT_CENTER, format!("{no}  {text}"), FontId::proportional(12.5), TEXT);
            x += sw;
            if k < 2 {
                let mid = Pos2::new(x + gap / 2.0, row.center().y);
                for d in [-5.0, 2.0] {
                    p.line_segment([mid + Vec2::new(d - 2.0, -4.0), mid + Vec2::new(d + 2.0, 0.0)], Stroke::new(1.6, DIM));
                    p.line_segment([mid + Vec2::new(d + 2.0, 0.0), mid + Vec2::new(d - 2.0, 4.0)], Stroke::new(1.6, DIM));
                }
                x += gap;
            }
        }
    }
}
