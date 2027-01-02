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

    fn icon(self) -> Icon {
        match self {
            SettingsTab::Music => Icon::Music,
            SettingsTab::Disc => Icon::Send,
            SettingsTab::Rip => Icon::Cd,
            SettingsTab::App => Icon::Update,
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
        let room = (ctx.content_rect().height() - 250.0).max(200.0);
        let body_h = room.min(440.0);
        egui::Window::new("Settings")
            .title_bar(false)
            .frame(glass::modal_frame())
            .collapsible(false)
            .resizable(false)
            .default_width(620.0)
            .pivot(Align2::CENTER_CENTER)
            .default_pos(ctx.content_rect().center())
            .show(ctx, |ui| {
            ui.set_width(620.0);
            if glass::screen_header(ui, Icon::Settings, "Settings", "Choose how Disc Harbor looks after your music and your discs", ACCENT) {
                open = false;
            }
            ui.add_space(12.0);
            let tabs: Vec<(SettingsTab, Icon, &str, &str)> = SettingsTab::ALL.iter().map(|t| (*t, t.icon(), t.name(), t.about())).collect();
            if let Some(t) = glass::tab_strip(ui, &tabs, self.settings_tab) {
                self.settings_tab = t;
            }
            ui.add_space(4.0);
            ui.label(RichText::new(self.settings_tab.about()).size(11.5).color(DIM));
            ui.add_space(6.0);
            egui::ScrollArea::vertical().id_salt(("settings", self.settings_tab as u8)).max_height(body_h).min_scrolled_height(body_h).auto_shrink([false, false]).show(ui, |ui| {
                ui.set_min_height(body_h);
                ui.set_width(ui.available_width() - 10.0);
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
        // Escape closes it too.
        if ctx.input(|i| i.key_pressed(Key::Escape)) && !self.install.open && !self.update.open {
            open = false;
        }
        self.show_settings = open;
    }

    fn settings_music(&mut self, ui: &mut egui::Ui) {
        glass::section(ui, Icon::Folder, "Music folders", ACCENT, |ui| self.settings_folders(ui));
        glass::section(ui, Icon::List, "Saved library", ACCENT, |ui| self.settings_saved(ui));
    }

    fn settings_folders(&mut self, ui: &mut egui::Ui) {
        let mut remove = None;
        for (i, f) in self.settings.folders.iter().enumerate() {
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(Vec2::splat(15.0), Sense::hover());
                Icon::Folder.paint(ui.painter(), r, DIM);
                ui.label(RichText::new(f.display().to_string()).color(TEXT));
                if ui.add(ibtn(Icon::Close, "Remove").small()).on_hover_text("Stop showing this folder's music in My Music (no files are touched)").clicked() {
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
                if ui.add(ibtn(Icon::Close, "Remove them").small()).clicked() {
                    self.settings.files.clear();
                    self.settings.save();
                    let ctx = ui.ctx().clone();
                    self.rescan(&ctx);
                }
            });
        }
    }

    fn settings_saved(&mut self, ui: &mut egui::Ui) {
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
                .add_enabled(!self.scanning, ibtn(Icon::Refresh, "Re-read all music").small())
                .on_hover_text("Forget the saved library and read every file's tags again")
                .clicked()
            {
                let ctx = ui.ctx().clone();
                self.full_rescan(&ctx);
            }
        });
    }

    fn settings_disc(&mut self, ui: &mut egui::Ui) {
        glass::section(ui, Icon::Label, "Track titles", ACCENT, |ui| {
            ui.label(
                RichText::new(
                    "How songs are named on the disc (MiniDisc players show one line per track). For an album by one \
                     artist, the disc's title can say who it's by, so the songs only need their names.",
                )
                .size(11.5)
                .color(DIM),
            );
            ui.add_space(4.0);
            let choices = [
                (library::TITLES_NAME, "Song name only", "\"Harbour Lights\""),
                (
                    library::TITLES_COMPILATIONS,
                    "Song name, with the artist for compilations",
                    "\"Harbour Lights\" on an album by one artist; \"The Night Ferries - Harbour Lights\" on a various-artists album",
                ),
                (library::TITLES_ARTIST, "Artist - Title on every song", "\"The Night Ferries - Harbour Lights\""),
            ];
            for (value, label, example) in choices {
                let text = if value == library::TITLES_COMPILATIONS { format!("{label} (recommended)") } else { label.to_string() };
                if ui.radio_value(&mut self.settings.disc_titles, value, text).changed() {
                    self.settings.save();
                }
                ui.horizontal_wrapped(|ui| {
                    ui.add_space(22.0);
                    ui.label(RichText::new(format!("For example {example}")).size(10.5).color(DIM));
                });
            }
            ui.add_space(2.0);
            ui.label(
                RichText::new(
                    "A compilation is found from the tags (the compilation mark, or \"Various Artists\" as the album artist) \
                     or from an album whose songs are by different artists. Hi-MD discs keep the artist separately, so this \
                     is for standard MiniDiscs.",
                )
                .size(10.5)
                .color(DIM),
            );
        });
        glass::section(ui, Icon::Clock, "Long play (LP2 / LP4)", ACCENT, |ui| self.settings_encoder(ui));
        if cfg!(target_os = "macos") {
            glass::section(ui, Icon::Sparkle, "Experiment: Hi-MD Direct USB (Mac)", AMBER, |ui| self.mac_direct_usb_setting(ui));
        }
    }

    fn settings_encoder(&mut self, ui: &mut egui::Ui) {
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
            if ui.add(ibtn(Icon::Folder, "Browse...").small()).clicked() {
                if let Some(f) = rfd::FileDialog::new().set_title("Choose an atracdenc program").pick_file() {
                    self.settings.encoder_path = f.display().to_string();
                    self.settings.save();
                }
            }
            if !self.settings.encoder_path.is_empty() && ui.add(ibtn(Icon::Refresh, "Use built-in").small()).clicked() {
                self.settings.encoder_path.clear();
                self.settings.save();
            }
        });
    }

    /// Mac only: the Direct USB experiment for Hi-MD writing.
    fn mac_direct_usb_setting(&mut self, ui: &mut egui::Ui) {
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
        let title = if crate::cd::SUPPORTED { "Ripping CDs" } else { "Ripping CDs (not on this system)" };
        glass::section(ui, Icon::Cd, title, ACCENT, |ui| {
            ui.add(
                egui::Label::new(
                    RichText::new(
                        "The \"Add\" tab of My Music rips a music CD into your library, carrying on in the background while you browse and listen. Album and track titles are looked up on \
                         MusicBrainz, a free online music database, and covers come from the Cover Art Archive. Only the \
                         CD's track layout is sent, nothing about you.",
                    )
                    .size(12.0)
                    .color(DIM),
                )
                .wrap(),
            );
        });
        glass::section(ui, Icon::Folder, "Where they go", ACCENT, |ui| self.settings_rip_where(ui));
        glass::section(ui, Icon::Wave, "How they're ripped", ACCENT, |ui| self.settings_rip_how(ui));
    }

    fn settings_rip_where(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Save ripped CDs in").color(TEXT));
            ui.label(RichText::new(self.settings.rip_root().display().to_string()).color(DIM));
            if ui.add(ibtn(Icon::Folder, "Change...").small()).clicked() {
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
    }

    fn settings_rip_how(&mut self, ui: &mut egui::Ui) {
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
                if ui.add(ibtn(Icon::Folder, "Open the log folder").small()).on_hover_text(dir.display().to_string()).clicked() {
                    let _ = std::fs::create_dir_all(&dir);
                    crate::himd::open_in_file_browser(&dir);
                }
            }
            if let Some(f) = crate::activity::current_file() {
                ui.add(egui::Label::new(RichText::new(f.display().to_string()).size(11.0).color(DIM)).truncate());
            }
        });
    }

    fn settings_app(&mut self, ui: &mut egui::Ui) {
        if cfg!(target_os = "windows") {
            glass::section(ui, Icon::Download, "This computer", ACCENT, |ui| self.install_settings(ui));
        }
        glass::section(ui, Icon::Update, "Updates", GREEN, |ui| self.update_settings(ui));
        glass::section(ui, Icon::File, "Activity log", ACCENT, |ui| self.activity_settings(ui));
        glass::section(ui, Icon::Heart, "Support Disc Harbor", RED, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("Disc Harbor {} is free. If you'd like to support it:", env!("CARGO_PKG_VERSION"))).color(DIM));
                if ui.add(ibtn(Icon::Heart, "Buy me a coffee").small()).on_hover_text(COFFEE_URL).clicked() {
                    crate::install::open_web(COFFEE_URL);
                }
            });
        });
    }
}
