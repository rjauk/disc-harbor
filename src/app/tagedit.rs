//! "Edit tags": change one track's tags, or many at once, from My Music's
//! right-click menu. Quick tools tidy titles copied badly between files
//! ("M.O.S The Annual 2004 CD1 02 - Ian Van Dahl - I Cant Let You Go.").
//! Also "Open file location" for the same menu.

use super::*;
use crate::cleanup::{self, TagSet};
use std::path::Path;

/// Asked for from a right-click menu; acted on by the window next frame.
#[derive(Clone)]
pub(super) enum TagRequest {
    Edit(Vec<usize>),
    Reveal(PathBuf),
    Delete(Vec<usize>),
}

fn request_id() -> egui::Id {
    egui::Id::unique("disc-harbor-tag-request")
}

/// The menu items: "Edit tags..." for `tracks` (library indexes), and
/// "Open file location" for `reveal`. Sample tracks (no file) get neither.
pub(super) fn tag_menu(ui: &mut egui::Ui, lib: &[LibTrack], tracks: Vec<usize>, reveal: Option<PathBuf>) {
    let tracks: Vec<usize> = tracks.into_iter().filter(|i| lib.get(*i).is_some_and(|t| t.path.is_some())).collect();
    if tracks.is_empty() && reveal.is_none() {
        return;
    }
    ui.separator();
    if !tracks.is_empty() {
        let label = if tracks.len() == 1 { "Edit tags...".to_string() } else { format!("Edit tags of {} tracks...", tracks.len()) };
        if ui.button(label).on_hover_text("Change the title, artist, album, track number and more, saved in the music files").clicked() {
            ui.ctx().data_mut(|d| d.insert_temp(request_id(), Some(TagRequest::Edit(tracks.clone()))));
            ui.ctx().request_repaint();
            ui.close();
        }
    }
    if let Some(p) = reveal {
        if ui.button("Open file location").on_hover_text("Show the file in File Explorer").clicked() {
            ui.ctx().data_mut(|d| d.insert_temp(request_id(), Some(TagRequest::Reveal(p))));
            ui.ctx().request_repaint();
            ui.close();
        }
    }
    if !tracks.is_empty() {
        ui.separator();
        let label = super::delete::delete_label(lib, &tracks);
        if ui
            .button(RichText::new(format!("🗑 {label}...")).color(RED))
            .on_hover_text("Take it out of My Music: the files are moved into Disc Harbor's Recycle Bin, not deleted, so it can be undone")
            .clicked()
        {
            ui.ctx().data_mut(|d| d.insert_temp(request_id(), Some(TagRequest::Delete(tracks))));
            ui.ctx().request_repaint();
            ui.close();
        }
    }
}

/// Open the editor for `tracks` (next frame).
pub(super) fn ask_to_edit(ctx: &egui::Context, tracks: Vec<usize>) {
    ctx.data_mut(|d| d.insert_temp(request_id(), Some(TagRequest::Edit(tracks))));
    ctx.request_repaint();
}

/// The tracks a right-click on track `i` is about: the whole selection
/// when `i` is part of it, else just `i`.
pub(super) fn menu_tracks(sel: &BTreeSet<usize>, i: usize) -> Vec<usize> {
    if sel.contains(&i) && sel.len() > 1 {
        sel.iter().copied().collect()
    } else {
        vec![i]
    }
}

/// Show a file in File Explorer, selected.
fn reveal(p: &Path) {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new("explorer").raw_arg(format!("/select,\"{}\"", p.display())).spawn();
    }
    #[cfg(not(target_os = "windows"))]
    if let Some(dir) = p.parent() {
        crate::himd::open_in_file_browser(dir);
    }
}

// ------------------------------------------------------------ title tools

/// The start every title shares, up to the end of a word ("M.O.S The
/// Annual 2004 CD1 "), when taking it away leaves something of each.
pub fn same_start(titles: &[String]) -> Option<String> {
    if titles.len() < 2 {
        return None;
    }
    let first: Vec<char> = titles[0].chars().collect();
    let mut n = first.len();
    for t in &titles[1..] {
        n = n.min(t.chars().zip(&first).take_while(|(a, b)| a == *b).count());
    }
    let common: String = first[..n].iter().collect();
    // Back to the end of a word.
    let cut = if common.ends_with([' ', '-', '_']) { common.len() } else { common.rfind([' ', '-', '_']).map(|i| i + 1)? };
    let start = common[..cut].to_string();
    let left = |t: &String| t[start.len()..].trim_start_matches([' ', '-', '_']).trim().to_string();
    (!start.trim().is_empty() && titles.iter().all(|t| !left(t).is_empty())).then_some(start)
}

/// A track number at the start of a title: "02 - Ian Van Dahl" is
/// (2, "Ian Van Dahl"); also "02. Song", "2 Song". Not "1999 Song".
pub fn leading_number(s: &str) -> Option<(u32, String)> {
    let digits: String = s.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() || digits.len() > 3 {
        return None;
    }
    let rest = &s[digits.len()..];
    if !rest.starts_with([' ', '-', '.', '_', ')']) {
        return None;
    }
    let rest = rest.trim_start_matches([' ', '-', '.', '_', ')']).trim();
    (!rest.is_empty()).then(|| (digits.parse().unwrap_or(0), rest.to_string()))
}

/// "Artist - Title" split at the first " - ".
pub fn split_artist(s: &str) -> Option<(String, String)> {
    let (a, t) = s.split_once(" - ")?;
    let (a, t) = (a.trim(), t.trim());
    (!a.is_empty() && !t.is_empty()).then(|| (a.to_string(), t.to_string()))
}

/// Without one full stop at the end ("Satisfaction." is "Satisfaction";
/// "Wait..." stays).
pub fn without_end_stop(s: &str) -> Option<String> {
    let t = s.trim_end();
    (t.ends_with('.') && !t.ends_with("..")).then(|| t[..t.len() - 1].trim_end().to_string())
}

// ------------------------------------------------------------ the window

/// One track being edited: as it was (from the file), and as edited.
struct Item {
    lib: usize,
    path: PathBuf,
    was: TagSet,
    title: String,
    artist: String,
    track: String,
    disc: String,
}

/// A field shared by the tracks (album, album artist, year, genre): the
/// value shown, and what it was (`None`: different on each track).
struct Shared {
    label: &'static str,
    value: String,
    was: Option<String>,
}

impl Shared {
    fn new(label: &'static str, values: Vec<String>) -> Self {
        let same = values.first().filter(|f| values.iter().all(|v| v == *f)).cloned();
        Shared { label, value: same.clone().unwrap_or_default(), was: same }
    }

    /// Edited: to be written to every track.
    fn changed(&self) -> bool {
        match &self.was {
            Some(w) => self.value.trim() != w.trim(),
            None => !self.value.trim().is_empty(),
        }
    }
}

#[derive(Default)]
pub(super) struct TagEditor {
    open: bool,
    items: Vec<Item>,
    shared: Vec<Shared>,
    find: String,
    replace: String,
    /// Saving: (done, of, problems).
    saving: Option<(usize, usize, Vec<String>)>,
    rx: Option<Receiver<SaveResult>>,
    note: Option<(Color32, String)>,
    /// A compilation (songs by several artists): as ticked, and as the
    /// files say (`None`: some say so and some don't).
    comp: bool,
    comp_was: Option<bool>,
    /// The tick was changed by hand.
    comp_touched: bool,
    /// Reading the tracks' tags (away from the window, so it doesn't
    /// freeze on a big album over a network).
    loading: Option<Loading>,
}

/// One saved track: its place in the editor, and the track as read back
/// (or why it couldn't be saved).
type SaveResult = (usize, Result<Option<LibTrack>, String>);

/// The tags being read: how many so far, of how many, a stop sign, and
/// the tracks when all are read.
struct Loading {
    read: Arc<std::sync::atomic::AtomicUsize>,
    of: usize,
    stop: Arc<AtomicBool>,
    rx: Receiver<Vec<Item>>,
}

impl TagEditor {
    /// The compilation tick says something new, to write.
    fn comp_changed(&self) -> bool {
        self.comp_touched && self.comp_was != Some(self.comp)
    }
}

/// The tracks say they're from a compilation: the flag, or "Various
/// Artists" as the album artist.
fn says_compilation(w: &TagSet) -> bool {
    w.compilation.is_some() || w.album_artist.as_deref().is_some_and(cleanup::is_various_artist)
}

fn opt(s: &Option<String>) -> String {
    s.clone().unwrap_or_default()
}

impl App {
    /// For screenshots: the editor open on made-up badly-titled tracks
    /// (`tidy`: with the quick tools used on them).
    pub(super) fn preview_tags(&mut self, tidy: bool) {
        let names = [
            "M.O.S The Annual 2004 CD1 02 - Ian Van Dahl - I Cant Let You Go.",
            "M.O.S The Annual 2004 CD1 03 - Jurgen Vries feat Shena - Wilderness.",
            "M.O.S The Annual 2004 CD1 05 - Bebby Benassi pres The Biz - Satisfaction.",
            "M.O.S The Annual 2004 CD1 07 - Love Inc - Your A Superstar.",
            "M.O.S The Annual 2004 CD1 10 - Yomanda - Your Free [ Synth Mix ].",
        ];
        let items = names
            .iter()
            .enumerate()
            .map(|(k, n)| {
                let was = TagSet { title: Some(n.to_string()), artist: Some("Various".into()), album: Some("MOS The Annual 2004".into()), track: Some((k + 1).to_string()), ..Default::default() };
                Item { lib: k, path: PathBuf::from(format!("M:/MOS The Annual 2004/{n}.mp3")), title: opt(&was.title), artist: opt(&was.artist), track: opt(&was.track), disc: String::new(), was }
            })
            .collect::<Vec<_>>();
        let shared = vec![
            Shared::new("Album", vec!["MOS The Annual 2004".into(); 5]),
            Shared::new("Album artist", vec![String::new(); 5]),
            Shared::new("Year", vec!["2004".into(), "2003".into(), "2004".into(), "2004".into(), "2004".into()]),
            Shared::new("Genre", vec!["Dance".into(); 5]),
        ];
        self.tags = TagEditor { open: true, items, shared, ..Default::default() };
        if tidy {
            let titles: Vec<String> = self.tags.items.iter().map(|it| it.title.clone()).collect();
            let start = same_start(&titles).unwrap_or_default();
            for it in &mut self.tags.items {
                let rest = it.title[start.len()..].to_string();
                let (n, rest) = leading_number(&rest).unwrap_or((0, rest));
                let (a, t) = split_artist(&rest).unwrap_or((it.artist.clone(), rest));
                it.title = without_end_stop(&t).unwrap_or(t);
                it.artist = a;
                it.track = n.to_string();
            }
            self.tags.shared[1].value = "Various Artists".into();
        }
    }

    /// Act on a right-click choice, and draw the editor when it's open.
    pub(super) fn tag_editor(&mut self, ctx: &egui::Context) {
        if let Some(req) = ctx.data_mut(|d| d.remove_temp::<Option<TagRequest>>(request_id())).flatten() {
            match req {
                TagRequest::Reveal(p) => reveal(&p),
                TagRequest::Edit(tracks) => self.open_tag_editor(tracks),
                TagRequest::Delete(tracks) => self.ask_delete(tracks),
            }
        }
        self.poll_tag_save();
        self.delete_window(ctx);
        if let Some(items) = self.tags.loading.as_ref().and_then(|l| l.rx.try_recv().ok()) {
            self.tags_read(items);
        }
        if self.tags.loading.is_some() {
            self.tags_loading_window(ctx);
        } else if self.tags.open {
            self.tag_window(ctx);
        }
    }

    /// Tags are being saved.
    pub(super) fn tags_saving(&self) -> bool {
        self.tags.saving.is_some()
    }

    /// Close the editor (if it isn't saving).
    pub(super) fn close_tags(&mut self) {
        if self.tags.saving.is_none() {
            if let Some(l) = &self.tags.loading {
                l.stop.store(true, Ordering::Relaxed);
            }
            self.tags = TagEditor::default();
        }
    }

    /// While the tags are read: how far, and a way to stop.
    fn tags_loading_window(&mut self, ctx: &egui::Context) {
        let Some(l) = &self.tags.loading else { return };
        let (read, of) = (l.read.load(Ordering::Relaxed).min(l.of), l.of);
        let mut stop = false;
        egui::Window::new(if of == 1 { "Edit tags".to_string() } else { format!("Edit tags · {of} tracks") })
            .id(egui::Id::unique("tag-editor-loading"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new().size(16.0));
                    ui.label(format!("Reading the tags... {read} of {of}"));
                });
                ui.add(egui::ProgressBar::new(read as f32 / of.max(1) as f32).desired_width(320.0));
                ui.label(RichText::new("You can keep using Disc Harbor while this finishes.").size(11.0).color(DIM));
                if ui.button("Cancel").clicked() {
                    stop = true;
                }
            });
        if stop {
            self.close_tags();
        }
    }

    fn open_tag_editor(&mut self, tracks: Vec<usize>) {
        if self.tags.saving.is_some() || self.deleting() {
            return;
        }
        self.close_tags();
        const MOST: usize = 500;
        // What My Music shows, for a file whose tags can't be read.
        let todo: Vec<(usize, PathBuf, TagSet)> = tracks
            .into_iter()
            .take(MOST)
            .filter_map(|i| {
                let t = self.library.get(i)?;
                let shown = TagSet {
                    title: Some(t.title.clone()),
                    artist: Some(t.artist.clone()),
                    album: Some(t.album.clone()),
                    track: (t.track_no > 0).then(|| t.track_no.to_string()),
                    disc: (t.disc_no > 0).then(|| t.disc_no.to_string()),
                    ..Default::default()
                };
                Some((i, t.path.clone()?, shown))
            })
            .collect();
        if todo.is_empty() {
            return;
        }
        // From the files (they know the album artist, year and genre), away
        // from the window: a big album on a network drive takes a while.
        let read = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, rx) = std::sync::mpsc::channel();
        let of = todo.len();
        let (r, s, ctx) = (read.clone(), stop.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let mut items = Vec::new();
            for (i, path, shown) in todo {
                if s.load(Ordering::Relaxed) {
                    return;
                }
                let was = cleanup::read_tags(&path).unwrap_or(shown);
                items.push(Item { lib: i, title: opt(&was.title), artist: opt(&was.artist), track: opt(&was.track), disc: opt(&was.disc), path, was });
                r.fetch_add(1, Ordering::Relaxed);
                ctx.request_repaint();
            }
            let _ = tx.send(items);
            ctx.request_repaint();
        });
        self.tags = TagEditor { open: true, loading: Some(Loading { read, of, stop, rx }), ..Default::default() };
    }

    /// The tags are read: fill the editor.
    fn tags_read(&mut self, items: Vec<Item>) {
        if items.is_empty() {
            self.tags = TagEditor::default();
            return;
        }
        let col = |f: &dyn Fn(&TagSet) -> &Option<String>| items.iter().map(|it| opt(f(&it.was))).collect::<Vec<_>>();
        let shared = vec![
            Shared::new("Album", col(&|w| &w.album)),
            Shared::new("Album artist", col(&|w| &w.album_artist)),
            Shared::new("Year", col(&|w| &w.year)),
            Shared::new("Genre", col(&|w| &w.genre)),
        ];
        let first = says_compilation(&items[0].was);
        let comp_was = items.iter().all(|it| says_compilation(&it.was) == first).then_some(first);
        self.tags = TagEditor { open: true, items, shared, comp: comp_was.unwrap_or(false), comp_was, ..Default::default() };
    }

    /// What would be written: (path, changes) for each track with any.
    fn tag_jobs(&self) -> Vec<(usize, PathBuf, TagSet)> {
        let e = &self.tags;
        let field = |now: &str, was: &Option<String>| (now.trim() != opt(was).trim()).then(|| now.trim().to_string());
        let shared = |k: usize| e.shared[k].changed().then(|| e.shared[k].value.trim().to_string());
        let comp_changed = e.comp_changed();
        e.items
            .iter()
            .enumerate()
            .map(|(k, it)| {
                let set = TagSet {
                    title: field(&it.title, &it.was.title),
                    artist: field(&it.artist, &it.was.artist),
                    track: field(&it.track, &it.was.track),
                    disc: field(&it.disc, &it.was.disc),
                    album: shared(0),
                    album_artist: shared(1),
                    year: shared(2),
                    genre: shared(3),
                    // The flag, where the track's differs from the tick.
                    compilation: (comp_changed && it.was.compilation.is_some() != e.comp).then(|| if e.comp { "1".to_string() } else { String::new() }),
                };
                (k, it.path.clone(), set)
            })
            .filter(|(_, _, s)| !s.is_empty())
            .collect()
    }

    fn save_tags(&mut self) {
        let jobs = self.tag_jobs();
        if jobs.is_empty() {
            self.tags.open = false;
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx = self.ctx.clone();
        let index: Vec<usize> = jobs.iter().map(|(k, _, _)| *k).collect();
        let work: Vec<(PathBuf, TagSet)> = jobs.into_iter().map(|(_, p, s)| (p, s)).collect();
        self.tags.saving = Some((0, work.len(), Vec::new()));
        self.tags.rx = Some(rx);
        std::thread::spawn(move || {
            cleanup::write_tags(&work, &|j, r| {
                // Read back here (not in the window) for My Music to show.
                let back = r.map(|()| library::load_file(&work[j].0));
                let _ = tx.send((index[j], back));
                ctx.request_repaint();
            });
        });
    }

    fn poll_tag_save(&mut self) {
        let Some(rx) = &self.tags.rx else { return };
        let got: Vec<SaveResult> = rx.try_iter().collect();
        for (k, r) in got {
            let Some((done, _, problems)) = &mut self.tags.saving else { continue };
            *done += 1;
            match r {
                // My Music shows the new tags.
                Ok(back) => {
                    let lib = self.tags.items.get(k).map(|it| it.lib);
                    if let (Some(t), Some(slot)) = (back, lib.and_then(|i| self.library.get_mut(i))) {
                        *slot = t;
                    }
                }
                Err(e) => {
                    let name = self.tags.items.get(k).and_then(|it| it.path.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                    problems.push(format!("{name}: {e}"));
                }
            }
        }
        let Some((done, n, problems)) = &self.tags.saving else { return };
        if done < n {
            return;
        }
        let (n, problems) = (*n, problems.clone());
        self.tags.saving = None;
        self.tags.rx = None;
        library::save_cache(&self.library);
        self.lib_version += 1;
        self.groups_cache = None;
        let ok = n - problems.len();
        if ok > 0 {
            self.info(format!("Tags changed on {ok} track{}", if ok == 1 { "" } else { "s" }));
        }
        if problems.is_empty() {
            self.tags.open = false;
        } else {
            for p in &problems {
                self.error(format!("Couldn't change the tags: {p}"));
            }
            self.tags.note = Some((RED, format!("{} of {n} couldn't be changed (see the log below). The rest were saved.", problems.len())));
            // What's left to do: the ones that failed, as they are.
            self.tags.items.retain(|it| problems.iter().any(|p| it.path.file_name().is_some_and(|f| p.starts_with(&*f.to_string_lossy()))));
        }
    }

    fn tag_window(&mut self, ctx: &egui::Context) {
        let mut open = true;
        let multi = self.tags.items.len() > 1;
        let title = if multi { format!("Edit tags · {} tracks", self.tags.items.len()) } else { "Edit tags".to_string() };
        let mut save = false;
        let mut cancel = false;
        let shown = egui::Window::new(title)
            .id(egui::Id::unique("tag-editor"))
            .collapsible(false)
            .resizable(true)
            .default_width(if multi { 820.0 } else { 520.0 })
            .open(&mut open)
            .show(ctx, |ui| {
                let busy = self.tags.saving.is_some();
                ui.add_enabled_ui(!busy, |ui| {
                    if multi {
                        self.tag_tools(ui);
                        ui.add_space(4.0);
                    }
                    self.tag_fields(ui, multi);
                });
                ui.add_space(6.0);
                if let Some((c, n)) = &self.tags.note {
                    ui.label(RichText::new(n).size(12.0).color(*c));
                }
                let jobs = self.tag_jobs().len();
                ui.horizontal(|ui| {
                    if let Some((done, n, _)) = &self.tags.saving {
                        ui.add(egui::Spinner::new().size(14.0));
                        ui.label(RichText::new(format!("Saving {} of {n}...", (done + 1).min(*n))).color(DIM));
                        return;
                    }
                    let label = match jobs {
                        0 => "Save".to_string(),
                        1 => "Save (1 track changed)".to_string(),
                        n => format!("Save ({n} tracks changed)"),
                    };
                    if ui.add_enabled(jobs > 0, ibtn(Icon::Check, RichText::new(label).strong()).primary()).clicked() {
                        save = true;
                    }
                    if ui.add(ibtn(Icon::Close, "Cancel")).clicked() {
                        cancel = true;
                    }
                    ui.label(RichText::new("Changed values are in amber. Saved changes can be undone with Clean up library › Undo last clean-up.").size(11.0).color(DIM));
                });
            });
        glass::title_icon(ctx, &shown, Icon::Label, ACCENT);
        if save {
            self.save_tags();
        }
        if (cancel || !open) && self.tags.saving.is_none() {
            self.tags.open = false;
        }
    }

    /// One-click tidying of the titles (shown when several tracks are open).
    fn tag_tools(&mut self, ui: &mut egui::Ui) {
        let titles: Vec<String> = self.tags.items.iter().map(|it| it.title.clone()).collect();
        let start = same_start(&titles);
        let numbered = self.tags.items.iter().filter(|it| leading_number(&it.title).is_some()).count();
        let dashed = self.tags.items.iter().filter(|it| split_artist(&it.title).is_some()).count();
        let stops = self.tags.items.iter().filter(|it| without_end_stop(&it.title).is_some()).count();
        ui.label(RichText::new("Tidy the titles").size(12.0).color(DIM));
        ui.horizontal_wrapped(|ui| {
            let tip = match &start {
                Some(s) => format!("Take \"{}\" off the start of every title", s.trim()),
                None => "The titles don't all start the same way".to_string(),
            };
            if ui.add_enabled(start.is_some(), egui::Button::new("Remove the same start")).on_hover_text(tip).on_disabled_hover_text("The titles don't all start the same way").clicked() {
                if let Some(s) = &start {
                    for it in &mut self.tags.items {
                        it.title = it.title[s.len()..].trim_start_matches([' ', '-', '_']).trim().to_string();
                    }
                }
            }
            if ui
                .add_enabled(numbered > 0, egui::Button::new("Number at the start → track number"))
                .on_hover_text("\"02 - Song\" becomes the title \"Song\", track 2")
                .clicked()
            {
                for it in &mut self.tags.items {
                    if let Some((n, rest)) = leading_number(&it.title) {
                        it.title = rest;
                        if n > 0 {
                            it.track = n.to_string();
                        }
                    }
                }
            }
            if ui
                .add_enabled(dashed > 0, egui::Button::new("Split \"Artist - Title\""))
                .on_hover_text("\"Ian Van Dahl - I Cant Let You Go\" becomes the artist \"Ian Van Dahl\" and the title \"I Cant Let You Go\"")
                .clicked()
            {
                for it in &mut self.tags.items {
                    if let Some((a, t)) = split_artist(&it.title) {
                        it.artist = a;
                        it.title = t;
                    }
                }
            }
            if ui.add_enabled(stops > 0, egui::Button::new("Remove the full stop at the end")).clicked() {
                for it in &mut self.tags.items {
                    if let Some(t) = without_end_stop(&it.title) {
                        it.title = t;
                    }
                }
            }
        });
        ui.horizontal(|ui| {
            ui.label(RichText::new("In the titles, change").size(12.0).color(DIM));
            ui.add(egui::TextEdit::singleline(&mut self.tags.find).desired_width(160.0).hint_text("this"));
            ui.label(RichText::new("to").size(12.0).color(DIM));
            ui.add(egui::TextEdit::singleline(&mut self.tags.replace).desired_width(160.0).hint_text("this (or nothing)"));
            let hits = if self.tags.find.is_empty() { 0 } else { self.tags.items.iter().filter(|it| it.title.contains(&self.tags.find)).count() };
            if ui.add_enabled(hits > 0, egui::Button::new(format!("Change ({hits})"))).clicked() {
                let (f, r) = (self.tags.find.clone(), self.tags.replace.clone());
                for it in &mut self.tags.items {
                    it.title = it.title.replace(&f, &r).trim().to_string();
                }
            }
            if ui.button("Undo these").on_hover_text("Put every field back as it is in the files").clicked() {
                for it in &mut self.tags.items {
                    it.title = opt(&it.was.title);
                    it.artist = opt(&it.was.artist);
                    it.track = opt(&it.was.track);
                    it.disc = opt(&it.was.disc);
                }
                for s in &mut self.tags.shared {
                    s.value = s.was.clone().unwrap_or_default();
                }
                self.tags.comp = self.tags.comp_was.unwrap_or(false);
                self.tags.comp_touched = false;
            }
        });
    }

    /// The fields: those every track shares, then each track's own.
    fn tag_fields(&mut self, ui: &mut egui::Ui, multi: bool) {
        let edit = |ui: &mut egui::Ui, value: &mut String, changed: bool, width: f32, hint: &str| {
            let col = if changed { AMBER } else { TEXT };
            ui.add_sized([width, 20.0], egui::TextEdit::singleline(value).text_color(col).hint_text(hint));
        };
        egui::Grid::new("tag-shared").num_columns(4).spacing([10.0, 6.0]).show(ui, |ui| {
            if !multi {
                let it = &mut self.tags.items[0];
                ui.label(RichText::new("Title").color(DIM));
                let c = it.title.trim() != opt(&it.was.title).trim();
                edit(ui, &mut it.title, c, 380.0, "");
                ui.end_row();
                ui.label(RichText::new("Artist").color(DIM));
                let c = it.artist.trim() != opt(&it.was.artist).trim();
                edit(ui, &mut it.artist, c, 380.0, "");
                ui.end_row();
            }
            for (k, s) in self.tags.shared.iter_mut().enumerate() {
                ui.label(RichText::new(s.label).color(DIM));
                let hint = if s.was.is_none() { "(different on each track: leave empty to keep them)" } else { "" };
                let c = s.changed();
                edit(ui, &mut s.value, c, if k >= 2 && s.was.is_some() { 160.0 } else { 420.0 }, hint);
                ui.end_row();
            }
            // Songs by several artists: shown under Compilations, not under each singer.
            ui.label(RichText::new("Compilation").color(DIM));
            ui.horizontal(|ui| {
                let changed = self.tags.comp_changed();
                let text = RichText::new("Songs by various artists").color(if changed { AMBER } else { TEXT });
                let r = ui.checkbox(&mut self.tags.comp, text).on_hover_text(
                    "Marks the album as a compilation: its tracks get the compilation flag and \"Various Artists\" as their album artist, as most music players expect. My Music then lists it under Compilations instead of under each singer (even a lone song from it), and the library clean-up sorts it into Compilation Albums.",
                );
                if r.changed() {
                    self.tags.comp_touched = true;
                    let aa = &mut self.tags.shared[1];
                    if self.tags.comp && !cleanup::is_various_artist(&aa.value) {
                        aa.value = "Various Artists".into();
                    } else if !self.tags.comp && cleanup::is_various_artist(&aa.value) {
                        aa.value.clear();
                    }
                }
                if self.tags.comp_was.is_none() {
                    ui.label(RichText::new("(some tracks are marked, some not)").size(11.0).color(DIM));
                }
            });
            ui.end_row();
            if !multi {
                let it = &mut self.tags.items[0];
                ui.label(RichText::new("Track / CD").color(DIM));
                ui.horizontal(|ui| {
                    let c = it.track.trim() != opt(&it.was.track).trim();
                    edit(ui, &mut it.track, c, 50.0, "#");
                    ui.label(RichText::new("CD").color(DIM));
                    let c = it.disc.trim() != opt(&it.was.disc).trim();
                    edit(ui, &mut it.disc, c, 50.0, "");
                });
                ui.end_row();
                ui.label(RichText::new("File").color(DIM));
                ui.add(egui::Label::new(RichText::new(it.path.display().to_string()).size(11.0).color(DIM)).truncate());
                ui.end_row();
            }
        });
        if !multi {
            return;
        }
        ui.add_space(6.0);
        // Each track's own: CD, number, title, artist.
        let gap = ui.spacing().item_spacing.x;
        let spare = (ui.available_width() - 40.0 - 44.0 - 3.0 * gap - 16.0).max(240.0);
        let (title_w, artist_w) = (spare * 0.62, spare * 0.38);
        ui.horizontal(|ui| {
            for (w, h) in [(40.0, "CD"), (44.0, "#"), (title_w, "Title"), (artist_w, "Artist")] {
                ui.add_sized([w, 14.0], egui::Label::new(RichText::new(h).size(11.0).color(DIM)));
            }
        });
        egui::ScrollArea::vertical().max_height(360.0).auto_shrink([false, true]).show(ui, |ui| {
            for it in &mut self.tags.items {
                let file = it.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                ui.horizontal(|ui| {
                    let cell = |ui: &mut egui::Ui, v: &mut String, was: &Option<String>, w: f32| {
                        let col = if v.trim() != opt(was).trim() { AMBER } else { TEXT };
                        ui.add_sized([w, 20.0], egui::TextEdit::singleline(v).text_color(col)).on_hover_text(&file);
                    };
                    cell(ui, &mut it.disc, &it.was.disc, 40.0);
                    cell(ui, &mut it.track, &it.was.track, 44.0);
                    cell(ui, &mut it.title, &it.was.title, title_w);
                    cell(ui, &mut it.artist, &it.was.artist, artist_w);
                });
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_copied_from_a_file_name_are_tidied() {
        let titles: Vec<String> = [
            "M.O.S The Annual 2004 CD1 02 - Ian Van Dahl - I Cant Let You Go.",
            "M.O.S The Annual 2004 CD1 03 - Jurgen Vries feat Shena - Wilderness.",
            "M.O.S The Annual 2004 CD1 10 - Yomanda - Your Free [ Synth Mix ].",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let start = same_start(&titles).unwrap();
        assert_eq!(start, "M.O.S The Annual 2004 CD1 ");
        let rest = &titles[0][start.len()..];
        let (n, rest) = leading_number(rest).unwrap();
        assert_eq!((n, rest.as_str()), (2, "Ian Van Dahl - I Cant Let You Go."));
        let (artist, title) = split_artist(&rest).unwrap();
        assert_eq!(artist, "Ian Van Dahl");
        assert_eq!(without_end_stop(&title).unwrap(), "I Cant Let You Go");
        // Things that aren't like that are left alone.
        assert_eq!(same_start(&["Song".to_string(), "Other".to_string()]), None);
        assert_eq!(same_start(&["Live A".to_string(), "Live B".to_string()]), Some("Live ".into()));
        assert_eq!(leading_number("1999 Remix"), None);
        assert_eq!(leading_number("99 Red Balloons"), Some((99, "Red Balloons".into())));
        assert_eq!(without_end_stop("Wait..."), None);
        assert_eq!(split_artist("Title"), None);
    }
}
