//! "A new version is available": the quiet check on GitHub, the small
//! notice in the top bar, its window, and the part of Settings about it.

use super::*;
use crate::{selfupdate, update};

#[derive(Default)]
pub(super) struct UpdateUi {
    /// A check under way.
    rx: Option<Receiver<Result<Option<String>, String>>>,
    /// The check was asked for in Settings, so say how it went.
    by_hand: bool,
    pub(super) open: bool,
    note: Option<(Color32, String)>,
    /// Updating by itself: what it's doing, and how far along (0..1).
    run: Option<Receiver<UpEv>>,
    step: Option<(String, f32)>,
    failed: Option<String>,
}

/// News from the update under way.
enum UpEv {
    Step(selfupdate::Step),
    Done(Result<std::path::PathBuf, String>),
}

impl App {
    /// Why Disc Harbor can't update itself right now (it's in the middle of
    /// something that shouldn't be cut off), or None when it's idle.
    pub(super) fn busy_with(&self) -> Option<&'static str> {
        let devs = std::iter::once(&self.dev).chain(self.others.iter());
        if self.queue.iter().any(|q| q.state.active()) || devs.clone().any(|d| d.himd_busy) {
            Some("music is being sent to a recorder")
        } else if devs.clone().any(|d| d.busy.is_some()) {
            Some("a recorder is busy (changing its disc)")
        } else if self.rec.recording() {
            Some("a recording is under way")
        } else if self.rip_progress().is_some() {
            Some("a CD is being ripped")
        } else if self.clean.working() {
            Some("Clean up library is changing files")
        } else if self.tags_saving() {
            Some("tags are being saved")
        } else {
            None
        }
    }

    /// After updating itself, the new copy says so in the log.
    pub(super) fn note_updated(&mut self) {
        let args: Vec<String> = std::env::args().collect();
        if let Some(from) = args.iter().position(|a| a == "--updated-from").and_then(|i| args.get(i + 1)) {
            self.info(format!("Disc Harbor was updated from {from} to {}.", update::CURRENT));
            self.settings.update_latest.clear();
            // A screenshot run never writes the person's settings.
            if self.shot.is_none() {
                self.settings.save();
            }
        }
    }

    /// Download and put in place version `v`, in the background.
    fn start_self_update(&mut self, v: String) {
        if self.update.run.is_some() || self.busy_with().is_some() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let report = |s: selfupdate::Step| {
                let _ = tx.send(UpEv::Step(s));
                ctx.request_repaint();
            };
            let r = selfupdate::update_to(&v, &report);
            let _ = tx.send(UpEv::Done(r));
            ctx.request_repaint();
        });
        self.update.run = Some(rx);
        self.update.failed = None;
        self.update.step = Some(("Starting...".into(), 0.0));
    }

    /// How the update under way is going; when done, start the new copy and close.
    pub(super) fn poll_self_update(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.update.run else { return };
        let mut done = None;
        while let Ok(ev) = rx.try_recv() {
            match ev {
                UpEv::Step(selfupdate::Step::Downloading(got, total)) => {
                    let f = if total > 0 { got as f32 / total as f32 } else { 0.0 };
                    self.update.step = Some((format!("Downloading... {:.1} of {:.1} MB", got as f64 / 1e6, total as f64 / 1e6), f * 0.85));
                }
                UpEv::Step(selfupdate::Step::Checking) => self.update.step = Some(("Checking the download...".into(), 0.88)),
                UpEv::Step(selfupdate::Step::Unpacking) => self.update.step = Some(("Unpacking...".into(), 0.92)),
                UpEv::Step(selfupdate::Step::Installing) => self.update.step = Some(("Putting the new version in place...".into(), 0.96)),
                UpEv::Done(r) => done = Some(r),
            }
        }
        let Some(r) = done else { return };
        self.update.run = None;
        self.update.step = None;
        match r.and_then(|exe| {
            self.settings.save();
            selfupdate::start(&exe, update::CURRENT)
        }) {
            Ok(()) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            Err(e) => {
                self.error(format!("Updating Disc Harbor didn't work: {e}"));
                self.update.failed = Some(e);
                self.update.open = true;
            }
        }
    }

    /// "Update now" (greyed out, saying why, while something is going on).
    fn update_now_button(&mut self, ui: &mut egui::Ui, v: &str) {
        let busy = self.busy_with();
        let ok = busy.is_none() && self.update.run.is_none();
        let b = ui.add_enabled(ok, ibtn(Icon::Download, RichText::new("Update now").strong()).primary());
        let b = b.on_hover_text(format!("Downloads Disc Harbor {v}, puts it in place of this copy and starts it again. Your music and settings are kept."));
        let b = match busy {
            Some(why) => b.on_disabled_hover_text(format!("Disc Harbor can update once nothing is going on: wait until {why} has finished.")),
            None => b,
        };
        if b.clicked() {
            self.start_self_update(v.to_string());
        }
    }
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
        let shown = egui::Window::new("A new version is available").open(&mut open).collapsible(false).resizable(false).default_width(420.0).anchor(egui::Align2::RIGHT_TOP, [-14.0, 64.0]).show(ctx, |ui| {
            ui.label(RichText::new(format!("Disc Harbor {v} is out. You have {}.", update::CURRENT)).strong().color(TEXT));
            let how = if selfupdate::supported() {
                "Update now downloads it, puts it in place of this copy and starts Disc Harbor again; your music and settings are kept. \
                 See what's new on the GitHub page."
            } else if cfg!(target_os = "windows") {
                "Download it from the GitHub page and open the new copy. If Disc Harbor is installed on this computer, the new copy offers \"Update the installed copy\" to replace this one; your music and settings are kept."
            } else if cfg!(target_os = "macos") {
                "Download it from the GitHub page and drag it into Applications; your music and settings are kept. \
                 (This copy is being run straight from the download, so macOS doesn't let it replace itself. \
                 Once Disc Harbor is in Applications, Update now does it all.)"
            } else {
                "Download it from the GitHub page and use it in place of this copy; your music and settings are kept."
            };
            ui.add(egui::Label::new(RichText::new(how).size(12.0).color(DIM)).wrap());
            if let Some(why) = self.busy_with().filter(|_| selfupdate::supported() && self.update.run.is_none()) {
                ui.label(RichText::new(format!("Update now can start once {why} has finished.")).size(12.0).color(AMBER));
            }
            if let Some((what, f)) = &self.update.step {
                ui.add_space(4.0);
                ui.add(egui::ProgressBar::new(*f).desired_width(380.0).text(RichText::new(what.as_str()).size(11.5)));
            }
            if let Some(e) = &self.update.failed {
                ui.add(egui::Label::new(RichText::new(format!("Updating didn't work: {e}")).size(12.0).color(AMBER)).wrap());
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if selfupdate::supported() {
                    self.update_now_button(ui, &v);
                    if ui.add(ibtn(Icon::Sparkle, "What's new")).on_hover_text(update::RELEASES_URL).clicked() {
                        crate::install::open_web(update::RELEASES_URL);
                    }
                } else if ui.add(ibtn(Icon::Link, RichText::new("Open the download page").strong()).primary()).on_hover_text(update::RELEASES_URL).clicked() {
                    crate::install::open_web(update::RELEASES_URL);
                    close = true;
                }
                if ui.add_enabled(self.update.run.is_none(), ibtn(Icon::Clock, "Not now")).on_hover_text("Hide this until the next new version").clicked() {
                    self.settings.update_skipped = v.clone();
                    self.settings.save();
                    close = true;
                }
            });
        });
        glass::title_icon(ctx, &shown, Icon::Update, GREEN);
        if !open || close {
            self.update.open = false;
        }
    }

    pub(super) fn update_settings(&mut self, ui: &mut egui::Ui) {
        if ui
            .checkbox(&mut self.settings.update_check, "Tell me when a new version of Disc Harbor is out")
            .on_hover_text("Looks at the Disc Harbor page on GitHub once a day. Nothing about you or your music is sent.")
            .changed()
        {
            self.settings.save();
        }
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("You have version {}.", update::CURRENT)).color(DIM));
            if ui.add_enabled(self.update.rx.is_none(), ibtn(Icon::Refresh, "Check now").small()).clicked() {
                self.start_update_check(true);
            }
            if let Some(v) = self.update_available().map(str::to_owned) {
                if selfupdate::supported() {
                    if ui.small_button(format!("Update to {v}...")).clicked() {
                        self.update.open = true;
                    }
                } else if ui.small_button(format!("Get {v}")).on_hover_text(update::RELEASES_URL).clicked() {
                    crate::install::open_web(update::RELEASES_URL);
                }
            }
        });
        if let Some((c, n)) = &self.update.note {
            ui.label(RichText::new(n).size(12.0).color(*c));
        }
    }
}
