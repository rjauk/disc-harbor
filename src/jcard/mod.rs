//! J-cards: the printed inserts that go in a MiniDisc case, made from the
//! disc in a recorder. A card is a strip folded at the spine: a narrow rear
//! tab, the spine, the front cover and (in the fold-out styles) one or two
//! panels for the track list.
//!
//! The sizes follow the common MiniDisc case template (a rear tab of 11 mm, a
//! 5.5 mm spine, a 68 mm front, fold-out panels of 66 and 64 mm, all 73 mm
//! tall), as used by duplication firms' printing templates.
//!
//! - [`font`]: the typeface and its measurements;
//! - [`layout`]: where everything goes on a card, in millimetres;
//! - [`label`]: stick-on labels for the disc itself, made from the same card;
//! - [`sheet`]: cards arranged on A4 or US Letter paper;
//! - [`pdf`]: the sheet written as a PDF, true to size, ready to print.

pub mod blend;
pub mod font;
pub mod label;
pub mod layout;
pub mod pdf;
pub mod shape;
pub mod sheet;

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// The height of every MiniDisc J-card, in mm.
pub const HEIGHT: f32 = 73.0;

/// Which kind of card.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Style {
    /// Rear tab, spine and front: the basic insert.
    Standard,
    /// Plus one fold-out panel for the track list.
    #[default]
    FoldOut1,
    /// Plus two fold-out panels, for long track lists.
    FoldOut2,
    /// The front on its own, as a square-ish picture insert.
    FrontOnly,
}

/// A part of the card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Panel {
    Tab,
    Spine,
    Front,
    /// A fold-out panel (1 or 2).
    Fold(u8),
}

impl Style {
    pub const ALL: [Style; 4] = [Style::Standard, Style::FoldOut1, Style::FoldOut2, Style::FrontOnly];

    pub fn label(self) -> &'static str {
        match self {
            Style::Standard => "Standard: front, spine and tab",
            Style::FoldOut1 => "Fold-out: one track-list panel",
            Style::FoldOut2 => "Fold-out: two track-list panels",
            Style::FrontOnly => "Front cover only",
        }
    }

    /// What it is, with its size.
    pub fn about(self) -> String {
        let parts = match self {
            Style::Standard => "rear tab 11 mm, spine 5.5 mm, front 68 mm",
            Style::FoldOut1 => "rear tab 11 mm, spine 5.5 mm, front 68 mm, fold-out 66 mm",
            Style::FoldOut2 => "rear tab 11 mm, spine 5.5 mm, front 68 mm, fold-outs 66 and 64 mm",
            Style::FrontOnly => "a 68 mm front, for a case that shows only the cover",
        };
        format!("{:.1} × {:.0} mm: {parts}. The usual MiniDisc case insert, 73 mm tall.", self.width(), HEIGHT)
    }

    /// The panels from left to right, with their widths in mm.
    pub fn panels(self) -> Vec<(Panel, f32)> {
        let mut p = Vec::new();
        if self != Style::FrontOnly {
            p.push((Panel::Tab, 11.0));
            p.push((Panel::Spine, 5.5));
        }
        p.push((Panel::Front, 68.0));
        if matches!(self, Style::FoldOut1 | Style::FoldOut2) {
            p.push((Panel::Fold(1), 66.0));
        }
        if self == Style::FoldOut2 {
            p.push((Panel::Fold(2), 64.0));
        }
        p
    }

    pub fn width(self) -> f32 {
        self.panels().iter().map(|(_, w)| w).sum()
    }

    /// Has panels for the track list.
    pub fn has_folds(self) -> bool {
        matches!(self, Style::FoldOut1 | Style::FoldOut2)
    }

    /// Has a spine and a rear tab.
    pub fn has_spine(self) -> bool {
        self != Style::FrontOnly
    }
}

/// How the cover picture sits on the front.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CoverFit {
    /// A square picture with the title and artist underneath.
    #[default]
    Square,
    /// The picture fills the whole front.
    Fill,
    /// The whole picture fills the front (nothing cut off), the gaps it
    /// leaves filled with its own edges, blurred.
    Blend,
}

/// One line of the track list.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CardTrack {
    pub on: bool,
    pub title: String,
    pub time: String,
    /// A heading shown before this track (the disc's group starting here).
    pub group: String,
}

/// A whole card: what's on it and how it looks.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Card {
    pub style: Style,
    pub title: String,
    pub artist: String,
    /// The cover picture (a copy kept in Disc Harbor's settings folder).
    pub cover: Option<PathBuf>,
    pub show_cover: bool,
    pub cover_fit: CoverFit,
    /// The title and artist on the front.
    pub front_text: bool,
    /// The front shows the track list instead of the picture (for styles
    /// without fold-out panels).
    pub front_tracks: bool,
    pub spine: bool,
    pub spine_text: String,
    /// The spine reads from top to bottom (else from bottom to top).
    pub spine_down: bool,
    pub tab: bool,
    pub tab_text: String,
    pub list: bool,
    /// The album and artist above the track list.
    pub list_header: bool,
    pub numbers: bool,
    pub times: bool,
    pub groups: bool,
    pub total: bool,
    pub tracks: Vec<CardTrack>,
    /// Extra lines after the track list.
    pub notes: String,
    pub background: [u8; 3],
    pub text: [u8; 3],
    pub accent: [u8; 3],
    /// The typeface's name (see [`font::choices`]).
    pub font: String,
}

impl Default for Card {
    fn default() -> Self {
        Self {
            style: Style::default(),
            title: String::new(),
            artist: String::new(),
            cover: None,
            show_cover: true,
            cover_fit: CoverFit::Square,
            front_text: true,
            front_tracks: false,
            spine: true,
            spine_text: String::new(),
            spine_down: true,
            tab: true,
            tab_text: String::new(),
            list: true,
            list_header: true,
            numbers: true,
            times: true,
            groups: true,
            total: true,
            tracks: Vec::new(),
            notes: String::new(),
            background: DARK,
            text: [0xf4, 0xf4, 0xf0],
            accent: [0xf0, 0xb0, 0x40],
            font: String::new(),
        }
    }
}

/// The background when there's no cover to take colours from.
const DARK: [u8; 3] = [0x1e, 0x24, 0x33];

impl Card {
    /// The total time of the tracks shown, as "47:12" (empty if unknown).
    pub fn total_time(&self) -> String {
        let secs: u32 = self.tracks.iter().filter(|t| t.on).filter_map(|t| parse_time(&t.time)).sum();
        if secs == 0 { String::new() } else { fmt_secs(secs as f64) }
    }

    /// Colours that go with the cover: its average colour, darkened, as the
    /// background, with text that stands out on it.
    pub fn colours_from(&mut self, rgb: [u8; 3]) {
        let [r, g, b] = rgb.map(|c| c as f32);
        // Darker and a little richer, so light text reads well on it.
        let lum = 0.299 * r + 0.587 * g + 0.114 * b;
        let k = if lum > 70.0 { 70.0 / lum } else { 1.0 };
        let sat = |c: f32| (lum + (c - lum) * 1.3).clamp(0.0, 255.0);
        self.background = [sat(r) * k, sat(g) * k, sat(b) * k].map(|c| c.round().clamp(0.0, 255.0) as u8);
        self.text = [0xf4, 0xf4, 0xf0];
        // A lighter, brighter version of the colour for headings.
        let bright = [r, g, b].map(|c| (c * 1.0 + (255.0 - c) * 0.55).clamp(0.0, 255.0) as u8);
        self.accent = if contrast(bright, self.background) > 3.0 { bright } else { [0xf0, 0xb0, 0x40] };
    }

    /// Where it's saved between uses: the same disc opens the same design.
    pub fn key(disc_title: &str, tracks: usize) -> String {
        format!("{}|{tracks}", disc_title.trim().to_lowercase())
    }
}

/// How bright one colour is against another (WCAG contrast ratio).
fn contrast(a: [u8; 3], b: [u8; 3]) -> f32 {
    let l = |c: [u8; 3]| {
        let f = |v: u8| {
            let s = v as f32 / 255.0;
            if s <= 0.03928 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * f(c[0]) + 0.7152 * f(c[1]) + 0.0722 * f(c[2])
    };
    let (x, y) = (l(a), l(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// "3:45" or "1:02:03" for a number of seconds.
pub fn fmt_secs(secs: f64) -> String {
    let s = secs.round().max(0.0) as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

/// Seconds from "3:45" or "1:02:03".
pub fn parse_time(t: &str) -> Option<u32> {
    let parts: Vec<u32> = t.trim().split(':').map(|p| p.trim().parse().ok()).collect::<Option<_>>()?;
    match parts.as_slice() {
        [m, s] => Some(m * 60 + s),
        [h, m, s] => Some(h * 3600 + m * 60 + s),
        _ => None,
    }
}

/// What a disc in a recorder says about itself.
#[derive(Clone, Debug, Default)]
pub struct DiscFacts {
    pub title: String,
    pub tracks: Vec<TrackFacts>,
    /// Groups: their name and (0-based) tracks.
    pub groups: Vec<(String, Vec<usize>)>,
    /// The recording modes on it ("SP", "LP2"...).
    pub modes: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct TrackFacts {
    pub title: String,
    /// Known on Hi-MD discs; on Net MD, read from "Artist - Title".
    pub artist: String,
    pub album: String,
    pub secs: f64,
}

/// "Artist - Title" split in two (None when there's no " - ").
pub fn split_artist(s: &str) -> Option<(String, String)> {
    for sep in [" - ", " – ", " — "] {
        if let Some((a, t)) = s.split_once(sep) {
            let (a, t) = (a.trim(), t.trim());
            if !a.is_empty() && !t.is_empty() {
                return Some((a.to_string(), t.to_string()));
            }
        }
    }
    None
}

/// The one value every item shares (case aside), if there is one.
fn shared<'a>(items: impl Iterator<Item = &'a str>) -> Option<String> {
    let mut first: Option<&str> = None;
    for s in items {
        let s = s.trim();
        if s.is_empty() {
            return None;
        }
        match first {
            None => first = Some(s),
            Some(f) if f.eq_ignore_ascii_case(s) => {}
            Some(_) => return None,
        }
    }
    first.map(str::to_string)
}

/// A card filled in from a disc as well as can be guessed: the album and
/// artist from the disc's title ("Artist - Album") or from what its tracks
/// share, the track list with times and groups, and the spine and tab text.
pub fn from_disc(d: &DiscFacts) -> Card {
    let mut card = Card::default();
    // Each track's artist and title: Hi-MD knows them; on Net MD they're
    // often written "Artist - Title".
    let split: Vec<(String, String)> = d
        .tracks
        .iter()
        .map(|t| {
            if !t.artist.trim().is_empty() {
                (t.artist.trim().to_string(), t.title.trim().to_string())
            } else {
                split_artist(&t.title).unwrap_or_else(|| (String::new(), t.title.trim().to_string()))
            }
        })
        .collect();
    let common_artist = shared(split.iter().map(|(a, _)| a.as_str()));
    let common_album = shared(d.tracks.iter().map(|t| t.album.as_str()));

    let (mut artist, mut album) = match split_artist(&d.title) {
        Some((a, t)) => (a, t),
        None => (String::new(), d.title.trim().to_string()),
    };
    if artist.is_empty() {
        artist = common_artist.clone().unwrap_or_default();
    }
    if album.is_empty() {
        album = common_album.unwrap_or_default();
    }
    // A title that is just "Artist - Album" where the artist matches every
    // track: fine as it is. A disc titled only with the artist's name: keep.
    card.title = album;
    card.artist = artist;

    // Track names without the artist when it's the same on every track
    // (the album's artist); with it on a mix of artists.
    let same = common_artist.is_some();
    let group_start = |i: usize| d.groups.iter().find(|(_, ts)| ts.first() == Some(&i)).map(|(n, _)| n.clone()).unwrap_or_default();
    card.tracks = split
        .iter()
        .zip(&d.tracks)
        .enumerate()
        .map(|(i, ((a, t), facts))| CardTrack {
            on: true,
            title: if same || a.is_empty() { t.clone() } else { format!("{a} - {t}") },
            time: if facts.secs > 0.0 { fmt_secs(facts.secs) } else { String::new() },
            group: group_start(i),
        })
        .collect();
    card.groups = card.tracks.iter().any(|t| !t.group.trim().is_empty());

    card.spine_text = match (card.artist.is_empty(), card.title.is_empty()) {
        (false, false) => format!("{} - {}", card.artist, card.title),
        (false, true) => card.artist.clone(),
        (true, false) => card.title.clone(),
        (true, true) => "MiniDisc".into(),
    };
    let total = card.total_time();
    let modes = d.modes.join(" / ");
    card.tab_text = [modes, total].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("  ·  ");
    // Many tracks: two panels, so the list stays readable.
    if card.tracks.len() > 18 {
        card.style = Style::FoldOut2;
    }
    card
}

/// The average colour of a picture (for matching the card to its cover).
pub fn average_colour(img: &image::RgbImage) -> [u8; 3] {
    let (mut r, mut g, mut b, mut n) = (0u64, 0u64, 0u64, 0u64);
    for p in img.pixels().step_by(7) {
        r += p[0] as u64;
        g += p[1] as u64;
        b += p[2] as u64;
        n += 1;
    }
    if n == 0 {
        return DARK;
    }
    [(r / n) as u8, (g / n) as u8, (b / n) as u8]
}

/// Where cards, the print sheet and their pictures are kept.
pub fn dir() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("DiscHarbor").join("jcards"))
}

/// Keep a copy of a cover picture with the cards, so a card still has its
/// picture later (and on the print sheet). Returns where it's kept.
pub fn keep_cover(bytes: &[u8]) -> Option<PathBuf> {
    let png = bytes.starts_with(&[0x89, b'P', b'N', b'G']);
    if !png && !bytes.starts_with(&[0xFF, 0xD8]) {
        return None;
    }
    // Named after its contents, so the same picture is kept once.
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h = (h ^ *b as u64).wrapping_mul(0x0100_0000_01b3);
    }
    let dir = dir()?.join("covers");
    std::fs::create_dir_all(&dir).ok()?;
    let p = dir.join(format!("{h:016x}.{}", if png { "png" } else { "jpg" }));
    if !p.is_file() {
        std::fs::write(&p, bytes).ok()?;
    }
    Some(p)
}

/// Designs saved per disc, so a card opens as it was left.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Designs {
    cards: std::collections::BTreeMap<String, Card>,
    labels: std::collections::BTreeMap<String, label::DiscLabel>,
}

fn designs_file() -> Option<PathBuf> {
    dir().map(|d| d.join("designs.json"))
}

fn designs() -> Option<Designs> {
    let text = std::fs::read_to_string(designs_file()?).ok()?;
    serde_json::from_str(&text).ok()
}

pub fn saved_design(key: &str) -> Option<Card> {
    designs()?.cards.get(key).cloned()
}

/// The disc label as it was left for this disc.
pub fn saved_label(key: &str) -> Option<label::DiscLabel> {
    designs()?.labels.get(key).cloned().map(label::DiscLabel::upgraded)
}

/// Keep the card and the disc label for this disc.
pub fn save_design(key: &str, card: &Card, disc_label: &label::DiscLabel) {
    let Some(path) = designs_file() else { return };
    let mut d = designs().unwrap_or_default();
    d.cards.insert(key.to_string(), card.clone());
    d.labels.insert(key.to_string(), disc_label.clone());
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(text) = serde_json::to_string_pretty(&d) {
        let _ = std::fs::write(path, text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(title: &str, secs: f64) -> TrackFacts {
        TrackFacts { title: title.into(), secs, ..Default::default() }
    }

    #[test]
    fn sizes_follow_the_minidisc_case_template() {
        assert_eq!(Style::Standard.width(), 84.5);
        assert_eq!(Style::FoldOut1.width(), 150.5);
        assert_eq!(Style::FoldOut2.width(), 214.5);
        assert_eq!(Style::FrontOnly.width(), 68.0);
    }

    #[test]
    fn an_album_disc_fills_in_its_card() {
        let d = DiscFacts {
            title: "The Night Ferries - Harbour Lights".into(),
            tracks: vec![t("Morning Static", 201.0), t("Cassette Weather", 188.0)],
            groups: vec![],
            modes: vec!["SP".into()],
        };
        let c = from_disc(&d);
        assert_eq!((c.artist.as_str(), c.title.as_str()), ("The Night Ferries", "Harbour Lights"));
        assert_eq!(c.spine_text, "The Night Ferries - Harbour Lights");
        assert_eq!(c.tracks[0].title, "Morning Static");
        assert_eq!(c.tracks[0].time, "3:21");
        assert_eq!(c.total_time(), "6:29");
        assert_eq!(c.tab_text, "SP  ·  6:29");
    }

    #[test]
    fn a_mix_keeps_each_tracks_artist_and_one_artist_is_taken_off() {
        let mix = DiscFacts {
            title: "Summer Mix".into(),
            tracks: vec![t("Low - Lullaby", 60.0), t("Yo La Tengo - Tom Courtenay", 60.0)],
            groups: vec![("Side A".into(), vec![0, 1])],
            ..Default::default()
        };
        let c = from_disc(&mix);
        assert_eq!(c.title, "Summer Mix");
        assert_eq!(c.artist, "");
        assert_eq!(c.tracks[1].title, "Yo La Tengo - Tom Courtenay");
        assert_eq!(c.tracks[0].group, "Side A");
        assert!(c.groups);

        let one = DiscFacts { title: "Trust".into(), tracks: vec![t("Low - Canada", 60.0), t("Low - Point of Disgust", 60.0)], ..Default::default() };
        let c = from_disc(&one);
        assert_eq!((c.artist.as_str(), c.tracks[0].title.as_str()), ("Low", "Canada"));
        assert_eq!(c.spine_text, "Low - Trust");
    }

    #[test]
    fn hi_md_tracks_bring_their_artist_and_album() {
        let d = DiscFacts {
            title: String::new(),
            tracks: vec![
                TrackFacts { title: "Harbour Lights".into(), artist: "Mira Okafor".into(), album: "Tidelines".into(), secs: 241.0 },
                TrackFacts { title: "Salt Road".into(), artist: "Mira Okafor".into(), album: "Tidelines".into(), secs: 198.0 },
            ],
            ..Default::default()
        };
        let c = from_disc(&d);
        assert_eq!((c.artist.as_str(), c.title.as_str()), ("Mira Okafor", "Tidelines"));
    }

    #[test]
    fn times_read_and_write() {
        assert_eq!(parse_time("3:45"), Some(225));
        assert_eq!(parse_time("1:02:03"), Some(3723));
        assert_eq!(parse_time("x"), None);
        assert_eq!(fmt_secs(3723.0), "1:02:03");
    }

    #[test]
    fn colours_from_a_bright_cover_stay_readable() {
        let mut c = Card::default();
        c.colours_from([250, 240, 200]);
        assert!(contrast(c.text, c.background) > 4.5, "{:?}", c.background);
        assert!(contrast(c.accent, c.background) > 3.0);
    }
}
