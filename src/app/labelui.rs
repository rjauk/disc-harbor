//! The disc label's pages in the "Label maker..." window: the
//! picture and names, the pieces' sizes, and the preview (the label stuck
//! on a disc, and the pieces as they print).

use super::jcarddraw::draw;
use super::jcardui::picture;
use super::*;
use crate::jcard::label::{self as jlabel, PieceKind, SmallArt};
use crate::jcard::layout::{Fill, Group, Prim};
use crate::jcard::shape;

/// A size in millimetres.
fn mm(ui: &mut egui::Ui, v: &mut f32, range: std::ops::RangeInclusive<f32>) -> bool {
    ui.add(egui::DragValue::new(v).range(range).speed(0.1).fixed_decimals(1).suffix(" mm")).changed()
}

impl App {
    pub(super) fn label_picture(&mut self, ui: &mut egui::Ui) {
        ui.checkbox(&mut self.jcard.label.show_cover, RichText::new("Picture").strong());
        self.jcard_picture_row(ui);
        let l = &mut self.jcard.label;
        ui.add_enabled_ui(l.show_cover, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.radio_value(&mut l.whole_picture, false, "Fill the label")
                    .on_hover_text("The picture is enlarged to cover the whole label, so a little is cut off its top and bottom (or sides)");
                ui.radio_value(&mut l.whole_picture, true, "Fill, whole picture")
                    .on_hover_text("The whole picture, nothing cut off (lettering at its edges stays), with the gaps around it filled by its own edges, softly blurred so it blends in");
            });
        });
        ui.add_space(8.0);
        ui.label(RichText::new("Album and artist").strong());
        self.jcard_names(ui);
        let has_pic = self.jcard.label.show_cover && self.jcard.card.cover.as_ref().is_some_and(|p| p.is_file());
        let l = &mut self.jcard.label;
        ui.add_space(6.0);
        if has_pic {
            ui.checkbox(&mut l.main_text, "Show them across the main label");
            ui.add_enabled_ui(l.main_text, |ui| {
                ui.horizontal(|ui| {
                    ui.radio_value(&mut l.text_top, true, "at the top");
                    ui.radio_value(&mut l.text_top, false, "at the bottom")
                        .on_hover_text("Runs on across the recess label, when it shows the design");
                });
            });
        } else {
            ui.label(RichText::new("With no picture, the album and artist fill the main label.").size(11.5).color(DIM));
        }
        ui.add_space(10.0);
        ui.label(RichText::new("Shutter and recess labels").strong());
        ui.radio_value(&mut l.small, SmallArt::Continue, "The design carries on across them")
            .on_hover_text("Each shows its part of the picture (and of the names, if they run across), so the label looks whole once they're stuck on");
        ui.radio_value(&mut l.small, SmallArt::Plain, "Plain colour");
        ui.add_enabled_ui(l.small == SmallArt::Plain || !has_pic, |ui| {
            ui.checkbox(&mut l.small_text, "Album on the shutter, artist on the recess");
        });
        ui.add_space(8.0);
        ui.label(
            RichText::new("The small labels go on the metal shutter and in the recess beside it. Their sizes, and where they sit, are on the Sizes page. The label is saved for this disc.")
                .size(11.5)
                .color(DIM),
        );
    }

    pub(super) fn label_sizes(&mut self, ui: &mut egui::Ui) {
        let l = &mut self.jcard.label;
        ui.label(RichText::new("Sizes are in millimetres. The usual ones fit a standard MiniDisc; switch a piece off to leave it out.").size(11.5).color(DIM));
        for k in PieceKind::ALL {
            ui.add_space(8.0);
            let p = l.piece_mut(k);
            ui.checkbox(&mut p.on, RichText::new(k.name()).strong());
            ui.add_enabled_ui(p.on, |ui| {
                egui::Grid::new(format!("label-size-{}", k.name())).num_columns(4).spacing([8.0, 4.0]).show(ui, |ui| {
                    ui.label("Width");
                    mm(ui, &mut p.w, 5.0..=150.0);
                    ui.label("Height");
                    mm(ui, &mut p.h, 5.0..=150.0);
                    ui.end_row();
                    ui.label(if k == PieceKind::Main { "Corners" } else { "Left corners" })
                        .on_hover_text("How round the corners are (0 for square)");
                    mm(ui, &mut p.r, 0.0..=20.0);
                    ui.end_row();
                    if k != PieceKind::Main {
                        ui.label("From the top").on_hover_text("Where it sits on the front: from the main label's top edge");
                        mm(ui, &mut p.top, -30.0..=150.0);
                        if k == PieceKind::Shutter {
                            ui.label("From the right").on_hover_text("Where it sits on the front: from the main label's right edge");
                            mm(ui, &mut p.right, -30.0..=150.0);
                        } else {
                            ui.label("Shift right").on_hover_text(
                                "From the shutter label's left edge (0 lines them up). The recess label stops short on the right, because the shutter slides over the recess",
                            );
                            mm(ui, &mut p.left, -30.0..=150.0);
                        }
                        ui.end_row();
                    }
                });
            });
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Room around the small labels").strong())
                .on_hover_text("How much bigger the main label's cut-out is than the shutter and recess labels: they move, so they need a little room");
            mm(ui, &mut l.gap, 0.0..=5.0);
        });
        ui.add_space(6.0);
        ui.label(
            RichText::new("These place the small labels on the front: the recess label lines up with the shutter label on the left, and stops short on the right so the shutter can slide over it. The main label has a cut-out where they go, so together the three make up the whole label. The preview shows them stuck on and as printed.")
                .size(11.5)
                .color(DIM),
        );
    }

    /// The label stuck on a disc, and the pieces as they print.
    pub(super) fn label_preview(&mut self, ui: &mut egui::Ui, max_h: f32) {
        let fonts = self.jcard.card_fonts();
        let j = &mut self.jcard;
        let pic = j.card.cover.as_ref().filter(|p| p.is_file()).and_then(|p| picture(&mut j.pictures, ui.ctx(), p).map(|(_, w, h)| (p.clone(), *w, *h)));
        let cover = pic.as_ref().map(|(p, w, h)| (p.as_path(), *w, *h));
        let (card, l) = (&j.card, &j.label);

        // The disc (72 × 68 mm, or more for a bigger label), the main label in
        // its middle. Under the cut-out: the metal shutter, and the recess.
        let (dw, dh) = (l.main.w.max(70.0) + 2.0, l.main.h.max(65.0) + 3.0);
        let (mx, my) = ((dw - l.main.w) / 2.0, (dh - l.main.h) / 2.0);
        let body = [0x3a, 0x3e, 0x47];
        let mut prims = vec![Prim::Shape { pts: shape::rounded(0.0, 0.0, dw, dh, [3.5; 4]), fill: Fill::Colour(body) }];
        for (k, colour) in [(PieceKind::Recess, [0x2a, 0x2d, 0x34]), (PieceKind::Shutter, [0xa9, 0xae, 0xb6])] {
            let p = l.piece(k);
            if p.on {
                let (x, y) = l.spot(k);
                let pad = l.gap * 0.6;
                let (x0, y0) = (mx + x - pad, my + y - pad);
                prims.push(Prim::Shape { pts: shape::rounded(x0, y0, dw - x0, p.h + 2.0 * pad, [p.r + pad, 0.0, 0.0, p.r + pad]), fill: Fill::Colour(colour) });
            }
        }
        let on_disc = l.on_disc();
        prims.extend(jlabel::pieces(card, l, &fonts, cover, &on_disc).into_iter().map(|p| p.moved(mx, my)));

        // As printed, to the right: all three together on white, with the
        // lines to cut along.
        let px = dw + 12.0;
        let printed = l.printed();
        let (uw, uh) = l.size();
        let m = 2.5;
        prims.push(Prim::Rect { x: px - m, y: (dh - uh) / 2.0 - m, w: uw + 2.0 * m, h: uh + 2.0 * m, colour: [0xff, 0xff, 0xff] });
        let py = (dh - uh) / 2.0;
        prims.extend(jlabel::pieces(card, l, &fonts, cover, &printed).into_iter().map(|p| p.moved(px, py)));
        for (k, x, y) in &printed {
            prims.push(l.cut_line(*k, px + x, py + y, [0x70, 0x70, 0x70]));
        }

        let (tw, th) = (px + uw.max(20.0) + m, dh.max(uh + 2.0 * m));
        let avail = ui.available_width().max(200.0);
        let scale = (avail / tw).min((max_h - 24.0).max(150.0) / th).min(8.0);
        let (rect, _) = ui.allocate_exact_size(Vec2::new(avail, th * scale + 24.0), Sense::hover());
        let origin = Pos2::new(rect.center().x - tw * scale / 2.0, rect.top());
        let painter = ui.painter_at(rect);
        let groups = vec![Group { fonts, prims }];
        draw(ui.ctx(), &painter, &groups, origin, scale, &mut j.pictures, &mut j.calib);
        let caption = |x: f32, text: &str| painter.text(Pos2::new(origin.x + x * scale, origin.y + th * scale + 12.0), Align2::CENTER_CENTER, text, egui::FontId::proportional(11.0), DIM);
        caption(dw / 2.0, "stuck on the disc");
        if !printed.is_empty() {
            caption(px + uw / 2.0, "as printed, to cut out");
        }
        // Over the label on the disc, while the cover is being looked for.
        let disc = Rect::from_min_size(origin, Vec2::new(dw * scale, dh * scale));
        self.looking_badge(ui, disc);
    }
}
