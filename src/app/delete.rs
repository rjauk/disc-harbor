//! "Delete" from My Music's right-click menu: a track's or album's files
//! are moved into the music folder's "_Set aside by Disc Harbor" folder
//! (network drives have no Recycle Bin, so nothing is really deleted) and
//! leave My Music. "Undo last clean-up" puts them back.

use super::*;
use crate::cleanup;
use std::path::Path;

/// The folder an album's file is in.
fn folder(p: &Path) -> PathBuf {
    p.parent().map(|d| d.to_path_buf()).unwrap_or_default()
}

/// The album `tracks` (library indexes) make up all of, if they do: every
/// track has that album name, and every track of it in their folders is
/// among them.
fn whole_album(lib: &[LibTrack], tracks: &[usize]) -> Option<String> {
    let first = lib.get(*tracks.first()?)?;
    let key = first.album.trim().to_lowercase();
    if key.is_empty() || tracks.len() < 2 {
        return None;
    }
    let picked: Vec<&LibTrack> = tracks.iter().filter_map(|i| lib.get(*i)).collect();
    if picked.iter().any(|t| t.album.trim().to_lowercase() != key) {
        return None;
    }
    let folders: BTreeSet<PathBuf> = picked.iter().filter_map(|t| t.path.as_deref()).map(folder).collect();
    let all = lib.iter().filter(|t| t.album.trim().to_lowercase() == key && t.path.as_deref().is_some_and(|p| folders.contains(&folder(p)))).count();
    (all == picked.len()).then(|| first.album.trim().to_string())
}

/// The menu item: "Delete track", "Delete album" or "Delete 5 tracks".
pub(super) fn delete_label(lib: &[LibTrack], tracks: &[usize]) -> String {
    match tracks.len() {
        1 => "Delete track".into(),
        _ if whole_album(lib, tracks).is_some() => "Delete album".into(),
        n => format!("Delete {n} tracks"),
    }
}

/// Waiting for "Delete" to be pressed, or moving the files.
#[derive(Default)]
pub(super) struct DeleteWin {
    /// Asked: the files, and what they are ("the album \"No Angel\"").
    ask: Option<(Vec<PathBuf>, String, String)>,
    /// Moving: the files, the ones moved, problems.
    busy: Option<(Vec<PathBuf>, Vec<PathBuf>, Vec<String>, usize)>,
    rx: Option<Receiver<(usize, Result<(), String>)>>,
}

impl App {
    /// "Delete..." was chosen: ask first.
    /// Files are being moved.
    pub(super) fn deleting(&self) -> bool {
        self.delete.busy.is_some()
    }

    pub(super) fn ask_delete(&mut self, tracks: Vec<usize>) {
        if self.deleting() {
            return;
        }
        if self.tags_saving() {
            self.error("Wait for the tags to finish saving, then delete");
            return;
        }
        let tracks: Vec<usize> = tracks.into_iter().filter(|i| self.library.get(*i).is_some_and(|t| t.path.is_some())).collect();
        let Some(first) = tracks.first().and_then(|i| self.library.get(*i)) else { return };
        let (title, what) = if tracks.len() == 1 {
            ("Delete track".to_string(), format!("\"{}\"{}", first.title, if first.artist.trim().is_empty() { String::new() } else { format!(" by {}", first.artist) }))
        } else if let Some(album) = whole_album(&self.library, &tracks) {
            ("Delete album".to_string(), format!("the album \"{album}\" ({} tracks)", tracks.len()))
        } else {
            (format!("Delete {} tracks", tracks.len()), format!("these {} tracks", tracks.len()))
        };
        let paths: Vec<PathBuf> = tracks.iter().filter_map(|i| self.library.get(*i)?.path.clone()).collect();
        self.delete.ask = Some((paths, title, what));
    }

    fn start_delete(&mut self, paths: Vec<PathBuf>) {
        // Not while a recorder is still to be sent one of them.
        let sending: Vec<&PathBuf> = paths.iter().filter(|p| self.queue.iter().any(|q| q.state.active() && q.job.path.as_ref() == Some(*p))).collect();
        if !sending.is_empty() {
            self.error(format!("{} of them {} still being sent to a recorder; delete once that's finished", sending.len(), if sending.len() == 1 { "is" } else { "are" }));
            return;
        }
        // Stop playing a file that is about to move.
        if self.player.track.and_then(|i| self.library.get(i)).and_then(|t| t.path.as_ref()).is_some_and(|p| paths.contains(p)) {
            self.player.stop();
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx = self.ctx.clone();
        let roots = self.settings.folders.clone();
        let work = paths.clone();
        self.delete.busy = Some((paths, Vec::new(), Vec::new(), 0));
        self.delete.rx = Some(rx);
        std::thread::spawn(move || {
            cleanup::set_aside_tracks(&work, &roots, &|k, r| {
                let _ = tx.send((k, r));
                ctx.request_repaint();
            });
            // The finished folders are tidied after the last file: wake once more.
            ctx.request_repaint();
        });
    }

    fn poll_delete(&mut self) {
        let Some(rx) = &self.delete.rx else { return };
        let mut got: Vec<(usize, Result<(), String>)> = Vec::new();
        let finished = loop {
            match rx.try_recv() {
                Ok(m) => got.push(m),
                Err(std::sync::mpsc::TryRecvError::Empty) => break false,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => break true,
            }
        };
        let Some((paths, moved, problems, done)) = &mut self.delete.busy else { return };
        for (k, r) in got {
            *done += 1;
            let Some(p) = paths.get(k) else { continue };
            match r {
                Ok(()) => moved.push(p.clone()),
                Err(e) => problems.push(format!("{}: {e}", p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default())),
            }
        }
        if !finished {
            return;
        }
        let Some((_, moved, problems, _)) = self.delete.busy.take() else { return };
        self.delete.rx = None;
        self.forget_tracks(&moved);
        let n = moved.len();
        if n > 0 {
            self.info(format!(
                "Deleted {n} track{}: moved into Disc Harbor's Recycle Bin (Clean up library › Undo last clean-up puts {} back)",
                if n == 1 { "" } else { "s" },
                if n == 1 { "it" } else { "them" }
            ));
        }
        for p in problems {
            self.error(format!("Couldn't delete {p}"));
        }
    }

    /// Take tracks out of My Music (by file), keeping the selection, the
    /// playing track and next / previous pointing at the same tracks.
    fn forget_tracks(&mut self, gone: &[PathBuf]) {
        if gone.is_empty() {
            return;
        }
        let gone: std::collections::HashSet<&PathBuf> = gone.iter().collect();
        let mut new_index: Vec<Option<usize>> = Vec::with_capacity(self.library.len());
        let mut next = 0;
        for t in &self.library {
            if t.path.as_ref().is_some_and(|p| gone.contains(p)) {
                new_index.push(None);
            } else {
                new_index.push(Some(next));
                next += 1;
            }
        }
        let map = |i: usize| new_index.get(i).copied().flatten();
        self.lib_sel = self.lib_sel.iter().filter_map(|i| map(*i)).collect();
        self.lib_anchor = self.lib_anchor.and_then(map);
        self.preview_list = self.preview_list.iter().filter_map(|i| map(*i)).collect();
        self.lib_visible = self.lib_visible.iter().filter_map(|i| map(*i)).collect();
        if let Some(f) = &mut self.finding {
            f.list = f.list.iter().filter_map(|i| map(*i)).collect();
        }
        match self.player.track.map(map) {
            Some(Some(i)) => self.player.track = Some(i),
            Some(None) => {
                self.player.stop();
                self.player.track = None;
            }
            None => {}
        }
        // An open tag editor knows its tracks by position: close it (not
        // while it's saving).
        self.close_tags();
        self.library.retain(|t| !t.path.as_ref().is_some_and(|p| gone.contains(p)));
        self.scan_buf.retain(|t| !t.path.as_ref().is_some_and(|p| gone.contains(p)));
        library::save_cache(&self.library);
        self.lib_version += 1;
        self.groups_cache = None;
        self.multi_disc.clear();
    }

    /// The question, and progress while the files move.
    pub(super) fn delete_window(&mut self, ctx: &egui::Context) {
        self.poll_delete();
        if let Some((paths, _, _, done)) = &self.delete.busy {
            let n = paths.len();
            egui::Window::new("Deleting")
                .id(egui::Id::unique("delete-busy"))
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new().size(14.0));
                        ui.label(format!("Moving {} of {n} into the Recycle Bin...", (*done + 1).min(n)));
                    });
                });
            return;
        }
        let Some((paths, title, what)) = &self.delete.ask else { return };
        let (mut go, mut cancel, mut open) = (false, false, true);
        let folder = paths.first().map(|p| folder(p).display().to_string()).unwrap_or_default();
        let shown = egui::Window::new(title.as_str())
            .id(egui::Id::unique("delete-ask"))
            .collapsible(false)
            .resizable(false)
            .default_width(440.0)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .open(&mut open)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    glass::badge(ui, Icon::Delete, 40.0, RED);
                    ui.add_space(4.0);
                    ui.label(RichText::new(format!("Delete {what}?")).size(15.0).strong());
                });
                ui.add_space(6.0);
                ui.label(format!(
                    "{} moved out of My Music into Disc Harbor's Recycle Bin (the \"{}\" folder in your music folder). Nothing is lost: Clean up library › Undo last clean-up puts {} back, and Clean up library › Empty Recycle Bin deletes them for good when you're sure.",
                    if paths.len() == 1 { "The file is" } else { "The files are" },
                    cleanup::SET_ASIDE,
                    if paths.len() == 1 { "it" } else { "them" }
                ));
                ui.add_space(2.0);
                ui.add(egui::Label::new(RichText::new(folder).size(11.0).color(DIM)).truncate());
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.add(ibtn(Icon::Delete, RichText::new(title.as_str()).strong()).fill(RED.gamma_multiply(0.85)).color(egui::Color32::WHITE)).clicked() {
                        go = true;
                    }
                    if ui.add(ibtn(Icon::Close, "Cancel")).clicked() {
                        cancel = true;
                    }
                });
            });
        glass::title_icon(ctx, &shown, Icon::Delete, RED);
        if go {
            if let Some((paths, _, _)) = self.delete.ask.take() {
                self.start_delete(paths);
            }
        } else if cancel || !open || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.delete.ask = None;
        }
    }

    /// For screenshots: asking to delete a made-up album.
    pub(super) fn preview_delete(&mut self) {
        let paths = (1..=12).map(|n| PathBuf::from(format!("M:/Dido/No Angel/{n:02} Song.mp3"))).collect();
        self.delete.ask = Some((paths, "Delete album".into(), "the album \"No Angel\" (12 tracks)".into()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(album: &str, path: &str) -> LibTrack {
        LibTrack {
            path: Some(PathBuf::from(path)),
            title: "Song".into(),
            artist: "Dido".into(),
            album: album.into(),
            disc_no: 0,
            track_no: 1,
            secs: 200.0,
            kind: "MP3".into(),
            atrac: None,
            size: 1000,
            mtime: 0,
            album_artist: String::new(),
            compilation: false,
            tags_v: library::TAGS_VERSION,
        }
    }

    #[test]
    fn the_menu_says_album_only_for_a_whole_album() {
        let lib = vec![
            t("No Angel", "M:/Dido/No Angel/01.mp3"),
            t("No Angel", "M:/Dido/No Angel/02.mp3"),
            t("No Angel", "M:/Dido/No Angel/03.mp3"),
            t("Greatest Hits", "M:/Other/Greatest Hits/01.mp3"),
            t("Greatest Hits", "M:/Dido/Greatest Hits/01.mp3"),
            t("Greatest Hits", "M:/Dido/Greatest Hits/02.mp3"),
        ];
        assert_eq!(delete_label(&lib, &[0]), "Delete track");
        assert_eq!(delete_label(&lib, &[0, 1, 2]), "Delete album");
        assert_eq!(delete_label(&lib, &[0, 1]), "Delete 2 tracks");
        // Another artist's album of the same name doesn't count.
        assert_eq!(delete_label(&lib, &[4, 5]), "Delete album");
        assert_eq!(delete_label(&lib, &[0, 4]), "Delete 2 tracks");
    }
}
