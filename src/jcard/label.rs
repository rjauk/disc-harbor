//! Stick-on labels for the disc itself: the cover cut into three pieces.
//! The main label goes on the front of the disc, and two small ones go on
//! the metal shutter and on the recess beside it, so the picture carries on
//! across all three when they're stuck on.
//!
//! The usual sizes: the main label 70 × 65 mm with rounded corners that
//! follow the disc's; the shutter label 26 × 18 mm and the recess label
//! 25 × 17 mm, rounded on their left side. Every size can be changed.
//!
//! The album, artist, picture, colours and typeface come from the J-card
//! ([`Card`]), so the two always match; only the label's own settings are
//! kept here.

use std::path::Path;

use serde::{Deserialize, Serialize};

use super::font::{fit, Fonts};
use super::layout::{centred, crop_uv, names, wrap_to_fit, Fill, Prim};
use super::Card;

/// Room between the pieces when printed.
pub const GAP: f32 = 3.0;

/// Room kept clear inside a label's edge for text.
const MARGIN: f32 = 3.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PieceKind {
    Main,
    Shutter,
    Recess,
}

impl PieceKind {
    pub const ALL: [PieceKind; 3] = [PieceKind::Main, PieceKind::Shutter, PieceKind::Recess];

    pub fn name(self) -> &'static str {
        match self {
            PieceKind::Main => "Main label",
            PieceKind::Shutter => "Shutter label",
            PieceKind::Recess => "Recess label",
        }
    }
}

/// One piece of the label: its size and corner, and (for the two small
/// ones) where it sits on the front, measured from the main label's top
/// and right edges.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Piece {
    pub on: bool,
    pub w: f32,
    pub h: f32,
    /// Corner radius (mm): all four corners on the main label, the left two
    /// on the small ones.
    pub r: f32,
    pub top: f32,
    pub right: f32,
}

impl Default for Piece {
    fn default() -> Self {
        Self { on: true, w: 70.0, h: 65.0, r: 3.0, top: 0.0, right: 0.0 }
    }
}

/// What the shutter and recess labels show.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SmallArt {
    /// The part of the picture they cover, so it carries on unbroken.
    #[default]
    Continue,
    /// The whole picture, small.
    Whole,
    /// The background colour (with the album and artist if wanted).
    Plain,
}

/// A disc label's own settings.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DiscLabel {
    pub main: Piece,
    pub shutter: Piece,
    pub recess: Piece,
    /// The picture on the main label.
    pub show_cover: bool,
    /// The album and artist in a band across the main label (they're always
    /// shown when there's no picture).
    pub main_text: bool,
    /// The band is at the top (else at the bottom).
    pub text_top: bool,
    pub small: SmallArt,
    /// The album on the shutter and the artist on the recess, when they're
    /// plain.
    pub small_text: bool,
}

impl Default for DiscLabel {
    fn default() -> Self {
        Self {
            main: Piece::default(),
            shutter: Piece { on: true, w: 26.0, h: 18.0, r: 2.0, top: 21.0, right: 0.0 },
            recess: Piece { on: true, w: 25.0, h: 17.0, r: 2.0, top: 40.5, right: 0.0 },
            show_cover: true,
            main_text: false,
            text_top: true,
            small: SmallArt::Continue,
            small_text: true,
        }
    }
}

impl DiscLabel {
    pub fn piece(&self, k: PieceKind) -> &Piece {
        match k {
            PieceKind::Main => &self.main,
            PieceKind::Shutter => &self.shutter,
            PieceKind::Recess => &self.recess,
        }
    }

    pub fn piece_mut(&mut self, k: PieceKind) -> &mut Piece {
        match k {
            PieceKind::Main => &mut self.main,
            PieceKind::Shutter => &mut self.shutter,
            PieceKind::Recess => &mut self.recess,
        }
    }

    /// Where each piece is printed (its top-left, mm): the main label, with
    /// the two small ones side by side under it.
    pub fn printed(&self) -> Vec<(PieceKind, f32, f32)> {
        let mut out = Vec::new();
        let mut y = 0.0;
        if self.main.on {
            out.push((PieceKind::Main, 0.0, 0.0));
            y = self.main.h + GAP;
        }
        let mut x = 0.0;
        for k in [PieceKind::Shutter, PieceKind::Recess] {
            let p = self.piece(k);
            if p.on {
                out.push((k, x, y));
                x += p.w + GAP;
            }
        }
        out
    }

    /// Where each piece sits once stuck on, relative to the main label.
    pub fn on_disc(&self) -> Vec<(PieceKind, f32, f32)> {
        PieceKind::ALL.into_iter().filter(|k| self.piece(*k).on).map(|k| (k, self.spot(k).0, self.spot(k).1)).collect()
    }

    fn spot(&self, k: PieceKind) -> (f32, f32) {
        let p = self.piece(k);
        match k {
            PieceKind::Main => (0.0, 0.0),
            _ => (self.main.w - p.right - p.w, p.top),
        }
    }

    /// The width and height of everything printed for one disc.
    pub fn size(&self) -> (f32, f32) {
        self.extent(&self.printed())
    }

    pub fn extent(&self, spots: &[(PieceKind, f32, f32)]) -> (f32, f32) {
        spots.iter().fold((0.0f32, 0.0f32), |(w, h), (k, x, y)| {
            let p = self.piece(*k);
            (w.max(x + p.w), h.max(y + p.h))
        })
    }

    /// A piece's corner radii: top-left, top-right, bottom-right, bottom-left.
    pub fn radii(&self, k: PieceKind) -> [f32; 4] {
        let p = self.piece(k);
        let r = p.r.clamp(0.0, p.w.min(p.h) / 2.0);
        match k {
            PieceKind::Main => [r; 4],
            _ => [r, 0.0, 0.0, r],
        }
    }

    /// The line to cut along around a piece at (x, y).
    pub fn outline(&self, k: PieceKind, x: f32, y: f32, colour: [u8; 3]) -> Prim {
        let p = self.piece(k);
        Prim::Rounded { x, y, w: p.w, h: p.h, r: self.radii(k), fill: Fill::Outline(0.12, colour) }
    }
}

/// The shapes for the pieces placed at `spots`.
pub fn pieces(card: &Card, l: &DiscLabel, fonts: &Fonts, cover: Option<(&Path, u32, u32)>, spots: &[(PieceKind, f32, f32)]) -> Vec<Prim> {
    spots.iter().flat_map(|(k, x, y)| piece(card, l, fonts, cover, *k).into_iter().map(|p| p.moved(*x, *y)).collect::<Vec<_>>()).collect()
}

/// One piece's shapes, from its own top-left corner.
pub fn piece(card: &Card, l: &DiscLabel, fonts: &Fonts, cover: Option<(&Path, u32, u32)>, k: PieceKind) -> Vec<Prim> {
    let p = *l.piece(k);
    let r = l.radii(k);
    let (w, h) = (p.w, p.h);
    let mut out = vec![Prim::Rounded { x: 0.0, y: 0.0, w, h, r, fill: Fill::Colour(card.background) }];
    let picture = cover.filter(|_| l.show_cover);
    match k {
        PieceKind::Main => match picture {
            Some((path, iw, ih)) => {
                out.push(Prim::Rounded { x: 0.0, y: 0.0, w, h, r, fill: Fill::Picture(path.to_path_buf(), crop_uv(iw, ih, w, h)) });
                if l.main_text && !(card.title.trim().is_empty() && card.artist.trim().is_empty()) {
                    // A band of the background colour, so the names can be read.
                    let band = 12.0f32.min(h);
                    let (y, br) = if l.text_top { (0.0, [r[0], r[1], 0.0, 0.0]) } else { (h - band, [0.0, 0.0, r[2], r[3]]) };
                    out.push(Prim::Rounded { x: 0.0, y, w, h: band, r: br, fill: Fill::Colour(card.background) });
                    names(fonts, card, w / 2.0, y + 1.6, w - 2.0 * MARGIN, &mut out);
                }
            }
            None => big_names(card, l, fonts, w, h, &mut out),
        },
        PieceKind::Shutter | PieceKind::Recess => {
            let art = picture.filter(|_| l.small != SmallArt::Plain);
            match art {
                Some((path, iw, ih)) => {
                    let uv = if l.small == SmallArt::Continue { carried_on(l, k, iw, ih) } else { crop_uv(iw, ih, w, h) };
                    out.push(Prim::Rounded { x: 0.0, y: 0.0, w, h, r, fill: Fill::Picture(path.to_path_buf(), uv) });
                }
                None if l.small_text => {
                    let (title, artist) = (card.title.trim(), card.artist.trim());
                    let text = match k {
                        PieceKind::Shutter if !title.is_empty() => title,
                        _ if !artist.is_empty() => artist,
                        _ => title,
                    };
                    if !text.is_empty() {
                        let left = p.r.max(1.5);
                        let inner = (w - left - 1.5).max(4.0);
                        let bold = k == PieceKind::Shutter;
                        let f = if bold { &fonts.bold } else { &fonts.regular };
                        let (size, lines) = wrap_to_fit(f, text, inner, 2, 4.0, 1.6);
                        let line_h = size * 1.2;
                        let block = (lines.len() as f32 - 1.0) * line_h + f.cap(size);
                        let mut y = (h - block) / 2.0 + f.cap(size);
                        let colour = if bold { card.text } else { card.accent };
                        for line in &lines {
                            out.push(centred(f, line, size, left + inner / 2.0, y, bold, colour));
                            y += line_h;
                        }
                    }
                }
                None => {}
            }
        }
    }
    out
}

/// The part of the main label's picture a small label covers once stuck on.
fn carried_on(l: &DiscLabel, k: PieceKind, iw: u32, ih: u32) -> [f32; 4] {
    let m = l.main;
    let p = l.piece(k);
    let [u0, v0, u1, v1] = crop_uv(iw, ih, m.w, m.h);
    let (x, y) = l.spot(k);
    let u = |mm: f32| (u0 + (mm / m.w) * (u1 - u0)).clamp(0.0, 1.0);
    let v = |mm: f32| (v0 + (mm / m.h) * (v1 - v0)).clamp(0.0, 1.0);
    [u(x), v(y), u(x + p.w), v(y + p.h)]
}

/// No picture: the album large, the artist under it, clear of the small
/// labels on the right.
fn big_names(card: &Card, l: &DiscLabel, fonts: &Fonts, w: f32, h: f32, out: &mut Vec<Prim>) {
    let avoid = [PieceKind::Shutter, PieceKind::Recess].iter().filter(|k| l.piece(**k).on).map(|k| l.piece(*k).w + l.piece(*k).right).fold(0.0f32, f32::max);
    let room = if w - avoid > 30.0 { w - avoid } else { w };
    let inner = room - 2.0 * MARGIN;
    let cx = room / 2.0;
    let (title, artist) = (card.title.trim(), card.artist.trim());
    let main = if title.is_empty() { artist } else { title };
    let main = if main.is_empty() { "MiniDisc" } else { main };
    let f = &fonts.bold;
    let (size, lines) = wrap_to_fit(f, main, inner, 4, 8.0, 3.0);
    let sub = if title.is_empty() { "" } else { artist };
    let sub_size = super::font::size_to_fit(&fonts.regular, sub, (size * 0.55).clamp(2.4, 4.0), 1.8, inner);
    let line_h = size * 1.15;
    let block = lines.len() as f32 * line_h + if sub.is_empty() { 0.0 } else { sub_size * 1.8 };
    let mut y = (h - block) / 2.0 + f.cap(size);
    for line in &lines {
        out.push(centred(f, line, size, cx, y, true, card.text));
        y += line_h;
    }
    if !sub.is_empty() {
        y += sub_size * 0.6;
        out.push(centred(&fonts.regular, &fit(&fonts.regular, sub, sub_size, inner), sub_size, cx, y, false, card.accent));
    }
}

#[cfg(test)]
mod tests {
    use super::super::font;
    use super::*;

    #[test]
    fn the_usual_sizes() {
        let l = DiscLabel::default();
        assert_eq!((l.main.w, l.main.h), (70.0, 65.0));
        assert_eq!((l.shutter.w, l.shutter.h), (26.0, 18.0));
        assert_eq!((l.recess.w, l.recess.h), (25.0, 17.0));
        assert_eq!(l.radii(PieceKind::Shutter), [2.0, 0.0, 0.0, 2.0]);
        // Printed: the main label with the small ones under it.
        assert_eq!(l.size(), (70.0, 65.0 + GAP + 18.0));
        // Stuck on: the small ones inside the main label, at its right edge.
        for (k, x, y) in l.on_disc() {
            let p = l.piece(k);
            assert!(x >= 0.0 && y >= 0.0 && x + p.w <= 70.01 && y + p.h <= 65.01, "{k:?}");
        }
    }

    #[test]
    fn the_small_labels_carry_the_picture_on() {
        let l = DiscLabel::default();
        // A square picture on a 70 × 65 label: cut top and bottom.
        let [u0, v0, u1, v1] = carried_on(&l, PieceKind::Shutter, 1000, 1000);
        assert!((u1 - 1.0).abs() < 0.001, "flush with the right edge");
        assert!((u1 - u0 - 26.0 / 70.0).abs() < 0.001);
        let main = crop_uv(1000, 1000, 70.0, 65.0);
        let per_mm = (main[3] - main[1]) / 65.0;
        assert!((v0 - (main[1] + 21.0 * per_mm)).abs() < 0.001);
        assert!((v1 - v0 - 18.0 * per_mm).abs() < 0.001);
    }

    #[test]
    fn switched_off_pieces_are_left_out() {
        let mut l = DiscLabel::default();
        l.main.on = false;
        let spots = l.printed();
        assert_eq!(spots.len(), 2);
        assert_eq!(spots[0], (PieceKind::Shutter, 0.0, 0.0));
        assert_eq!(l.size(), (26.0 + GAP + 25.0, 18.0));
    }

    #[test]
    fn without_a_picture_the_names_are_shown() {
        let card = Card { title: "Harbour Lights".into(), artist: "The Night Ferries".into(), ..Default::default() };
        let l = DiscLabel::default();
        let fonts = font::load("");
        let prims = pieces(&card, &l, &fonts, None, &l.printed());
        let texts: Vec<&str> = prims.iter().filter_map(|p| if let Prim::Text { text, .. } = p { Some(text.as_str()) } else { None }).collect();
        // Large on the main label (over two lines), and on the small ones.
        assert!(texts.starts_with(&["Harbour", "Lights", "The Night Ferries"]), "{texts:?}");
        assert!(texts.len() > 3, "the shutter and recess say something too: {texts:?}");
        // Text stays inside its piece.
        for p in &prims {
            if let Prim::Text { x, y, .. } = p {
                assert!(*x >= 0.0 && *x <= 70.0 && *y >= 0.0 && *y <= l.size().1, "{p:?}");
            }
        }
    }
}
