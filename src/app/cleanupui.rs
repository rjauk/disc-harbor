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
        if ui.button(label).on_hover_text("Find untidy tags, duplicates and empty folders, and fix the ones you choose").clicked() {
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
        let w = (screen.width() - 80.0).clamp(560.0, 980.0);
        let h = (screen.height() - 80.0).clamp(420.0, 680.0);
        let resp = egui::Modal::new(egui::Id::unique("clean-up-library")).show(ctx, |ui| {
            ui.set_width(w);
            ui.set_height(h);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Clean up library").size(18.0).strong().color(TEXT));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add_enabled(!busy, egui::Button::new("Close")).clicked() {
                        self.clean.open = false;
                    }
                });
            });
            ui.label(
                RichText::new("Nothing changes until you press Apply. Changed tags are checked on a copy before the file is replaced, duplicates are moved to Disc Harbor's Recycle Bin (a folder in your music folder, because network drives have no Windows Recycle Bin) instead of being deleted, and everything can be undone.")
                    .size(11.5)
                    .color(DIM),
            );
            ui.add_space(6.0);

            // What to look for.
            ui.add_enabled_ui(!busy, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.checkbox(&mut self.clean.opts.musicbrainz, "Check artist spellings on MusicBrainz")
                        .on_hover_text("For artists written in several ways, ask MusicBrainz how the name is officially spelled. One question a second, only for those artists.");
                    ui.checkbox(&mut self.clean.opts.find_albums, "Find missing albums on MusicBrainz")
                        .on_hover_text("For songs with no album, ask MusicBrainz which album each comes from. One question a second, so a few minutes for a hundred songs.");
                    ui.checkbox(&mut self.clean.opts.covers, "Find missing album covers")
                        .on_hover_text("For albums with no cover picture, ask MusicBrainz for the album and fetch its cover from the Cover Art Archive. Checking which albums have a cover reads one track per album, and the lookups go about one a second, so this takes a while on a big library.");
                    ui.checkbox(&mut self.clean.opts.empty_folders, "Look for empty folders")
                        .on_hover_text("Reads every folder in your music folders. This is slow on a network drive (a few minutes); you can stop it at any time.");
                    ui.checkbox(&mut self.clean.opts.reorganise, "Suggest sorting into Artist \\ Album folders")
                        .on_hover_text("Plans moving each album into Artist \\ Album \\ 01 - Title. Compilations go together into Compilation Albums. Not ticked until you choose.");
                });
            });
            ui.horizontal(|ui| {
                if let Some((job, cancel)) = &self.clean.job {
                    ui.add(egui::Spinner::new().size(14.0));
                    ui.add(egui::ProgressBar::new(self.clean.progress.1).desired_width(160.0));
                    ui.label(RichText::new(&self.clean.progress.0).size(12.0).color(DIM));
                    if *job != Job::Undo && ui.button("Stop").on_hover_text("Stop after the current step").clicked() {
                        cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                    }
                } else {
                    let label = if self.clean.scanned { "Scan again" } else { "Scan library" };
                    if ui.add_enabled(!self.library.is_empty() && !self.showing_samples, egui::Button::new(RichText::new(label).strong()).fill(ACCENT_DIM)).clicked() {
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
                ui.label(RichText::new(text).size(12.0).color(*c));
            }
            if let Some(text) = self.clean.background.clone() {
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new().size(12.0));
                    ui.add(egui::Label::new(RichText::new(text).size(12.0).color(DIM)).truncate()).on_hover_text(
                        "MusicBrainz turns lookups away when it's busy, so these are asked about one every few seconds, with a minute's rest between rounds. Covers found join the list as they come; you can apply the others meanwhile, close this window, or stop. What's learned is remembered, so the next clean-up doesn't ask again.",
                    );
                    if ui.small_button("Stop").clicked() {
                        self.stop_background();
                    }
                });
            }
            ui.separator();

            let footer_h = 40.0;
            let body_h = (ui.available_height() - footer_h).max(120.0);
            if self.clean.fixes.is_empty() {
                ui.allocate_space(Vec2::new(ui.available_width(), body_h));
            } else {
                ui.horizontal(|ui| {
                    ui.set_height(body_h);
                    // Kinds, each with its own tick box for "all of these".
                    ui.vertical(|ui| {
                        ui.set_width(270.0);
                        for k in Kind::ALL {
                            let (on, total) = self.clean.count(k);
                            let applied = self.clean.fixes.iter().zip(&self.clean.done).filter(|(f, d)| f.kind == k && matches!(d, Some(Ok(())))).count();
                            if total == 0 && applied == 0 {
                                continue;
                            }
                            ui.horizontal(|ui| {
                                let mut all = total > 0 && on == total;
                                let resp = ui.add_enabled(total > 0 && !busy, egui::Checkbox::without_text(&mut all).indeterminate(on > 0 && on < total));
                                if resp.on_hover_text("Tick or untick all of these").changed() {
                                    for (f, d) in self.clean.fixes.iter_mut().zip(&self.clean.done) {
                                        if f.kind == k && d.is_none() {
                                            f.on = all;
                                        }
                                    }
                                }
                                let text = if applied > 0 && total == 0 { format!("{}  (done)", k.label()) } else { format!("{}  {on}/{total}", k.label()) };
                                if ui.selectable_label(self.clean.kind == k, text).clicked() {
                                    self.clean.kind = k;
                                }
                            });
                        }
                    });
                    ui.separator();
                    // The fixes of the chosen kind, one by one.
                    ui.vertical(|ui| {
                        let k = self.clean.kind;
                        ui.label(RichText::new(k.help()).size(11.5).color(DIM));
                        ui.add_space(4.0);
                        let rows: Vec<usize> = (0..self.clean.fixes.len()).filter(|i| self.clean.fixes[*i].kind == k).collect();
                        let row_h = 22.0;
                        egui::ScrollArea::vertical().id_salt("clean-rows").auto_shrink([false, false]).show_rows(ui, row_h, rows.len(), |ui, range| {
                            for &i in &rows[range] {
                                ui.horizontal(|ui| {
                                    ui.set_height(row_h);
                                    let done = self.clean.done[i].clone();
                                    match &done {
                                        Some(Ok(())) => {
                                            ui.label(RichText::new("✓").color(GREEN)).on_hover_text("Done");
                                        }
                                        Some(Err(e)) => {
                                            ui.label(RichText::new("✗").color(RED)).on_hover_text(e);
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
                    });
                });
            }

            ui.separator();
            ui.horizontal(|ui| {
                let n = self.clean.ticked();
                let apply = egui::Button::new(RichText::new(if n == 1 { "Apply 1 fix".to_string() } else { format!("Apply {n} fixes") }).strong()).fill(ACCENT_DIM);
                if ui.add_enabled(n > 0 && !busy, apply).on_hover_text("Make the ticked changes. Tags first, then duplicates, moves and empty folders.").clicked() {
                    self.start_clean_apply();
                }
                if ui
                    .add_enabled(self.clean.can_undo && !busy, egui::Button::new("Undo last clean-up"))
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
                        if ui.small_button("Open the clean-up logs").clicked() {
                            let _ = std::fs::create_dir_all(&dir);
                            crate::himd::open_in_file_browser(&dir);
                        }
                    }
                    if !self.settings.folders.is_empty()
                        && ui
                            .small_button("Open the Recycle Bin")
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
