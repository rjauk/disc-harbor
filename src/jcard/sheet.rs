//! Cards laid out on sheets of paper, as many to a page as fit, ready to
//! print and cut out.

use std::path::PathBuf;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::font::Fonts;
use super::label::{self, DiscLabel};
use super::layout::{self, Group, Prim};
use super::{Card, HEIGHT};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Paper {
    #[default]
    A4,
    Letter,
}

impl Paper {
    pub const ALL: [Paper; 2] = [Paper::A4, Paper::Letter];

    pub fn label(self) -> &'static str {
        match self {
            Paper::A4 => "A4 (210 × 297 mm)",
            Paper::Letter => "US Letter (8.5 × 11 in)",
        }
    }

    /// Width and height, upright, in mm.
    pub fn size(self) -> (f32, f32) {
        match self {
            Paper::A4 => (210.0, 297.0),
            Paper::Letter => (215.9, 279.4),
        }
    }
}

/// Room left at the paper's edges (most printers can't print right up to
/// them), and between cards.
pub const EDGE: f32 = 8.0;
pub const GAP: f32 = 3.0;

/// A card (or a disc label) waiting to be printed, and how many of it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    /// The J-card; for a disc label, where its album, artist, picture,
    /// colours and typeface come from.
    pub card: Card,
    pub copies: u32,
    /// Set for a disc label rather than a J-card.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<DiscLabel>,
}

impl Entry {
    pub fn card(card: Card, copies: u32) -> Entry {
        Entry { card, copies, label: None }
    }

    /// The room one copy takes on the paper (mm).
    pub fn size(&self) -> (f32, f32) {
        match &self.label {
            Some(l) => l.size(),
            None => (self.card.style.width(), HEIGHT),
        }
    }
}

/// The cards to print, and how.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sheet {
    pub entries: Vec<Entry>,
    pub paper: Paper,
    /// Thin lines around each card, to cut along.
    pub cut_lines: bool,
    /// Dashed lines where the card folds.
    pub fold_lines: bool,
    /// The sheet of disc labels (kept apart from the J-cards: they're
    /// printed on sticker paper).
    #[serde(skip)]
    pub labels: bool,
}

impl Default for Sheet {
    fn default() -> Self {
        Self { entries: Vec::new(), paper: Paper::A4, cut_lines: true, fold_lines: true, labels: false }
    }
}

/// Where one card goes: its page, its top-left corner (mm), and which entry.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    pub page: usize,
    pub x: f32,
    pub y: f32,
    pub entry: usize,
}

/// The pages: the paper's way round (landscape or not), how many pages, and
/// where each card goes.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub landscape: bool,
    pub page_w: f32,
    pub page_h: f32,
    pub pages: usize,
    pub spots: Vec<Spot>,
}

/// Cards in rows across the page, a new page when one is full. Both ways
/// round are tried, and the one needing fewer pages (or more cards on the
/// first page) is kept. A card too big for the page in both is put on a
/// page of its own.
pub fn plan(sheet: &Sheet) -> Plan {
    let cards: Vec<(usize, f32, f32)> = sheet
        .entries
        .iter()
        .enumerate()
        .flat_map(|(i, e)| {
            let (w, h) = e.size();
            std::iter::repeat_n((i, w, h), e.copies as usize)
        })
        .collect();
    let (w, h) = sheet.paper.size();
    let upright = pack(&cards, w, h);
    let turned = pack(&cards, h, w);
    let (landscape, (pages, spots)) = if turned.0 < upright.0 || (turned.0 == upright.0 && turned.0 > 0 && turned.0 != usize::MAX && first_page(&turned.1) > first_page(&upright.1)) {
        (true, turned)
    } else {
        (false, upright)
    };
    let (page_w, page_h) = if landscape { (h, w) } else { (w, h) };
    let pages = if pages == usize::MAX { 0 } else { pages };
    Plan { landscape, page_w, page_h, pages, spots }
}

fn first_page(spots: &[Spot]) -> usize {
    spots.iter().filter(|s| s.page == 0).count()
}

fn pack(cards: &[(usize, f32, f32)], pw: f32, ph: f32) -> (usize, Vec<Spot>) {
    let (room_w, room_h) = (pw - 2.0 * EDGE, ph - 2.0 * EDGE);
    if cards.iter().any(|(_, w, h)| *w > room_w + 0.01 || *h > room_h + 0.01) {
        // Doesn't fit this way round.
        return (usize::MAX, Vec::new());
    }
    let mut spots = Vec::new();
    let (mut page, mut x, mut y, mut row_h) = (0usize, 0.0f32, 0.0f32, 0.0f32);
    let mut used = false;
    for &(entry, w, h) in cards {
        if used && x > 0.0 && x + w > room_w + 0.01 {
            x = 0.0;
            y += row_h + GAP;
            row_h = 0.0;
        }
        if used && y > 0.0 && y + h > room_h + 0.01 {
            page += 1;
            x = 0.0;
            y = 0.0;
            row_h = 0.0;
        }
        spots.push(Spot { page, x, y, entry });
        used = true;
        x += w + GAP;
        row_h = row_h.max(h);
    }
    // Centre each page's cards on the paper.
    let pages = if used { page + 1 } else { 0 };
    for p in 0..pages {
        let on: Vec<usize> = (0..spots.len()).filter(|i| spots[*i].page == p).collect();
        let right = on.iter().map(|i| spots[*i].x + cards[*i].1).fold(0.0, f32::max);
        let bottom = on.iter().map(|i| spots[*i].y + cards[*i].2).fold(0.0, f32::max);
        let (dx, dy) = (EDGE + ((room_w - right) / 2.0).max(0.0), EDGE + ((room_h - bottom) / 2.0).max(0.0).min(6.0));
        for i in on {
            spots[i].x += dx;
            spots[i].y += dy;
        }
    }
    (pages, spots)
}

/// A card's picture and its size in pixels, if it can be read.
pub fn picture_size(path: &Option<PathBuf>) -> Option<(PathBuf, u32, u32)> {
    let p = path.as_ref()?;
    let (w, h) = image::image_dimensions(p).ok()?;
    Some((p.clone(), w, h))
}

/// Everything on one page, in mm from its top-left corner.
pub fn page_groups(sheet: &Sheet, plan: &Plan, page: usize, fonts_for: &dyn Fn(&str) -> Arc<Fonts>) -> Vec<Group> {
    let mut groups = Vec::new();
    let mut out = Vec::new();
    let grey = [0x9a, 0x9a, 0x9a];
    for s in plan.spots.iter().filter(|s| s.page == page) {
        let entry = &sheet.entries[s.entry];
        let card = &entry.card;
        let fonts = fonts_for(&card.font);
        let pic = picture_size(&card.cover);
        let pic = pic.as_ref().map(|(p, w, h)| (p.as_path(), *w, *h));
        if let Some(l) = &entry.label {
            let spots = l.printed();
            let prims = label::pieces(card, l, &fonts, pic, &spots);
            groups.push(Group { fonts, prims: prims.iter().map(|p| p.moved(s.x, s.y)).collect() });
            if sheet.cut_lines {
                for (k, x, y) in spots {
                    out.push(l.cut_line(k, s.x + x, s.y + y, [0x70, 0x70, 0x70]));
                }
            }
            continue;
        }
        let prims = layout::card(card, &fonts, pic);
        groups.push(Group { fonts, prims: prims.iter().map(|p| p.moved(s.x, s.y)).collect() });
        let (w, h) = (card.style.width(), HEIGHT);
        if sheet.fold_lines {
            for fx in layout::folds(card) {
                // Just outside the card, so they show after cutting too.
                out.push(Prim::Line { a: [s.x + fx, s.y - 2.5], b: [s.x + fx, s.y - 0.4], width: 0.15, colour: grey, dashed: false });
                out.push(Prim::Line { a: [s.x + fx, s.y + h + 0.4], b: [s.x + fx, s.y + h + 2.5], width: 0.15, colour: grey, dashed: false });
                out.push(Prim::Line { a: [s.x + fx, s.y], b: [s.x + fx, s.y + h], width: 0.12, colour: grey, dashed: true });
            }
        }
        if sheet.cut_lines {
            let c = [0x70, 0x70, 0x70];
            for (a, b) in [([0.0, 0.0], [w, 0.0]), ([w, 0.0], [w, h]), ([w, h], [0.0, h]), ([0.0, h], [0.0, 0.0])] {
                out.push(Prim::Line { a: [s.x + a[0], s.y + a[1]], b: [s.x + b[0], s.y + b[1]], width: 0.12, colour: c, dashed: false });
            }
        }
    }
    // A note at the foot of the page, with a line to check the size by.
    let fonts = fonts_for("");
    let (y, size) = (plan.page_h - EDGE + 4.0, 2.2);
    let note = "Print at 100% (\"Actual size\"), not \"Fit to page\". This line should measure 50 mm:";
    let w = fonts.regular.width(note, size);
    let x = (plan.page_w - w - 53.0) / 2.0;
    out.push(Prim::Text { x, y, size, bold: false, colour: [0x60, 0x60, 0x60], text: note.into(), angle: 0.0 });
    let lx = x + w + 3.0;
    out.push(Prim::Line { a: [lx, y - 0.8], b: [lx + 50.0, y - 0.8], width: 0.25, colour: [0x30, 0x30, 0x30], dashed: false });
    for tx in [lx, lx + 50.0] {
        out.push(Prim::Line { a: [tx, y - 2.0], b: [tx, y + 0.4], width: 0.25, colour: [0x30, 0x30, 0x30], dashed: false });
    }
    groups.push(Group { fonts, prims: out });
    groups
}

/// The sheet as a PDF.
pub fn to_pdf(sheet: &Sheet, fonts_for: &dyn Fn(&str) -> Arc<Fonts>) -> Result<Vec<u8>, String> {
    let plan = plan(sheet);
    if plan.pages == 0 {
        return Err("There are no cards to print".into());
    }
    let pages: Vec<super::pdf::Page> = (0..plan.pages).map(|p| super::pdf::Page { w: plan.page_w, h: plan.page_h, groups: page_groups(sheet, &plan, p, fonts_for) }).collect();
    super::pdf::write(&pages)
}

fn sheet_file(labels: bool) -> Option<PathBuf> {
    super::dir().map(|d| d.join(if labels { "label-sheet.json" } else { "sheet.json" }))
}

impl Sheet {
    /// The print sheet (of J-cards, or of disc labels) as it was left.
    pub fn load(labels: bool) -> Sheet {
        let mut s: Sheet = sheet_file(labels).and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        s.labels = labels;
        // Only the right kind belongs on each sheet.
        s.entries.retain(|e| e.label.is_some() == labels);
        s
    }

    pub fn save(&self) {
        let Some(p) = sheet_file(self.labels) else { return };
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        if let Ok(t) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(p, t);
        }
    }

    /// How many cards, copies included.
    pub fn count(&self) -> u32 {
        self.entries.iter().map(|e| e.copies).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::super::Style;
    use super::*;

    fn sheet(style: Style, copies: u32, paper: Paper) -> Sheet {
        let card = Card { style, ..Default::default() };
        Sheet { entries: vec![Entry::card(card, copies)], paper, ..Default::default() }
    }

    fn per_page(style: Style, paper: Paper) -> usize {
        let p = plan(&sheet(style, 40, paper));
        p.spots.iter().filter(|s| s.page == 0).count()
    }

    #[test]
    fn as_many_cards_fit_a_page_as_will_go() {
        assert_eq!(per_page(Style::Standard, Paper::A4), 6);
        assert_eq!(per_page(Style::FoldOut1, Paper::A4), 3);
        assert_eq!(per_page(Style::FoldOut2, Paper::A4), 2);
        assert_eq!(per_page(Style::FrontOnly, Paper::A4), 8);
        assert_eq!(per_page(Style::FoldOut1, Paper::Letter), 3);
        assert_eq!(per_page(Style::FoldOut2, Paper::Letter), 2);
    }

    #[test]
    fn cards_stay_on_the_paper_and_apart() {
        for style in Style::ALL {
            for paper in Paper::ALL {
                let s = sheet(style, 9, paper);
                let p = plan(&s);
                let w = style.width();
                for a in &p.spots {
                    assert!(a.x >= EDGE - 0.01 && a.x + w <= p.page_w - EDGE + 0.01, "{style:?} {paper:?} {a:?}");
                    assert!(a.y >= EDGE - 0.01 && a.y + HEIGHT <= p.page_h - EDGE + 0.01, "{style:?} {paper:?} {a:?}");
                    for b in &p.spots {
                        if a != b && a.page == b.page {
                            let apart = a.x + w <= b.x + 0.01 || b.x + w <= a.x + 0.01 || a.y + HEIGHT <= b.y + 0.01 || b.y + HEIGHT <= a.y + 0.01;
                            assert!(apart, "{a:?} overlaps {b:?}");
                        }
                    }
                }
                assert_eq!(p.spots.len(), 9);
            }
        }
    }

    #[test]
    fn mixed_cards_share_pages() {
        let mut s = sheet(Style::FoldOut1, 1, Paper::A4);
        s.entries.push(Entry::card(Card { style: Style::Standard, ..Default::default() }, 2));
        let p = plan(&s);
        assert_eq!(p.pages, 1);
    }

    #[test]
    fn disc_labels_fill_a_page() {
        let label = |paper| Sheet { entries: vec![Entry { card: Card::default(), copies: 20, label: Some(DiscLabel::default()) }], paper, labels: true, ..Default::default() };
        for (paper, want) in [(Paper::A4, 8), (Paper::Letter, 6)] {
            let p = plan(&label(paper));
            assert_eq!(p.spots.iter().filter(|s| s.page == 0).count(), want, "{paper:?}");
        }
        // Each label's three pieces are on the page, with a cut line each.
        let s = label(Paper::A4);
        let p = plan(&s);
        let groups = page_groups(&s, &p, 0, &|f| super::super::font::load(f));
        let outlines: Vec<&Prim> = groups.iter().flat_map(|g| &g.prims).filter(|p| matches!(p, Prim::Shape { fill: layout::Fill::Outline(..), .. })).collect();
        assert_eq!(outlines.len(), 24);
        for prim in outlines {
            if let Prim::Shape { pts, .. } = prim {
                for q in pts {
                    assert!(q[0] >= EDGE - 0.01 && q[1] >= EDGE - 0.01 && q[0] <= p.page_w - EDGE + 0.01 && q[1] <= p.page_h - EDGE + 0.01, "{q:?}");
                }
            }
        }
    }

    /// Writes a sample sheet to target/jcard-sample.pdf to look at by eye:
    /// `cargo test --bin disc-harbor sample_sheet -- --ignored`.
    #[test]
    #[ignore]
    fn sample_sheet() {
        use super::super::{from_disc, DiscFacts, TrackFacts};
        let d = DiscFacts {
            title: "The Night Ferries - Harbour Lights".into(),
            tracks: (0..12).map(|i| TrackFacts { title: format!("Song number {}", i + 1), secs: 200.0 + i as f64 * 7.0, ..Default::default() }).collect(),
            modes: vec!["SP".into()],
            ..Default::default()
        };
        let card = from_disc(&d);
        let mut two = card.clone();
        two.style = Style::FoldOut2;
        let mut s = Sheet { entries: vec![Entry::card(card.clone(), 2), Entry::card(two, 1)], ..Default::default() };
        if std::env::var("JCARD_SAMPLE").as_deref() == Ok("labels") {
            // A picture with a grid on it, to see it carry on across the pieces.
            let pic = concat!(env!("CARGO_MANIFEST_DIR"), "/target/jcard-sample-cover.png");
            let img = image::RgbImage::from_fn(600, 600, |x, y| if x % 60 < 4 || y % 60 < 4 { image::Rgb([250, 250, 250]) } else { image::Rgb([(x / 3) as u8, 60, (y / 3) as u8]) });
            img.save(pic).unwrap();
            let mut plain = card.clone();
            let mut card = card;
            card.cover = Some(pic.into());
            plain.cover = None;
            let mut text = DiscLabel { main_text: true, text_top: false, ..Default::default() };
            text.main.r = 5.0;
            let flat = DiscLabel { small: label::SmallArt::Plain, main_text: true, ..Default::default() };
            s.entries = vec![
                Entry { card: card.clone(), copies: 4, label: Some(DiscLabel::default()) },
                Entry { card: card.clone(), copies: 1, label: Some(text) },
                Entry { card, copies: 1, label: Some(flat) },
                Entry { card: plain, copies: 2, label: Some(DiscLabel::default()) },
            ];
            s.labels = true;
        }
        let pdf = to_pdf(&s, &|f| super::super::font::load(f)).unwrap();
        std::fs::write(concat!(env!("CARGO_MANIFEST_DIR"), "/target/jcard-sample.pdf"), pdf).unwrap();
    }
}
