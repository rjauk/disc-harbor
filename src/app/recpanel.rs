//! Drawing the "Line in" part of the Add tab.

use super::*;

/// What "Line in" does (a tip on the tab and on the ⓘ beside "Record from").
pub(in crate::app) const INTRO: &str = "Record a record, a tape or any other player plugged into this computer, or an app playing music on it. Disc Harbor cuts the recording into tracks at the quiet gaps between songs, names them, and saves them into My Music.";

/// How to set the level (a tip on the meter).
const LEVEL_TIP: &str = "Play the loudest part: it should reach the amber, never the red.";

/// What the input volume slider does (Linux).
const IN_VOLUME_TIP: &str = "The input's own volume on this computer (the same one as in the desktop's sound settings). 100% records the line-in as it comes; turn it down if the meter reaches the red.";

/// What naming the album does (a tip on "What are you playing?").
const ALBUM_TIP: &str = "Say which album it is and the tracks are cut to its track lengths and named for you. Not sure? Leave it empty: the tracks are cut at the gaps and can be named by their sound after recording.";

/// A small "ⓘ" that shows `tip` when pointed at.
pub(in crate::app) fn info(ui: &mut egui::Ui, tip: &str) {
    info_icon(ui, DIM).on_hover_text(tip);
}

/// A small circled "i", drawn rather than typed: not every computer's fonts
/// have the "ⓘ" character (Linux often shows an empty box instead).
pub(in crate::app) fn info_icon(ui: &mut egui::Ui, color: egui::Color32) -> egui::Response {
    let (rect, r) = ui.allocate_exact_size(egui::vec2(13.0, 13.0), egui::Sense::hover());
    let p = ui.painter();
    p.circle_stroke(rect.center(), 5.5, egui::Stroke::new(1.0, color));
    p.text(rect.center() + egui::vec2(0.0, 0.5), egui::Align2::CENTER_CENTER, "i", egui::FontId::proportional(9.5), color);
    r
}

impl App {
    /// The "Line in" part of the Add tab.
    pub(in crate::app) fn record_panel(&mut self, ui: &mut egui::Ui) {
        self.rec.last_shown = Instant::now();
        if !self.rec.listed {
            self.rec.listed = true;
            if !self.rec.preview {
                self.rec.inputs = record::sources();
                self.rec.leftovers = record::leftovers();
            }
        }
        let busy = self.rec.saving.is_some() || self.rec.identifying.is_some();
        let have_take = self.rec.take.is_some();
        // The input opens (for the level meter) while this is showing.
        if !have_take && self.rec.rec.is_none() && self.rec.open_error.is_none() && !self.rec.inputs.is_empty() && !self.rec.opening {
            self.open_input();
        }
        self.rec_leftovers(ui);
        self.rec_input_section(ui, have_take || busy);
        ui.separator();
        self.rec_album_section(ui, busy);
        ui.separator();
        self.rec_record_section(ui);
        if let Some((c, t)) = &self.rec.note {
            ui.label(RichText::new(t).size(12.0).color(*c));
        }
        if have_take && !self.rec.spans.is_empty() {
            ui.separator();
            self.rec_tracks_section(ui, busy);
            ui.separator();
            self.rec_save_section(ui, busy);
        }
    }

    fn rec_leftovers(&mut self, ui: &mut egui::Ui) {
        if self.rec.take.is_some() || self.rec.recording() {
            return;
        }
        let mut open = None;
        let mut delete = None;
        for (i, p) in self.rec.leftovers.iter().enumerate().take(3) {
            let Ok((rate, frames)) = record::wav_info(p) else { continue };
            let when = std::fs::metadata(p)
                .and_then(|m| m.modified())
                .ok()
                .map(|t| chrono::DateTime::<chrono::Local>::from(t).format("%d %b %H:%M").to_string())
                .unwrap_or_default();
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("A recording from {when} ({}) wasn't saved as tracks.", fmt_time(frames as f64 / rate.max(1) as f64))).size(12.0).color(AMBER));
                if ui.small_button("Open").on_hover_text("Cut it into tracks and save them").clicked() {
                    open = Some(i);
                }
                if ui.small_button("Delete").on_hover_text("Throw this recording away").clicked() {
                    delete = Some(i);
                }
            });
        }
        if let Some(i) = delete {
            let p = self.rec.leftovers.remove(i);
            if !self.rec.preview {
                let _ = std::fs::remove_file(p);
            }
        }
        if let Some(i) = open {
            let p = self.rec.leftovers.remove(i);
            self.open_leftover(p);
        }
        if self.rec.opening {
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().size(14.0));
                ui.label(RichText::new("Opening the recording...").size(12.0).color(DIM));
            });
        }
    }

    fn rec_input_section(&mut self, ui: &mut egui::Ui, locked: bool) {
        let recording = self.rec.recording();
        let mut changed = false;
        // The source chosen: the one open, else the one remembered, else the first.
        let chosen = self.rec.rec.as_ref().map(|r| r.key.clone()).unwrap_or_else(|| {
            self.rec.inputs.iter().find(|s| s.key == self.settings.rec_input).or(self.rec.inputs.first()).map(|s| s.key.clone()).unwrap_or_default()
        });
        let kind = self.rec.inputs.iter().find(|s| s.key == chosen).map(|s| s.kind).unwrap_or(record::SourceKind::Input);
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Record from").color(DIM)).on_hover_text(INTRO);
            info(ui, INTRO);
            let shown = self
                .rec
                .rec
                .as_ref()
                .map(|r| r.device.clone())
                .or_else(|| self.rec.inputs.iter().find(|s| s.key == chosen).map(|s| s.label.clone()))
                .unwrap_or_else(|| "Nothing to record from found".into());
            let mut pick = chosen.clone();
            ui.add_enabled_ui(!recording && !locked && !self.rec.inputs.is_empty(), |ui| {
                egui::ComboBox::from_id_salt("rec-input").width(260.0).selected_text(&shown).show_ui(ui, |ui| {
                    // In three groups: inputs, the whole computer, apps.
                    let mut last = None;
                    for s in &self.rec.inputs {
                        if last != Some(s.kind) {
                            last = Some(s.kind);
                            let head = match s.kind {
                                record::SourceKind::Input => "Inputs (line-in, microphone, USB decks)",
                                record::SourceKind::Everything => "This computer",
                                record::SourceKind::App => "Apps (as in Windows' Volume Mixer)",
                            };
                            if s.kind != record::SourceKind::Input {
                                ui.separator();
                            }
                            ui.label(RichText::new(head).size(11.0).color(DIM));
                        }
                        let label = if s.active { format!("{}   ·  playing now", s.label) } else { s.label.clone() };
                        ui.selectable_value(&mut pick, s.key.clone(), label);
                    }
                    if cfg!(windows) && !self.rec.inputs.iter().any(|s| s.kind == record::SourceKind::App) {
                        ui.separator();
                        ui.label(RichText::new("No apps have played sound yet: start one playing, then Look again").size(11.0).color(DIM));
                    }
                });
            });
            if pick != chosen {
                self.settings.rec_input = pick;
                changed = true;
                self.rec.rec = None;
                self.rec.open_error = None;
            }
            if ui
                .add_enabled(!recording, egui::Button::new("Look again").small())
                .on_hover_text("Look again for inputs (after plugging in a USB turntable or deck) and for apps playing sound")
                .clicked()
                && !self.rec.preview
            {
                self.rec.inputs = record::sources();
                self.rec.rec = None;
                self.rec.open_error = None;
            }
            let mut hear = self.settings.rec_hear;
            if kind != record::SourceKind::Input {
                let tip = if kind == record::SourceKind::App {
                    "The app's sound is copied on its way to the speakers; other sounds (notifications, other apps) aren't included. Keep its volume up: a quiet app records quietly."
                } else {
                    "Everything the speakers play is copied, including notification sounds, so turn those off while recording."
                };
                ui.label(RichText::new("(you hear it as it plays)").size(11.5).color(DIM)).on_hover_text(tip);
            } else if ui.checkbox(&mut hear, "Hear it through the speakers").on_hover_text("Play the input through this computer's sound output while it records").changed() {
                self.settings.rec_hear = hear;
                changed = true;
                if let Some(r) = &mut self.rec.rec {
                    if let Err(e) = r.hear(hear) {
                        self.rec.note = Some((AMBER, e));
                    }
                }
            }
            let settings_tip = if cfg!(windows) { "Windows' recording settings: the input's level, and which input is which" } else { "The desktop's sound settings: the inputs, their levels and connectors" };
            if ui.small_button("Sound settings").on_hover_text(settings_tip).clicked() && !self.rec.preview {
                #[cfg(windows)]
                let _ = std::process::Command::new("control").arg("mmsys.cpl,,1").spawn();
                #[cfg(target_os = "linux")]
                crate::pulse::open_settings();
            }
        });
        if changed {
            self.settings.save();
        }
        if let Some(e) = &self.rec.open_error {
            ui.label(RichText::new(e).size(12.0).color(RED));
        }
        if !self.rec.preview {
            if let Some(tip) = record::missing_tools_hint() {
                ui.label(RichText::new(tip).size(11.5).color(AMBER));
            }
        }
        // The level meter: the loudest since last time, falling back slowly.
        let (peak, clipped) = match &self.rec.rec {
            Some(r) => match r.live.lock() {
                Ok(mut l) => {
                    let p = l.peak;
                    l.peak = [0.0; 2];
                    let c = l.clipped;
                    l.clipped = false;
                    (p, c)
                }
                Err(_) => ([0.0; 2], false),
            },
            None if self.rec.preview => ([0.62, 0.58], false),
            None => ([0.0; 2], false),
        };
        self.rec.clipped |= clipped;
        for ch in 0..2 {
            self.rec.hold[ch] = (self.rec.hold[ch] * 0.93).max(peak[ch]);
        }
        if self.rec.rec.is_none() && !self.rec.preview {
            return;
        }
        ui.horizontal(|ui| {
            ui.label(RichText::new("Level").color(DIM)).on_hover_text(LEVEL_TIP);
            let w = (ui.available_width() - if self.rec.clipped { 260.0 } else { 30.0 }).clamp(140.0, 520.0);
            let (rect, meter) = ui.allocate_exact_size(Vec2::new(w, 18.0), Sense::hover());
            meter.on_hover_text(LEVEL_TIP);
            let p = ui.painter_at(rect);
            p.rect_filled(rect, 3.0, ROW_ALT);
            for ch in 0..2 {
                let r = Rect::from_min_size(Pos2::new(rect.left(), rect.top() + 1.0 + ch as f32 * 8.0), Vec2::new(rect.width(), 7.0));
                // In dB from -48 to 0, like a recorder's meter.
                let db = 20.0 * self.rec.hold[ch].max(1e-5).log10();
                let f = ((db + 48.0) / 48.0).clamp(0.0, 1.0);
                let col = if db > -1.0 { RED } else if db > -9.0 { AMBER } else { GREEN };
                p.rect_filled(Rect::from_min_size(r.min, Vec2::new(r.width() * f, r.height())), 2.0, col);
            }
            for db in [-24.0f32, -12.0, -6.0] {
                let x = rect.left() + rect.width() * (db + 48.0) / 48.0;
                p.line_segment([Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom())], Stroke::new(1.0, LINE));
            }
            if self.rec.clipped {
                ui.label(RichText::new("Too loud: turn the level down").size(12.0).color(RED));
                if ui.small_button("OK").clicked() {
                    self.rec.clipped = false;
                }
            } else {
                info(ui, LEVEL_TIP);
            }
        });
        // Linux: the input's own volume in the sound server, so a line-in
        // that comes in too loud can be turned down right here.
        if let (Some(mut v), Some(r)) = (self.rec.in_volume, self.rec.rec.as_ref()) {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Input volume").color(DIM)).on_hover_text(IN_VOLUME_TIP);
                let resp = ui.add(egui::Slider::new(&mut v, 0..=150).suffix("%")).on_hover_text(IN_VOLUME_TIP);
                if resp.changed() {
                    r.set_input_volume(v);
                    self.rec.in_volume = Some(v);
                }
                info(ui, IN_VOLUME_TIP);
            });
        }
    }

    fn rec_album_section(&mut self, ui: &mut egui::Ui, busy: bool) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("What are you playing?").strong().color(TEXT)).on_hover_text(ALBUM_TIP);
            info(ui, ALBUM_TIP);
        });
        let mut search = false;
        let mut clear = false;
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Artist").color(DIM));
            let r1 = ui.add_enabled(!busy, egui::TextEdit::singleline(&mut self.rec.find_artist).desired_width(160.0).hint_text("e.g. Fleetwood Mac"));
            ui.label(RichText::new("Album").color(DIM));
            let r2 = ui.add_enabled(!busy, egui::TextEdit::singleline(&mut self.rec.find_album).desired_width(180.0).hint_text("e.g. Rumours"));
            let enter = (r1.lost_focus() || r2.lost_focus()) && ui.input(|i| i.key_pressed(Key::Enter));
            let can = !busy && !self.rec.searching && !self.rec.find_album.trim().is_empty();
            if (ui.add_enabled(can, egui::Button::new("Find")).on_hover_text("Look the album up on MusicBrainz").clicked() || enter) && can {
                search = true;
            }
            if self.rec.searching || self.rec.loading {
                ui.add(egui::Spinner::new().size(14.0));
            }
            if self.rec.release.is_some() && ui.add_enabled(!busy, egui::Button::new("Clear").small()).on_hover_text("Forget this album: cut at the gaps instead").clicked() {
                clear = true;
            }
        });
        if search {
            self.search_album();
        }
        if clear {
            self.forget_album();
        }
        if !self.rec.found.is_empty() {
            let labels: Vec<String> = self.rec.found.iter().map(|f| f.label()).collect();
            let cur = self.rec.picked.and_then(|i| labels.get(i).cloned()).unwrap_or_else(|| "Pick the one you have".into());
            let mut pick = self.rec.picked.unwrap_or(usize::MAX);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Edition").color(DIM));
                ui.add_enabled_ui(!busy, |ui| {
                    egui::ComboBox::from_id_salt("rec-edition").width((ui.available_width() - 10.0).clamp(200.0, 520.0)).selected_text(cur).show_ui(ui, |ui| {
                        for (i, l) in labels.iter().enumerate() {
                            ui.selectable_value(&mut pick, i, l);
                        }
                    });
                })
                .response
                .on_hover_text("Records and tapes are listed first. Editions can have different tracks or a different order, so pick the one you have.");
            });
            if Some(pick) != self.rec.picked && pick != usize::MAX {
                self.pick_edition(pick);
            }
        }
        let Some(rel) = self.rec.release.clone() else { return };
        let mut set_sides: Option<Option<String>> = None;
        ui.horizontal_top(|ui| {
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(96.0), Sense::hover());
            match &self.rec.cover_tex {
                Some(t) => {
                    ui.painter().image(t.id(), rect, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
                }
                None => {
                    ui.painter().rect_filled(rect, 4.0, ROW_ALT);
                    ui.painter().text(rect.center(), Align2::CENTER_CENTER, "No cover", FontId::proportional(11.0), DIM);
                }
            }
            ui.vertical(|ui| {
                egui::Grid::new("rec-album").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
                    ui.label(RichText::new("Album").color(DIM));
                    ui.add_enabled(!busy, egui::TextEdit::singleline(&mut self.rec.album).desired_width(260.0));
                    ui.end_row();
                    ui.label(RichText::new("Artist").color(DIM));
                    ui.add_enabled(!busy, egui::TextEdit::singleline(&mut self.rec.album_artist).desired_width(260.0));
                    ui.end_row();
                    ui.label(RichText::new("Year").color(DIM));
                    ui.add_enabled(!busy, egui::TextEdit::singleline(&mut self.rec.year).desired_width(60.0));
                    ui.end_row();
                });
                // Which sides are being played.
                let mut sides: Vec<String> = Vec::new();
                for t in &rel.tracks {
                    let s = RecWin::side_of(&rel, t);
                    if !t.side().is_empty() && !sides.contains(&s) {
                        sides.push(s);
                    }
                }
                ui.horizontal_wrapped(|ui| {
                    let fmt = if rel.format.is_empty() { String::new() } else { format!(" · {}", rel.format) };
                    ui.label(RichText::new(format!("{} tracks{fmt}", rel.tracks.len())).size(12.0).color(DIM));
                    if sides.len() > 1 {
                        ui.label(RichText::new("Playing:").size(12.0).color(DIM));
                        if ui.add_enabled(!busy, egui::Button::new("All").small()).clicked() {
                            set_sides = Some(None);
                        }
                        for s in &sides {
                            if ui.add_enabled(!busy, egui::Button::new(format!("Side {s}")).small()).on_hover_text("Only this side").clicked() {
                                set_sides = Some(Some(s.clone()));
                            }
                        }
                    }
                });
            });
        });
        let mut changed = false;
        if let Some(which) = set_sides {
            for (k, t) in rel.tracks.iter().enumerate() {
                if let Some(p) = self.rec.playing.get_mut(k) {
                    *p = which.as_ref().is_none_or(|w| *w == RecWin::side_of(&rel, t));
                }
            }
            changed = true;
        }
        // The album's tracks, to tick the ones being played.
        egui::CollapsingHeader::new(RichText::new("The album's tracks (tick the ones you'll play)").size(12.5).color(DIM))
            .id_salt("rec-album-tracks")
            .default_open(self.rec.take.is_none())
            .show(ui, |ui| {
                egui::Grid::new("rec-album-list").num_columns(4).spacing([8.0, 2.0]).striped(true).show(ui, |ui| {
                    for (k, t) in rel.tracks.iter().enumerate() {
                        let Some(on) = self.rec.playing.get_mut(k) else { break };
                        changed |= ui.add_enabled(!busy, egui::Checkbox::without_text(on)).changed();
                        ui.label(RichText::new(&t.number).monospace().size(11.5).color(DIM));
                        let who = if t.artist != rel.artist { format!("{} — {}", t.title, t.artist) } else { t.title.clone() };
                        ui.label(RichText::new(who).size(12.5).color(TEXT));
                        ui.label(RichText::new(if t.secs > 0.0 { fmt_time(t.secs) } else { "?".into() }).size(12.0).color(DIM));
                        ui.end_row();
                    }
                });
                if rel.tracks.iter().any(|t| t.secs <= 0.0) {
                    ui.label(RichText::new("Some track lengths aren't known, so the tracks are cut at the gaps.").size(11.5).color(AMBER));
                }
            });
        if changed && self.rec.take.is_some() {
            self.split_take();
        }
    }

    fn rec_record_section(&mut self, ui: &mut egui::Ui) {
        let have_take = self.rec.take.is_some();
        let (recording, frames, rate) = match (&self.rec.rec, &self.rec.preview_live) {
            (Some(r), _) => (r.recording(), r.live.lock().map(|l| l.frames).unwrap_or(0), r.rate),
            (None, Some(env)) => (true, env.len() as u64 * 441, 44100),
            (None, None) => (false, 0, 44100),
        };
        let started = frames > 0;
        let armed = self.rec.rec.as_ref().is_some_and(|r| r.armed()) || self.rec.preview_sync;
        let mut stop = false;
        let mut discard = false;
        let sync_note = "Line Sync is on: start the record or tape (or press play in the app). Recording starts by itself as soon as the sound begins, keeping the second before it, so nothing is cut off. At the end of a side, turn it over: the recording carries on.";
        ui.horizontal_wrapped(|ui| {
            if let Some(t) = &self.rec.take {
                ui.label(RichText::new(format!("Recorded {}", fmt_time(t.frames as f64 / t.rate as f64))).color(TEXT));
                if ui.add_enabled(self.rec.saving.is_none(), egui::Button::new("Discard")).on_hover_text("Throw this recording away and start again").clicked() {
                    discard = true;
                }
                return;
            }
            if armed {
                // Line Sync: waiting for the sound to start.
                ui.add(egui::Spinner::new().size(14.0).color(RED));
                ui.label(RichText::new(if started { "Waiting for the sound to carry on..." } else { "Waiting for the sound to start..." }).color(TEXT));
                let label = if started { "Carry on now" } else { "●  Record now" };
                if ui.add_enabled(self.rec.rec.is_some(), egui::Button::new(label)).on_hover_text("Don't wait: start recording straight away").clicked() {
                    if let Some(r) = &self.rec.rec {
                        r.record(true);
                    }
                }
                if ui.button("Cancel").on_hover_text("Stop waiting for the sound").clicked() {
                    if let Some(r) = &self.rec.rec {
                        r.sync(false);
                    }
                    self.rec.preview_sync = false;
                    self.rec.note = None;
                }
                if started && ui.add(egui::Button::new(RichText::new("■  Stop").strong()).fill(ACCENT_DIM)).on_hover_text("Finish recording and cut it into tracks").clicked() {
                    stop = true;
                }
            } else if !started {
                let ok = self.rec.rec.is_some();
                let rec_button = egui::Button::new(RichText::new("●  Record").color(Color32::WHITE).strong()).fill(Color32::from_rgb(0xb0, 0x30, 0x30));
                if ui.add_enabled(ok, rec_button).on_hover_text("Start recording, then start the record or tape").clicked() {
                    if let Some(r) = &self.rec.rec {
                        r.record(true);
                    }
                    self.rec.note = Some((DIM, "Recording: start the record or tape now. At the end of a side, turn it over: the recording carries on.".into()));
                }
                let sync_button = egui::Button::new(RichText::new("◎  Line Sync").color(Color32::WHITE).strong()).fill(Color32::from_rgb(0x7a, 0x2a, 0x2a));
                if ui
                    .add_enabled(ok, sync_button)
                    .on_hover_text("Get ready, then start the record or tape: recording starts by itself as soon as the chosen source starts playing (the second before is kept, so the start isn't cut off)")
                    .clicked()
                {
                    if let Some(r) = &self.rec.rec {
                        r.sync(true);
                    }
                    self.rec.note = Some((DIM, sync_note.into()));
                }
            } else {
                if recording {
                    if ui.button("Pause").on_hover_text("Pause (what follows counts as a new side)").clicked() {
                        if let Some(r) = &self.rec.rec {
                            r.record(false);
                        }
                    }
                } else {
                    if ui.button("Carry on").clicked() {
                        if let Some(r) = &self.rec.rec {
                            r.record(true);
                        }
                    }
                    if ui.button("◎  Line Sync").on_hover_text("Carry on by itself as soon as the sound starts again (after turning the record or tape over)").clicked() {
                        if let Some(r) = &self.rec.rec {
                            r.sync(true);
                        }
                        self.rec.note = Some((DIM, sync_note.into()));
                    }
                }
                if ui.add(egui::Button::new(RichText::new("■  Stop").strong()).fill(ACCENT_DIM)).on_hover_text("Finish recording and cut it into tracks").clicked() {
                    stop = true;
                }
                let state = if recording { RichText::new("● REC").color(RED).strong() } else { RichText::new("Paused").color(AMBER) };
                ui.label(state);
                ui.label(RichText::new(fmt_time(frames as f64 / rate as f64)).monospace().color(TEXT));
            }
            let mut auto = self.settings.rec_autostop;
            if ui.checkbox(&mut auto, "Stop after a minute of quiet").changed() {
                self.settings.rec_autostop = auto;
                self.settings.save();
            }
        });
        if stop {
            self.stop_recording();
            return;
        }
        if discard {
            self.discard_take();
            return;
        }
        if have_take || !started {
            return;
        }
        // While recording: the sound so far and the tracks found in it.
        let (env, breaks) = match (&self.rec.rec, &self.rec.preview_live) {
            (Some(r), _) => r.live.lock().map(|l| (l.env.clone(), l.breaks.clone())).unwrap_or_default(),
            (None, Some(env)) => (env.clone(), Vec::new()),
            (None, None) => return,
        };
        let expected = self.rec.expected();
        if env.len() >= self.rec.live_spans.0 + PER_SEC {
            let opt = split::Options { min_gap: self.settings.rec_gap, ..Default::default() };
            self.rec.live_spans = (env.len(), split::find_tracks(&env, &breaks, &expected, &opt));
        }
        let spans = self.rec.live_spans.1.clone();
        let playing: Vec<String> = match &self.rec.release {
            Some(rel) => rel.tracks.iter().zip(&self.rec.playing).filter(|(_, on)| **on).map(|(t, _)| t.title.clone()).collect(),
            None => Vec::new(),
        };
        if expected.is_empty() || playing.len() != expected.len() {
            strip(ui, &env, &spans, &[], env.len().max(10 * 60 * PER_SEC), None);
            let n = spans.len();
            let line = if n == 0 { "Waiting for music...".to_string() } else { format!("Track {n}") };
            ui.label(RichText::new(line).size(12.5).color(TEXT));
        } else {
            // The album laid out in full, filling in as it plays.
            let lens: Vec<usize> = expected.iter().map(|e| (e.secs * PER_SEC as f64) as usize).collect();
            let plan = plan_layout(&env, &spans, &lens);
            album_strip(ui, &env, &spans, &plan, &lens, &playing);
            let m = lens.len();
            let now = env.len();
            let line = match plan.over {
                Some(from) if now > from => {
                    let n = spans.iter().filter(|s| s.extra).count().max(1);
                    format!("Past the end of the album · extra track {n} · {} recorded", fmt_time(now as f64 / PER_SEC as f64))
                }
                _ if plan.found == 0 => format!("Waiting for music... · the album is about {} long", fmt_time(plan.end as f64 / PER_SEC as f64)),
                _ => {
                    let k = plan.found - 1;
                    let into = now.saturating_sub(plan.starts[k]) as f64 / PER_SEC as f64;
                    format!(
                        "Track {} of {m}: {} · {} of {} · album {} of about {}",
                        k + 1,
                        playing[k],
                        fmt_time(into),
                        fmt_time(lens[k] as f64 / PER_SEC as f64),
                        fmt_time(now as f64 / PER_SEC as f64),
                        fmt_time(plan.end as f64 / PER_SEC as f64)
                    )
                }
            };
            ui.label(RichText::new(line).size(12.5).color(TEXT));
            if plan.over.is_some_and(|from| now > from + 10 * PER_SEC) {
                ui.horizontal(|ui| {
                    let tip = "The amber part is after the album's last track. If the tape has another album on it, that's fine: what follows is kept as extra tracks, cut at their gaps. Or stop now and record the next album on its own.";
                    ui.label(RichText::new("Past the end of the album").size(12.0).color(AMBER)).on_hover_text(tip);
                    info(ui, tip);
                });
            }
        }
        if let Some(q) = split::quiet_at_end(&env).filter(|_| recording) {
            if q >= 4.0 {
                ui.label(RichText::new(format!("Quiet for {q:.0} s. If the side has finished, turn the record or tape over: the recording carries on, and what follows counts as the next side.")).size(12.0).color(AMBER));
            }
        }
    }

    fn rec_tracks_section(&mut self, ui: &mut egui::Ui, busy: bool) {
        let Some(t) = &self.rec.take else { return };
        let env = t.env.clone();
        // The whole recording, with the cuts (drag one to move it).
        let names: Vec<String> = self.rec.rows.iter().map(|r| r.title.clone()).collect();
        if let Some((k, at)) = strip(ui, &env, &self.rec.spans, &names, env.len(), Some(busy)) {
            self.move_cut(k, at);
        }
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Shortest gap between songs").size(12.0).color(DIM));
            let mut g = self.settings.rec_gap;
            let r = ui.add_enabled(!busy, egui::Slider::new(&mut g, 0.3..=4.0).suffix(" s").max_decimals(1));
            if r.changed() {
                self.settings.rec_gap = g;
            }
            if r.drag_stopped() || r.lost_focus() {
                self.settings.save();
            }
            if ui.add_enabled(!busy, egui::Button::new("Find the tracks again")).on_hover_text("Cut again with this gap length (changes made by hand are lost)").clicked() {
                self.split_take();
            }
            ui.label(RichText::new("Drag a line on the strip to move a cut.").size(11.5).color(DIM));
        });
        // Naming by sound.
        let mut identify = false;
        ui.horizontal_wrapped(|ui| {
            let has_key = !self.settings.acoustid_key.trim().is_empty();
            if let Some((d, n)) = self.rec.identifying {
                ui.add(egui::Spinner::new().size(14.0));
                ui.label(RichText::new(format!("Listening to track {} of {n}...", d + 1)).size(12.0).color(DIM));
            } else if ui
                .add_enabled(!busy && has_key, egui::Button::new("Name the tracks by their sound"))
                .on_hover_text("Each track's sound fingerprint (a short summary, not the sound itself) and length are looked up on AcoustID, which links to MusicBrainz; the album most tracks are on is filled in")
                .on_disabled_hover_text("Needs a free AcoustID app key (next to this)")
                .clicked()
            {
                identify = true;
            }
            ui.label(RichText::new("AcoustID key").size(12.0).color(DIM));
            if ui.add(egui::TextEdit::singleline(&mut self.settings.acoustid_key).desired_width(110.0).password(true).hint_text("paste it here")).lost_focus() {
                self.settings.save();
            }
            if !has_key {
                ui.label(RichText::new("Free: sign in at acoustid.org, choose \"Register a new application\" and paste its API key here.").size(11.5).color(DIM));
            }
        });
        if identify {
            self.identify_tracks();
        }
        // The tracks.
        let mut play: Option<(usize, usize)> = None;
        let mut nudge: Option<(usize, i64)> = None;
        // Fixed columns (tick, number, title, artist, length, listen and
        // move buttons); the title and artist share what's left.
        let gap = ui.spacing().item_spacing.x;
        // (Generous: a row wider than the panel would make it grow, and the
        // next frame's rows with it.)
        let spare = (ui.available_width() - 22.0 - 24.0 - 40.0 - 186.0 - 9.0 * gap - 8.0).max(180.0);
        let (title_w, artist_w) = (spare * 0.58, spare * 0.42);
        let mut was_extra = false;
        for (i, (row, span)) in self.rec.rows.iter_mut().zip(&self.rec.spans).enumerate() {
            if span.extra && !was_extra {
                ui.label(RichText::new("After the album ended (perhaps another album on the tape):").size(12.0).color(AMBER));
            }
            was_extra = span.extra;
            let (note, col) = match span.kind {
                _ if span.extra => ("After the album: recorded once the album had ended (perhaps another album on the tape)", AMBER),
                CutKind::ByLength => ("Cut by length: there's no gap here, so listen to check it", AMBER),
                CutKind::Manual => ("Moved by hand", GREEN),
                CutKind::Start if i > 0 => ("First track of a new side", DIM),
                _ => ("", DIM),
            };
            ui.horizontal(|ui| {
                ui.add_enabled(!busy, egui::Checkbox::without_text(&mut row.on));
                let no = ui.add_sized([24.0, 20.0], egui::Label::new(RichText::new(format!("{:02}", row.track)).monospace().size(11.5).color(if note.is_empty() { DIM } else { col })));
                if !note.is_empty() {
                    no.on_hover_text(note);
                }
                ui.add_enabled_ui(!busy, |ui| {
                    ui.add_sized([title_w, 20.0], egui::TextEdit::singleline(&mut row.title).hint_text("title"));
                    ui.add_sized([artist_w, 20.0], egui::TextEdit::singleline(&mut row.artist).hint_text("artist"));
                });
                ui.add_sized([40.0, 20.0], egui::Label::new(RichText::new(fmt_time((span.end - span.start) as f64 / PER_SEC as f64)).size(12.0).color(DIM)));
                if ui.small_button("▶ start").on_hover_text("Listen to the first 6 seconds").clicked() {
                    play = Some((span.start, span.start + 6 * PER_SEC));
                }
                if ui.small_button("▶ end").on_hover_text("Listen to the last 6 seconds").clicked() {
                    play = Some((span.end.saturating_sub(6 * PER_SEC), span.end));
                }
                if i > 0 && !busy {
                    if ui.small_button("‹").on_hover_text("Start half a second earlier").clicked() {
                        nudge = Some((i, -(PER_SEC as i64) / 2));
                    }
                    if ui.small_button("›").on_hover_text("Start half a second later").clicked() {
                        nudge = Some((i, PER_SEC as i64 / 2));
                    }
                }
            });
            if span.kind == CutKind::ByLength {
                ui.label(RichText::new(format!("      {note}")).size(11.0).color(AMBER));
            }
        }
        if let Some((from, to)) = play {
            self.play_snippet(from, to);
        }
        if let Some((i, d)) = nudge {
            let at = (self.rec.spans[i].start as i64 + d).max(0) as usize;
            self.move_cut(i, at);
        }
        if self.rec.snippet.is_some() && ui.small_button("Stop listening").clicked() {
            self.stop_snippet();
        }
    }

    fn rec_save_section(&mut self, ui: &mut egui::Ui, busy: bool) {
        let mut changed = false;
        egui::Grid::new("rec-save").num_columns(2).spacing([8.0, 5.0]).show(ui, |ui| {
            ui.label(RichText::new("Clean up").color(DIM));
            ui.horizontal(|ui| {
                ui.add_enabled_ui(!busy, |ui| {
                    changed |= ui.checkbox(&mut self.settings.rec_clicks, "Remove clicks").on_hover_text("Smooths over a record's clicks and pops (very short spikes); the music itself isn't touched").changed();
                    ui.add_space(8.0);
                    ui.label(RichText::new("Hum").color(DIM));
                    for (v, l, tip) in [(0u8, "Keep", "Leave the sound as it is"), (50, "50 Hz", "Remove mains hum (UK, Europe, Australia, most of Asia)"), (60, "60 Hz", "Remove mains hum (North America)")] {
                        changed |= ui.radio_value(&mut self.settings.rec_hum, v, l).on_hover_text(tip).changed();
                    }
                });
            });
            ui.end_row();
            ui.label(RichText::new("Format").color(DIM));
            ui.horizontal(|ui| {
                ui.add_enabled_ui(!busy, |ui| {
                    changed |= ui.radio_value(&mut self.settings.rip_format, 0, "FLAC").on_hover_text("Lossless and about half the size, with titles and cover inside the file").changed();
                    changed |= ui.radio_value(&mut self.settings.rip_format, 1, "WAV").on_hover_text("Uncompressed: larger files, titles only in the file names").changed();
                });
            });
            ui.end_row();
            ui.label(RichText::new("Save in").color(DIM));
            ui.horizontal(|ui| {
                let root = self.settings.rip_root();
                ui.label(RichText::new(root.display().to_string()).color(TEXT));
                if ui.add_enabled(!busy, egui::Button::new("Change...").small()).clicked() {
                    if let Some(dir) = rfd::FileDialog::new().set_title("Where should recordings go?").set_directory(&root).pick_folder() {
                        self.settings.rip_folder = Some(dir);
                        changed = true;
                    }
                }
            });
            ui.end_row();
            ui.label(RichText::new("File names").color(DIM));
            ui.horizontal(|ui| {
                changed |= ui.add_enabled(!busy, egui::TextEdit::singleline(&mut self.settings.rip_pattern).desired_width(300.0)).changed();
                ui.label(RichText::new("?").color(ACCENT))
                    .on_hover_text("The same names as ripped CDs. Use / for folders. You can use:\n{albumartist}  {artist}  {album}  {title}\n{tracknumber}  {year}  {discnumber}");
            });
            ui.end_row();
            let ext = if self.settings.rip_format == 0 { "flac" } else { "wav" };
            let root = self.settings.rip_root();
            if let Some(row) = self.rec.rows.iter().find(|r| r.on) {
                let first = rip_path(&root, &self.settings.rip_pattern, &self.rec_fields(row), ext);
                ui.label("");
                ui.label(RichText::new(format!("e.g. {}", first.strip_prefix(&root).unwrap_or(&first).display())).size(12.0).color(DIM));
                ui.end_row();
            }
        });
        if changed {
            self.settings.save();
        }
        if self.rec.album.trim().is_empty() {
            ui.horizontal(|ui| {
                let tip = "Find the album above, or name the tracks by their sound, or the tracks go in an \"Unknown\" folder.";
                ui.label(RichText::new("No album name yet").size(12.0).color(AMBER)).on_hover_text(tip);
                info(ui, tip);
            });
        }
        ui.add_space(4.0);
        let mut save = false;
        ui.horizontal(|ui| {
            if let Some(s) = &self.rec.saving {
                let f = (s.done as f32 + s.frac) / s.n.max(1) as f32;
                ui.add(egui::ProgressBar::new(f).desired_width(320.0).text(format!("Saving {} of {}", (s.done + 1).min(s.n), s.n)).fill(ACCENT_DIM));
                if ui.button("Stop").clicked() {
                    s.cancel.store(true, Ordering::Relaxed);
                }
                return;
            }
            let any = self.rec.rows.iter().any(|r| r.on);
            if ui.add_enabled(any && !busy, egui::Button::new(RichText::new("Save to My Music").strong()).fill(ACCENT_DIM)).clicked() {
                save = true;
            }
        });
        if save {
            self.save_take();
        }
    }
}

/// Where the album's tracks sit on a recording in progress (in blocks).
struct Plan {
    /// Each album track's start: where it was found, or, for those still
    /// to come, where the lengths before it put it.
    starts: Vec<usize>,
    /// How many of the album's tracks have started.
    found: usize,
    /// Where the album is expected to end.
    end: usize,
    /// Where the music after the album began, once it has gone past it.
    over: Option<usize>,
}

/// Lay the album out along the recording so far: the tracks already
/// playing are pinned where they were found, the rest follow by their
/// lengths (and move along when a track runs long or the record is being
/// turned over).
fn plan_layout(env: &[f32], spans: &[Span], lens: &[usize]) -> Plan {
    let now = env.len();
    let album: Vec<&Span> = spans.iter().filter(|s| !s.extra).collect();
    let found = album.len().min(lens.len());
    let mut starts: Vec<usize> = Vec::with_capacity(lens.len());
    for k in 0..lens.len() {
        let at = if k < found {
            album[k].start
        } else if k == 0 {
            // Before the first track is found: from where the music began
            // (clearly above the hiss for half a second), else from now.
            let floor = env.iter().copied().filter(|d| *d > -90.0).fold(-90.0f32, |a, d| if a <= -90.0 { d } else { a.min(d) });
            let loud = |d: &f32| *d > floor + 15.0 && *d > -50.0;
            env.windows(PER_SEC / 2).position(|w| w.iter().all(loud)).unwrap_or(now)
        } else {
            let after = starts[k - 1] + lens[k - 1];
            if k == found { after.max(now) } else { after }
        };
        starts.push(at);
    }
    let end = starts.last().zip(lens.last()).map(|(s, l)| s + l).unwrap_or(now);
    let over = spans.iter().find(|s| s.extra).map(|s| s.start).or_else(|| (found == lens.len() && now > end + 15 * PER_SEC).then_some(end));
    Plan { starts, found, end, over }
}

/// While recording an album that's known: the whole album laid out as
/// blocks, one per track, which fill in as the sound comes in, like a
/// progress bar. Anything past the album's end is shown in amber.
fn album_strip(ui: &mut egui::Ui, env: &[f32], spans: &[Span], plan: &Plan, lens: &[usize], titles: &[String]) {
    let w = ui.available_width().clamp(200.0, 900.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 78.0), Sense::hover());
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 4.0, ROW_ALT);
    let now = env.len();
    let total = ((plan.end.max(now) as f32 * 1.02) as usize + 5 * PER_SEC).max(1);
    let x_of = |b: usize| rect.left() + rect.width() * b as f32 / total as f32;
    let x_now = x_of(now);
    let blue = |a: u8| Color32::from_rgba_unmultiplied(0x39, 0xb5, 0xe0, a);
    let block = |k: usize| Rect::from_min_max(Pos2::new(x_of(plan.starts[k]), rect.top() + 2.0), Pos2::new(x_of(plan.starts[k] + lens[k]), rect.bottom() - 2.0));
    let over = plan.over.filter(|from| now > *from);
    // The track under the mouse (its full name is shown, as the block is
    // often too narrow for it).
    let hover_x = resp.hover_pos().map(|p| p.x);
    let in_over = hover_x.is_some_and(|x| over.is_some_and(|from| x >= x_of(from) && x <= x_now));
    let hovered = hover_x.filter(|_| !in_over).and_then(|x| (0..lens.len()).find(|k| {
        let r = block(*k);
        x >= r.left() && x <= r.right()
    }));
    // The album's tracks: an outline for each, filled as far as it's played.
    for k in 0..lens.len() {
        let r = block(k);
        p.rect_filled(r, 2.0, blue(if k % 2 == 0 { 8 } else { 16 }));
        if x_now > r.left() {
            let played = Rect::from_min_max(r.min, Pos2::new(r.right().min(x_now), r.bottom()));
            p.rect_filled(played, 2.0, blue(if k % 2 == 0 { 38 } else { 58 }));
        }
        let edge = if hovered == Some(k) { Stroke::new(1.5, ACCENT) } else { Stroke::new(1.0, blue(90)) };
        p.rect_stroke(r, 2.0, edge, egui::StrokeKind::Inside);
        let col = if k < plan.found { TEXT } else { DIM };
        p.with_clip_rect(r.shrink(2.0)).text(Pos2::new(r.left() + 4.0, r.top() + 3.0), Align2::LEFT_TOP, format!("{} {}", k + 1, titles[k]), FontId::proportional(10.5), col);
    }
    // Past the end of the album.
    if let Some(from) = over {
        let r = Rect::from_min_max(Pos2::new(x_of(from), rect.top() + 2.0), Pos2::new(x_now, rect.bottom() - 2.0));
        p.rect_filled(r, 2.0, Color32::from_rgba_unmultiplied(0xe0, 0xa0, 0x30, 40));
        p.with_clip_rect(r.shrink(2.0)).text(Pos2::new(r.left() + 4.0, r.top() + 3.0), Align2::LEFT_TOP, "Beyond the album", FontId::proportional(10.5), AMBER);
    }
    // The sound so far.
    let cols = rect.width().max(1.0) as usize;
    let mid = rect.center().y + 8.0;
    for c in 0..cols {
        let a = c * total / cols;
        if a >= now {
            break;
        }
        let b = ((c + 1) * total / cols).max(a + 1).min(now);
        let db = env[a..b].iter().copied().fold(-100.0f32, f32::max);
        let h = ((db + 60.0) / 60.0).clamp(0.0, 1.0) * (rect.height() - 24.0);
        let x = rect.left() + c as f32 + 0.5;
        let col = if over.is_some_and(|from| a >= from) { AMBER } else { ACCENT };
        p.line_segment([Pos2::new(x, mid - h / 2.0), Pos2::new(x, mid + h / 2.0)], Stroke::new(1.0, col));
    }
    // Where tracks were found to change.
    for s in spans.iter().skip(1) {
        let x = x_of(s.start);
        let col = match s.kind {
            CutKind::ByLength => AMBER,
            CutKind::Start => DIM,
            _ => TEXT,
        };
        p.line_segment([Pos2::new(x, rect.top() + 16.0), Pos2::new(x, rect.bottom() - 2.0)], Stroke::new(1.5, col));
    }
    // The album's end, and where the recording has got to.
    let xe = x_of(plan.end);
    p.line_segment([Pos2::new(xe, rect.top()), Pos2::new(xe, rect.bottom())], Stroke::new(1.0, DIM));
    if over.is_none() && xe - x_now > 60.0 {
        p.text(Pos2::new(xe - 4.0, rect.bottom() - 3.0), Align2::RIGHT_BOTTOM, format!("ends {}", fmt_time(plan.end as f64 / PER_SEC as f64)), FontId::proportional(9.5), DIM);
    }
    p.line_segment([Pos2::new(x_now, rect.top()), Pos2::new(x_now, rect.bottom())], Stroke::new(2.0, RED));
    if in_over {
        let n = spans.iter().filter(|s| s.extra).count();
        let text = if n > 0 {
            format!("Beyond the album: {n} extra track{} so far, kept as Track N", if n == 1 { "" } else { "s" })
        } else {
            "Beyond the album: the recording has gone past the album's end".to_string()
        };
        resp.on_hover_text_at_pointer(text);
    } else if let Some(k) = hovered {
        let len = fmt_time(lens[k] as f64 / PER_SEC as f64);
        let state = if k + 1 < plan.found {
            "recorded".to_string()
        } else if k + 1 == plan.found {
            format!("recording now, {} in", fmt_time(now.saturating_sub(plan.starts[k]) as f64 / PER_SEC as f64))
        } else {
            format!("still to come, in about {}", fmt_time(plan.starts[k].saturating_sub(now) as f64 / PER_SEC as f64))
        };
        resp.on_hover_text_at_pointer(format!("{}. {}\n{len} · {state}", k + 1, titles[k]));
    }
}

/// The loudness of a recording as a strip, each track shaded and the cuts
/// marked. `total` blocks fill the width. With `edit` (Some(busy)) a cut
/// can be dragged: returns (the track whose start moved, the new place).
fn strip(ui: &mut egui::Ui, env: &[f32], spans: &[Span], names: &[String], total: usize, edit: Option<bool>) -> Option<(usize, usize)> {
    let w = ui.available_width().clamp(200.0, 900.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 64.0), Sense::hover());
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 4.0, ROW_ALT);
    let total = total.max(1);
    let x_of = |b: usize| rect.left() + rect.width() * b as f32 / total as f32;
    // The track under the mouse: its name and length are shown.
    let hovered = resp.hover_pos().and_then(|pos| spans.iter().position(|s| pos.x >= x_of(s.start) && pos.x <= x_of(s.end)));
    for (i, s) in spans.iter().enumerate() {
        let r = Rect::from_min_max(Pos2::new(x_of(s.start), rect.top()), Pos2::new(x_of(s.end), rect.bottom()));
        let shade = if hovered == Some(i) { 60 } else if i % 2 == 0 { 18 } else { 36 };
        let fill = if s.extra { Color32::from_rgba_unmultiplied(0xe0, 0xa0, 0x30, shade + 6) } else { Color32::from_rgba_unmultiplied(0x39, 0xb5, 0xe0, shade) };
        p.rect_filled(r, 0.0, fill);
        p.text(Pos2::new(r.left() + 3.0, r.top() + 2.0), Align2::LEFT_TOP, format!("{}", i + 1), FontId::proportional(10.0), DIM);
    }
    let cols = rect.width().max(1.0) as usize;
    let mid = rect.center().y + 6.0;
    for c in 0..cols {
        let a = c * total / cols;
        if a >= env.len() {
            break;
        }
        let b = ((c + 1) * total / cols).max(a + 1).min(env.len());
        let db = env[a..b].iter().copied().fold(-100.0f32, f32::max);
        let h = ((db + 60.0) / 60.0).clamp(0.0, 1.0) * (rect.height() - 16.0);
        let x = rect.left() + c as f32 + 0.5;
        p.line_segment([Pos2::new(x, mid - h / 2.0), Pos2::new(x, mid + h / 2.0)], Stroke::new(1.0, ACCENT));
    }
    let mut moved = None;
    for (k, s) in spans.iter().enumerate().skip(1) {
        let x = x_of(s.start);
        let col = match s.kind {
            CutKind::ByLength => AMBER,
            CutKind::Manual => GREEN,
            CutKind::Start => DIM,
            CutKind::Gap => TEXT,
        };
        p.line_segment([Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom())], Stroke::new(1.5, col));
        if edit != Some(false) {
            continue;
        }
        let hit = Rect::from_center_size(Pos2::new(x, rect.center().y), Vec2::new(10.0, rect.height()));
        let r = ui.interact(hit, ui.scope_id().with(("rec-cut", k)), Sense::drag()).on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
        if r.dragged() {
            if let Some(pos) = r.interact_pointer_pos() {
                moved = Some((k, (((pos.x - rect.left()) / rect.width()).clamp(0.0, 1.0) * total as f32) as usize));
            }
        }
    }
    if let Some(i) = hovered {
        let s = &spans[i];
        let name = names.get(i).map(|n| n.trim()).filter(|n| !n.is_empty()).map(str::to_string).unwrap_or_else(|| format!("Track {}", i + 1));
        let mut text = format!("{}. {name}\n{}", i + 1, fmt_time((s.end - s.start) as f64 / PER_SEC as f64));
        if s.extra {
            text.push_str(" · after the album");
        }
        resp.on_hover_text_at_pointer(text);
    }
    moved
}
