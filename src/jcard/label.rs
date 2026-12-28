//! Stick-on labels for the disc itself: the cover cut into three pieces.
//! The main label goes on the front of the disc, with a cut-out on its
//! right where two small labels go: one on the metal shutter and one on the
//! recess beside it. The cut-out is a little bigger than they are (the
//! shutter moves), and together the three make up the whole design, the
//! picture and names carrying on across them.
//!
//! The usual sizes: the main label 70 × 66 mm with rounded corners that
//! follow the disc's, its cut-out 23.5 mm from the top and 5 mm from the
//! bottom; the shutter label 26 × 18 mm and the recess label 25 × 17 mm,
//! rounded on their left side; 1 mm of room around them. Every
//! size can be changed. They're printed as they go on the disc, so the
//! sheet shows the finished label.
//!
//! The album, artist, picture, colours and typeface come from the J-card
//! ([`Card`]), so the two always match; only the label's own settings are
//! kept here.

use std::path::Path;

use serde::{Deserialize, Serialize};

use super::font::{fit, Fonts};
use super::layout::{centred, crop_uv, names, wrap_to_fit, Fill, Prim};
use super::shape::{self, Pt};
use super::Card;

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
    /// The shutter label: from the main label's right edge.
    pub right: f32,
    /// The recess label: from the shutter label's left edge (they line up
    /// on the left; the recess label stops short on the right, where the
    /// shutter slides over the recess).
    pub left: f32,
}

impl Default for Piece {
    fn default() -> Self {
        Self { on: true, w: 70.0, h: 66.0, r: 3.0, top: 0.0, right: 0.0, left: 0.0 }
    }
}

/// What the shutter and recess labels show.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SmallArt {
    /// Their part of the main design, so it carries on unbroken.
    #[default]
    #[serde(alias = "Whole")]
    Continue,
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
    /// Room (mm) between the small labels and the edge of the main label's
    /// cut-out.
    pub gap: f32,
    /// The picture on the label.
    pub show_cover: bool,
    /// The whole picture, nothing cut off, the gaps around it filled with
    /// its own edges blurred (else it's enlarged to cover the label, losing
    /// a little at its edges).
    pub whole_picture: bool,
    /// The album and artist in a band across the label (they're always
    /// shown when there's no picture).
    pub main_text: bool,
    /// The band is at the top (else at the bottom, running on into the
    /// recess label).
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
            // With the 1 mm gap: the main label's cut-out starts 23.5 mm
            // from its top and ends 5 mm from its bottom.
            shutter: Piece { on: true, w: 26.0, h: 18.0, r: 2.0, top: 24.5, right: 0.0, left: 0.0 },
            recess: Piece { on: true, w: 25.0, h: 17.0, r: 2.0, top: 43.0, right: 0.0, left: 0.0 },
            gap: 1.0,
            show_cover: true,
            whole_picture: false,
            main_text: false,
            text_top: true,
            small: SmallArt::Continue,
            small_text: true,
        }
    }
}

impl DiscLabel {
    /// A label saved with the sizes that were the usual ones up to 0.1.10
    /// (65 mm high, cut-out 20 mm from the top) gets today's usual sizes;
    /// one with sizes of its own is left as it is.
    pub fn upgraded(mut self) -> Self {
        let old = self.main.h == 65.0 && self.shutter.top == 21.0 && self.recess.top == 40.5;
        let usual = DiscLabel::default();
        let same_pieces = self.main.w == usual.main.w
            && (self.shutter.w, self.shutter.h) == (usual.shutter.w, usual.shutter.h)
            && (self.recess.w, self.recess.h) == (usual.recess.w, usual.recess.h)
            && self.gap == usual.gap;
        if old && same_pieces {
            self.main.h = usual.main.h;
            self.shutter.top = usual.shutter.top;
            self.recess.top = usual.recess.top;
        }
        self
    }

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

    fn smalls(&self) -> impl Iterator<Item = PieceKind> + '_ {
        [PieceKind::Shutter, PieceKind::Recess].into_iter().filter(|k| self.piece(*k).on)
    }

    /// Where a piece's top-left corner sits on the disc, from the main
    /// label's top-left.
    pub fn spot(&self, k: PieceKind) -> (f32, f32) {
        let p = self.piece(k);
        let shutter_left = self.main.w - self.shutter.right - self.shutter.w;
        match k {
            PieceKind::Main => (0.0, 0.0),
            PieceKind::Shutter => (shutter_left, p.top),
            PieceKind::Recess => (shutter_left + p.left, p.top),
        }
    }

    /// Where each piece sits once stuck on, relative to the main label.
    pub fn on_disc(&self) -> Vec<(PieceKind, f32, f32)> {
        PieceKind::ALL.into_iter().filter(|k| self.piece(*k).on).map(|k| (k, self.spot(k).0, self.spot(k).1)).collect()
    }

    /// Where each piece is printed: as they go on the disc, so the sheet
    /// shows the finished label (moved so it starts at 0, 0).
    pub fn printed(&self) -> Vec<(PieceKind, f32, f32)> {
        let spots = self.on_disc();
        let x0 = spots.iter().map(|s| s.1).fold(f32::MAX, f32::min);
        let y0 = spots.iter().map(|s| s.2).fold(f32::MAX, f32::min);
        spots.into_iter().map(|(k, x, y)| (k, x - x0, y - y0)).collect()
    }

    /// The width and height of everything printed for one disc.
    pub fn size(&self) -> (f32, f32) {
        self.printed().iter().fold((0.0f32, 0.0f32), |(w, h), (k, x, y)| {
            let p = self.piece(*k);
            (w.max(x + p.w), h.max(y + p.h))
        })
    }

    /// The main label's cut-out, if the small labels are on: how far in from
    /// the left it starts, and its top and bottom.
    pub fn notch(&self) -> Option<(f32, f32, f32)> {
        let spots: Vec<(PieceKind, f32, f32)> = self.smalls().map(|k| (k, self.spot(k).0, self.spot(k).1)).collect();
        if spots.is_empty() {
            return None;
        }
        let left = spots.iter().map(|s| s.1).fold(f32::MAX, f32::min) - self.gap;
        let top = spots.iter().map(|s| s.2).fold(f32::MAX, f32::min) - self.gap;
        let bottom = spots.iter().map(|(k, _, y)| y + self.piece(*k).h).fold(f32::MIN, f32::max) + self.gap;
        Some((left, top, bottom))
    }

    /// A piece's outline, from its own top-left corner.
    pub fn outline(&self, k: PieceKind) -> Vec<Pt> {
        let p = self.piece(k);
        match (k, self.notch()) {
            (PieceKind::Main, Some((left, top, bottom))) => {
                // The cut-out's corners follow the small labels', with the room added.
                let nr = self.smalls().map(|k| self.piece(k).r).fold(0.0, f32::max) + self.gap;
                shape::notched(p.w, p.h, p.r, left, top, bottom, nr)
            }
            (PieceKind::Main, None) => shape::rounded(0.0, 0.0, p.w, p.h, [p.r; 4]),
            _ => shape::rounded(0.0, 0.0, p.w, p.h, [p.r, 0.0, 0.0, p.r]),
        }
    }

    /// Rectangles that together make up a piece (for drawing on screen).
    fn rects(&self, k: PieceKind) -> Vec<[f32; 4]> {
        let p = self.piece(k);
        match (k, self.notch()) {
            (PieceKind::Main, Some((left, top, bottom))) if left > 0.0 && left < p.w => {
                vec![[0.0, 0.0, left, p.h], [left, 0.0, p.w, top.max(0.0)], [left, bottom.min(p.h), p.w, p.h]]
            }
            _ => vec![[0.0, 0.0, p.w, p.h]],
        }
    }

    /// The line to cut along around a piece at (x, y).
    pub fn cut_line(&self, k: PieceKind, x: f32, y: f32, colour: [u8; 3]) -> Prim {
        Prim::Shape { pts: shape::moved(&self.outline(k), x, y), fill: Fill::Outline(0.12, colour) }
    }
}

/// The shapes for the pieces placed at `spots`.
pub fn pieces(card: &Card, l: &DiscLabel, fonts: &Fonts, cover: Option<(&Path, u32, u32)>, spots: &[(PieceKind, f32, f32)]) -> Vec<Prim> {
    spots.iter().flat_map(|(k, x, y)| piece(card, l, fonts, cover, *k).into_iter().map(|p| p.moved(*x, *y)).collect::<Vec<_>>()).collect()
}

/// One piece's shapes, from its own top-left corner: its part of the whole
/// design, cut to its outline.
pub fn piece(card: &Card, l: &DiscLabel, fonts: &Fonts, cover: Option<(&Path, u32, u32)>, k: PieceKind) -> Vec<Prim> {
    let picture = cover.filter(|_| l.show_cover);
    let outline = l.outline(k);
    let rects = l.rects(k);
    let carry = k == PieceKind::Main || (l.small == SmallArt::Continue && picture.is_some());
    if carry {
        let (x, y) = l.spot(k);
        let rects: Vec<[f32; 4]> = rects.iter().map(|r| [r[0] + x, r[1] + y, r[2] + x, r[3] + y]).collect();
        cut(&design(card, l, fonts, picture), &shape::moved(&outline, x, y), rects).into_iter().map(|p| p.moved(-x, -y)).collect()
    } else {
        cut(&plain(card, l, fonts, k), &outline, rects)
    }
}

/// Shapes cut to an outline: boxes and pictures become shapes, and text is
/// kept inside it.
fn cut(src: &[Prim], outline: &[Pt], rects: Vec<[f32; 4]>) -> Vec<Prim> {
    let mut out = Vec::new();
    let mut inside = Vec::new();
    for p in src {
        match p {
            Prim::Rect { x, y, w, h, colour } => {
                let pts = shape::clip(outline, [*x, *y, x + w, y + h]);
                if !pts.is_empty() {
                    out.push(Prim::Shape { pts, fill: Fill::Colour(*colour) });
                }
            }
            Prim::Image { x, y, w, h, path, uv } => {
                let pts = shape::clip(outline, [*x, *y, x + w, y + h]);
                if !pts.is_empty() {
                    out.push(Prim::Shape { pts, fill: Fill::Picture { path: path.clone(), uv: *uv, at: [*x, *y, *w, *h] } });
                }
            }
            // Text that comes nowhere near the piece is left off. (A rough
            // reach is enough: what's kept is cut to the outline anyway.)
            Prim::Text { x, y, size, text, angle, .. } if *angle == 0.0 => {
                let reach = [*x, y - size, x + size * 0.75 * text.chars().count() as f32, y + size * 0.3];
                if rects.iter().any(|r| reach[0] < r[2] && reach[2] > r[0] && reach[1] < r[3] && reach[3] > r[1]) {
                    inside.push(p.clone());
                }
            }
            other => inside.push(other.clone()),
        }
    }
    if !inside.is_empty() {
        out.push(Prim::Clip { area: outline.to_vec(), rects, prims: inside });
    }
    out
}

/// The whole design across the main label (before it's cut into pieces):
/// the background, the picture and the names.
fn design(card: &Card, l: &DiscLabel, fonts: &Fonts, picture: Option<(&Path, u32, u32)>) -> Vec<Prim> {
    let (w, h) = (l.main.w, l.main.h);
    let mut out = vec![Prim::Rect { x: 0.0, y: 0.0, w, h, colour: card.background }];
    match picture {
        Some((path, iw, ih)) => {
            let text = l.main_text && !(card.title.trim().is_empty() && card.artist.trim().is_empty());
            let band = 12.0f32.min(h);
            if l.whole_picture {
                // The whole picture in the space the names' band leaves, the
                // gaps blended in (as it is, if it already fits).
                let (py, ph) = match (text, l.text_top) {
                    (true, true) => (band, h - band),
                    (true, false) => (0.0, h - band),
                    _ => (0.0, h),
                };
                match super::blend::blended(path, iw, ih, w, ph) {
                    Some(p) => out.push(Prim::Image { x: 0.0, y: py, w, h: ph, path: p, uv: [0.0, 0.0, 1.0, 1.0] }),
                    None => out.push(Prim::Image { x: 0.0, y: py, w, h: ph, path: path.to_path_buf(), uv: crop_uv(iw, ih, w, ph) }),
                }
            } else {
                out.push(Prim::Image { x: 0.0, y: 0.0, w, h, path: path.to_path_buf(), uv: crop_uv(iw, ih, w, h) });
            }
            if text {
                // A band of the background colour, so the names can be read.
                let y = if l.text_top { 0.0 } else { h - band };
                out.push(Prim::Rect { x: 0.0, y, w, h: band, colour: card.background });
                names(fonts, card, w / 2.0, y + 1.6, w - 2.0 * MARGIN, &mut out);
            }
        }
        None => big_names(card, l, fonts, &mut out),
    }
    out
}

/// A plain shutter or recess label: the background, with the album (on the
/// shutter) or the artist (on the recess).
fn plain(card: &Card, l: &DiscLabel, fonts: &Fonts, k: PieceKind) -> Vec<Prim> {
    let p = l.piece(k);
    let (w, h) = (p.w, p.h);
    let mut out = vec![Prim::Rect { x: 0.0, y: 0.0, w, h, colour: card.background }];
    if !l.small_text {
        return out;
    }
    let (title, artist) = (card.title.trim(), card.artist.trim());
    let text = match k {
        PieceKind::Shutter if !title.is_empty() => title,
        _ if !artist.is_empty() => artist,
        _ => title,
    };
    if text.is_empty() {
        return out;
    }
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
    out
}

/// No picture: the album large, the artist under it, clear of the cut-out.
fn big_names(card: &Card, l: &DiscLabel, fonts: &Fonts, out: &mut Vec<Prim>) {
    let (w, h) = (l.main.w, l.main.h);
    let room = match l.notch() {
        Some((left, _, _)) if left > 30.0 => left,
        _ => w,
    };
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

    fn texts(p: &[Prim]) -> Vec<String> {
        let mut out = Vec::new();
        for p in p {
            match p {
                Prim::Text { text, .. } => out.push(text.clone()),
                Prim::Clip { prims, .. } => out.extend(texts(prims)),
                _ => {}
            }
        }
        out
    }

    #[test]
    fn the_usual_sizes() {
        let l = DiscLabel::default();
        assert_eq!((l.main.w, l.main.h), (70.0, 66.0));
        assert_eq!((l.shutter.w, l.shutter.h), (26.0, 18.0));
        assert_eq!((l.recess.w, l.recess.h), (25.0, 17.0));
        // Printed together as they go on the disc: the main label's size.
        assert_eq!(l.size(), (70.0, 66.0));
        for (k, x, y) in l.on_disc() {
            let p = l.piece(k);
            assert!(x >= 0.0 && y >= 0.0 && x + p.w <= 70.01 && y + p.h <= 66.01, "{k:?}");
        }
        // The cut-out: 23.5 mm from the top, 5 mm from the bottom.
        let (_, top, bottom) = l.notch().unwrap();
        assert_eq!((top, l.main.h - bottom), (23.5, 5.0));
    }

    #[test]
    fn labels_saved_with_the_old_usual_sizes_get_the_new_ones() {
        let mut old = DiscLabel::default();
        old.main.h = 65.0;
        old.shutter.top = 21.0;
        old.recess.top = 40.5;
        old.show_cover = false;
        let up = old.clone().upgraded();
        assert_eq!(up, DiscLabel { show_cover: false, ..DiscLabel::default() });
        // Sizes of its own are kept.
        let mut own = old;
        own.main.w = 68.0;
        assert_eq!(own.clone().upgraded(), own);
    }

    #[test]
    fn the_main_label_has_room_cut_out_for_the_small_ones() {
        let l = DiscLabel::default();
        let (left, top, bottom) = l.notch().unwrap();
        assert_eq!((left, top, bottom), (70.0 - 26.0 - 1.0, 23.5, 43.0 + 17.0 + 1.0));
        let main = shape::area(&l.outline(PieceKind::Main)).abs();
        let whole = shape::area(&shape::rounded(0.0, 0.0, 70.0, 66.0, [3.0; 4])).abs();
        let small = |k| shape::area(&l.outline(k)).abs();
        // Taken away: more than the small labels cover (the room around them).
        assert!(whole - main > small(PieceKind::Shutter) + small(PieceKind::Recess) + 20.0, "{}", whole - main);
        // No main label, no cut-out to make room in... but the small ones still sit apart.
        let mut alone = l.clone();
        alone.main.on = false;
        let spots = alone.printed();
        assert_eq!(spots[0], (PieceKind::Shutter, 0.0, 0.0));
        // Lined up on the left: the recess label stops 1 mm short on the right.
        assert_eq!(spots[1], (PieceKind::Recess, 0.0, 18.5));
        let (sx, _) = l.spot(PieceKind::Shutter);
        let (rx, _) = l.spot(PieceKind::Recess);
        assert_eq!((sx, rx), (44.0, 44.0));
        assert_eq!(rx + l.recess.w, 69.0);
    }

    #[test]
    fn names_at_the_bottom_run_on_into_the_recess_label() {
        let card = Card { title: "The Best of the Night Ferries".into(), artist: "The Night Ferries".into(), cover: Some("x.png".into()), ..Default::default() };
        let l = DiscLabel { main_text: true, text_top: false, ..Default::default() };
        let fonts = font::load("");
        let cover = Some((Path::new("x.png"), 500, 500));
        let recess = piece(&card, &l, &fonts, cover, PieceKind::Recess);
        // The band and the end of the names are on the recess label too.
        assert!(recess.iter().any(|p| matches!(p, Prim::Shape { fill: Fill::Colour(c), .. } if *c == card.background)));
        assert!(texts(&recess).iter().any(|t| t.contains("Night Ferries")), "{:?}", texts(&recess));
        // With the band at the top, the recess shows just the picture.
        let top = DiscLabel { main_text: true, ..Default::default() };
        assert!(texts(&piece(&card, &top, &fonts, cover, PieceKind::Recess)).is_empty());
    }

    #[test]
    fn without_a_picture_the_names_are_shown() {
        let card = Card { title: "Harbour Lights".into(), artist: "The Night Ferries".into(), ..Default::default() };
        let l = DiscLabel::default();
        let fonts = font::load("");
        let prims = pieces(&card, &l, &fonts, None, &l.printed());
        let texts = texts(&prims);
        // Large on the main label (over two lines), and on the small ones.
        assert!(texts.starts_with(&["Harbour".to_string(), "Lights".to_string(), "The Night Ferries".to_string()]), "{texts:?}");
        assert!(texts.len() > 3, "the shutter and recess say something too: {texts:?}");
    }
}
