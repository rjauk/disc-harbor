//! "Empty Recycle Bin" in the Clean up library window: deletes, for good,
//! what is in the "_Set aside by Disc Harbor" folders (copies the clean-up
//! put out of the way, and tracks deleted from My Music). It counts first,
//! then warns and explains before anything goes.

use super::*;
use crate::cleanup;
use std::sync::mpsc::Receiver;

pub(super) enum BinEv {
    /// The set-aside folders, and the files and bytes in them.
    Counted(Vec<PathBuf>, usize, u64),
    /// Files deleted so far.
    Gone(usize),
    /// Finished: files deleted, problems.
    Done(usize, Vec<String>),
}

#[derive(Default)]
pub(super) enum Bin {
    #[default]
    Idle,
    Counting(Receiver<BinEv>),
    /// Waiting for "Delete for ever" or Cancel.
    Ask { dirs: Vec<PathBuf>, files: usize, bytes: u64 },
    Emptying { rx: Receiver<BinEv>, files: usize, gone: usize },
}

/// "1.2 GB", "340 MB", "12 KB".
fn size_text(bytes: u64) -> String {
    let b = bytes as f64;
    if b >= 1e9 {
        format!("{:.1} GB", b / 1e9)
    } else if b >= 1e6 {
        format!("{:.0} MB", b / 1e6)
    } else {
        format!("{:.0} KB", (b / 1e3).ceil())
    }
}

impl App {
    /// Busy counting or emptying.
    pub(super) fn bin_busy(&self) -> bool {
        matches!(self.clean.bin, Bin::Counting(_) | Bin::Emptying { .. })
    }

    /// The footer button.
    pub(super) fn bin_button(&mut self, ui: &mut egui::Ui, enabled: bool) {
        let tip = format!(
            "Delete everything in Disc Harbor's Recycle Bin (the \"{}\" folder) for good: the extra copies the clean-up moved out of the way, and tracks you deleted from My Music. You're shown how much there is and asked first.",
            cleanup::SET_ASIDE
        );
        let label = match &self.clean.bin {
            Bin::Counting(_) => "Looking in the Recycle Bin...".to_string(),
            Bin::Emptying { files, gone, .. } => format!("Emptying: {gone} of {files}..."),
            _ => "Empty Recycle Bin...".to_string(),
        };
        if ui.add_enabled(enabled && !self.bin_busy() && !self.settings.folders.is_empty(), ibtn(Icon::Delete, label).small().color(RED)).on_hover_text(tip).clicked() {
            self.count_bin();
        }
    }

    fn count_bin(&mut self) {
        let (tx, rx) = std::sync::mpsc::channel();
        let roots = self.settings.folders.clone();
        let files = self.settings.files.clone();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let dirs = cleanup::set_aside_dirs(&roots, &files);
            let (n, bytes) = cleanup::set_aside_size(&dirs);
            let _ = tx.send(BinEv::Counted(dirs, n, bytes));
            ctx.request_repaint();
        });
        self.clean.bin = Bin::Counting(rx);
    }

    pub(super) fn poll_bin(&mut self) {
        let mut done = None;
        match &mut self.clean.bin {
            Bin::Counting(rx) => {
                if let Ok(BinEv::Counted(dirs, files, bytes)) = rx.try_recv() {
                    if files == 0 {
                        self.clean.bin = Bin::Idle;
                        self.clean.note = Some((DIM, "The Recycle Bin is empty: nothing has been put in it yet.".into()));
                    } else {
                        self.clean.bin = Bin::Ask { dirs, files, bytes };
                    }
                }
            }
            Bin::Emptying { rx, gone, .. } => {
                for ev in rx.try_iter() {
                    match ev {
                        BinEv::Gone(n) => *gone = n,
                        BinEv::Done(n, problems) => done = Some((n, problems)),
                        BinEv::Counted(..) => {}
                    }
                }
            }
            _ => {}
        }
        if let Some((n, problems)) = done {
            self.clean.bin = Bin::Idle;
            let msg = if problems.is_empty() {
                format!("Recycle Bin emptied: {n} file{} deleted for good.", if n == 1 { "" } else { "s" })
            } else {
                format!("Recycle Bin: {n} file{} deleted, {} couldn't be (see the log).", if n == 1 { "" } else { "s" }, problems.len())
            };
            self.clean.note = Some((if problems.is_empty() { GREEN } else { AMBER }, msg.clone()));
            self.log_as("Clean up", !problems.is_empty(), msg);
            for p in problems.iter().take(20) {
                self.error(format!("Couldn't delete {p}"));
            }
        }
    }

    fn start_emptying(&mut self, dirs: Vec<PathBuf>, files: usize) {
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let last = std::cell::Cell::new(std::time::Instant::now());
            let (n, problems) = cleanup::empty_set_aside(&dirs, &|n| {
                if last.get().elapsed().as_millis() > 100 {
                    last.set(std::time::Instant::now());
                    let _ = tx.send(BinEv::Gone(n));
                    ctx.request_repaint();
                }
            });
            let _ = tx.send(BinEv::Done(n, problems));
            ctx.request_repaint();
        });
        self.clean.bin = Bin::Emptying { rx, files, gone: 0 };
    }

    /// The warning, over the Clean up library window.
    pub(super) fn bin_window(&mut self, ctx: &egui::Context) {
        self.poll_bin();
        if self.bin_busy() {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }
        let Bin::Ask { dirs, files, bytes } = &self.clean.bin else { return };
        let (n, size) = (*files, size_text(*bytes));
        let places: Vec<String> = dirs.iter().map(|d| d.display().to_string()).collect();
        let (mut go, mut cancel) = (false, false);
        let resp = egui::Modal::new(egui::Id::unique("empty-recycle-bin")).frame(glass::modal_frame()).show(ctx, |ui| {
            ui.set_width(480.0);
            ui.horizontal(|ui| {
                glass::badge(ui, Icon::Delete, 42.0, RED);
                ui.add_space(4.0);
                ui.vertical(|ui| {
                    ui.add_space(2.0);
                    ui.label(RichText::new("Empty the Recycle Bin?").size(17.0).strong().color(TEXT));
                    ui.label(RichText::new(format!("{n} file{}, {size}", if n == 1 { "" } else { "s" })).size(12.0).color(DIM));
                });
            });
            ui.add_space(8.0);
            ui.label(format!(
                "This deletes the {n} file{} ({size}) in Disc Harbor's Recycle Bin, the \"{}\" folder, for good.",
                if n == 1 { "" } else { "s" },
                cleanup::SET_ASIDE
            ));
            ui.add_space(4.0);
            ui.label(
                RichText::new(
                    "It holds the extra copies the clean-up moved out of the way, the hidden leftovers from empty folders, and the tracks and albums you deleted from My Music. They aren't in My Music any more.",
                )
                .size(12.5)
                .color(DIM),
            );
            ui.add_space(4.0);
            ui.label(
                RichText::new("This can't be undone. They don't go on to the computer's own Recycle Bin (a network drive has none), and \"Undo last clean-up\" can't bring them back afterwards. If you're not sure, open the Recycle Bin and look first.")
                    .size(12.5)
                    .color(AMBER),
            );
            ui.add_space(4.0);
            for p in &places {
                ui.add(egui::Label::new(RichText::new(p).size(11.0).color(DIM)).truncate());
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                let label = format!("Delete {n} file{} for good", if n == 1 { "" } else { "s" });
                if ui.add(ibtn(Icon::Delete, RichText::new(label).strong()).fill(RED.gamma_multiply(0.85)).color(egui::Color32::WHITE)).clicked() {
                    go = true;
                }
                if ui.add(ibtn(Icon::Close, "Cancel")).clicked() {
                    cancel = true;
                }
                if ui.add(ibtn(Icon::Folder, "Open the Recycle Bin").small()).on_hover_text("Look at what's in it first").clicked() {
                    if let Some(d) = dirs.first() {
                        crate::himd::open_in_file_browser(d);
                    }
                }
            });
        });
        if go {
            if let Bin::Ask { dirs, files, .. } = std::mem::take(&mut self.clean.bin) {
                self.start_emptying(dirs, files);
            }
        } else if cancel || resp.should_close() {
            self.clean.bin = Bin::Idle;
        }
    }

    /// For screenshots: the warning, as if a few albums were set aside.
    pub(super) fn preview_bin(&mut self) {
        self.clean.bin = Bin::Ask { dirs: vec![PathBuf::from("M:\\_Set aside by Disc Harbor")], files: 214, bytes: 1_480_000_000 };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_read_easily() {
        assert_eq!(size_text(1_480_000_000), "1.5 GB");
        assert_eq!(size_text(340_200_000), "340 MB");
        assert_eq!(size_text(8), "1 KB");
    }
}
