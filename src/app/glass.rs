//! Disc Harbor's look: a deep backdrop with soft coloured light behind
//! frosted "glass" panels and cards, a faint pattern of disc rings, and a
//! set of line icons drawn in code (so they're sharp at every size and need
//! no image files). All original drawings.

use super::*;

/// The bars across the top and bottom.
pub(super) const GLASS_BAR: Color32 = glass_rgba(12, 16, 22, 185);
/// The big content panels (the backdrop's light shows through a little).
pub(super) const GLASS_BODY: Color32 = glass_rgba(10, 13, 18, 105);
/// A card on a panel.
pub(super) const GLASS_CARD: Color32 = glass_rgba(255, 255, 255, 9);
/// A card's edge, and hairlines.
pub(super) const GLASS_EDGE: Color32 = glass_rgba(255, 255, 255, 24);
/// Every other row in a list.
pub(super) const GLASS_ROW: Color32 = glass_rgba(255, 255, 255, 6);
/// A row under the pointer.
pub(super) const GLASS_HOVER: Color32 = glass_rgba(255, 255, 255, 15);
/// A chosen row: the accent, see-through.
pub(super) const GLASS_SELECTED: Color32 = glass_rgba(57, 181, 224, 64);
/// Dialogs and other windows.
pub(super) const GLASS_WINDOW: Color32 = glass_rgba(20, 25, 34, 248);
/// Buttons at rest, and when pointed at.
pub(super) const GLASS_BUTTON: Color32 = glass_rgba(255, 255, 255, 13);
pub(super) const GLASS_BUTTON_HOT: Color32 = glass_rgba(255, 255, 255, 26);
/// The second colour of the backdrop's light (a deep violet-blue).
pub(super) const INDIGO: Color32 = Color32::from_rgb(0x6a, 0x5c, 0xf0);

// ---------------------------------------------------------------------------
// The backdrop

/// Paint the backdrop behind everything: a dark gradient, three soft pools
/// of light and faint rings like a disc's tracks.
pub(super) fn paint_backdrop(ctx: &egui::Context) {
    let screen = ctx.content_rect();
    let p = ctx.layer_painter(egui::LayerId::background());
    // A gentle gradient from top to bottom.
    let mut mesh = egui::Mesh::default();
    let top = Color32::from_rgb(0x0e, 0x12, 0x1a);
    let bottom = Color32::from_rgb(0x09, 0x0b, 0x11);
    let i = mesh.vertices.len() as u32;
    mesh.colored_vertex(screen.left_top(), top);
    mesh.colored_vertex(screen.right_top(), top);
    mesh.colored_vertex(screen.right_bottom(), bottom);
    mesh.colored_vertex(screen.left_bottom(), bottom);
    mesh.add_triangle(i, i + 1, i + 2);
    mesh.add_triangle(i, i + 2, i + 3);
    p.add(egui::Shape::mesh(mesh));
    let (w, h) = (screen.width(), screen.height());
    let at = |fx: f32, fy: f32| screen.min + Vec2::new(w * fx, h * fy);
    let big = w.max(h);
    glow(&p, at(0.10, 0.10), big * 0.55, ACCENT, 95);
    glow(&p, at(0.90, 0.92), big * 0.60, INDIGO, 90);
    glow(&p, at(0.55, 0.45), big * 0.35, Color32::from_rgb(0x2b, 0xc0, 0xb0), 34);
    // Disc tracks: faint rings around a point low on the right.
    let c = at(0.80, 0.66);
    let mut r = big * 0.08;
    while r < big * 0.5 {
        p.circle_stroke(c, r, Stroke::new(1.0, glass_rgba(255, 255, 255, 5)));
        r += big * 0.028;
    }
    p.circle_stroke(c, big * 0.035, Stroke::new(1.5, glass_rgba(57, 181, 224, 14)));
}

/// A soft round pool of light: brightest in the middle, fading to nothing.
pub(super) fn glow(p: &egui::Painter, center: Pos2, radius: f32, color: Color32, alpha: u8) {
    let [r, g, b, _] = color.to_array();
    let ring = |f: f32| glass_rgba(r, g, b, (alpha as f32 * f) as u8);
    let mut mesh = egui::Mesh::default();
    const N: usize = 64;
    // Centre, then rings at 35%, 70% and 100% of the radius.
    let stops = [(0.0, 1.0), (0.35, 0.55), (0.7, 0.18), (1.0, 0.0)];
    mesh.colored_vertex(center, ring(1.0));
    for &(f, a) in &stops[1..] {
        for k in 0..N {
            let t = k as f32 / N as f32 * std::f32::consts::TAU;
            mesh.colored_vertex(center + Vec2::new(t.cos(), t.sin()) * radius * f, ring(a));
        }
    }
    let n = N as u32;
    for k in 0..n {
        let k2 = (k + 1) % n;
        mesh.add_triangle(0, 1 + k, 1 + k2);
        for ringi in 0..2u32 {
            let a = 1 + ringi * n;
            let b = a + n;
            mesh.add_triangle(a + k, b + k, b + k2);
            mesh.add_triangle(a + k, b + k2, a + k2);
        }
    }
    p.add(egui::Shape::mesh(mesh));
}

/// The app's logo (the recorder drawn in icon.rs), made into a texture once.
pub(super) fn app_logo(ctx: &egui::Context) -> egui::TextureHandle {
    let id = egui::Id::unique("app_logo_texture");
    ctx.data_mut(|d| d.get_temp::<egui::TextureHandle>(id)).unwrap_or_else(|| {
        let img = egui::ColorImage::from_rgba_unmultiplied([128, 128], &crate::icon::minidisc_rgba(128));
        let t = ctx.load_texture("app_logo", img, egui::TextureOptions::LINEAR);
        ctx.data_mut(|d| d.insert_temp(id, t.clone()));
        t
    })
}

// ---------------------------------------------------------------------------
// Glass frames

/// A big frosted panel floating over the backdrop, with a gap round it where
/// the light shows through.
pub(super) fn floating(fill: Color32, left: i8, right: i8) -> egui::Frame {
    egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0, GLASS_EDGE))
        .corner_radius(CornerRadius::same(18))
        .outer_margin(Margin { left, right, top: 10, bottom: 10 })
        .inner_margin(Margin::same(PANEL_PAD))
        .shadow(egui::Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_black_alpha(90) })
}

/// The space inside a floating panel.
pub(super) const PANEL_PAD: i8 = 14;
pub(super) const GLASS_PANEL: Color32 = glass_rgba(14, 19, 27, 150);
pub(super) const GLASS_PANEL_LIGHT: Color32 = glass_rgba(34, 42, 56, 150);

/// The sheen along a floating panel's top (call inside the panel).
pub(super) fn panel_sheen(ui: &egui::Ui) {
    let r = ui.max_rect().expand(PANEL_PAD as f32);
    let p = ui.ctx().layer_painter(ui.layer_id());
    sheen(&p, r, 18.0);
}

/// The light catching a glass surface's top edge.
pub(super) fn sheen(p: &egui::Painter, rect: Rect, radius: f32) {
    let y = rect.top() + 0.5;
    let x0 = rect.left() + radius;
    let x1 = rect.right() - radius;
    if x1 <= x0 {
        return;
    }
    // Brightest in the middle, fading towards the corners.
    let mut mesh = egui::Mesh::default();
    let clear = Color32::TRANSPARENT;
    let bright = glass_rgba(255, 255, 255, 60);
    let mid = (x0 + x1) / 2.0;
    for (x, c) in [(x0, clear), (mid, bright), (x1, clear)] {
        mesh.colored_vertex(Pos2::new(x, y - 0.5), c);
        mesh.colored_vertex(Pos2::new(x, y + 0.7), c);
    }
    for k in 0..2u32 {
        let a = k * 2;
        mesh.add_triangle(a, a + 1, a + 3);
        mesh.add_triangle(a, a + 3, a + 2);
    }
    p.add(egui::Shape::mesh(mesh));
    // A faint wash of light down the top of the surface.
    let wash_h = (rect.height() * 0.45).min(36.0);
    let mut wash = egui::Mesh::default();
    let top = glass_rgba(255, 255, 255, 7);
    let inner = rect.shrink2(Vec2::new(radius * 0.6, 0.0));
    wash.colored_vertex(Pos2::new(inner.left(), rect.top() + 1.0), top);
    wash.colored_vertex(Pos2::new(inner.right(), rect.top() + 1.0), top);
    wash.colored_vertex(Pos2::new(inner.right(), rect.top() + wash_h), clear);
    wash.colored_vertex(Pos2::new(inner.left(), rect.top() + wash_h), clear);
    wash.add_triangle(0, 1, 2);
    wash.add_triangle(0, 2, 3);
    p.add(egui::Shape::mesh(wash));
}

/// Apply the glass look to egui's own widgets and windows.
pub(super) fn style_visuals(v: &mut egui::Visuals) {
    v.window_fill = GLASS_WINDOW;
    v.window_stroke = Stroke::new(1.0, glass_rgba(255, 255, 255, 30));
    v.window_corner_radius = CornerRadius::same(16);
    v.window_shadow = egui::Shadow { offset: [0, 14], blur: 44, spread: 0, color: Color32::from_black_alpha(150) };
    v.popup_shadow = egui::Shadow { offset: [0, 8], blur: 22, spread: 0, color: Color32::from_black_alpha(120) };
    v.menu_corner_radius = CornerRadius::same(10);
    v.extreme_bg_color = glass_rgba(6, 8, 12, 200);
    v.faint_bg_color = GLASS_ROW;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, glass_rgba(255, 255, 255, 18));
    v.widgets.inactive.weak_bg_fill = GLASS_BUTTON;
    v.widgets.inactive.bg_fill = GLASS_BUTTON;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0, glass_rgba(255, 255, 255, 16));
    v.widgets.hovered.weak_bg_fill = GLASS_BUTTON_HOT;
    v.widgets.hovered.bg_fill = GLASS_BUTTON_HOT;
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, glass_rgba(57, 181, 224, 110));
    v.widgets.active.weak_bg_fill = glass_rgba(57, 181, 224, 90);
    v.widgets.active.bg_stroke = Stroke::new(1.0, ACCENT);
    v.widgets.open.weak_bg_fill = GLASS_BUTTON_HOT;
    v.selection.bg_fill = glass_rgba(57, 181, 224, 90);
    for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.noninteractive, &mut v.widgets.open] {
        w.corner_radius = CornerRadius::same(8);
    }
}

// ---------------------------------------------------------------------------
// Icons

/// The app's line icons (a whole set, so some wait for a place to be used).
#[allow(dead_code)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Icon {
    Music,
    Disc,
    Recorder,
    Send,
    Settings,
    Help,
    Search,
    Play,
    Pause,
    Stop,
    Prev,
    Next,
    Eject,
    Rename,
    Delete,
    Up,
    Down,
    Group,
    Ungroup,
    Save,
    Label,
    Erase,
    Usb,
    Info,
    Warning,
    Check,
    Close,
    Add,
    Refresh,
    Folder,
    File,
    Wave,
    Cd,
    Broom,
    Magic,
    Copy,
    List,
    Update,
    Heart,
    Link,
    Plug,
    Artist,
    Album,
    Grid,
    Headphones,
    Lock,
    Mic,
    Record,
    Tape,
    Clock,
    Download,
    Sparkle,
    Globe,
}

impl Icon {
    /// Draw the icon to fill `rect` (designed on a 24 x 24 grid).
    pub(super) fn paint(self, p: &egui::Painter, rect: Rect, color: Color32) {
        use egui::epaint::PathShape;
        let side = rect.width().min(rect.height());
        let s = side / 24.0;
        let o = rect.center() - Vec2::splat(side / 2.0);
        let g = |x: f32, y: f32| o + Vec2::new(x * s, y * s);
        let sw = (1.7 * s).max(1.2);
        let st = Stroke::new(sw, color);
        let line = |pts: &[(f32, f32)]| {
            p.add(PathShape::line(pts.iter().map(|&(x, y)| g(x, y)).collect(), st));
        };
        let closed = |pts: &[(f32, f32)]| {
            p.add(PathShape::closed_line(pts.iter().map(|&(x, y)| g(x, y)).collect(), st));
        };
        let fill = |pts: &[(f32, f32)]| {
            p.add(PathShape::convex_polygon(pts.iter().map(|&(x, y)| g(x, y)).collect(), color, Stroke::NONE));
        };
        let ring = |x: f32, y: f32, r: f32| {
            p.circle_stroke(g(x, y), r * s, st);
        };
        let dot = |x: f32, y: f32, r: f32| {
            p.circle_filled(g(x, y), r * s, color);
        };
        let rrect = |x0: f32, y0: f32, x1: f32, y1: f32, r: f32| {
            p.rect_stroke(Rect::from_min_max(g(x0, y0), g(x1, y1)), CornerRadius::same((r * s) as u8), st, StrokeKind::Middle);
        };
        let rfill = |x0: f32, y0: f32, x1: f32, y1: f32, r: f32, c: Color32| {
            p.rect_filled(Rect::from_min_max(g(x0, y0), g(x1, y1)), CornerRadius::same((r * s) as u8), c);
        };
        let arc = |x: f32, y: f32, r: f32, a0: f32, a1: f32| -> Vec<Pos2> {
            let n = 24;
            (0..=n)
                .map(|k| {
                    let t = (a0 + (a1 - a0) * k as f32 / n as f32).to_radians();
                    g(x + r * t.cos(), y + r * t.sin())
                })
                .collect()
        };
        let soft = color.gamma_multiply(0.35);
        match self {
            Icon::Music => {
                line(&[(9.0, 18.0), (9.0, 5.5), (19.0, 3.5), (19.0, 16.0)]);
                dot(6.6, 18.0, 2.8);
                dot(16.6, 16.0, 2.8);
            }
            Icon::Disc => {
                // A MiniDisc cartridge: the case, its sliding shutter and the disc's hub.
                rrect(3.0, 3.0, 21.0, 21.0, 3.0);
                rfill(3.8, 6.0, 11.0, 15.0, 1.0, soft);
                line(&[(11.0, 6.0), (11.0, 15.0)]);
                ring(14.5, 13.0, 4.5);
                dot(14.5, 13.0, 1.3);
            }
            Icon::Recorder => {
                rrect(3.0, 3.5, 21.0, 20.5, 3.5);
                rfill(6.0, 6.5, 18.0, 11.0, 1.5, soft);
                rrect(6.0, 6.5, 18.0, 11.0, 1.5);
                dot(7.5, 15.5, 1.2);
                dot(10.5, 15.5, 1.2);
                rfill(13.5, 14.3, 18.0, 16.7, 1.0, color);
            }
            Icon::Send => {
                closed(&[(3.0, 11.0), (21.0, 3.0), (14.0, 21.0), (11.0, 13.0)]);
                line(&[(11.0, 13.0), (21.0, 3.0)]);
            }
            Icon::Settings => {
                for k in 0..8 {
                    let t = (k as f32 * 45.0).to_radians();
                    let (c, sn) = (t.cos(), t.sin());
                    p.line_segment([g(12.0 + 6.5 * c, 12.0 + 6.5 * sn), g(12.0 + 9.5 * c, 12.0 + 9.5 * sn)], Stroke::new(sw * 1.7, color));
                }
                ring(12.0, 12.0, 6.5);
                ring(12.0, 12.0, 2.6);
            }
            Icon::Help => {
                ring(12.0, 12.0, 9.5);
                line(&[(9.2, 9.6), (9.6, 8.0), (11.0, 7.0), (13.0, 7.0), (14.6, 8.2), (14.8, 9.8), (13.8, 11.2), (12.2, 12.2), (12.0, 14.0)]);
                dot(12.0, 17.2, 1.2);
            }
            Icon::Search => {
                ring(10.5, 10.5, 6.5);
                line(&[(15.3, 15.3), (20.5, 20.5)]);
            }
            Icon::Play => fill(&[(7.0, 4.0), (20.0, 12.0), (7.0, 20.0)]),
            Icon::Pause => {
                rfill(6.0, 4.5, 10.0, 19.5, 1.0, color);
                rfill(14.0, 4.5, 18.0, 19.5, 1.0, color);
            }
            Icon::Stop => rfill(5.5, 5.5, 18.5, 18.5, 2.0, color),
            Icon::Prev => {
                fill(&[(19.0, 5.0), (9.0, 12.0), (19.0, 19.0)]);
                rfill(5.0, 5.0, 7.5, 19.0, 0.5, color);
            }
            Icon::Next => {
                fill(&[(5.0, 5.0), (15.0, 12.0), (5.0, 19.0)]);
                rfill(16.5, 5.0, 19.0, 19.0, 0.5, color);
            }
            Icon::Eject => {
                fill(&[(4.0, 13.5), (12.0, 4.5), (20.0, 13.5)]);
                rfill(4.0, 16.5, 20.0, 19.5, 1.0, color);
            }
            Icon::Rename => {
                closed(&[(4.0, 20.0), (5.0, 15.0), (16.0, 4.0), (20.0, 8.0), (9.0, 19.0)]);
                line(&[(13.5, 6.5), (17.5, 10.5)]);
            }
            Icon::Delete => {
                line(&[(4.0, 6.5), (20.0, 6.5)]);
                line(&[(6.0, 6.5), (7.0, 20.5), (17.0, 20.5), (18.0, 6.5)]);
                line(&[(9.0, 6.5), (9.5, 3.5), (14.5, 3.5), (15.0, 6.5)]);
                line(&[(10.0, 10.5), (10.2, 16.5)]);
                line(&[(14.0, 10.5), (13.8, 16.5)]);
            }
            Icon::Up => {
                line(&[(12.0, 20.0), (12.0, 5.0)]);
                line(&[(6.0, 11.0), (12.0, 5.0), (18.0, 11.0)]);
            }
            Icon::Down => {
                line(&[(12.0, 4.0), (12.0, 19.0)]);
                line(&[(6.0, 13.0), (12.0, 19.0), (18.0, 13.0)]);
            }
            Icon::Group => {
                closed(&[(12.0, 3.0), (21.0, 8.0), (12.0, 13.0), (3.0, 8.0)]);
                line(&[(3.0, 12.0), (12.0, 17.0), (21.0, 12.0)]);
                line(&[(3.0, 16.0), (12.0, 21.0), (21.0, 16.0)]);
            }
            Icon::Ungroup => {
                rrect(3.0, 3.0, 11.5, 11.5, 2.0);
                rrect(12.5, 12.5, 21.0, 21.0, 2.0);
                line(&[(14.0, 4.0), (20.0, 4.0), (20.0, 10.0)]);
                line(&[(4.0, 14.0), (4.0, 20.0), (10.0, 20.0)]);
            }
            Icon::Save | Icon::Download => {
                line(&[(12.0, 3.0), (12.0, 15.0)]);
                line(&[(7.0, 10.0), (12.0, 15.0), (17.0, 10.0)]);
                line(&[(4.0, 15.0), (4.0, 20.0), (20.0, 20.0), (20.0, 15.0)]);
            }
            Icon::Label => {
                closed(&[(3.0, 12.0), (12.0, 3.0), (20.0, 3.0), (21.0, 4.0), (21.0, 12.0), (12.0, 21.0)]);
                ring(16.3, 7.7, 1.7);
            }
            Icon::Erase => {
                ring(12.0, 12.0, 8.5);
                ring(12.0, 12.0, 2.2);
                line(&[(5.5, 18.5), (18.5, 5.5)]);
            }
            Icon::Usb => {
                line(&[(12.0, 20.0), (12.0, 4.5)]);
                fill(&[(9.5, 7.0), (12.0, 3.0), (14.5, 7.0)]);
                line(&[(12.0, 16.0), (7.0, 13.0), (7.0, 10.0)]);
                ring(7.0, 8.7, 1.4);
                line(&[(12.0, 13.0), (17.0, 10.0), (17.0, 8.5)]);
                rfill(15.6, 5.8, 18.4, 8.6, 0.3, color);
                dot(12.0, 20.0, 1.9);
            }
            Icon::Info => {
                ring(12.0, 12.0, 9.5);
                line(&[(12.0, 11.0), (12.0, 17.0)]);
                dot(12.0, 7.7, 1.2);
            }
            Icon::Warning => {
                closed(&[(12.0, 3.0), (22.0, 20.5), (2.0, 20.5)]);
                line(&[(12.0, 9.5), (12.0, 14.5)]);
                dot(12.0, 17.5, 1.2);
            }
            Icon::Check => line(&[(5.0, 12.5), (10.0, 17.5), (19.0, 7.0)]),
            Icon::Close => {
                line(&[(6.0, 6.0), (18.0, 18.0)]);
                line(&[(18.0, 6.0), (6.0, 18.0)]);
            }
            Icon::Add => {
                line(&[(12.0, 5.0), (12.0, 19.0)]);
                line(&[(5.0, 12.0), (19.0, 12.0)]);
            }
            Icon::Refresh => {
                p.add(PathShape::line(arc(12.0, 12.0, 7.5, -60.0, 250.0), st));
                let t = (-60f32).to_radians();
                let e = (12.0 + 7.5 * t.cos(), 12.0 + 7.5 * t.sin());
                fill(&[(e.0 + 3.2, e.1 - 0.6), (e.0 - 2.4, e.1 - 3.4), (e.0 - 0.4, e.1 + 2.8)]);
            }
            Icon::Folder => closed(&[(3.0, 6.0), (9.0, 6.0), (11.0, 8.5), (21.0, 8.5), (21.0, 19.0), (3.0, 19.0)]),
            Icon::File => {
                closed(&[(6.0, 3.0), (14.0, 3.0), (19.0, 8.0), (19.0, 21.0), (6.0, 21.0)]);
                line(&[(14.0, 3.0), (14.0, 8.0), (19.0, 8.0)]);
            }
            Icon::Wave => {
                for (x, h) in [(4.0, 3.0), (7.5, 8.0), (11.0, 14.0), (14.5, 9.0), (18.0, 5.0), (21.0, 10.0)] {
                    p.line_segment([g(x, 12.0 - h / 2.0), g(x, 12.0 + h / 2.0)], Stroke::new(sw * 1.2, color));
                }
            }
            Icon::Cd => {
                ring(12.0, 12.0, 9.5);
                ring(12.0, 12.0, 2.6);
                p.add(PathShape::line(arc(12.0, 12.0, 6.2, 200.0, 250.0), Stroke::new(sw, soft)));
            }
            Icon::Broom => {
                line(&[(20.0, 3.0), (12.0, 12.5)]);
                closed(&[(12.0, 12.5), (7.0, 13.5), (3.0, 21.0), (10.5, 21.0), (14.0, 15.5)]);
                line(&[(7.0, 21.0), (8.8, 16.5)]);
            }
            Icon::Magic => {
                line(&[(4.0, 20.0), (15.0, 9.0)]);
                line(&[(17.0, 2.5), (17.0, 7.5)]);
                line(&[(14.5, 5.0), (19.5, 5.0)]);
                line(&[(20.5, 11.0), (20.5, 14.0)]);
                line(&[(19.0, 12.5), (22.0, 12.5)]);
                line(&[(9.5, 3.0), (9.5, 6.0)]);
                line(&[(8.0, 4.5), (11.0, 4.5)]);
            }
            Icon::Copy => {
                rrect(8.0, 8.0, 20.0, 20.0, 2.0);
                line(&[(16.0, 8.0), (16.0, 4.0), (4.0, 4.0), (4.0, 16.0), (8.0, 16.0)]);
            }
            Icon::List => {
                for y in [6.0, 12.0, 18.0] {
                    line(&[(9.0, y), (20.0, y)]);
                    dot(4.8, y, 1.3);
                }
            }
            Icon::Update => {
                ring(12.0, 12.0, 9.5);
                line(&[(12.0, 16.5), (12.0, 7.5)]);
                line(&[(8.5, 11.0), (12.0, 7.5), (15.5, 11.0)]);
            }
            Icon::Heart => {
                let pts: Vec<(f32, f32)> = (0..40)
                    .map(|k| {
                        let t = k as f32 / 40.0 * std::f32::consts::TAU;
                        let x = 16.0 * t.sin().powi(3);
                        let y = 13.0 * t.cos() - 5.0 * (2.0 * t).cos() - 2.0 * (3.0 * t).cos() - (4.0 * t).cos();
                        (12.0 + x * 0.55, 11.5 - y * 0.55)
                    })
                    .collect();
                closed(&pts);
            }
            Icon::Link => {
                line(&[(14.0, 4.0), (20.0, 4.0), (20.0, 10.0)]);
                line(&[(20.0, 4.0), (11.0, 13.0)]);
                line(&[(10.0, 6.0), (4.0, 6.0), (4.0, 20.0), (18.0, 20.0), (18.0, 14.0)]);
            }
            Icon::Plug => {
                line(&[(9.0, 3.0), (9.0, 8.0)]);
                line(&[(15.0, 3.0), (15.0, 8.0)]);
                closed(&[(6.0, 8.0), (18.0, 8.0), (18.0, 12.0), (14.5, 16.0), (9.5, 16.0), (6.0, 12.0)]);
                line(&[(12.0, 16.0), (12.0, 21.0)]);
            }
            Icon::Artist => {
                ring(12.0, 8.0, 4.0);
                line(&[(4.0, 21.0), (5.0, 17.0), (8.0, 14.5), (16.0, 14.5), (19.0, 17.0), (20.0, 21.0)]);
            }
            Icon::Album => {
                rrect(3.0, 3.0, 21.0, 21.0, 2.5);
                ring(12.0, 12.0, 5.0);
                dot(12.0, 12.0, 1.2);
            }
            Icon::Grid => {
                for (x, y) in [(3.0, 3.0), (13.0, 3.0), (3.0, 13.0), (13.0, 13.0)] {
                    rrect(x, y, x + 8.0, y + 8.0, 2.0);
                }
            }
            Icon::Headphones => {
                p.add(PathShape::line(arc(12.0, 13.5, 8.5, 180.0, 360.0), st));
                rfill(3.0, 13.0, 7.0, 20.5, 2.0, color);
                rfill(17.0, 13.0, 21.0, 20.5, 2.0, color);
            }
            Icon::Lock => {
                rrect(5.0, 11.0, 19.0, 21.0, 2.0);
                let mut pts = vec![g(7.5, 11.0)];
                pts.extend(arc(12.0, 8.0, 4.5, 180.0, 360.0));
                pts.push(g(16.5, 11.0));
                p.add(PathShape::line(pts, st));
            }
            Icon::Mic => {
                rrect(9.0, 3.0, 15.0, 14.5, 3.0);
                p.add(PathShape::line(arc(12.0, 11.0, 6.0, 0.0, 180.0), st));
                line(&[(12.0, 17.0), (12.0, 21.0)]);
                line(&[(8.5, 21.0), (15.5, 21.0)]);
            }
            Icon::Record => {
                ring(12.0, 12.0, 9.5);
                dot(12.0, 12.0, 5.5);
            }
            Icon::Tape => {
                rrect(2.5, 5.0, 21.5, 19.0, 2.5);
                ring(8.0, 11.0, 2.3);
                ring(16.0, 11.0, 2.3);
                line(&[(7.0, 19.0), (8.5, 15.5), (15.5, 15.5), (17.0, 19.0)]);
            }
            Icon::Clock => {
                ring(12.0, 12.0, 9.5);
                line(&[(12.0, 6.5), (12.0, 12.0), (16.0, 14.0)]);
            }
            Icon::Globe => {
                ring(12.0, 12.0, 9.5);
                let pts: Vec<(f32, f32)> = (0..=32).map(|k| { let t = k as f32 / 32.0 * std::f32::consts::TAU; (12.0 + 4.2 * t.cos(), 12.0 + 9.5 * t.sin()) }).collect();
                closed(&pts);
                line(&[(2.5, 12.0), (21.5, 12.0)]);
                line(&[(4.0, 7.0), (20.0, 7.0)]);
                line(&[(4.0, 17.0), (20.0, 17.0)]);
            }
            Icon::Sparkle => {
                fill(&[(12.0, 2.5), (14.0, 10.0), (21.5, 12.0), (14.0, 14.0), (12.0, 21.5), (10.0, 14.0), (2.5, 12.0), (10.0, 10.0)]);
            }
        }
    }
}

/// A glowing glass badge with an icon in it (dialog and section headings).
pub(super) fn badge(ui: &mut egui::Ui, icon: Icon, size: f32, color: Color32) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    if ui.is_rect_visible(rect) {
        paint_badge(ui.painter(), rect, icon, color);
    }
    resp
}

pub(super) fn paint_badge(p: &egui::Painter, rect: Rect, icon: Icon, color: Color32) {
    let r = (rect.height() * 0.3) as u8;
    glow(p, rect.center(), rect.width() * 0.95, color, 40);
    let [cr, cg, cb, _] = color.to_array();
    p.rect(rect, CornerRadius::same(r), glass_rgba(cr, cg, cb, 38), Stroke::new(1.0, glass_rgba(cr, cg, cb, 120)), StrokeKind::Inside);
    sheen(p, rect, r as f32);
    icon.paint(p, rect.shrink(rect.width() * 0.24), color);
}

// ---------------------------------------------------------------------------
// Buttons with icons

/// A button with an icon before its text (or an icon alone).
pub(super) struct IconButton {
    icon: Icon,
    text: Option<WidgetText>,
    fill: Option<Color32>,
    color: Option<Color32>,
    small: bool,
    selected: bool,
    frame: bool,
    min_width: f32,
    tall: bool,
}

use egui::WidgetText;

impl IconButton {
    pub(super) fn new(icon: Icon, text: impl Into<WidgetText>) -> Self {
        IconButton { icon, text: Some(text.into()), fill: None, color: None, small: false, selected: false, frame: true, min_width: 0.0, tall: false }
    }

    /// Just the icon (give it a hover text).
    pub(super) fn bare(icon: Icon) -> Self {
        IconButton { icon, text: None, fill: None, color: None, small: false, selected: false, frame: true, min_width: 0.0, tall: false }
    }

    pub(super) fn fill(mut self, c: Color32) -> Self {
        self.fill = Some(c);
        self
    }

    /// The icon's (and text's) colour.
    pub(super) fn color(mut self, c: Color32) -> Self {
        self.color = Some(c);
        self
    }

    pub(super) fn small(mut self) -> Self {
        self.small = true;
        self
    }

    pub(super) fn selected(mut self, on: bool) -> Self {
        self.selected = on;
        self
    }

    pub(super) fn frame(mut self, on: bool) -> Self {
        self.frame = on;
        self
    }

    pub(super) fn min_width(mut self, w: f32) -> Self {
        self.min_width = w;
        self
    }

    /// Taller, for the main call to action.
    pub(super) fn tall(mut self) -> Self {
        self.tall = true;
        self
    }

    /// The main action: filled with the accent, dark text.
    pub(super) fn primary(self) -> Self {
        self.fill(ACCENT).color(BG)
    }
}

impl egui::Widget for IconButton {
    fn ui(self, ui: &mut egui::Ui) -> egui::Response {
        let pad = if self.small { Vec2::new(7.0, 3.0) } else { Vec2::new(10.0, 5.0) };
        let isz = if self.tall { 18.0 } else if self.small { 12.0 } else { 14.0 };
        let gap = if self.small { 5.0 } else { 7.0 };
        let galley = self.text.clone().map(|t| {
            let t = if self.small && !matches!(t, WidgetText::RichText(_)) { WidgetText::from(RichText::new(t.text()).size(12.0)) } else { t };
            t.into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, egui::TextStyle::Button)
        });
        let text_w = galley.as_ref().map_or(0.0, |g| gap + g.size().x);
        let text_h = galley.as_ref().map_or(0.0, |g| g.size().y);
        let min_h = if self.tall { 44.0 } else if self.small { 24.0 } else { ui.spacing().interact_size.y.max(24.0) };
        let size = Vec2::new((pad.x * 2.0 + isz + text_w).max(self.min_width), (isz.max(text_h) + pad.y * 2.0).max(min_h));
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
        let label = galley.as_ref().map(|g| g.text().to_string()).unwrap_or_else(|| format!("{:?}", self.icon));
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), self.selected, &label));
        if ui.is_rect_visible(rect) {
            let vis = ui.style().interact_selectable(&resp, self.selected);
            let radius = if self.tall { 12 } else { 8 };
            let p = ui.painter();
            if self.frame || resp.hovered() || self.selected {
                let fill = match self.fill {
                    Some(c) if resp.hovered() => c.gamma_multiply(1.12),
                    Some(c) => c,
                    None => vis.weak_bg_fill,
                };
                let stroke = if self.fill.is_some() { Stroke::NONE } else { vis.bg_stroke };
                if self.fill.is_some() && ui.is_enabled() {
                    glow(p, rect.center(), rect.width().max(40.0) * 0.75, self.fill.unwrap_or(ACCENT), if resp.hovered() { 46 } else { 26 });
                }
                p.rect(rect, CornerRadius::same(radius), fill, stroke, StrokeKind::Inside);
                if self.frame {
                    sheen(p, rect, radius as f32);
                }
            }
            let color = self.color.unwrap_or(if self.selected { Color32::WHITE } else { vis.text_color() });
            let content_w = isz + text_w;
            let left = if self.min_width > 0.0 || self.tall { rect.center().x - content_w / 2.0 } else { rect.left() + pad.x };
            let irect = Rect::from_center_size(Pos2::new(left + isz / 2.0, rect.center().y), Vec2::splat(isz));
            self.icon.paint(p, irect, color);
            if let Some(g) = galley {
                let pos = Pos2::new(left + isz + gap, rect.center().y - g.size().y / 2.0);
                p.galley(pos, g, color);
            }
        }
        resp
    }
}

/// Shorthand for an icon button.
pub(super) fn ibtn(icon: Icon, text: impl Into<WidgetText>) -> IconButton {
    IconButton::new(icon, text)
}

// ---------------------------------------------------------------------------
// Windows

/// Put a glowing icon badge at the left of a window's title bar (the close
/// button sits at the right), so every dialog shows what it's about at a
/// glance. Call with what `egui::Window::show` returned.
pub(super) fn title_icon<R>(ctx: &egui::Context, shown: &Option<egui::InnerResponse<R>>, icon: Icon, color: Color32) {
    let Some(r) = shown else { return };
    let rect = r.response.rect;
    let p = ctx.layer_painter(r.response.layer_id);
    // The title bar: the window's top margin plus a row of text.
    let h = ctx.global_style().spacing.interact_size.y.max(ctx.global_style().text_styles[&egui::TextStyle::Heading].size * 1.0);
    let cy = rect.top() + ctx.global_style().spacing.window_margin.top as f32 + h / 2.0 + 1.0;
    let badge = Rect::from_center_size(Pos2::new(rect.left() + 20.0, cy), Vec2::splat(22.0));
    paint_badge(&p, badge, icon, color);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn see_through_colours_are_premultiplied() {
        let c = glass_rgba(255, 255, 255, 51);
        assert_eq!(c.to_array(), [51, 51, 51, 51]);
        assert_eq!(glass_rgba(57, 181, 224, 0).to_array(), [0, 0, 0, 0]);
        assert_eq!(glass_rgba(16, 19, 23, 255).to_array(), [16, 19, 23, 255]);
    }

    #[test]
    fn icons_and_buttons_draw() {
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(Default::default(), |ui| {
            let p = ui.painter().clone();
            for (k, icon) in [Icon::Music, Icon::Disc, Icon::Send, Icon::Settings, Icon::Refresh, Icon::Heart, Icon::Lock, Icon::Mic, Icon::Headphones, Icon::Usb]
                .into_iter()
                .enumerate()
            {
                icon.paint(&p, Rect::from_min_size(Pos2::new(k as f32 * 30.0, 0.0), Vec2::splat(24.0)), TEXT);
            }
            ui.add(ibtn(Icon::Send, "Send").primary().tall().min_width(128.0));
            ui.add(IconButton::bare(Icon::Up).small());
            paint_backdrop(ui.ctx());
        });
        assert!(!out.shapes.is_empty());
        out.textures_delta.clear();
    }
}

/// The frame for big full-window screens shown over the app (modals).
pub(super) fn modal_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(GLASS_WINDOW)
        .stroke(Stroke::new(1.0, glass_rgba(255, 255, 255, 30)))
        .corner_radius(CornerRadius::same(18))
        .inner_margin(Margin::same(18))
        .shadow(egui::Shadow { offset: [0, 16], blur: 48, spread: 0, color: Color32::from_black_alpha(160) })
}

/// The heading of a glass screen: a glowing badge, the title and a line
/// about it, and a close button on the right. True when close is pressed.
pub(super) fn screen_header(ui: &mut egui::Ui, icon: Icon, title: &str, sub: &str, color: Color32) -> bool {
    let top = ui.max_rect();
    glow(ui.painter(), top.left_top() + Vec2::new(22.0, 22.0), 150.0, color, 38);
    let mut close = false;
    ui.horizontal(|ui| {
        badge(ui, icon, 46.0, color);
        ui.add_space(6.0);
        ui.vertical(|ui| {
            ui.add_space(2.0);
            ui.label(RichText::new(title).size(21.0).strong().color(TEXT));
            ui.label(RichText::new(sub).size(12.0).color(DIM));
        });
        ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
            close = ui.add(IconButton::bare(Icon::Close)).on_hover_text("Close").clicked();
        });
    });
    close
}

/// Tabs in a frosted strip: each an icon and a name; returns the one clicked.
pub(super) fn tab_strip<T: Copy + PartialEq>(ui: &mut egui::Ui, tabs: &[(T, Icon, &str, &str)], current: T) -> Option<T> {
    let mut picked = None;
    let r = egui::Frame::new()
        .fill(GLASS_CARD)
        .stroke(Stroke::new(1.0, GLASS_EDGE))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::same(4))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for &(t, icon, name, about) in tabs {
                    let sel = t == current;
                    let text = RichText::new(name).size(13.5).strong().color(if sel { Color32::WHITE } else { DIM });
                    let b = IconButton::new(icon, text).selected(sel).frame(sel);
                    let b = if sel { b.fill(glass_rgba(57, 181, 224, 70)).color(Color32::WHITE) } else { b };
                    if ui.add(b).on_hover_text(about).clicked() && !sel {
                        picked = Some(t);
                    }
                }
            });
        });
    sheen(ui.painter(), r.response.rect, 12.0);
    picked
}

/// A frosted card for one group of settings or help: a small icon badge and
/// a title, then what's in it.
pub(super) fn section<R>(ui: &mut egui::Ui, icon: Icon, title: &str, color: Color32, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let r = egui::Frame::new()
        .fill(GLASS_CARD)
        .stroke(Stroke::new(1.0, GLASS_EDGE))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                badge(ui, icon, 28.0, color);
                ui.add_space(2.0);
                ui.label(RichText::new(title).size(14.5).strong().color(TEXT));
            });
            ui.add_space(4.0);
            add(ui)
        });
    sheen(ui.painter(), r.response.rect, 12.0);
    ui.add_space(8.0);
    r.inner
}

/// A step's number in a small glowing circle, the text beside it.
pub(super) fn step(ui: &mut egui::Ui, mark: &str, text: &str) {
    ui.horizontal_top(|ui| {
        let (r, _) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
        let p = ui.painter();
        if mark == "•" {
            p.circle_filled(r.center() + Vec2::new(0.0, 1.0), 3.0, ACCENT);
        } else {
            p.circle_filled(r.center(), 9.5, glass_rgba(57, 181, 224, 45));
            p.circle_stroke(r.center(), 9.5, Stroke::new(1.0, glass_rgba(57, 181, 224, 120)));
            p.text(r.center(), Align2::CENTER_CENTER, mark.trim_end_matches('.'), FontId::proportional(11.0), ACCENT);
        }
        ui.add(egui::Label::new(RichText::new(text).color(TEXT)).wrap());
    });
    ui.add_space(3.0);
}
