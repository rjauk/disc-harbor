//! The "Cover Art" view of My Music: albums flow past as covers on the left
//! (the chosen one large, its neighbours tilted away above and below), and
//! the chosen album's tracks are listed on the right.

use super::*;

/// One cover's place in the flow.
struct Placed {
    k: usize,
    /// Corners: top-left, top-right, bottom-right, bottom-left.
    quad: [Pos2; 4],
    shade: f32,
}

/// Where a cover `d` places from the front one goes (0 = in front). The
/// flow runs top to bottom; covers further away are smaller, darker and
/// tilted (their far edge narrower).
fn place(d: f32, center: Pos2, big: f32) -> ([Pos2; 4], f32) {
    let small = big * 0.58;
    let a = d.abs();
    let near_gap = big * 0.5 + small * 0.27;
    let (size, off, tilt) = if a <= 1.0 { (big + (small - big) * a, a * near_gap, a) } else { (small, near_gap + (a - 1.0) * small * 0.42, 1.0) };
    let cy = center.y + d.signum() * off;
    let h = size * (1.0 - 0.3 * tilt);
    let half = size * 0.5;
    let far = half * (1.0 - 0.2 * tilt);
    let (top, bottom) = (cy - h * 0.5, cy + h * 0.5);
    // Above the front cover the top edge is further away, below it the bottom.
    let (top_half, bottom_half) = if d < 0.0 { (far, half) } else { (half, far) };
    let quad = [
        Pos2::new(center.x - top_half, top),
        Pos2::new(center.x + top_half, top),
        Pos2::new(center.x + bottom_half, bottom),
        Pos2::new(center.x - bottom_half, bottom),
    ];
    (quad, 1.0 - 0.5 * (a / 3.0).min(1.0))
}

fn inside(quad: &[Pos2; 4], p: Pos2) -> bool {
    let min_x = quad.iter().map(|q| q.x).fold(f32::MAX, f32::min);
    let max_x = quad.iter().map(|q| q.x).fold(f32::MIN, f32::max);
    p.x >= min_x && p.x <= max_x && p.y >= quad[0].y && p.y <= quad[2].y
}

fn textured_quad(p: &egui::Painter, tex: egui::TextureId, quad: [Pos2; 4], shade: f32) {
    let g = (shade * 255.0) as u8;
    let tint = Color32::from_rgb(g, g, g);
    let mut mesh = egui::Mesh::with_texture(tex);
    let uv = [Pos2::new(0.0, 0.0), Pos2::new(1.0, 0.0), Pos2::new(1.0, 1.0), Pos2::new(0.0, 1.0)];
    for (pos, uv) in quad.iter().zip(uv) {
        mesh.vertices.push(egui::epaint::Vertex { pos: *pos, uv, color: tint });
    }
    mesh.indices.extend([0, 1, 2, 0, 2, 3]);
    p.add(egui::Shape::mesh(mesh));
}

impl App {
    pub(super) fn cover_view(&mut self, ui: &mut egui::Ui) {
        const ROW_H: f32 = 24.0;
        let ctx = ui.ctx().clone();
        self.covers.poll(&ctx);
        let (key, groups) = self.take_groups(true);

        // Albums with something matching the search.
        let f = self.lib_filter.trim().to_lowercase();
        let matches = |i: usize| {
            let t = &self.library[i];
            f.is_empty() || t.title.to_lowercase().contains(&f) || t.artist.to_lowercase().contains(&f) || t.album.to_lowercase().contains(&f)
        };
        let shown: Vec<usize> = (0..groups.len()).filter(|gi| groups[*gi].albums.iter().any(|a| a.tracks.iter().any(|i| matches(*i)))).collect();
        if shown.is_empty() {
            ui.add_space(30.0);
            ui.vertical_centered(|ui| ui.label(RichText::new("No albums match the search").color(DIM)));
            self.groups_cache = Some((key, groups));
            return;
        }
        let n = shown.len();
        let mut sel = self.cover_key.as_ref().and_then(|k| shown.iter().position(|gi| &groups[*gi].key == k)).unwrap_or(0);
        if self.cover_key.is_none() || !shown.iter().any(|gi| Some(&groups[*gi].key) == self.cover_key.as_ref()) {
            // A new list (first time, or the search changed): start in place.
            self.cover_pos = sel as f32;
        }

        // Keys: up/down (or left/right) one album, page up/down ten, home/end.
        let typing = ctx.memory(|m| m.focused().is_some());
        if !typing {
            ui.input(|i| {
                let step = |k: egui::Key| i.key_pressed(k);
                if step(egui::Key::ArrowDown) || step(egui::Key::ArrowRight) {
                    sel = (sel + 1).min(n - 1);
                }
                if step(egui::Key::ArrowUp) || step(egui::Key::ArrowLeft) {
                    sel = sel.saturating_sub(1);
                }
                if step(egui::Key::PageDown) {
                    sel = (sel + 10).min(n - 1);
                }
                if step(egui::Key::PageUp) {
                    sel = sel.saturating_sub(10);
                }
                if step(egui::Key::Home) {
                    sel = 0;
                }
                if step(egui::Key::End) {
                    sel = n - 1;
                }
            });
        }

        // A-Z: jump to the first album filed under a letter.
        let mut letters: Vec<(char, usize)> = Vec::new();
        for (k, gi) in shown.iter().enumerate() {
            if letters.last().map(|l| l.0) != Some(groups[*gi].letter) {
                letters.push((groups[*gi].letter, k));
            }
        }
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            for (c, k) in &letters {
                let r = ui.add(egui::Button::new(RichText::new(c.to_string()).size(11.0).monospace()).min_size(Vec2::new(18.0, 18.0)).frame(false));
                if r.on_hover_text(format!("Jump to {c}")).clicked() {
                    sel = *k;
                }
            }
        });
        ui.add_space(4.0);

        let avail = ui.available_size();
        let lw = (avail.x * 0.46).clamp(190.0, 330.0);
        let mut listen: Option<usize> = None;
        let mut clicked: Option<usize> = None;
        let mut dbl: Option<usize> = None;
        let mut drag_start = false;
        let mut send_group: Option<Vec<usize>> = None;
        let mut select_group: Option<Vec<usize>> = None;
        let mut label_album: Option<(Vec<usize>, String)> = None;
        let mods = ui.input(|i| i.modifiers);

        ui.horizontal_top(|ui| {
            // ---- The covers.
            let (rect, resp) = ui.allocate_exact_size(Vec2::new(lw, avail.y.max(200.0)), Sense::click_and_drag());
            let p = ui.painter().with_clip_rect(rect);
            p.rect_filled(rect, CornerRadius::same(6), Color32::from_rgb(0x12, 0x15, 0x1a));
            let big = (lw - 36.0).min(rect.height() * 0.46).max(80.0);
            let center = Pos2::new(rect.center().x - 6.0, rect.center().y);
            // Wheel and drag move through the albums.
            if resp.hovered() {
                self.cover_wheel += ui.input(|i| i.smooth_scroll_delta.y);
                while self.cover_wheel <= -40.0 {
                    self.cover_wheel += 40.0;
                    sel = (sel + 1).min(n - 1);
                }
                while self.cover_wheel >= 40.0 {
                    self.cover_wheel -= 40.0;
                    sel = sel.saturating_sub(1);
                }
            }
            let step_px = big * 0.45;
            if resp.dragged() {
                self.cover_pos = (self.cover_pos - resp.drag_delta().y / step_px).clamp(0.0, (n - 1) as f32);
                sel = self.cover_pos.round() as usize;
            } else {
                let dt = ui.input(|i| i.stable_dt).min(0.1);
                let to = sel as f32;
                self.cover_pos += (to - self.cover_pos) * (dt * 12.0).min(1.0);
                if (to - self.cover_pos).abs() < 0.002 {
                    self.cover_pos = to;
                } else {
                    ctx.request_repaint();
                }
            }

            // Back to front, so nearer covers are drawn over further ones.
            let lo = (self.cover_pos - 5.0).floor().max(0.0) as usize;
            let hi = ((self.cover_pos + 5.0).ceil() as usize).min(n - 1);
            let mut placed: Vec<Placed> = (lo..=hi)
                .map(|k| {
                    let (quad, shade) = place(k as f32 - self.cover_pos, center, big);
                    Placed { k, quad, shade }
                })
                .filter(|pl| pl.quad[2].y > rect.top() && pl.quad[0].y < rect.bottom())
                .collect();
            placed.sort_by(|a, b| (b.k as f32 - self.cover_pos).abs().total_cmp(&(a.k as f32 - self.cover_pos).abs()));
            let generic = self.covers.generic(&ctx);
            for pl in &placed {
                let g = &groups[shown[pl.k]];
                let track = g.albums.first().and_then(|a| a.tracks.first()).and_then(|i| self.library[*i].path.as_deref());
                let (tex, missing) = match self.covers.get(&g.key, track) {
                    Ok(t) => (t.id(), false),
                    Err(loading) => (generic.id(), !loading),
                };
                textured_quad(&p, tex, pl.quad, pl.shade);
                let front = pl.k == sel && (self.cover_pos - sel as f32).abs() < 0.5;
                if front {
                    let r = Rect::from_min_max(pl.quad[0], pl.quad[2]);
                    p.rect_stroke(r, CornerRadius::ZERO, egui::Stroke::new(1.0, LINE), egui::StrokeKind::Outside);
                    if missing {
                        // No cover: the album's name on the stand-in sleeve.
                        let galley = p.layout(g.name.clone(), FontId::proportional(14.0), TEXT, r.width() - 20.0);
                        let at = Pos2::new(r.center().x - galley.size().x * 0.5, r.bottom() - galley.size().y - 10.0);
                        p.rect_filled(Rect::from_min_size(at - Vec2::new(6.0, 4.0), galley.size() + Vec2::new(12.0, 8.0)), CornerRadius::same(4), Color32::from_black_alpha(150));
                        p.galley(at, galley, TEXT);
                    }
                }
            }
            // Where in the list we are.
            let bar = Rect::from_min_max(Pos2::new(rect.right() - 6.0, rect.top() + 8.0), Pos2::new(rect.right() - 3.0, rect.bottom() - 8.0));
            p.rect_filled(bar, CornerRadius::same(2), PANEL);
            let fy = if n > 1 { self.cover_pos / (n - 1) as f32 } else { 0.0 };
            let knob_h = (bar.height() / n as f32).max(14.0);
            let ky = bar.top() + (bar.height() - knob_h) * fy;
            p.rect_filled(Rect::from_min_size(Pos2::new(bar.left(), ky), Vec2::new(bar.width(), knob_h)), CornerRadius::same(2), ACCENT_DIM);
            p.text(Pos2::new(rect.left() + 8.0, rect.bottom() - 8.0), Align2::LEFT_BOTTOM, format!("{} of {n}", sel + 1), FontId::proportional(11.0), DIM);

            // Click a cover to bring it to the front; double-click the front one to play it.
            if let Some(pt) = resp.interact_pointer_pos() {
                if resp.clicked() || resp.double_clicked() {
                    if let Some(pl) = placed.iter().rev().find(|pl| inside(&pl.quad, pt)) {
                        if resp.double_clicked() && pl.k == sel {
                            listen = groups[shown[sel]].albums.first().and_then(|a| a.tracks.first().copied());
                        }
                        sel = pl.k;
                    }
                }
            }
            // Right-click the front cover: the same menu as the album's title.
            let front_cover = placed.iter().find(|pl| pl.k == sel).map(|pl| pl.quad);
            let on_front = resp.interact_pointer_pos().or(resp.hover_pos()).zip(front_cover).is_some_and(|(pt, q)| inside(&q, pt));
            let resp = resp.on_hover_text("Scroll, drag or use the arrow keys to look through your albums; click a cover to bring it forward; right-click the front one to make a label for it");
            if on_front || resp.context_menu_opened() {
                resp.context_menu(|ui| {
                    let g = &groups[shown[sel]];
                    if ui.button("Label maker for this album...").clicked() {
                        label_album = Some((g.albums[0].tracks.clone(), g.name.clone()));
                        ui.close();
                    }
                });
            }

            // ---- The chosen album's tracks.
            ui.add_space(8.0);
            ui.vertical(|ui| {
                let g = &groups[shown[sel]];
                let album = &g.albums[0];
                let tracks: Vec<usize> = album.tracks.clone();
                // Numbers from the file names when those set the album's order.
                let file_nos = library::file_order(&self.library, &tracks);
                let title = ui.add(egui::Label::new(RichText::new(&g.name).size(18.0).strong().color(TEXT)).wrap().sense(Sense::click()));
                title.context_menu(|ui| {
                    if ui
                        .button("Label maker for this album...")
                        .on_hover_text("Make a J-card and disc labels for this album, filled in from its tags: the album, artist, track list, times and cover")
                        .clicked()
                    {
                        label_album = Some((tracks.clone(), g.name.clone()));
                        ui.close();
                    }
                });
                ui.label(RichText::new(&album.name).size(13.0).color(AMBER));
                let plural = if tracks.len() == 1 { "" } else { "s" };
                ui.label(RichText::new(format!("{} track{plural} · {}", tracks.len(), fmt_time(album.secs))).size(11.5).color(DIM));
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if ui.add(egui::Button::new(RichText::new("Play").color(BG).strong()).fill(ACCENT)).on_hover_text("Listen to the album from the start").clicked() {
                        listen = tracks.first().copied();
                    }
                    if ui.button("Select all").on_hover_text("Select the whole album, to send or drag it").clicked() {
                        select_group = Some(tracks.clone());
                    }
                    if ui.button("Send to disc").on_hover_text("Record the whole album onto the MiniDisc").clicked() {
                        send_group = Some(tracks.clone());
                    }
                    let files = tracks.iter().any(|i| self.library[*i].path.is_some());
                    if files && ui.button("Edit tags").on_hover_text("Change the album's tags: its name, artist, year, and each track's title and number").clicked() {
                        tagedit::ask_to_edit(ui.ctx(), tracks.clone());
                    }
                });
                ui.add_space(4.0);
                let show_artist = album.name == library::COMPILATION;
                let now = ui.input(|i| i.time) as f32;
                if self.player.is_playing() {
                    ctx.request_repaint_after(std::time::Duration::from_millis(60));
                }
                egui::ScrollArea::vertical().id_salt("cover-tracks").auto_shrink([false, false]).show_rows(ui, ROW_H, tracks.len(), |ui, range| {
                    for pos in range {
                        let i = tracks[pos];
                        let t = &self.library[i];
                        let w = ui.available_width();
                        let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, ROW_H), Sense::click_and_drag());
                        let p = ui.painter();
                        let y = rect.center().y;
                        let sel_row = self.lib_sel.contains(&i);
                        let hover = resp.hovered();
                        p.rect_filled(rect, CornerRadius::ZERO, if sel_row { ACCENT_DIM } else if hover { Color32::from_rgb(0x24, 0x2b, 0x35) } else { BG });
                        // The number turns into a play button on hover, and bars while it plays.
                        let spot = Rect::from_min_max(rect.min, Pos2::new(rect.left() + 30.0, rect.bottom()));
                        let on_spot = resp.hover_pos().is_some_and(|pt| spot.contains(pt));
                        let this = self.player.track == Some(i);
                        if this && !on_spot {
                            draw_playing_bars(p, Pos2::new(spot.center().x - 2.0, y), now, self.player.is_playing(), GREEN);
                        } else if hover {
                            let glyph = if this && self.player.is_playing() { Glyph::Pause } else { Glyph::Play };
                            if on_spot {
                                p.circle_filled(Pos2::new(spot.center().x, y), 10.0, ACCENT);
                            }
                            draw_glyph(p, Pos2::new(spot.center().x, y), glyph, if on_spot { BG } else { ACCENT });
                        } else {
                            let multi = t.disc_no > 0 && self.multi_disc.contains(&i);
                            let track_no = file_nos.as_ref().map(|f| f[pos].1).unwrap_or(t.track_no);
                            let no = match (multi, track_no) {
                                (true, n) if n > 0 => format!("{}-{:02}", t.disc_no, n),
                                (_, n) if n > 0 => format!("{n:02}"),
                                _ => String::new(),
                            };
                            p.text(Pos2::new(rect.left() + 6.0, y), Align2::LEFT_CENTER, no, FontId::monospace(10.5), DIM);
                        }
                        // Title (and a compilation's artist after it) up to the time, cut short with "…".
                        let end = rect.right() - 60.0;
                        let room = end - (rect.left() + 36.0);
                        let title_col = if sel_row { Color32::WHITE } else if this { GREEN } else { TEXT };
                        let artist = if show_artist { t.artist.trim() } else { "" };
                        let artist_w = if artist.is_empty() { 0.0 } else { text_width(p, artist, FontId::proportional(12.0)) + 8.0 };
                        let title_room = if artist.is_empty() { room } else { (room - artist_w).max(room * 0.6) };
                        let painted = fit_text(p, Pos2::new(rect.left() + 36.0, y), &t.title, FontId::proportional(13.0), title_col, title_room);
                        if !artist.is_empty() {
                            let at = painted.right().max(rect.left() + 36.0) + 8.0;
                            fit_text(p, Pos2::new(at, y), artist, FontId::proportional(12.0), if sel_row { Color32::WHITE } else { DIM }, end - at);
                        }
                        p.text(Pos2::new(rect.right() - 6.0, y), Align2::RIGHT_CENTER, fmt_time(t.secs), FontId::proportional(12.5), if sel_row { Color32::WHITE } else { DIM });
                        let on_spot_click = resp.interact_pointer_pos().is_some_and(|pt| spot.contains(pt));
                        if resp.clicked() && on_spot_click {
                            listen = Some(i);
                        } else if resp.clicked() {
                            clicked = Some(i);
                        }
                        if resp.double_clicked() && !on_spot_click {
                            dbl = Some(i);
                        }
                        if resp.drag_started() {
                            if !self.lib_sel.contains(&i) {
                                clicked = Some(i);
                            }
                            drag_start = true;
                        }
                        resp.context_menu(|ui| {
                            let playing_this = this && self.player.is_playing();
                            if ui.button(if playing_this { "Pause" } else { "Listen" }).clicked() {
                                listen = Some(i);
                                ui.close();
                            }
                            if ui.button("Send to the disc").clicked() {
                                send_group = Some(vec![i]);
                                ui.close();
                            }
                            tag_menu(ui, &self.library, menu_tracks(&self.lib_sel, i), self.library[i].path.clone());
                        });
                    }
                });
            });
        });

        let album_tracks = groups[shown[sel]].albums[0].tracks.clone();
        self.cover_key = Some(groups[shown[sel]].key.clone());
        self.groups_cache = Some((key, groups));
        self.lib_visible = album_tracks.clone();

        if let Some(i) = listen {
            if self.player.track == Some(i) {
                self.player.toggle();
            } else {
                self.preview(i, album_tracks.clone());
            }
        }
        if let Some(tracks) = select_group {
            self.lib_sel = tracks.into_iter().collect();
            self.lib_anchor = None;
        }
        if let Some(tracks) = send_group {
            self.lib_sel = tracks.into_iter().collect();
            self.send_selected();
        }
        if let Some((tracks, name)) = label_album {
            self.open_jcard_for_album(&tracks, &name);
        }
        if let Some(i) = clicked {
            if mods.shift {
                if let (Some(a), Some(b)) = (self.lib_anchor.and_then(|a| album_tracks.iter().position(|x| *x == a)), album_tracks.iter().position(|x| *x == i)) {
                    let (lo, hi) = if a < b { (a, b) } else { (b, a) };
                    if !mods.command {
                        self.lib_sel.clear();
                    }
                    self.lib_sel.extend(album_tracks[lo..=hi].iter().copied());
                }
            } else if mods.command {
                if !self.lib_sel.remove(&i) {
                    self.lib_sel.insert(i);
                }
                self.lib_anchor = Some(i);
            } else {
                self.lib_sel = [i].into();
                self.lib_anchor = Some(i);
            }
        }
        if let Some(i) = dbl {
            self.lib_sel = [i].into();
            self.send_selected();
        }
        if drag_start {
            self.dragging = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_front_cover_is_largest_and_neighbours_tilt_away() {
        let c = Pos2::new(100.0, 300.0);
        let (front, shade) = place(0.0, c, 200.0);
        assert_eq!(front[1].x - front[0].x, 200.0);
        assert_eq!(shade, 1.0);
        let (above, _) = place(-1.0, c, 200.0);
        let (below, _) = place(1.0, c, 200.0);
        // Above: its top edge (further away) is narrower; below: its bottom.
        assert!(above[1].x - above[0].x < above[2].x - above[3].x);
        assert!(below[2].x - below[3].x < below[1].x - below[0].x);
        assert!(above[2].y <= c.y && below[0].y >= c.y - 1.0);
        // Further covers keep going outwards.
        let (two, _) = place(2.0, c, 200.0);
        assert!(two[0].y > below[0].y);
    }
}
