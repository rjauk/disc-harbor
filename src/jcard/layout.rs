//! Where everything goes on a card, in millimetres from its top-left corner
//! (y downwards). The same list of shapes is drawn in the preview and
//! written to the PDF.

use std::path::{Path, PathBuf};

use super::font::{fit, size_to_fit, Face, Fonts};
use super::shape::Pt;
use super::{Card, CoverFit, Panel, HEIGHT};

#[derive(Clone, Debug, PartialEq)]
pub enum Prim {
    Rect { x: f32, y: f32, w: f32, h: f32, colour: [u8; 3] },
    Line { a: [f32; 2], b: [f32; 2], width: f32, colour: [u8; 3], dashed: bool },
    /// A picture, showing the part `uv` (u0, v0, u1, v1, from 0 to 1).
    Image { x: f32, y: f32, w: f32, h: f32, path: PathBuf, uv: [f32; 4] },
    /// Text starting at (x, y) on its baseline, turned `angle` degrees
    /// clockwise (90: reads top to bottom; -90: bottom to top).
    Text { x: f32, y: f32, size: f32, bold: bool, colour: [u8; 3], text: String, angle: f32 },
    /// A shape (a closed outline, see [`super::shape`]): filled, showing a
    /// picture, or just its edge.
    Shape { pts: Vec<Pt>, fill: Fill },
    /// Shapes shown only inside the outline `area`. `rects` are rectangles
    /// that together make it up, for drawing on screen (which can only cut
    /// to rectangles).
    Clip { area: Vec<Pt>, rects: Vec<[f32; 4]>, prims: Vec<Prim> },
}

/// What's inside a [`Prim::Shape`].
#[derive(Clone, Debug, PartialEq)]
pub enum Fill {
    Colour([u8; 3]),
    /// A picture placed over the box `at` (x, y, w, h), showing its part
    /// `uv` as in [`Prim::Image`], and seen only inside the shape.
    Picture { path: PathBuf, uv: [f32; 4], at: [f32; 4] },
    /// Just its edge: a line this wide (mm), in this colour.
    Outline(f32, [u8; 3]),
}

/// Shapes drawn with one typeface (a card's own).
#[derive(Clone)]
pub struct Group {
    pub fonts: std::sync::Arc<Fonts>,
    pub prims: Vec<Prim>,
}

impl Prim {
    pub fn moved(&self, dx: f32, dy: f32) -> Prim {
        let mut p = self.clone();
        match &mut p {
            Prim::Rect { x, y, .. } | Prim::Image { x, y, .. } | Prim::Text { x, y, .. } => {
                *x += dx;
                *y += dy;
            }
            Prim::Shape { pts, fill } => {
                *pts = super::shape::moved(pts, dx, dy);
                if let Fill::Picture { at, .. } = fill {
                    at[0] += dx;
                    at[1] += dy;
                }
            }
            Prim::Clip { area, rects, prims } => {
                *area = super::shape::moved(area, dx, dy);
                for r in rects.iter_mut() {
                    *r = [r[0] + dx, r[1] + dy, r[2] + dx, r[3] + dy];
                }
                *prims = prims.iter().map(|p| p.moved(dx, dy)).collect();
            }
            Prim::Line { a, b, .. } => {
                a[0] += dx;
                a[1] += dy;
                b[0] += dx;
                b[1] += dy;
            }
        }
        p
    }
}

/// Where each panel starts, and how wide it is.
pub fn panel_spans(card: &Card) -> Vec<(Panel, f32, f32)> {
    let mut x = 0.0;
    card.style
        .panels()
        .into_iter()
        .map(|(p, w)| {
            let s = (p, x, w);
            x += w;
            s
        })
        .collect()
}

/// The fold lines (x positions between panels).
pub fn folds(card: &Card) -> Vec<f32> {
    let spans = panel_spans(card);
    spans.iter().skip(1).map(|(_, x, _)| *x).collect()
}

/// The part of a picture `iw` x `ih` that fills a `w` x `h` box (cut evenly
/// from both sides).
pub fn crop_uv(iw: u32, ih: u32, w: f32, h: f32) -> [f32; 4] {
    if iw == 0 || ih == 0 || w <= 0.0 || h <= 0.0 {
        return [0.0, 0.0, 1.0, 1.0];
    }
    let (a, want) = (iw as f32 / ih as f32, w / h);
    if a > want {
        let keep = want / a;
        [(1.0 - keep) / 2.0, 0.0, (1.0 + keep) / 2.0, 1.0]
    } else {
        let keep = a / want;
        [0.0, (1.0 - keep) / 2.0, 1.0, (1.0 + keep) / 2.0]
    }
}

const MARGIN: f32 = 3.5;

/// The shapes for `card`. `cover` is its picture and the picture's size in
/// pixels, when it has one that can be read.
pub fn card(card: &Card, fonts: &Fonts, cover: Option<(&Path, u32, u32)>) -> Vec<Prim> {
    let mut out = vec![Prim::Rect { x: 0.0, y: 0.0, w: card.style.width(), h: HEIGHT, colour: card.background }];
    let mut list_regions = Vec::new();
    for (panel, x, w) in panel_spans(card) {
        match panel {
            Panel::Tab if card.tab && !card.tab_text.trim().is_empty() => {
                let f = &fonts.regular;
                let size = size_to_fit(f, card.tab_text.trim(), 2.6, 1.4, HEIGHT - 2.0 * MARGIN).min(cap_limit(f, w * 0.42));
                let text = fit(f, card.tab_text.trim(), size, HEIGHT - 2.0 * MARGIN);
                out.push(across(f, &text, size, x + w / 2.0, HEIGHT / 2.0, card.spine_down, false, card.accent));
            }
            Panel::Spine if card.spine && !card.spine_text.trim().is_empty() => {
                let f = &fonts.bold;
                let size = size_to_fit(f, card.spine_text.trim(), 3.2, 1.4, HEIGHT - 2.0 * MARGIN).min(cap_limit(f, w * 0.5));
                let text = fit(f, card.spine_text.trim(), size, HEIGHT - 2.0 * MARGIN);
                out.push(across(f, &text, size, x + w / 2.0, HEIGHT / 2.0, card.spine_down, true, card.text));
            }
            Panel::Front => front(card, fonts, cover, x, w, &mut out, &mut list_regions),
            Panel::Fold(_) => {
                if card.list {
                    list_regions.push(Region { x: x + MARGIN, y: MARGIN, w: w - 2.0 * MARGIN, h: HEIGHT - 2.0 * MARGIN });
                }
            }
            _ => {}
        }
    }
    if !list_regions.is_empty() {
        track_list(card, fonts, &list_regions, &mut out);
    }
    out
}

/// The biggest size whose capitals fit across a strip `room` wide.
fn cap_limit(f: &Face, room: f32) -> f32 {
    room / (f.cap_height / f.upem).max(0.1)
}

/// Text running along a narrow upright strip (the spine or tab), centred.
#[allow(clippy::too_many_arguments)]
fn across(f: &Face, text: &str, size: f32, cx: f32, cy: f32, down: bool, bold: bool, colour: [u8; 3]) -> Prim {
    let (w, cap) = (f.width(text, size), f.cap(size));
    if down {
        // Turned clockwise: the letters' tops face right.
        Prim::Text { x: cx - cap / 2.0, y: cy - w / 2.0, size, bold, colour, text: text.into(), angle: 90.0 }
    } else {
        Prim::Text { x: cx + cap / 2.0, y: cy + w / 2.0, size, bold, colour, text: text.into(), angle: -90.0 }
    }
}

/// A line of text centred on `cx`, its baseline at `y`.
pub(super) fn centred(f: &Face, text: &str, size: f32, cx: f32, y: f32, bold: bool, colour: [u8; 3]) -> Prim {
    Prim::Text { x: cx - f.width(text, size) / 2.0, y, size, bold, colour, text: text.into(), angle: 0.0 }
}

fn front(card: &Card, fonts: &Fonts, cover: Option<(&Path, u32, u32)>, x: f32, w: f32, out: &mut Vec<Prim>, list: &mut Vec<Region>) {
    let cx = x + w / 2.0;
    let inner = w - 2.0 * MARGIN;
    if card.front_tracks && card.list && !card.style.has_folds() {
        list.push(Region { x: x + MARGIN, y: MARGIN, w: inner, h: HEIGHT - 2.0 * MARGIN });
        return;
    }
    let picture = cover.filter(|_| card.show_cover);
    let (title, artist) = (card.title.trim(), card.artist.trim());
    let any_text = card.front_text && !(title.is_empty() && artist.is_empty());
    match picture {
        Some((path, iw, ih)) if card.cover_fit == CoverFit::Blend => {
            // The picture whole above the names' band, the gaps blended in.
            let band = if any_text { 13.0 } else { 0.0 };
            let h = HEIGHT - band;
            match super::blend::blended(path, iw, ih, w, h) {
                Some(p) => out.push(Prim::Image { x, y: 0.0, w, h, path: p, uv: [0.0, 0.0, 1.0, 1.0] }),
                // Already the right shape (or unreadable): as it is.
                None => out.push(Prim::Image { x, y: 0.0, w, h, path: path.to_path_buf(), uv: crop_uv(iw, ih, w, h) }),
            }
            if any_text {
                out.push(Prim::Rect { x, y: h, w, h: band, colour: card.background });
                names(fonts, card, cx, h + 1.2, inner, out);
            }
        }
        Some((path, iw, ih)) if card.cover_fit == CoverFit::Fill => {
            out.push(Prim::Image { x, y: 0.0, w, h: HEIGHT, path: path.to_path_buf(), uv: crop_uv(iw, ih, w, HEIGHT) });
            if any_text {
                // A band across the bottom, so the names can be read.
                let band = 13.0;
                out.push(Prim::Rect { x, y: HEIGHT - band, w, h: band, colour: card.background });
                names(fonts, card, cx, HEIGHT - band + 1.2, inner, out);
            }
        }
        Some((path, iw, ih)) => {
            let side = inner;
            let top = if any_text { MARGIN } else { (HEIGHT - side) / 2.0 };
            out.push(Prim::Image { x: x + MARGIN, y: top, w: side, h: side, path: path.to_path_buf(), uv: crop_uv(iw, ih, side, side) });
            if any_text {
                names(fonts, card, cx, top + side + 0.9, inner, out);
            }
        }
        None => {
            // No picture: the names, large, in the middle.
            let main = if title.is_empty() { artist } else { title };
            let main = if main.is_empty() { "MiniDisc" } else { main };
            let f = &fonts.bold;
            let (size, lines) = wrap_to_fit(f, main, inner, 3, 8.0, 3.0);
            let sub = if title.is_empty() || !card.front_text { "" } else { artist };
            let sub_size = (size * 0.55).clamp(2.4, 4.0);
            let sub_size = size_to_fit(&fonts.regular, sub, sub_size, 1.8, inner);
            let line_h = size * 1.15;
            let block = lines.len() as f32 * line_h + if sub.is_empty() { 0.0 } else { sub_size * 1.8 };
            let mut y = (HEIGHT - block) / 2.0 + f.cap(size);
            for l in &lines {
                out.push(centred(f, l, size, cx, y, true, card.text));
                y += line_h;
            }
            if !sub.is_empty() {
                y += sub_size * 0.6;
                let s = fit(&fonts.regular, sub, sub_size, inner);
                out.push(centred(&fonts.regular, &s, sub_size, cx, y, false, card.accent));
            }
        }
    }
}

/// The album (bold) and artist under the picture, from `top`.
pub(super) fn names(fonts: &Fonts, card: &Card, cx: f32, top: f32, width: f32, out: &mut Vec<Prim>) {
    let (title, artist) = (card.title.trim(), card.artist.trim());
    let mut y = top;
    if !title.is_empty() {
        let size = size_to_fit(&fonts.bold, title, 3.4, 2.0, width);
        y += fonts.bold.cap(size);
        out.push(centred(&fonts.bold, &fit(&fonts.bold, title, size, width), size, cx, y, true, card.text));
        y += 1.3;
    }
    if !artist.is_empty() {
        let size = size_to_fit(&fonts.regular, artist, 2.6, 1.8, width);
        y += fonts.regular.cap(size);
        out.push(centred(&fonts.regular, &fit(&fonts.regular, artist, size, width), size, cx, y, false, card.accent));
    }
}

/// `text` broken into at most `max_lines` lines of `width`, at the biggest
/// size from `max` to `min` that manages it.
pub(super) fn wrap_to_fit(f: &Face, text: &str, width: f32, max_lines: usize, max: f32, min: f32) -> (f32, Vec<String>) {
    let mut size = max;
    loop {
        let lines = wrap(f, text, size, width);
        if lines.len() <= max_lines && lines.iter().all(|l| f.width(l, size) <= width) || size <= min {
            let lines = lines.into_iter().take(max_lines).map(|l| fit(f, &l, size, width)).collect();
            return (size, lines);
        }
        size -= 0.25;
    }
}

/// Words laid into lines no wider than `width`.
pub fn wrap(f: &Face, text: &str, size: f32, width: f32) -> Vec<String> {
    let mut lines = Vec::new();
    for para in text.lines() {
        let mut line = String::new();
        for word in para.split_whitespace() {
            let next = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
            if !line.is_empty() && f.width(&next, size) > width {
                lines.push(std::mem::take(&mut line));
                line = word.to_string();
            } else {
                line = next;
            }
        }
        lines.push(line);
    }
    lines
}

#[derive(Clone, Copy, Debug)]
struct Region {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

enum Item {
    Heading(String),
    Track { n: usize, title: String, time: String },
    Total(String),
}

/// The track list, as big as it can be while still fitting the panels.
fn track_list(card: &Card, fonts: &Fonts, regions: &[Region], out: &mut Vec<Prim>) {
    let mut items = Vec::new();
    for (i, t) in card.tracks.iter().enumerate().filter(|(_, t)| t.on) {
        if card.groups && !t.group.trim().is_empty() {
            items.push(Item::Heading(t.group.trim().to_string()));
        }
        items.push(Item::Track { n: i + 1, title: t.title.trim().to_string(), time: if card.times { t.time.trim().to_string() } else { String::new() } });
    }
    let total = card.total_time();
    if card.total && !total.is_empty() {
        items.push(Item::Total(format!("Total {total}")));
    }
    let notes = card.notes.trim();

    // The header: album and artist across the top of the first panel.
    let mut first = regions[0];
    if card.list_header {
        let (title, artist) = (card.title.trim(), card.artist.trim());
        let mut y = first.y;
        if !title.is_empty() {
            let size = size_to_fit(&fonts.bold, title, 3.6, 2.2, first.w);
            y += fonts.bold.cap(size);
            out.push(Prim::Text { x: first.x, y, size, bold: true, colour: card.text, text: fit(&fonts.bold, title, size, first.w), angle: 0.0 });
            y += 1.4;
        }
        if !artist.is_empty() {
            let size = size_to_fit(&fonts.regular, artist, 2.8, 1.8, first.w);
            y += fonts.regular.cap(size);
            out.push(Prim::Text { x: first.x, y, size, bold: false, colour: card.accent, text: fit(&fonts.regular, artist, size, first.w), angle: 0.0 });
            y += 1.0;
        }
        if y > first.y {
            y += 1.6;
            out.push(Prim::Line { a: [first.x, y - 1.0], b: [first.x + first.w, y - 1.0], width: 0.2, colour: card.accent, dashed: false });
            first.h -= y - first.y;
            first.y = y;
        }
    }
    let mut regs = regions.to_vec();
    regs[0] = first;

    // Try sizes from big to small: one column a panel, then two.
    let mut tries: Vec<(usize, f32)> = Vec::new();
    let mut s = 2.9;
    while s >= 1.95 {
        tries.push((1, s));
        s -= 0.05;
    }
    let mut s = 2.4;
    while s >= 1.4 {
        tries.push((2, s));
        s -= 0.05;
    }
    let mut s = 1.9;
    while s >= 1.4 {
        tries.push((1, s));
        s -= 0.05;
    }
    // First with every title whole; then letting long titles end in "…".
    for whole in [true, false] {
        for (cols, size) in &tries {
            let columns = split(&regs, *cols);
            if let Some(placed) = place(card, fonts, &items, notes, &columns, *size, false, whole) {
                out.extend(placed);
                return;
            }
        }
    }
    // Still too long: the smallest size, as much as fits.
    let columns = split(&regs, 2);
    out.extend(place(card, fonts, &items, notes, &columns, 1.4, true, false).unwrap_or_default());
}

/// Each region as `n` columns (only wide regions are split).
fn split(regions: &[Region], n: usize) -> Vec<Region> {
    let gap = 3.0;
    let mut cols = Vec::new();
    for r in regions {
        let k = if r.w > 45.0 { n } else { 1 };
        let w = (r.w - gap * (k as f32 - 1.0)) / k as f32;
        for i in 0..k {
            cols.push(Region { x: r.x + i as f32 * (w + gap), y: r.y, w, h: r.h });
        }
    }
    cols
}

/// Lay the items into the columns at `size`. None if they don't all fit
/// (unless `cut`, when what doesn't fit is left off, with a note saying so).
#[allow(clippy::too_many_arguments)]
fn place(card: &Card, fonts: &Fonts, items: &[Item], notes: &str, cols: &[Region], size: f32, cut: bool, whole: bool) -> Option<Vec<Prim>> {
    let (reg, bold) = (&fonts.regular, &fonts.bold);
    let lh = size * 1.42;
    let num_w = if card.numbers { reg.width(if card.tracks.len() >= 100 { "000" } else { "00" }, size) + size * 0.6 } else { 0.0 };
    let mut out = Vec::new();
    let (mut c, mut y) = (0usize, cols.first()?.y);
    // Notes are wrapped to the column width, after everything else.
    let note_lines: Vec<String> = if notes.is_empty() { Vec::new() } else { wrap(reg, notes, size, cols[0].w) };
    let total_items = items.len() + note_lines.len();
    let mut done = 0;
    let all = items.iter().map(Some).chain(note_lines.iter().map(|_| None)).enumerate();
    for (k, item) in all {
        let (h, before) = match item {
            Some(Item::Heading(_)) => (lh, if y > cols[c].y { lh * 0.35 } else { 0.0 }),
            Some(Item::Total(_)) => (lh, lh * 0.3),
            None => (lh, if k == items.len() && y > cols[c].y { lh * 0.4 } else { 0.0 }),
            Some(Item::Track { .. }) => (lh, 0.0),
        };
        // Room for one more line, and for "…and N more" when cutting.
        let reserve = if cut && done + 1 < total_items { lh } else { 0.0 };
        if y + before + h + reserve > cols[c].y + cols[c].h + 0.01 {
            c += 1;
            if c >= cols.len() {
                if !cut {
                    return None;
                }
                let last = cols[cols.len() - 1];
                let more = total_items - done;
                out.push(Prim::Text { x: last.x, y: last.y + last.h - lh * 0.3, size, bold: false, colour: card.accent, text: format!("…and {more} more"), angle: 0.0 });
                return Some(out);
            }
            y = cols[c].y;
        } else {
            y += before;
        }
        let col = cols[c];
        let base = y + reg.cap(size) + (lh - reg.cap(size)) * 0.35;
        match item {
            Some(Item::Heading(t)) => {
                out.push(Prim::Text { x: col.x, y: base, size, bold: true, colour: card.accent, text: fit(bold, t, size, col.w), angle: 0.0 });
            }
            Some(Item::Track { n, title, time }) => {
                if card.numbers {
                    let num = format!("{n:02}");
                    out.push(Prim::Text { x: col.x + num_w - size * 0.6 - reg.width(&num, size), y: base, size, bold: false, colour: card.accent, text: num, angle: 0.0 });
                }
                let time_w = if time.is_empty() { 0.0 } else { reg.width(time, size) + size * 0.8 };
                let room = col.w - num_w - time_w;
                if whole && reg.width(title, size) > room {
                    return None;
                }
                out.push(Prim::Text { x: col.x + num_w, y: base, size, bold: false, colour: card.text, text: fit(reg, title, size, room), angle: 0.0 });
                if !time.is_empty() {
                    out.push(Prim::Text { x: col.x + col.w - reg.width(time, size), y: base, size, bold: false, colour: card.text, text: time.clone(), angle: 0.0 });
                }
            }
            Some(Item::Total(t)) => {
                out.push(Prim::Text { x: col.x + col.w - bold.width(t, size), y: base, size, bold: true, colour: card.text, text: t.clone(), angle: 0.0 });
            }
            None => {
                let t = &note_lines[k - items.len()];
                out.push(Prim::Text { x: col.x, y: base, size, bold: false, colour: card.text, text: fit(reg, t, size, col.w), angle: 0.0 });
            }
        }
        y += h;
        done += 1;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::super::{from_disc, DiscFacts, Style, TrackFacts};
    use super::*;

    fn disc(n: usize) -> Card {
        let d = DiscFacts {
            title: "The Night Ferries - Harbour Lights".into(),
            tracks: (0..n).map(|i| TrackFacts { title: format!("Song number {i}"), secs: 200.0, ..Default::default() }).collect(),
            ..Default::default()
        };
        from_disc(&d)
    }

    fn texts(p: &[Prim]) -> Vec<&str> {
        p.iter().filter_map(|p| if let Prim::Text { text, .. } = p { Some(text.as_str()) } else { None }).collect()
    }

    fn inside(p: &[Prim], w: f32) {
        for p in p {
            if let Prim::Text { x, y, angle, .. } = p {
                assert!(*x >= -0.01 && *x <= w + 0.01 && *y >= -0.01 && *y <= HEIGHT + 0.01, "{p:?} outside {w}");
                let _ = angle;
            }
        }
    }

    #[test]
    fn every_track_fits_on_the_fold_out() {
        let fonts = super::super::font::load("");
        for (style, n) in [(Style::FoldOut1, 12), (Style::FoldOut1, 24), (Style::FoldOut2, 40)] {
            let mut c = disc(n);
            c.style = style;
            let p = card(&c, &fonts, None);
            let t = texts(&p);
            assert!(t.iter().any(|s| s.starts_with("Song number 0")), "{t:?}");
            assert!(t.iter().any(|s| s.starts_with(&format!("Song number {}", n - 1))), "{style:?} {n}: last track missing");
            assert!(!t.iter().any(|s| s.contains("more")));
            assert!(t.contains(&"Harbour Lights"));
            assert!(t.contains(&"Total 40:00") || n != 12);
            inside(&p, style.width());
        }
    }

    #[test]
    fn a_very_long_list_says_what_was_left_off() {
        let fonts = super::super::font::load("");
        let mut c = disc(150);
        c.style = Style::FoldOut1;
        let t = texts(&card(&c, &fonts, None)).join("|");
        assert!(t.contains("more"), "{t}");
    }

    #[test]
    fn the_spine_reads_down_the_middle_of_its_strip() {
        let fonts = super::super::font::load("");
        let c = disc(3);
        let p = card(&c, &fonts, None);
        let spine = p.iter().find(|p| matches!(p, Prim::Text { angle, bold: true, .. } if *angle == 90.0)).expect("spine text");
        if let Prim::Text { x, size, .. } = spine {
            let cap = fonts.bold.cap(*size);
            assert!((x + cap / 2.0 - (11.0 + 2.75)).abs() < 0.01);
        }
    }

    #[test]
    fn switched_off_parts_are_left_out() {
        let fonts = super::super::font::load("");
        let mut c = disc(3);
        c.spine = false;
        c.tab = false;
        c.list = false;
        c.front_text = false;
        let p = card(&c, &fonts, None);
        let t = texts(&p);
        // Only the big title on the front (there's no picture); with a wider
        // stand-in typeface (Linux) it may take two lines.
        assert_eq!(t.join(" "), "Harbour Lights");
    }

    #[test]
    fn a_picture_is_cut_to_fill_its_box() {
        assert_eq!(crop_uv(200, 100, 50.0, 50.0), [0.25, 0.0, 0.75, 1.0]);
        assert_eq!(crop_uv(100, 200, 50.0, 50.0), [0.0, 0.25, 1.0, 0.75]);
    }
}
