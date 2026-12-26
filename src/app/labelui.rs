//! The disc label's pages in the "J-card & disc label..." window: the
//! picture and names, the pieces' sizes, and the preview (the label stuck
//! on a disc, and the pieces as they print).

use super::jcardui::{draw, picture};
use super::*;
use crate::jcard::label::{self as jlabel, PieceKind, SmallArt};
use crate::jcard::layout::{Fill, Group, Prim};

/// A size in millimetres.
fn mm(ui: &mut egui::Ui, v: &mut f32, range: std::ops::RangeInclusive<f32>) -> bool {
    ui.add(egui::DragValue::new(v).range(range).speed(0.1).fixed_decimals(1).suffix(" mm")).changed()
}

impl App {
    pub(super) fn label_picture(&mut self, ui: &mut egui::Ui) {
        ui.checkbox(&mut self.jcard.label.show_cover, RichText::new("Picture").strong());
        self.jcard_picture_row(ui);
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
                    ui.radio_value(&mut l.text_top, false, "at the bottom");
                });
            });
        } else {
            ui.label(RichText::new("With no picture, the album and artist fill the main label.").size(11.5).color(DIM));
        }
        ui.add_space(10.0);
        ui.label(RichText::new("Shutter and recess labels").strong());
        ui.radio_value(&mut l.small, SmallArt::Continue, "The picture carries on across them")
            .on_hover_text("Each shows the part of the picture it covers, so the picture looks whole once they're stuck on");
        ui.radio_value(&mut l.small, SmallArt::Whole, "The whole picture, small");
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
                        ui.label("From the right").on_hover_text("Where it sits on the front: from the main label's right edge");
                        mm(ui, &mut p.right, -30.0..=150.0);
                        ui.end_row();
                    }
                });
            });
        }
        ui.add_space(8.0);
        ui.label(
            RichText::new("\"From the top\" and \"from the right\" place the small labels on the front, so the picture carries on across them. The preview shows them stuck on.")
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

        // The disc: a little bigger than the main label, which sits in its middle.
        let (dw, dh) = (l.main.w.max(70.0) + 2.0, l.main.h.max(65.0) + 3.0);
        let (mx, my) = ((dw - l.main.w) / 2.0, (dh - l.main.h) / 2.0);
        let on_disc = l.on_disc();
        let mut prims = vec![Prim::Rounded { x: 0.0, y: 0.0, w: dw, h: dh, r: [3.5; 4], fill: Fill::Colour([0x3a, 0x3e, 0x47]) }];
        prims.extend(jlabel::pieces(card, l, &fonts, cover, &on_disc).into_iter().map(|p| p.moved(mx, my)));
        for (k, x, y) in &on_disc {
            if *k != PieceKind::Main {
                prims.push(l.outline(*k, mx + x, my + y, [0x20, 0x20, 0x20]));
            }
        }
        // The pieces as printed, to the right.
        let px = dw + 14.0;
        let printed = l.printed();
        let (uw, uh) = l.size();
        prims.extend(jlabel::pieces(card, l, &fonts, cover, &printed).into_iter().map(|p| p.moved(px, 0.0)));
        for (k, x, y) in &printed {
            prims.push(l.outline(*k, px + x, *y, [0x9a, 0x9a, 0x9a]));
        }

        let (tw, th) = (px + uw.max(20.0), dh.max(uh));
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
    }
}
