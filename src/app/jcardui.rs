//! "J-card & disc label...": a printable insert for the MiniDisc case and
//! stick-on labels for the disc, made from the disc in the recorder, and the
//! print sheets that put several on a page. (The disc label's own pages are
//! in `labelui`.)

use std::collections::HashMap;

use super::*;
use crate::jcard::font::{self as jfont, Fonts};
use crate::jcard::label::DiscLabel;
use crate::jcard::layout::{self, Fill, Group, Prim};
use crate::jcard::sheet::{self, Entry, Paper, Sheet};
use crate::jcard::{self, Card, CoverFit, DiscFacts, Style, TrackFacts, HEIGHT};

/// News from looking for a cover.
enum CoverNews {
    Found(Vec<u8>, String),
    NotFound(String),
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Part {
    #[default]
    Front,
    Spine,
    Tracks,
    Look,
}

/// What the editor is making.
#[derive(Clone, Copy, Default, PartialEq)]
pub(super) enum Mode {
    #[default]
    Card,
    Label,
}

/// The disc label's pages.
#[derive(Clone, Copy, Default, PartialEq)]
pub(super) enum LPart {
    #[default]
    Picture,
    Sizes,
    Colours,
}

#[derive(Default)]
pub(super) struct JCardUi {
    pub(super) open: bool,
    pub(super) mode: Mode,
    pub(super) card: Card,
    /// The disc label's own settings (its names, picture and colours are the card's).
    pub(super) label: DiscLabel,
    pub(super) lpart: LPart,
    /// Where the design is saved (the disc's title and track count).
    key: String,
    /// What the disc says, to start again from.
    facts: DiscFacts,
    /// The card as it was last laid out, and its shapes.
    laid: Option<(Card, Vec<Prim>)>,
    fonts: HashMap<String, Arc<Fonts>>,
    choices: Vec<&'static str>,
    /// Pictures shown in the preview: a texture and the picture's size.
    pub(super) pictures: HashMap<PathBuf, Option<(egui::TextureHandle, u32, u32)>>,
    /// How much bigger egui draws each typeface than it measures (so the
    /// preview matches the print).
    pub(super) calib: HashMap<(String, bool), f32>,
    looking: Option<Receiver<CoverNews>>,
    pub(super) note: Option<(Color32, String)>,
    part: Part,
    copies: u32,
    /// Colours chosen by hand: a cover found later doesn't change them.
    own_colours: bool,
    pub(super) sheet: Option<Sheet>,
    /// The disc labels waiting to print (on sticker paper, so apart from the cards).
    pub(super) label_sheet: Option<Sheet>,
    /// The print sheet window shows the disc labels (else the J-cards).
    pub(super) sheet_labels: bool,
    pub(super) sheet_open: bool,
    page: usize,
    sheet_note: Option<(Color32, String)>,
    /// For screenshots: open the card once the demo disc has been read.
    pub(super) preview_pending: Option<String>,
}

impl JCardUi {
    fn fonts_for(&mut self, name: &str) -> Arc<Fonts> {
        if let Some(f) = self.fonts.get(name) {
            return f.clone();
        }
        let f = jfont::load(name);
        self.fonts.insert(name.to_string(), f.clone());
        f
    }

    /// The print sheet being shown: the disc labels' or the J-cards'.
    fn sheet(&mut self) -> &mut Sheet {
        self.sheet_for(self.sheet_labels)
    }

    /// The disc labels' print sheet, or the J-cards'.
    fn sheet_for(&mut self, labels: bool) -> &mut Sheet {
        let slot = if labels { &mut self.label_sheet } else { &mut self.sheet };
        slot.get_or_insert_with(|| Sheet::load(labels))
    }

    /// The fonts for the card's typeface.
    pub(super) fn card_fonts(&mut self) -> Arc<Fonts> {
        let name = self.card.font.clone();
        self.fonts_for(&name)
    }

    /// Every typeface the sheet's cards use (and the default one), loaded,
    /// as a lookup for laying out its pages.
    fn fonts_lookup(&mut self, s: &Sheet) -> impl Fn(&str) -> Arc<Fonts> + use<> {
        let mut names: Vec<String> = s.entries.iter().map(|e| e.card.font.clone()).collect();
        names.push(String::new());
        let map: HashMap<String, Arc<Fonts>> = names.into_iter().map(|n| (n.clone(), self.fonts_for(&n))).collect();
        move |f: &str| map.get(f).cloned().unwrap_or_else(|| jfont::load(f))
    }
}

/// The families the preview draws a typeface with.
fn families(f: &Fonts) -> (egui::FontFamily, egui::FontFamily) {
    (egui::FontFamily::Name(format!("jcard:{}:r", f.name).into()), egui::FontFamily::Name(format!("jcard:{}:b", f.name).into()))
}

/// Make a typeface drawable in the preview. False until it's ready (the
/// frame after it's added).
fn ensure_family(ctx: &egui::Context, f: &Fonts) -> bool {
    let (r, b) = families(f);
    let ready = ctx.fonts(|v| v.definitions().families.contains_key(&r) && v.definitions().families.contains_key(&b));
    if !ready {
        for (fam, face) in [(r, &f.regular), (b, &f.bold)] {
            let name = match &fam {
                egui::FontFamily::Name(n) => n.to_string(),
                _ => continue,
            };
            ctx.add_font(egui::epaint::text::FontInsert {
                name,
                data: egui::FontData::from_owned(face.bytes.to_vec()),
                families: vec![egui::epaint::text::InsertFontFamily { family: fam, priority: egui::epaint::text::FontPriority::Highest }],
            });
        }
        ctx.request_repaint();
    }
    ready
}

/// A picture as made up for the screenshot preview (a disc on a gradient).
fn preview_cover() -> Vec<u8> {
    let s = 400u32;
    let img = image::RgbImage::from_fn(s, s, |x, y| {
        let (fx, fy) = (x as f32 / s as f32, y as f32 / s as f32);
        let d = ((fx - 0.5).powi(2) + (fy - 0.55).powi(2)).sqrt();
        if d < 0.07 {
            image::Rgb([0x39, 0xb5, 0xe0])
        } else if d < 0.33 {
            let ring = ((d * 90.0).sin() * 12.0) as i32;
            image::Rgb([(0x1a + ring).clamp(0, 255) as u8, (0x1d + ring).clamp(0, 255) as u8, (0x24 + ring).clamp(0, 255) as u8])
        } else {
            image::Rgb([(0xd0 as f32 * (1.0 - fy) + 0x60 as f32 * fy) as u8, (0x58 as f32 * (1.0 - fy) + 0x20 as f32 * fy) as u8, (0x30 as f32 * (1.0 - fx * 0.5)) as u8])
        }
    });
    let mut out = Vec::new();
    let _ = image::DynamicImage::ImageRgb8(img).write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png);
    out
}

impl App {
    /// What the disc on the tab on screen says about itself.
    fn disc_facts(&self) -> Option<DiscFacts> {
        let mut modes: Vec<String> = Vec::new();
        let mut add_mode = |m: String| {
            if !m.is_empty() && !modes.contains(&m) {
                modes.push(m);
            }
        };
        if let Some(h) = &self.dev.himd {
            let tracks = h
                .tracks
                .iter()
                .map(|t| {
                    add_mode(t.format());
                    TrackFacts { title: t.title.clone(), artist: t.artist.clone(), album: t.album.clone(), secs: t.secs }
                })
                .collect();
            return Some(DiscFacts { title: h.title.clone(), tracks, groups: Vec::new(), modes });
        }
        let d = self.dev.disc.as_ref()?;
        let tracks = d
            .tracks
            .iter()
            .map(|t| {
                add_mode(t.mode.to_string());
                TrackFacts { title: t.title.clone(), secs: t.secs, ..Default::default() }
            })
            .collect();
        let groups = d.groups.iter().map(|g| (g.title.clone(), g.tracks.iter().map(|t| *t as usize).collect())).collect();
        Some(DiscFacts { title: d.title.clone(), tracks, groups, modes })
    }

    /// The "J-card & disc label..." button on the recorder's tab.
    pub(super) fn jcard_button(&mut self, ui: &mut egui::Ui, has_tracks: bool) {
        if ui
            .add_enabled(has_tracks, egui::Button::new("J-card & disc label..."))
            .on_hover_text("Make a printed insert for this disc's case (the cover, the spine and the track list) and stick-on labels for the disc itself, filled in from the disc")
            .on_disabled_hover_text("The disc has no tracks yet")
            .clicked()
        {
            self.open_jcard();
        }
    }

    /// Open the card for the disc on screen: as it was left, or filled in
    /// from the disc (and its cover looked for).
    pub(super) fn open_jcard(&mut self) {
        let Some(facts) = self.disc_facts() else { return };
        let key = Card::key(&facts.title, facts.tracks.len());
        let j = &mut self.jcard;
        if j.choices.is_empty() {
            j.choices = jfont::choices();
        }
        j.note = None;
        j.laid = None;
        j.copies = j.copies.max(1);
        let saved = if self.shot.is_some() { None } else { jcard::saved_design(&key) };
        let fresh = saved.is_none();
        j.card = saved.unwrap_or_else(|| {
            let mut c = jcard::from_disc(&facts);
            c.font = j.choices.first().map(|s| s.to_string()).unwrap_or_default();
            c
        });
        j.own_colours = !fresh;
        j.label = if self.shot.is_some() { None } else { jcard::saved_label(&key) }.unwrap_or_default();
        j.key = key;
        j.facts = facts;
        j.open = true;
        if self.shot.is_some() {
            // For screenshots: a made-up cover, kept out of the settings folder.
            let p = std::env::temp_dir().join("DiscHarbor").join("jcard-preview.png");
            let _ = std::fs::create_dir_all(p.parent().unwrap_or(&p));
            if std::fs::write(&p, preview_cover()).is_ok() {
                self.set_jcard_cover(p, None);
            }
        } else if fresh || self.jcard.card.cover.as_ref().is_none_or(|p| !p.is_file()) {
            self.look_for_cover();
        }
    }

    /// Use a picture as the cover, taking the card's colours from it (unless
    /// they were chosen by hand).
    fn set_jcard_cover(&mut self, path: PathBuf, from: Option<String>) {
        let j = &mut self.jcard;
        if !j.own_colours {
            if let Ok(img) = image::open(&path) {
                let small = img.thumbnail(64, 64).to_rgb8();
                j.card.colours_from(jcard::average_colour(&small));
            }
        }
        j.card.cover = Some(path);
        j.card.show_cover = true;
        if let Some(from) = from {
            j.note = Some((GREEN, format!("Cover found {from}.")));
        }
    }

    /// Look for the album's cover: in your music first, then (when the
    /// artist is known) on MusicBrainz and the Cover Art Archive.
    fn look_for_cover(&mut self) {
        let (album, artist) = (self.jcard.card.title.trim().to_string(), self.jcard.card.artist.trim().to_string());
        if album.is_empty() {
            self.jcard.note = Some((DIM, "Type the album's name to look for its cover, or choose a picture.".into()));
            return;
        }
        let norm = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase();
        let (na, nr) = (norm(&album), norm(&artist));
        let local: Vec<PathBuf> = self
            .library
            .iter()
            .filter(|t| norm(&t.album) == na && (nr.is_empty() || norm(&t.artist) == nr || norm(&t.album_artist) == nr))
            .filter_map(|t| t.path.clone())
            .take(4)
            .collect();
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let news = (|| {
                for p in &local {
                    if let Some(bytes) = crate::covers::cover_source(p).and_then(|s| crate::covers::read_source(&s)) {
                        return CoverNews::Found(bytes, "in your music".into());
                    }
                }
                if nr.is_empty() {
                    return CoverNews::NotFound("No cover for this album in your music. Add the artist to look it up online, or choose a picture.".into());
                }
                let fits = |t: &str| {
                    let t = norm(t);
                    t == na || t.starts_with(&na) || na.starts_with(&t) && !t.is_empty()
                };
                let same = |a: &str| norm(a) == nr;
                match crate::lookup::cover_for_album(&album, &artist, &fits, &same, &|_| {}) {
                    Ok(Some(m)) => match crate::lookup::group_cover(&m.group_id, 500) {
                        Some(b) => CoverNews::Found(b, format!("on the Cover Art Archive ({} by {})", m.title, m.artist)),
                        None => CoverNews::NotFound("The cover couldn't be downloaded. Try again, or choose a picture.".into()),
                    },
                    Ok(None) => CoverNews::NotFound(format!("No cover found for \"{album}\" by {artist}. Check the names, or choose a picture.")),
                    Err(e) => CoverNews::NotFound(e),
                }
            })();
            let _ = tx.send(news);
            ctx.request_repaint();
        });
        self.jcard.looking = Some(rx);
        self.jcard.note = Some((DIM, "Looking for the cover...".into()));
    }

    fn poll_jcard(&mut self) {
        let Some(rx) = &self.jcard.looking else { return };
        let Ok(news) = rx.try_recv() else { return };
        self.jcard.looking = None;
        match news {
            CoverNews::Found(bytes, from) => match jcard::keep_cover(&bytes) {
                Some(p) => self.set_jcard_cover(p, Some(from)),
                None => self.jcard.note = Some((AMBER, "The cover found isn't a picture Disc Harbor can use.".into())),
            },
            CoverNews::NotFound(why) => self.jcard.note = Some((DIM, why)),
        }
    }

    /// The card editor and the print sheet.
    pub(super) fn jcard_window(&mut self, ctx: &egui::Context) {
        if let Some(what) = self.jcard.preview_pending.clone() {
            if self.disc_facts().is_some_and(|f| !f.tracks.is_empty()) {
                self.jcard.preview_pending = None;
                self.open_jcard();
                if what == "sheet" {
                    let card = self.jcard.card.clone();
                    let mut other = card.clone();
                    other.style = Style::Standard;
                    let s = self.jcard.sheet.get_or_insert_with(Sheet::default);
                    s.entries = vec![Entry::card(card, 2), Entry::card(other, 3)];
                    self.jcard.sheet_open = true;
                } else if what == "tracks" {
                    self.jcard.part = Part::Tracks;
                } else if what.starts_with("label") {
                    self.jcard.mode = Mode::Label;
                    if what == "label-sizes" {
                        self.jcard.lpart = LPart::Sizes;
                    } else if what == "label-sheet" {
                        let card = self.jcard.card.clone();
                        let label = self.jcard.label.clone();
                        let s = self.jcard.label_sheet.get_or_insert_with(|| Sheet { labels: true, ..Default::default() });
                        s.entries = vec![Entry { card, copies: 5, label: Some(label) }];
                        self.jcard.sheet_labels = true;
                        self.jcard.sheet_open = true;
                    }
                }
            }
        }
        self.poll_jcard();
        if self.jcard.open {
            self.jcard_editor(ctx);
        }
        if self.jcard.sheet_open {
            self.jcard_sheet(ctx);
        }
    }

    fn jcard_editor(&mut self, ctx: &egui::Context) {
        let mut open = true;
        let room = ctx.content_rect().size();
        egui::Window::new("J-card and disc label")
            .id(egui::Id::unique("jcard-editor"))
            .open(&mut open)
            .collapsible(false)
            .default_size([room.x.min(1180.0) - 40.0, room.y.min(720.0) - 70.0])
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                // What to make: the case insert or the disc's own labels.
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Make").strong());
                    let j = &mut self.jcard;
                    let modes = [
                        (Mode::Card, "J-card", "The printed insert for the case: cover, spine and track list"),
                        (Mode::Label, "Disc label", "Stick-on labels for the disc: the main label and two small ones for the shutter and the recess beside it"),
                    ];
                    for (m, name, about) in modes {
                        if ui.selectable_label(j.mode == m, RichText::new(name).size(15.0).strong()).on_hover_text(about).clicked() && j.mode != m {
                            j.mode = m;
                            j.note = None;
                            j.sheet_labels = m == Mode::Label;
                        }
                    }
                    ui.label(RichText::new("Both use the same album, artist, picture and colours.").size(11.5).color(DIM));
                });
                ui.add_space(2.0);
                let h = ui.available_height().max(400.0);
                let label = self.jcard.mode == Mode::Label;
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(390.0);
                        ui.horizontal(|ui| {
                            if label {
                                for (p, name) in [(LPart::Picture, "Picture and names"), (LPart::Sizes, "Sizes"), (LPart::Colours, "Colours")] {
                                    if ui.selectable_label(self.jcard.lpart == p, name).clicked() {
                                        self.jcard.lpart = p;
                                    }
                                }
                            } else {
                                for (p, name) in [(Part::Front, "Front"), (Part::Spine, "Spine and tab"), (Part::Tracks, "Track list"), (Part::Look, "Style and colours")] {
                                    if ui.selectable_label(self.jcard.part == p, name).clicked() {
                                        self.jcard.part = p;
                                    }
                                }
                            }
                        });
                        ui.separator();
                        egui::ScrollArea::vertical().id_salt("jcard-controls").max_height(h - 40.0).show(ui, |ui| {
                            ui.set_width(380.0);
                            if label {
                                match self.jcard.lpart {
                                    LPart::Picture => self.label_picture(ui),
                                    LPart::Sizes => self.label_sizes(ui),
                                    LPart::Colours => self.jcard_colours(ui),
                                }
                            } else {
                                match self.jcard.part {
                                    Part::Front => self.jcard_front(ui),
                                    Part::Spine => self.jcard_spine(ui),
                                    Part::Tracks => self.jcard_tracks(ui),
                                    Part::Look => self.jcard_look(ui),
                                }
                            }
                        });
                    });
                    ui.separator();
                    ui.vertical(|ui| {
                        if label {
                            self.label_preview(ui, h - 110.0);
                        } else {
                            self.jcard_preview(ui, h - 110.0);
                        }
                        ui.add_space(8.0);
                        self.jcard_actions(ui);
                    });
                });
            });
        if !open {
            self.jcard.open = false;
            self.save_jcard_design();
        }
    }

    /// Keep the card and label for this disc (not when taking screenshots).
    fn save_jcard_design(&self) {
        if self.shot.is_none() {
            jcard::save_design(&self.jcard.key, &self.jcard.card, &self.jcard.label);
        }
    }

    fn jcard_front(&mut self, ui: &mut egui::Ui) {
        let c = &mut self.jcard.card;
        ui.checkbox(&mut c.show_cover, RichText::new("Cover picture").strong());
        self.jcard_picture_row(ui);
        let c = &mut self.jcard.card;
        ui.add_enabled_ui(c.show_cover, |ui| {
            ui.horizontal(|ui| {
                ui.radio_value(&mut c.cover_fit, CoverFit::Square, "Square, names below");
                ui.radio_value(&mut c.cover_fit, CoverFit::Fill, "Fill the front");
            });
        });
        ui.add_space(8.0);
        ui.checkbox(&mut c.front_text, RichText::new("Album and artist on the front").strong());
        self.jcard_names(ui);
        let c = &mut self.jcard.card;
        if !c.style.has_folds() {
            ui.add_space(8.0);
            ui.checkbox(&mut c.front_tracks, "Show the track list on the front instead")
                .on_hover_text("This style has no fold-out panel, so the track list can go on the front in place of the picture");
        }
        ui.add_space(8.0);
        ui.label(RichText::new("The spine and track list have their own pages above. Everything can be changed; the card is saved for this disc.").size(11.5).color(DIM));
    }

    /// The album and artist boxes (shared by the card and the label).
    pub(super) fn jcard_names(&mut self, ui: &mut egui::Ui) {
        let c = &mut self.jcard.card;
        egui::Grid::new("jcard-names").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
            ui.label("Album");
            ui.add(egui::TextEdit::singleline(&mut c.title).desired_width(290.0));
            ui.end_row();
            ui.label("Artist");
            ui.add(egui::TextEdit::singleline(&mut c.artist).desired_width(290.0).hint_text("(none: a mix of artists)"));
            ui.end_row();
        });
    }

    /// The picture, with buttons to choose it, find it or remove it.
    pub(super) fn jcard_picture_row(&mut self, ui: &mut egui::Ui) {
        let looking = self.jcard.looking.is_some();
        let cover = self.jcard.card.cover.clone().filter(|p| p.is_file());
        ui.horizontal(|ui| {
            if let Some(p) = &cover {
                if let Some((tex, _, _)) = picture(&mut self.jcard.pictures, ui.ctx(), p) {
                    ui.add(egui::Image::new((tex.id(), Vec2::splat(64.0))));
                }
            } else {
                ui.label(RichText::new("No picture yet.").color(DIM));
            }
            ui.vertical(|ui| {
                if ui.button("Choose picture...").on_hover_text("A JPEG or PNG from this computer").clicked() {
                    if let Some(f) = rfd::FileDialog::new().set_title("Choose the cover picture").add_filter("Pictures", &["jpg", "jpeg", "png"]).pick_file() {
                        match std::fs::read(&f).ok().and_then(|b| jcard::keep_cover(&b)) {
                            Some(p) => {
                                self.set_jcard_cover(p, None);
                                self.jcard.note = None;
                            }
                            None => self.jcard.note = Some((AMBER, "That file isn't a JPEG or PNG picture.".into())),
                        }
                    }
                }
                if ui
                    .add_enabled(!looking, egui::Button::new("Find the cover"))
                    .on_hover_text("Look in your music for the album's cover, then on MusicBrainz and the Cover Art Archive (only the album and artist are sent)")
                    .clicked()
                {
                    self.look_for_cover();
                }
                if cover.is_some() && ui.small_button("Remove the picture").clicked() {
                    self.jcard.card.cover = None;
                }
            });
        });
    }

    fn jcard_spine(&mut self, ui: &mut egui::Ui) {
        let c = &mut self.jcard.card;
        if !c.style.has_spine() {
            ui.label(RichText::new("This style is the front on its own, with no spine or tab. Choose another in \"Style and colours\".").color(DIM));
            return;
        }
        ui.checkbox(&mut c.spine, RichText::new("Spine").strong());
        ui.label(RichText::new("The narrow edge that shows when the case is on a shelf.").size(11.5).color(DIM));
        ui.add_enabled_ui(c.spine, |ui| {
            ui.add(egui::TextEdit::singleline(&mut c.spine_text).desired_width(360.0));
            ui.horizontal(|ui| {
                if ui.small_button("Use the album and artist").clicked() {
                    c.spine_text = match (c.artist.trim().is_empty(), c.title.trim().is_empty()) {
                        (false, false) => format!("{} - {}", c.artist.trim(), c.title.trim()),
                        (false, true) => c.artist.trim().to_string(),
                        _ => c.title.trim().to_string(),
                    };
                }
                if ui.small_button("CAPITALS").clicked() {
                    c.spine_text = c.spine_text.to_uppercase();
                }
            });
        });
        ui.horizontal(|ui| {
            ui.label("Spine and tab read");
            ui.radio_value(&mut c.spine_down, true, "top to bottom");
            ui.radio_value(&mut c.spine_down, false, "bottom to top");
        });
        ui.add_space(10.0);
        ui.checkbox(&mut c.tab, RichText::new("Rear tab").strong());
        ui.label(RichText::new("The strip that tucks in behind the spine: the recording mode and time, a date, a note.").size(11.5).color(DIM));
        ui.add_enabled_ui(c.tab, |ui| {
            ui.add(egui::TextEdit::singleline(&mut c.tab_text).desired_width(360.0));
            ui.horizontal(|ui| {
                if ui.small_button("Add today's date").clicked() {
                    let today = chrono::Local::now().format("%-d %b %Y").to_string();
                    c.tab_text = if c.tab_text.trim().is_empty() { today } else { format!("{}  ·  {today}", c.tab_text.trim()) };
                }
            });
        });
    }

    fn jcard_tracks(&mut self, ui: &mut egui::Ui) {
        let c = &mut self.jcard.card;
        let room = c.style.has_folds() || c.front_tracks;
        if !room {
            ui.label(
                RichText::new("This style has nowhere for the track list. Choose a fold-out style in \"Style and colours\", or put the list on the front (on the Front page).")
                    .color(AMBER),
            );
            ui.add_space(6.0);
        }
        ui.add_enabled_ui(room, |ui| {
            ui.checkbox(&mut c.list, RichText::new("Track list").strong());
            ui.add_enabled_ui(c.list, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.checkbox(&mut c.list_header, "Album and artist above it");
                    ui.checkbox(&mut c.numbers, "Track numbers");
                    ui.checkbox(&mut c.times, "Times");
                    ui.checkbox(&mut c.total, "Total time");
                    if c.tracks.iter().any(|t| !t.group.trim().is_empty()) {
                        ui.checkbox(&mut c.groups, "Group names as headings");
                    }
                });
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Untick a track to leave it off. The list gets smaller to fit.").size(11.5).color(DIM));
                    if ui.small_button("All").clicked() {
                        c.tracks.iter_mut().for_each(|t| t.on = true);
                    }
                    if ui.small_button("None").clicked() {
                        c.tracks.iter_mut().for_each(|t| t.on = false);
                    }
                });
                let groups = c.groups;
                // Each row is laid out by hand so the name box takes all the
                // width the time box leaves (a grid squeezed it to a few letters).
                let h = ui.spacing().interact_size.y;
                ui.spacing_mut().item_spacing.y = 4.0;
                for (i, t) in c.tracks.iter_mut().enumerate() {
                    if groups && !t.group.trim().is_empty() {
                        ui.horizontal(|ui| {
                            ui.add_sized([52.0, h], egui::Label::new(RichText::new("Group").size(11.0).color(DIM)));
                            let w = (ui.available_width() - 66.0).max(120.0);
                            ui.add(egui::TextEdit::singleline(&mut t.group).desired_width(w));
                        });
                    }
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.checkbox(&mut t.on, "");
                        ui.add_sized([20.0, h], egui::Label::new(RichText::new(format!("{:02}", i + 1)).color(DIM)));
                        let w = (ui.available_width() - 66.0).max(120.0);
                        ui.add(egui::TextEdit::singleline(&mut t.title).hint_text("Track name").desired_width(w));
                        ui.add(egui::TextEdit::singleline(&mut t.time).hint_text("0:00").desired_width(52.0));
                    });
                }
                ui.add_space(8.0);
                ui.label("Notes (after the list)");
                ui.add(egui::TextEdit::multiline(&mut c.notes).desired_rows(3).desired_width(360.0).hint_text("Recorded from..., a dedication, anything"));
            });
        });
    }

    fn jcard_look(&mut self, ui: &mut egui::Ui) {
        let c = &mut self.jcard.card;
        ui.label(RichText::new("Card style").strong());
        for s in Style::ALL {
            ui.radio_value(&mut c.style, s, s.label());
        }
        ui.label(RichText::new(c.style.about()).size(11.5).color(DIM));
        ui.add_space(10.0);
        self.jcard_colours(ui);
    }

    /// The typeface and colours (shared by the card and the label).
    pub(super) fn jcard_colours(&mut self, ui: &mut egui::Ui) {
        let choices = self.jcard.choices.clone();
        let c = &mut self.jcard.card;
        ui.horizontal(|ui| {
            ui.label(RichText::new("Typeface").strong());
            egui::ComboBox::from_id_salt("jcard-font").selected_text(if c.font.is_empty() { jfont::BUILT_IN } else { c.font.as_str() }).show_ui(ui, |ui| {
                for f in &choices {
                    ui.selectable_value(&mut c.font, f.to_string(), *f);
                }
            });
        });
        ui.add_space(10.0);
        ui.label(RichText::new("Colours").strong());
        let mut changed = false;
        egui::Grid::new("jcard-colours").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
            for (label, col) in [("Background", &mut c.background), ("Text", &mut c.text), ("Highlights (artist, numbers)", &mut c.accent)] {
                ui.label(label);
                changed |= ui.color_edit_button_srgb(col).changed();
                ui.end_row();
            }
        });
        if changed {
            self.jcard.own_colours = true;
        }
        ui.horizontal(|ui| {
            let cover = self.jcard.card.cover.clone().filter(|p| p.is_file());
            if ui.add_enabled(cover.is_some(), egui::Button::new("Match the cover")).on_hover_text("Colours taken from the cover picture").clicked() {
                if let Some(img) = cover.and_then(|p| image::open(p).ok()) {
                    let small = img.thumbnail(64, 64).to_rgb8();
                    self.jcard.card.colours_from(jcard::average_colour(&small));
                    self.jcard.own_colours = false;
                }
            }
            if ui.button("Black on white").on_hover_text("Saves ink").clicked() {
                let c = &mut self.jcard.card;
                c.background = [0xff, 0xff, 0xff];
                c.text = [0x10, 0x10, 0x10];
                c.accent = [0x55, 0x55, 0x55];
                self.jcard.own_colours = true;
            }
        });
    }

    /// The card, drawn as it will print, with the panels named underneath.
    fn jcard_preview(&mut self, ui: &mut egui::Ui, max_h: f32) {
        let j = &mut self.jcard;
        let fonts = j.fonts_for(&j.card.font.clone());
        let pic = j.card.cover.as_ref().filter(|_| j.card.show_cover).and_then(|p| picture(&mut j.pictures, ui.ctx(), p).map(|(_, w, h)| (p.clone(), *w, *h)));
        let stale = j.laid.as_ref().is_none_or(|(c, _)| *c != j.card);
        if stale {
            let prims = layout::card(&j.card, &fonts, pic.as_ref().map(|(p, w, h)| (p.as_path(), *w, *h)));
            j.laid = Some((j.card.clone(), prims));
        }
        let card_w = j.card.style.width();
        let avail = ui.available_width().max(200.0);
        let scale = (avail / card_w).min(max_h.max(150.0) / HEIGHT).min(9.0);
        let (rect, _) = ui.allocate_exact_size(Vec2::new(avail, HEIGHT * scale + 22.0), Sense::hover());
        let origin = Pos2::new(rect.center().x - card_w * scale / 2.0, rect.top());
        let card_rect = Rect::from_min_size(origin, Vec2::new(card_w * scale, HEIGHT * scale));
        let painter = ui.painter_at(rect);
        painter.rect_filled(card_rect.translate(Vec2::new(3.0, 4.0)), 2.0, Color32::from_black_alpha(90));
        let groups = vec![Group { fonts: fonts.clone(), prims: j.laid.as_ref().map(|(_, p)| p.clone()).unwrap_or_default() }];
        draw(ui.ctx(), &painter.with_clip_rect(card_rect), &groups, origin, scale, &mut j.pictures, &mut j.calib);
        // Where it folds, and what each part is.
        let spans = layout::panel_spans(&j.card);
        for (k, (panel, x, w)) in spans.iter().enumerate() {
            if k > 0 {
                let fx = origin.x + x * scale;
                painter.add(egui::Shape::dashed_line(&[Pos2::new(fx, card_rect.top()), Pos2::new(fx, card_rect.bottom())], Stroke::new(1.0, Color32::from_white_alpha(70)), 4.0, 4.0));
            }
            let name = match panel {
                jcard::Panel::Tab => "tab",
                jcard::Panel::Spine => "spine",
                jcard::Panel::Front => "front",
                jcard::Panel::Fold(_) => "fold-out",
            };
            let at = Pos2::new(origin.x + (x + w / 2.0) * scale, card_rect.bottom() + 11.0);
            painter.text(at, Align2::CENTER_CENTER, name, egui::FontId::proportional(11.0), DIM);
        }
    }

    /// What's being made, ready for a print sheet.
    fn jcard_entry(&self) -> Entry {
        let label = (self.jcard.mode == Mode::Label).then(|| self.jcard.label.clone());
        Entry { card: self.jcard.card.clone(), copies: self.jcard.copies.max(1), label }
    }

    fn jcard_actions(&mut self, ui: &mut egui::Ui) {
        // The sheet for what's being made: labels go on sticker paper, so
        // they have a sheet of their own.
        let labels = self.jcard.mode == Mode::Label;
        let n_sheet = self.jcard.sheet_for(labels).count();
        let thing = if labels { "label" } else { "card" };
        ui.horizontal(|ui| {
            ui.label("Copies");
            ui.add(egui::DragValue::new(&mut self.jcard.copies).range(1..=24));
            let hover = if labels {
                "Labels for several discs can share a sheet of sticker paper: add each one, then print them together"
            } else {
                "Cards from several discs can share a sheet of paper: add each one, then print them together"
            };
            if ui.add(egui::Button::new(RichText::new("Add to the print sheet").strong()).fill(ACCENT_DIM)).on_hover_text(hover).clicked() {
                let entry = self.jcard_entry();
                let shot = self.shot.is_some();
                let s = self.jcard.sheet_for(labels);
                s.entries.push(entry);
                let count = s.count();
                if !shot {
                    s.save();
                }
                self.save_jcard_design();
                let plan = sheet::plan(self.jcard.sheet_for(labels));
                self.jcard.note = Some((GREEN, format!("Added. The print sheet has {count} {thing}{} on {} page{}.", plural(count as usize), plan.pages, plural(plan.pages))));
            }
            if ui.button(format!("Print sheet ({n_sheet})...")).clicked() {
                self.jcard.sheet_labels = labels;
                self.jcard.sheet_open = true;
            }
            if ui.button(format!("Save this {thing} as PDF...")).on_hover_text(format!("Just this {thing}, on its own page")).clicked() {
                let one = Sheet { entries: vec![self.jcard_entry()], ..self.jcard.sheet_for(labels).clone() };
                self.jcard.note = Some(self.save_sheet_pdf(&one, &self.jcard.card.title.clone()));
            }
        });
        ui.horizontal(|ui| {
            if labels {
                if ui.small_button("Usual sizes and settings").on_hover_text("Put the label back as it starts: 70 × 65 mm, with 26 × 18 and 25 × 17 mm pieces for the shutter and recess").clicked() {
                    self.jcard.label = DiscLabel::default();
                }
            } else if ui.small_button("Start again from the disc").on_hover_text("Fill the card in afresh from the disc (the picture is kept)").clicked() {
                let cover = self.jcard.card.cover.clone();
                let font = self.jcard.card.font.clone();
                let mut c = jcard::from_disc(&self.jcard.facts);
                c.font = font;
                self.jcard.card = c;
                self.jcard.own_colours = false;
                if let Some(p) = cover {
                    self.set_jcard_cover(p, None);
                }
            }
            if let Some((c, t)) = &self.jcard.note {
                ui.add(egui::Label::new(RichText::new(t).size(12.0).color(*c)).wrap());
            }
        });
    }

    /// Ask where to save a sheet as PDF, and save it. Returns what to say.
    fn save_sheet_pdf(&mut self, s: &Sheet, name: &str) -> (Color32, String) {
        let fonts = self.jcard.fonts_lookup(s);
        let pdf = match sheet::to_pdf(s, &fonts) {
            Ok(p) => p,
            Err(e) => return (RED, e),
        };
        let clean: String = name.chars().filter(|c| !"\\/:*?\"<>|".contains(*c)).collect();
        let labels = s.entries.iter().any(|e| e.label.is_some());
        let (many, one) = if labels { ("MiniDisc labels", "disc label") } else { ("MiniDisc J-cards", "J-card") };
        let file = if clean.trim().is_empty() { format!("{many}.pdf") } else { format!("{} {one}.pdf", clean.trim()) };
        let title = if labels { "Save the disc labels as PDF" } else { "Save the J-cards as PDF" };
        let Some(path) = rfd::FileDialog::new().set_title(title).set_file_name(&file).add_filter("PDF", &["pdf"]).save_file() else {
            return (DIM, "Not saved.".into());
        };
        match std::fs::write(&path, pdf) {
            Ok(()) => (GREEN, format!("Saved {}. Print it at 100% (\"Actual size\").", path.display())),
            Err(e) => (RED, format!("Couldn't save it: {e}")),
        }
    }

    /// The print sheet: cards from any discs, as many to a page as fit.
    fn jcard_sheet(&mut self, ctx: &egui::Context) {
        let mut open = true;
        let room = ctx.content_rect().size();
        egui::Window::new("Print sheet")
            .id(egui::Id::unique("jcard-sheet"))
            .open(&mut open)
            .collapsible(false)
            .default_size([room.x.min(1000.0) - 60.0, room.y.min(720.0) - 80.0])
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                let h = ui.available_height().max(400.0);
                let shot = self.shot.is_some();
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(380.0);
                        // Two sheets: J-cards on paper, disc labels on sticker paper.
                        ui.horizontal(|ui| {
                            for (labels, name) in [(false, "J-cards"), (true, "Disc labels")] {
                                let n = self.jcard.sheet_for(labels).count();
                                if ui.selectable_label(self.jcard.sheet_labels == labels, RichText::new(format!("{name} ({n})")).strong()).clicked() {
                                    self.jcard.sheet_labels = labels;
                                    self.jcard.sheet_note = None;
                                    self.jcard.page = 0;
                                }
                            }
                        });
                        ui.add_space(4.0);
                        let labels = self.jcard.sheet_labels;
                        let thing = if labels { "label" } else { "card" };
                        let s = self.jcard.sheet();
                        let mut changed = false;
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Paper").strong());
                            egui::ComboBox::from_id_salt("jcard-paper").selected_text(s.paper.label()).show_ui(ui, |ui| {
                                for p in Paper::ALL {
                                    changed |= ui.selectable_value(&mut s.paper, p, p.label()).changed();
                                }
                            });
                        });
                        ui.horizontal(|ui| {
                            changed |= ui.checkbox(&mut s.cut_lines, "Cut lines").on_hover_text(format!("A thin line around each {thing}, to cut along")).changed();
                            if !labels {
                                changed |= ui.checkbox(&mut s.fold_lines, "Fold marks").on_hover_text("Dashed lines where each card folds, with small marks outside it").changed();
                            }
                        });
                        ui.separator();
                        if s.entries.is_empty() {
                            let how = if labels {
                                "No disc labels yet. Open \"J-card & disc label...\" on a disc's tab, choose \"Disc label\" and press \"Add to the print sheet\"; do the same for other discs to print several together."
                            } else {
                                "No cards yet. Open \"J-card & disc label...\" on a disc's tab and press \"Add to the print sheet\"; do the same for other discs to print several together."
                            };
                            ui.label(RichText::new(how).color(DIM));
                        }
                        let mut remove = None;
                        egui::ScrollArea::vertical().id_salt("jcard-entries").max_height(h - 250.0).show(ui, |ui| {
                            for (i, e) in s.entries.iter_mut().enumerate() {
                                ui.horizontal(|ui| {
                                    let name = if e.card.spine_text.trim().is_empty() || e.label.is_some() { e.card.title.clone() } else { e.card.spine_text.clone() };
                                    ui.add_sized([200.0, 18.0], egui::Label::new(RichText::new(name).color(TEXT)).truncate());
                                    let kind = if e.label.is_some() { "disc label" } else { short_style(e.card.style) };
                                    ui.label(RichText::new(kind).size(11.0).color(DIM));
                                    changed |= ui.add(egui::DragValue::new(&mut e.copies).range(1..=24).suffix("×")).changed();
                                    if ui.small_button("Remove").clicked() {
                                        remove = Some(i);
                                    }
                                });
                            }
                        });
                        if let Some(i) = remove {
                            s.entries.remove(i);
                            changed = true;
                        }
                        let plan = sheet::plan(s);
                        let count = s.count();
                        ui.add_space(6.0);
                        if count > 0 {
                            ui.label(format!(
                                "{count} {thing}{} on {} page{} ({}).",
                                plural(count as usize),
                                plan.pages,
                                plural(plan.pages),
                                if plan.landscape { "landscape" } else { "portrait" }
                            ));
                        }
                        if changed && !shot {
                            s.save();
                        }
                        ui.add_space(6.0);
                        let any = count > 0;
                        ui.horizontal(|ui| {
                            if ui.add_enabled(any, egui::Button::new(RichText::new("Print...").strong()).fill(ACCENT_DIM)).on_hover_text("Opens the sheet in your PDF viewer, ready to print").clicked() {
                                self.jcard.sheet_note = Some(self.print_sheet());
                            }
                            if ui.add_enabled(any, egui::Button::new("Save as PDF...")).clicked() {
                                let s = self.jcard.sheet().clone();
                                self.jcard.sheet_note = Some(self.save_sheet_pdf(&s, ""));
                            }
                            if ui.add_enabled(any, egui::Button::new("Clear the sheet")).clicked() {
                                let s = self.jcard.sheet();
                                s.entries.clear();
                                if !shot {
                                    s.save();
                                }
                            }
                        });
                        ui.add_space(6.0);
                        let tips = if labels {
                            "Print on full-page sticker paper (A4 or Letter label sheets) at 100% (\"Actual size\"), not \"Fit to page\", so the labels fit the disc. Each page has a 50 mm line to check. Cut along the lines with scissors or a craft knife; a matte sheet takes ink best."
                        } else {
                            "Print at 100% (\"Actual size\"), not \"Fit to page\", so the cards fit the case. Each page has a 50 mm line to check. Thicker paper (160-200 g/m²) folds and stands up best."
                        };
                        ui.label(RichText::new(tips).size(11.5).color(DIM));
                        if let Some((c, t)) = &self.jcard.sheet_note {
                            ui.add(egui::Label::new(RichText::new(t).size(12.0).color(*c)).wrap());
                        }
                    });
                    ui.separator();
                    ui.vertical(|ui| self.jcard_page_preview(ui, h - 30.0));
                });
            });
        if !open {
            self.jcard.sheet_open = false;
        }
    }

    fn jcard_page_preview(&mut self, ui: &mut egui::Ui, max_h: f32) {
        let s = self.jcard.sheet().clone();
        let plan = sheet::plan(&s);
        if plan.pages == 0 {
            return;
        }
        let j = &mut self.jcard;
        j.page = j.page.min(plan.pages - 1);
        ui.horizontal(|ui| {
            if ui.add_enabled(j.page > 0, egui::Button::new("‹")).clicked() {
                j.page -= 1;
            }
            ui.label(format!("Page {} of {}", j.page + 1, plan.pages));
            if ui.add_enabled(j.page + 1 < plan.pages, egui::Button::new("›")).clicked() {
                j.page += 1;
            }
        });
        let avail = ui.available_width().max(200.0);
        let scale = (avail / plan.page_w).min((max_h - 30.0).max(150.0) / plan.page_h);
        let (rect, _) = ui.allocate_exact_size(Vec2::new(avail, plan.page_h * scale), Sense::hover());
        let origin = Pos2::new(rect.center().x - plan.page_w * scale / 2.0, rect.top());
        let page = Rect::from_min_size(origin, Vec2::new(plan.page_w * scale, plan.page_h * scale));
        let painter = ui.painter_at(page);
        painter.rect_filled(page, 0.0, Color32::WHITE);
        let page_no = j.page;
        let fonts = j.fonts_lookup(&s);
        let groups = sheet::page_groups(&s, &plan, page_no, &fonts);
        draw(ui.ctx(), &painter, &groups, origin, scale, &mut j.pictures, &mut j.calib);
    }

    /// Save the sheet to a temporary PDF and open it in the PDF viewer.
    fn print_sheet(&mut self) -> (Color32, String) {
        let s = self.jcard.sheet().clone();
        let fonts = self.jcard.fonts_lookup(&s);
        let pdf = match sheet::to_pdf(&s, &fonts) {
            Ok(p) => p,
            Err(e) => return (RED, e),
        };
        let dir = std::env::temp_dir().join("DiscHarbor");
        let _ = std::fs::create_dir_all(&dir);
        let what = if s.labels { "MiniDisc labels" } else { "MiniDisc J-cards" };
        let path = dir.join(format!("{what} {}.pdf", chrono::Local::now().format("%Y-%m-%d %H%M%S")));
        if let Err(e) = std::fs::write(&path, pdf) {
            return (RED, format!("Couldn't make the PDF: {e}"));
        }
        if self.shot.is_none() {
            crate::himd::open_in_file_browser(&path);
        }
        (GREEN, "Opened in your PDF viewer: print from there at 100% (\"Actual size\").".into())
    }
}

pub(super) fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

fn short_style(s: Style) -> &'static str {
    match s {
        Style::Standard => "standard",
        Style::FoldOut1 => "1 fold-out",
        Style::FoldOut2 => "2 fold-outs",
        Style::FrontOnly => "front only",
    }
}

/// A picture for the preview (made smaller), and its full size in pixels.
pub(super) fn picture<'a>(cache: &'a mut HashMap<PathBuf, Option<(egui::TextureHandle, u32, u32)>>, ctx: &egui::Context, path: &PathBuf) -> Option<&'a (egui::TextureHandle, u32, u32)> {
    cache
        .entry(path.clone())
        .or_insert_with(|| {
            let img = image::open(path).ok()?;
            let (w, h) = (img.width(), img.height());
            let small = img.thumbnail(900, 900).to_rgba8();
            let ci = egui::ColorImage::from_rgba_unmultiplied([small.width() as usize, small.height() as usize], small.as_raw());
            Some((ctx.load_texture(format!("jcard:{}", path.display()), ci, egui::TextureOptions::LINEAR), w, h))
        })
        .as_ref()
}

/// Draw shapes laid out in mm: `origin` is where (0, 0) goes on screen and
/// `scale` is points per mm.
pub(super) fn draw(
    ctx: &egui::Context,
    painter: &egui::Painter,
    groups: &[Group],
    origin: Pos2,
    scale: f32,
    pictures: &mut HashMap<PathBuf, Option<(egui::TextureHandle, u32, u32)>>,
    calib: &mut HashMap<(String, bool), f32>,
) {
    let at = |x: f32, y: f32| Pos2::new(origin.x + x * scale, origin.y + y * scale);
    let col = |c: &[u8; 3]| Color32::from_rgb(c[0], c[1], c[2]);
    for g in groups {
        let ready = ensure_family(ctx, &g.fonts);
        let (fam_r, fam_b) = families(&g.fonts);
        for p in &g.prims {
            match p {
                Prim::Rect { x, y, w, h, colour } => {
                    painter.rect_filled(Rect::from_min_max(at(*x, *y), at(x + w, y + h)), 0.0, col(colour));
                }
                Prim::Line { a, b, width, colour, dashed } => {
                    let stroke = Stroke::new((width * scale).max(0.6), col(colour));
                    let pts = [at(a[0], a[1]), at(b[0], b[1])];
                    if *dashed {
                        painter.extend(egui::Shape::dashed_line(&pts, stroke, 0.9 * scale, 0.7 * scale));
                    } else {
                        painter.line_segment(pts, stroke);
                    }
                }
                Prim::Image { x, y, w, h, path, uv } => {
                    if let Some((tex, _, _)) = picture(pictures, ctx, path) {
                        let uv = Rect::from_min_max(Pos2::new(uv[0], uv[1]), Pos2::new(uv[2], uv[3]));
                        painter.image(tex.id(), Rect::from_min_max(at(*x, *y), at(x + w, y + h)), uv, Color32::WHITE);
                    }
                }
                Prim::Rounded { x, y, w, h, r, fill } => {
                    let rect = Rect::from_min_max(at(*x, *y), at(x + w, y + h));
                    let px = |v: f32| (v * scale).round().clamp(0.0, 255.0) as u8;
                    let corners = egui::CornerRadius { nw: px(r[0]), ne: px(r[1]), se: px(r[2]), sw: px(r[3]) };
                    match fill {
                        Fill::Colour(c) => {
                            painter.rect_filled(rect, corners, col(c));
                        }
                        Fill::Outline(width, c) => {
                            painter.rect_stroke(rect, corners, Stroke::new((width * scale).max(0.6), col(c)), egui::StrokeKind::Middle);
                        }
                        Fill::Picture(path, uv) => {
                            if let Some((tex, _, _)) = picture(pictures, ctx, path) {
                                let uv = Rect::from_min_max(Pos2::new(uv[0], uv[1]), Pos2::new(uv[2], uv[3]));
                                painter.add(egui::epaint::RectShape::filled(rect, corners, Color32::WHITE).with_texture(tex.id(), uv));
                            }
                        }
                    }
                }
                Prim::Text { x, y, size, bold, colour, text, angle } => {
                    if !ready {
                        continue;
                    }
                    let fam = if *bold { fam_b.clone() } else { fam_r.clone() };
                    let face = g.fonts.face(*bold);
                    let k = *calib.entry((g.fonts.name.clone(), *bold)).or_insert_with(|| {
                        let sample = "Hamburgefonstiv 0123";
                        let gal = painter.layout_no_wrap(sample.into(), egui::FontId::new(100.0, fam.clone()), Color32::WHITE);
                        let w = gal.size().x;
                        if w > 0.0 { face.width(sample, 100.0) / w } else { 1.0 }
                    });
                    let px = size * scale * k;
                    if px < 1.0 {
                        continue;
                    }
                    let galley = painter.layout_no_wrap(text.clone(), egui::FontId::new(px, fam), col(colour));
                    let base = galley.rows.first().and_then(|r| r.row.glyphs.first().map(|g| r.pos.y + g.pos.y)).unwrap_or(galley.size().y * 0.8);
                    let a = angle.to_radians();
                    let anchor = at(*x, *y);
                    // The galley's corner sits `base` above the baseline, turned with the text.
                    let pos = anchor - Vec2::new(-base * a.sin(), base * a.cos());
                    painter.add(egui::epaint::TextShape::new(pos, galley, col(colour)).with_angle(a));
                }
            }
        }
    }
}
