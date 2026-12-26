//! Drawing J-cards and disc labels on screen, from the same shapes that go
//! into the PDF, so the preview matches the print.

use std::collections::HashMap;

use super::jcardui::picture;
use super::*;
use crate::jcard::font::Fonts;
use crate::jcard::layout::{Fill, Group, Prim};
use crate::jcard::shape::{self, Pt};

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

type Pictures = HashMap<PathBuf, Option<(egui::TextureHandle, u32, u32)>>;

/// Where things go on screen, and what's needed to draw them.
struct Canvas<'a> {
    ctx: &'a egui::Context,
    origin: Pos2,
    scale: f32,
    pictures: &'a mut Pictures,
    calib: &'a mut HashMap<(String, bool), f32>,
}

impl Canvas<'_> {
    fn at(&self, x: f32, y: f32) -> Pos2 {
        Pos2::new(self.origin.x + x * self.scale, self.origin.y + y * self.scale)
    }

    /// A filled outline as triangles, coloured, or showing the part `uv` of a
    /// texture placed over the box `at`.
    fn mesh(&self, pts: &[Pt], colour: Color32, tex: Option<(egui::TextureId, [f32; 4], [f32; 4])>) -> egui::epaint::Mesh {
        let mut m = match tex {
            Some((id, ..)) => egui::epaint::Mesh::with_texture(id),
            None => egui::epaint::Mesh::default(),
        };
        for q in pts {
            let uv = match tex {
                Some((_, uv, [x, y, w, h])) => {
                    let (fx, fy) = (((q[0] - x) / w.max(1e-3)).clamp(0.0, 1.0), ((q[1] - y) / h.max(1e-3)).clamp(0.0, 1.0));
                    Pos2::new(uv[0] + (uv[2] - uv[0]) * fx, uv[1] + (uv[3] - uv[1]) * fy)
                }
                None => egui::epaint::WHITE_UV,
            };
            m.vertices.push(egui::epaint::Vertex { pos: self.at(q[0], q[1]), uv, color: colour });
        }
        for t in shape::triangles(pts) {
            m.indices.extend_from_slice(&t);
        }
        m
    }

    fn draw(&mut self, painter: &egui::Painter, fonts: &Fonts, prims: &[Prim], ready: bool) {
        let col = |c: &[u8; 3]| Color32::from_rgb(c[0], c[1], c[2]);
        let (fam_r, fam_b) = families(fonts);
        for p in prims {
            match p {
                Prim::Rect { x, y, w, h, colour } => {
                    painter.rect_filled(Rect::from_min_max(self.at(*x, *y), self.at(x + w, y + h)), 0.0, col(colour));
                }
                Prim::Line { a, b, width, colour, dashed } => {
                    let stroke = Stroke::new((width * self.scale).max(0.6), col(colour));
                    let pts = [self.at(a[0], a[1]), self.at(b[0], b[1])];
                    if *dashed {
                        painter.extend(egui::Shape::dashed_line(&pts, stroke, 0.9 * self.scale, 0.7 * self.scale));
                    } else {
                        painter.line_segment(pts, stroke);
                    }
                }
                Prim::Image { x, y, w, h, path, uv } => {
                    if let Some((tex, _, _)) = picture(self.pictures, self.ctx, path) {
                        let uv = Rect::from_min_max(Pos2::new(uv[0], uv[1]), Pos2::new(uv[2], uv[3]));
                        painter.image(tex.id(), Rect::from_min_max(self.at(*x, *y), self.at(x + w, y + h)), uv, Color32::WHITE);
                    }
                }
                Prim::Shape { pts, fill } => match fill {
                    Fill::Colour(c) => {
                        painter.add(self.mesh(pts, col(c), None));
                    }
                    Fill::Outline(width, c) => {
                        let screen: Vec<Pos2> = pts.iter().map(|q| self.at(q[0], q[1])).collect();
                        painter.add(egui::Shape::closed_line(screen, Stroke::new((width * self.scale).max(0.6), col(c))));
                    }
                    Fill::Picture { path, uv, at } => {
                        if let Some(id) = picture(self.pictures, self.ctx, path).map(|(t, _, _)| t.id()) {
                            painter.add(self.mesh(pts, Color32::WHITE, Some((id, *uv, *at))));
                        }
                    }
                },
                Prim::Clip { rects, prims, .. } => {
                    // The screen can only cut to rectangles: draw once inside each.
                    for r in rects {
                        let clip = Rect::from_min_max(self.at(r[0], r[1]), self.at(r[2], r[3])).intersect(painter.clip_rect());
                        if clip.is_positive() {
                            self.draw(&painter.with_clip_rect(clip), fonts, prims, ready);
                        }
                    }
                }
                Prim::Text { x, y, size, bold, colour, text, angle } => {
                    if !ready {
                        continue;
                    }
                    let fam = if *bold { fam_b.clone() } else { fam_r.clone() };
                    let face = fonts.face(*bold);
                    let k = *self.calib.entry((fonts.name.clone(), *bold)).or_insert_with(|| {
                        let sample = "Hamburgefonstiv 0123";
                        let gal = painter.layout_no_wrap(sample.into(), egui::FontId::new(100.0, fam.clone()), Color32::WHITE);
                        let w = gal.size().x;
                        if w > 0.0 { face.width(sample, 100.0) / w } else { 1.0 }
                    });
                    let px = size * self.scale * k;
                    if px < 1.0 {
                        continue;
                    }
                    let galley = painter.layout_no_wrap(text.clone(), egui::FontId::new(px, fam), col(colour));
                    let base = galley.rows.first().and_then(|r| r.row.glyphs.first().map(|g| r.pos.y + g.pos.y)).unwrap_or(galley.size().y * 0.8);
                    let a = angle.to_radians();
                    let anchor = self.at(*x, *y);
                    // The galley's corner sits `base` above the baseline, turned with the text.
                    let pos = anchor - Vec2::new(-base * a.sin(), base * a.cos());
                    painter.add(egui::epaint::TextShape::new(pos, galley, col(colour)).with_angle(a));
                }
            }
        }
    }
}

/// Draw shapes laid out in mm: `origin` is where (0, 0) goes on screen and
/// `scale` is points per mm.
pub(super) fn draw(ctx: &egui::Context, painter: &egui::Painter, groups: &[Group], origin: Pos2, scale: f32, pictures: &mut Pictures, calib: &mut HashMap<(String, bool), f32>) {
    let mut canvas = Canvas { ctx, origin, scale, pictures, calib };
    for g in groups {
        let ready = ensure_family(ctx, &g.fonts);
        canvas.draw(painter, &g.fonts, &g.prims, ready);
    }
}
