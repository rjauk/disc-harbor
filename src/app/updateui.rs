//! "A new version is available": the quiet check on GitHub, the small
//! notice in the top bar, its window, and the part of Settings about it.

use super::*;
use crate::update;

#[derive(Default)]
pub(super) struct UpdateUi {
    /// A check under way.
    rx: Option<Receiver<Result<Option<String>, String>>>,
    /// The check was asked for in Settings, so say how it went.
    by_hand: bool,
    pub(super) open: bool,
    note: Option<(Color32, String)>,
}

impl App {
    /// Ask GitHub in the background (by itself at most once a day).
    pub(super) fn start_update_check(&mut self, by_hand: bool) {
        if self.update.rx.is_some() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(update::latest());
            ctx.request_repaint();
        });
        self.update.rx = Some(rx);
        self.update.by_hand = by_hand;
        self.update.note = by_hand.then(|| (DIM, "Checking...".to_string()));
    }

    /// On start: check if it's on and the last check is a day old.
    pub(super) fn update_check_on_start(&mut self) {
        let since = library::now_secs().saturating_sub(self.settings.update_checked);
        if self.shot.is_none() && self.settings.update_check && since >= update::EVERY {
            self.start_update_check(false);
        }
    }

    pub(super) fn poll_update(&mut self) {
        let Some(rx) = &self.update.rx else { return };
        let Ok(answer) = rx.try_recv() else { return };
        self.update.rx = None;
        let by_hand = self.update.by_hand;
        let note = match answer {
            Ok(found) => {
                let newer = found.filter(|v| update::is_newer(v, update::CURRENT));
                self.settings.update_checked = library::now_secs();
                self.settings.update_latest = newer.clone().unwrap_or_default();
                if by_hand {
                    // Asked for: show it again even if "Not now" was pressed before.
                    self.settings.update_skipped.clear();
                }
                self.settings.save();
                match newer {
                    Some(v) => (ACCENT, format!("Disc Harbor {v} is available.")),
                    None => (GREEN, format!("You have the newest version ({}).", update::CURRENT)),
                }
            }
            Err(e) => (AMBER, e),
        };
        self.update.note = by_hand.then_some(note);
    }

    /// The newer version to tell about, unless the person said "Not now" to it.
    fn update_available(&self) -> Option<&str> {
        let v = self.settings.update_latest.as_str();
        (!v.is_empty() && update::is_newer(v, update::CURRENT) && v != self.settings.update_skipped).then_some(v)
    }

    /// The top bar's notice: small, and only when there's something newer.
    pub(super) fn update_notice(&mut self, ui: &mut egui::Ui) {
        let Some(v) = self.update_available().map(str::to_owned) else { return };
        let text = RichText::new(format!("Update available: {v}")).size(12.0).color(ACCENT);
        if ui
            .add(egui::Button::new(text).frame(false))
            .on_hover_text(format!("Disc Harbor {v} is out; you have {}. Click for more.", update::CURRENT))
            .clicked()
        {
            self.update.open = true;
        }
    }

    pub(super) fn update_window(&mut self, ctx: &egui::Context) {
        if !self.update.open {
            return;
        }
        let Some(v) = self.update_available().map(str::to_owned) else {
            self.update.open = false;
            return;
        };
        let mut open = true;
        let mut close = false;
        egui::Window::new("A new version is available").open(&mut open).collapsible(false).resizable(false).default_width(420.0).anchor(egui::Align2::RIGHT_TOP, [-14.0, 64.0]).show(ctx, |ui| {
            ui.label(RichText::new(format!("Disc Harbor {v} is out. You have {}.", update::CURRENT)).strong().color(TEXT));
            let how = if cfg!(target_os = "windows") {
                "Download it from the GitHub page and open the new copy. If Disc Harbor is installed on this computer, the new copy offers \"Update the installed copy\" to replace this one; your music and settings are kept."
            } else {
                "Download it from the GitHub page and use it in place of this copy; your music and settings are kept."
            };
            ui.add(egui::Label::new(RichText::new(how).size(12.0).color(DIM)).wrap());
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.add(egui::Button::new(RichText::new("Open the download page").color(BG).strong()).fill(ACCENT)).on_hover_text(update::RELEASES_URL).clicked() {
                    crate::install::open_web(update::RELEASES_URL);
                    close = true;
                }
                if ui.button("Not now").on_hover_text("Hide this until the next new version").clicked() {
                    self.settings.update_skipped = v.clone();
                    self.settings.save();
                    close = true;
                }
            });
        });
        if !open || close {
            self.update.open = false;
        }
    }

    pub(super) fn update_settings(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Updates").strong());
        if ui
            .checkbox(&mut self.settings.update_check, "Tell me when a new version of Disc Harbor is out")
            .on_hover_text("Looks at the Disc Harbor page on GitHub once a day. Nothing about you or your music is sent.")
            .changed()
        {
            self.settings.save();
        }
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("You have version {}.", update::CURRENT)).color(DIM));
            if ui.add_enabled(self.update.rx.is_none(), egui::Button::new("Check now").small()).clicked() {
                self.start_update_check(true);
            }
            if let Some(v) = self.update_available().map(str::to_owned) {
                if ui.small_button(format!("Get {v}")).on_hover_text(update::RELEASES_URL).clicked() {
                    crate::install::open_web(update::RELEASES_URL);
                }
            }
        });
        if let Some((c, n)) = &self.update.note {
            ui.label(RichText::new(n).size(12.0).color(*c));
        }
    }
}
