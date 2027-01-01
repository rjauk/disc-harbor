//! The Settings window: the settings in tabs, each a group that belongs
//! together (your music, sending to the disc, ripping CDs, the app itself),
//! rather than one long list.

use super::*;

/// The Settings window's tabs.
#[derive(Clone, Copy, Default, PartialEq)]
pub(super) enum SettingsTab {
    #[default]
    Music,
    Disc,
    Rip,
    App,
}

impl SettingsTab {
    const ALL: [SettingsTab; 4] = [SettingsTab::Music, SettingsTab::Disc, SettingsTab::Rip, SettingsTab::App];

    fn name(self) -> &'static str {
        match self {
            SettingsTab::Music => "My Music",
            SettingsTab::Disc => "Sending to disc",
            SettingsTab::Rip => "Ripping CDs",
            SettingsTab::App => "App and updates",
        }
    }

    fn about(self) -> &'static str {
        match self {
            SettingsTab::Music => "Your music folders, and the saved list of your music",
            SettingsTab::Disc => "How tracks are named on the disc, and the LP2 / LP4 encoder",
            SettingsTab::Rip => "Where ripped CDs go, their file names and format",
            SettingsTab::App => "Installing, updates, and supporting Disc Harbor",
        }
    }

    /// For screenshots: the tab named by DISC_HARBOR_PREVIEW_SETTINGS.
    pub(super) fn from_preview(v: &str) -> SettingsTab {
        match v {
            "disc" => SettingsTab::Disc,
            "rip" => SettingsTab::Rip,
            "app" | "end" => SettingsTab::App,
            _ => SettingsTab::Music,
        }
    }
}

impl App {
    pub(super) fn settings_window(&mut self, ctx: &egui::Context) {
        if !self.show_settings {
            return;
        }
        let mut open = true;
        // Taller than a small window, so a tab scrolls; every tab the same
        // height, so the window doesn't jump about between them.
        let room = (ctx.content_rect().height() - 170.0).max(200.0);
        let body_h = room.min(430.0);
        egui::Window::new("Settings")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(560.0)
            .pivot(Align2::CENTER_CENTER)
            .default_pos(ctx.content_rect().center())
            .show(ctx, |ui| {
            ui.set_width(560.0);
            ui.horizontal(|ui| {
                for t in SettingsTab::ALL {
                    let sel = self.settings_tab == t;
                    let text = RichText::new(t.name()).size(14.5).strong();
                    if ui.selectable_label(sel, if sel { text.color(Color32::WHITE) } else { text }).on_hover_text(t.about()).clicked() {
                        self.settings_tab = t;
                    }
                }
            });
            ui.label(RichText::new(self.settings_tab.about()).size(11.5).color(DIM));
            ui.separator();
            egui::ScrollArea::vertical().id_salt(("settings", self.settings_tab as u8)).max_height(body_h).min_scrolled_height(body_h).auto_shrink([false, false]).show(ui, |ui| {
                ui.set_min_height(body_h);
                match self.settings_tab {
                    SettingsTab::Music => self.settings_music(ui),
                    SettingsTab::Disc => self.settings_disc(ui),
                    SettingsTab::Rip => self.settings_rip(ui),
                    SettingsTab::App => self.settings_app(ui),
                }
                if self.shot.is_some() && std::env::var("DISC_HARBOR_PREVIEW_SETTINGS").is_ok_and(|v| v == "end") {
                    // For screenshots: the bottom of the tab.
                    ui.scroll_to_cursor(Some(Align::BOTTOM));
                }
            });
        });
        self.show_settings = open;
    }

    /// A heading inside a tab, with room above it after the first.
    fn settings_heading(ui: &mut egui::Ui, text: &str, first: bool) {
        if !first {
            ui.add_space(10.0);
        }
        ui.label(RichText::new(text).strong());
        ui.add_space(2.0);
    }

    fn settings_music(&mut self, ui: &mut egui::Ui) {
        Self::settings_heading(ui, "Music folders", true);
        let mut remove = None;
        for (i, f) in self.settings.folders.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.label(f.display().to_string());
                if ui.small_button("Remove").clicked() {
                    remove = Some(i);
                }
            });
        }
        if let Some(i) = remove {
            self.settings.folders.remove(i);
            self.settings.save();
            let ctx = ui.ctx().clone();
            self.rescan(&ctx);
        }
        if self.settings.folders.is_empty() {
            ui.label(RichText::new("None yet - use Add folder on My Music's \"Add\" tab.").color(DIM));
        }
        if !self.settings.files.is_empty() {
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("Plus {} single file(s) added by hand.", self.settings.files.len())).color(DIM));
                if ui.small_button("Remove them").clicked() {
                    self.settings.files.clear();
                    self.settings.save();
                    let ctx = ui.ctx().clone();
                    self.rescan(&ctx);
                }
            });
        }

        Self::settings_heading(ui, "Saved library", false);
        ui.label(
            RichText::new(
                "The app remembers your music between runs, so it opens with the list ready without reading your folders. \
                 Press Rescan to look for new music; it only reads files that are new or changed since last time.",
            )
            .size(12.0)
            .color(DIM),
        );
        if ui
            .checkbox(&mut self.settings.scan_on_start, "Check the music folders for changes every time the app starts")
            .on_hover_text("Off is best for large libraries: the folders are only read when you press Rescan")
            .changed()
        {
            self.settings.save();
        }
        ui.horizontal(|ui| {
            ui.label(RichText::new("Suggest a rescan when the last one is more than").color(TEXT));
            if ui.add(egui::DragValue::new(&mut self.settings.scan_reminder_days).range(1..=365)).changed() {
                self.settings.save();
            }
            ui.label(RichText::new("days old").color(TEXT));
        });
        if self.settings.last_scan > 0 {
            let since = library::now_secs().saturating_sub(self.settings.last_scan);
            ui.label(RichText::new(format!("Last checked {}.", library::ago(since))).size(12.0).color(DIM));
        }
        ui.horizontal(|ui| {
            let n = self.library.iter().filter(|t| t.path.is_some()).count();
            ui.label(RichText::new(format!("{n} tracks saved")).color(TEXT));
            if ui
                .add_enabled(!self.scanning, egui::Button::new("Re-read all music"))
                .on_hover_text("Forget the saved library and read every file's tags again")
                .clicked()
            {
                let ctx = ui.ctx().clone();
                self.full_rescan(&ctx);
            }
        });
    }

    fn settings_disc(&mut self, ui: &mut egui::Ui) {
        Self::settings_heading(ui, "Track titles", true);
        if ui.checkbox(&mut self.settings.title_with_artist, "Title tracks as \"Artist - Title\"").changed() {
            self.settings.save();
        }

        Self::settings_heading(ui, "Long play (LP2 / LP4)", false);
        ui.label(
            RichText::new(
                "LP2 and LP4 fit 2x or 4x more music on a disc. Disc Harbor encodes them with atracdenc, a free open-source \
                 ATRAC3 encoder (LGPL) that comes with the app on Windows and Linux. Its sound is good but not quite as good as \
                 Sony's own encoder, especially in LP4. Files that are already ATRAC LP2/LP4 are sent as they are.",
            )
            .size(12.0)
            .color(DIM),
        );
        if self.settings.encoder_path.is_empty() {
            self.runtime_note(ui);
        }
        match crate::encoder::resolve(&self.settings.encoder_path) {
            Some(src) => ui.label(RichText::new(format!("Using {}.", src.describe())).size(12.0).color(GREEN)),
            None => ui
                .label(RichText::new("No encoder found: install atracdenc (point here to see how) or choose its program below.").size(12.0).color(AMBER))
                .on_hover_text(encoder_help()),
        };
        ui.label(RichText::new("Use a different encoder program (optional):").size(12.0).color(DIM));
        ui.horizontal(|ui| {
            let hint = if cfg!(target_os = "windows") { "Built-in atracdenc" } else { "atracdenc on your system" };
            if ui.add(egui::TextEdit::singleline(&mut self.settings.encoder_path).hint_text(hint).desired_width(280.0)).changed() {
                self.settings.save();
            }
            if ui.button("Browse...").clicked() {
                if let Some(f) = rfd::FileDialog::new().set_title("Choose an atracdenc program").pick_file() {
                    self.settings.encoder_path = f.display().to_string();
                    self.settings.save();
                }
            }
            if !self.settings.encoder_path.is_empty() && ui.button("Use built-in").clicked() {
                self.settings.encoder_path.clear();
                self.settings.save();
            }
        });
        if cfg!(target_os = "macos") {
            self.mac_direct_usb_setting(ui);
        }
    }

    /// Mac only: the Direct USB experiment for Hi-MD writing.
    fn mac_direct_usb_setting(&mut self, ui: &mut egui::Ui) {
        Self::settings_heading(ui, "Experiment: Hi-MD Direct USB (Mac)", false);
        ui.add(
            egui::Label::new(
                RichText::new(
                    "On a Mac, Hi-MD discs take \"MP3 as is\" only. Writing PCM and the ATRAC formats needs the recorder's own signing commands, \
                     sent by taking the recorder over directly over USB, and macOS 26 doesn't allow that. Switch this on to try it on another \
                     macOS version: macOS will ask for an administrator's password, the disc disappears from Finder for a few seconds, and every \
                     step goes into the Hi-MD log. Try it with a disc whose music you have elsewhere.",
                )
                .size(12.0)
                .color(DIM),
            )
            .wrap(),
        );
        if ui
            .checkbox(&mut self.settings.mac_direct_usb, "Offer PCM and the ATRAC formats for Hi-MD discs (Direct USB, experimental)")
            .changed()
        {
            self.settings.save();
            crate::himd_write::set_mac_direct_usb(self.settings.mac_direct_usb);
            crate::activity::info("Settings", format!("Hi-MD Direct USB experiment {}", if self.settings.mac_direct_usb { "on" } else { "off" }));
            if !self.himd_mode.writable_here() {
                self.himd_mode = crate::himd_write::HimdMode::first_choice();
            }
        }
        if self.settings.mac_direct_usb {
            ui.label(RichText::new("On. On macOS 26, writing will still stop when macOS refuses the recorder's connection.").size(12.0).color(AMBER));
        }
    }

    fn settings_rip(&mut self, ui: &mut egui::Ui) {
        Self::settings_heading(ui, if crate::cd::SUPPORTED { "Ripping CDs" } else { "Ripping CDs (not on this system)" }, true);
        ui.label(
            RichText::new(
                "The \"Add\" tab of My Music rips a music CD into your library, carrying on in the background while you browse and listen. Album and track titles are looked up on \
                 MusicBrainz, a free online music database, and covers come from the Cover Art Archive. Only the \
                 CD's track layout is sent, nothing about you.",
            )
            .size(12.0)
            .color(DIM),
        );
        Self::settings_heading(ui, "Where they go", false);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Save ripped CDs in").color(TEXT));
            ui.label(RichText::new(self.settings.rip_root().display().to_string()).color(DIM));
            if ui.small_button("Change...").clicked() {
                if let Some(dir) = rfd::FileDialog::new().set_title("Where should ripped CDs go?").pick_folder() {
                    self.settings.rip_folder = Some(dir);
                    self.settings.save();
                }
            }
        });
        ui.horizontal(|ui| {
            ui.label(RichText::new("File names").color(TEXT));
            if ui
                .add(egui::TextEdit::singleline(&mut self.settings.rip_pattern).desired_width(300.0))
                .on_hover_text("Use / for folders. You can use:\n{albumartist}  {artist}  {album}  {title}\n{tracknumber}  {year}  {discnumber}")
                .changed()
            {
                self.settings.save();
            }
        });
        Self::settings_heading(ui, "How they're ripped", false);
        let mut changed = false;
        ui.horizontal(|ui| {
            ui.label(RichText::new("Format").color(TEXT));
            changed |= ui.radio_value(&mut self.settings.rip_format, 0, "FLAC (lossless, smaller)").changed();
            changed |= ui.radio_value(&mut self.settings.rip_format, 1, "WAV").changed();
        });
        changed |= ui.checkbox(&mut self.settings.rip_verify, "Read every part of the CD twice to catch read errors (slower)").changed();
        changed |= ui.checkbox(&mut self.settings.rip_cover_file, "Also save the cover as a picture next to the tracks").changed();
        changed |= ui.checkbox(&mut self.settings.rip_eject, "Eject the CD when ripping is done").changed();
        if changed {
            self.settings.save();
        }
    }

    /// What the activity log file records, and where it is.
    fn activity_settings(&mut self, ui: &mut egui::Ui) {
        use crate::activity::Level;
        Self::settings_heading(ui, "Activity log", false);
        ui.add(
            egui::Label::new(
                RichText::new(
                    "A file recording what Disc Harbor does, step by step, for working out problems afterwards. It's kept small: the newest five files of up to 2 MB each.",
                )
                .color(DIM),
            )
            .wrap(),
        );
        let mut level = Level::from_u8(self.settings.log_level);
        let before = level;
        ui.horizontal(|ui| {
            ui.label(RichText::new("Record").color(TEXT));
            egui::ComboBox::from_id_salt("log-level").width(360.0).selected_text(level.label()).show_ui(ui, |ui| {
                for l in Level::ALL {
                    ui.selectable_value(&mut level, l, l.label());
                }
            });
        });
        if level != before {
            self.settings.log_level = level as u8;
            self.settings.save();
            crate::activity::set_level(level);
        }
        if level == Level::Debug {
            ui.label(RichText::new("Everything is recorded: good while finding a problem, then set it back to the usual.").size(12.0).color(AMBER));
        }
        ui.horizontal(|ui| {
            if let Some(dir) = crate::activity::dir() {
                if ui.button("Open the log folder").on_hover_text(dir.display().to_string()).clicked() {
                    let _ = std::fs::create_dir_all(&dir);
                    crate::himd::open_in_file_browser(&dir);
                }
            }
            if let Some(f) = crate::activity::current_file() {
                ui.label(RichText::new(f.display().to_string()).size(11.0).color(DIM));
            }
        });
        ui.add_space(10.0);
    }

    fn settings_app(&mut self, ui: &mut egui::Ui) {
        if cfg!(target_os = "windows") {
            self.install_settings(ui);
            ui.add_space(10.0);
        }
        self.update_settings(ui);
        self.activity_settings(ui);
        Self::settings_heading(ui, "Support Disc Harbor", false);
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("Disc Harbor {} is free. If you'd like to support it:", env!("CARGO_PKG_VERSION"))).color(DIM));
            if ui.small_button("Buy me a coffee").on_hover_text(COFFEE_URL).clicked() {
                crate::install::open_web(COFFEE_URL);
            }
        });
    }
}
