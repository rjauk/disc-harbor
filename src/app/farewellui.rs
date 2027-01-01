//! The end of a recording session: after Disconnect, a card that shows the
//! recorder finishing up, says when it's safe to unplug, and notices when it
//! has been unplugged, so the session ends on a clear, friendly note.

use super::*;

/// Which recorder the session was with.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Target {
    /// A Hi-MD Walkman in Hi-MD mode, at this drive.
    HiMd(PathBuf),
    /// A Net MD recorder (its USB identity).
    NetMd(String),
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Stage {
    /// The recorder is finishing saving and stopping its disc.
    Saving,
    /// The computer has let go; the recorder is finalising the disc on its
    /// own (its screen says "Accessing"). Nothing on USB says when that's
    /// over, so the person says so.
    Finalising,
    /// Done: the recorder can be unplugged.
    Unplug,
    /// It has been unplugged.
    Unplugged,
    /// Disconnecting didn't work.
    Failed(String),
}

pub(super) struct Farewell {
    pub target: Target,
    pub name: String,
    pub stage: Stage,
    /// When the stage began.
    pub since: std::time::Instant,
    /// Tracks recorded to it this session.
    pub recorded: usize,
    /// The recorder was seen still plugged in over USB after its disc stopped
    /// (so its unplugging can be noticed).
    pub seen_on_usb: bool,
}

impl Farewell {
    pub fn new(target: Target, name: String, recorded: usize) -> Farewell {
        Farewell { target, name, stage: Stage::Saving, since: std::time::Instant::now(), recorded, seen_on_usb: false }
    }

    pub fn set(&mut self, stage: Stage) {
        if self.stage != stage {
            self.stage = stage;
            self.since = std::time::Instant::now();
        }
    }

    /// "3 tracks were recorded this session." (or nothing when none were).
    fn session_line(&self) -> String {
        match self.recorded {
            0 => String::new(),
            1 => "1 track was recorded this session.".into(),
            n => format!("{n} tracks were recorded this session."),
        }
    }
}

/// What the recorder's screen shows while it finalises the disc.
fn finalise_hint(target: &Target) -> &'static str {
    match target {
        Target::HiMd(_) => "Its screen shows \"Accessing\" while it does this.",
        Target::NetMd(_) => "Its screen shows that it's writing to the disc (on many models \"Accessing\" or \"TOC\") while it does this.",
    }
}

/// For screenshots: DISC_HARBOR_PREVIEW_FAREWELL = saving, finalise, unplug, done or failed.
pub(super) fn preview(v: &str) -> Farewell {
    let mut f = Farewell::new(Target::HiMd(PathBuf::from("F:\\")), "Sony MZ-NH700".into(), 4);
    f.stage = match v {
        "finalise" => Stage::Finalising,
        "unplug" => Stage::Unplug,
        "done" => Stage::Unplugged,
        "failed" => Stage::Failed("Windows says the recorder is still in use: close any window or program showing its files (such as File Explorer) and press Disconnect again.".into()),
        _ => Stage::Saving,
    };
    f
}

impl App {
    /// A Sony USB device without a driver is most likely a Hi-MD Walkman
    /// (one has been seen, or is being disconnected).
    pub(super) fn himd_context(&self) -> bool {
        self.himd_seen || self.himd_farewell()
    }

    /// A Hi-MD Walkman is being (or has just been) disconnected.
    pub(super) fn himd_farewell(&self) -> bool {
        self.farewells.iter().any(|f| matches!(f.target, Target::HiMd(_)))
    }

    /// Which recorder the tab on screen is, as an end-of-session card knows it.
    pub(super) fn dev_target(&self) -> Option<Target> {
        match &self.dev.kind {
            DevKind::HiMd(root) => Some(Target::HiMd(root.clone())),
            DevKind::NetMd(key) => Some(Target::NetMd(key.clone())),
            _ => None,
        }
    }

    /// The card for this recorder, if it has one.
    pub(super) fn farewell_of(&mut self, target: &Target) -> Option<&mut Farewell> {
        self.farewells.iter_mut().find(|f| f.target == *target)
    }

    /// Move the card for the recorder on screen on to `stage` (if it has one).
    pub(super) fn set_farewell_stage(&mut self, stage: Stage) {
        let Some(t) = self.dev_target() else { return };
        if let Some(f) = self.farewell_of(&t) {
            f.set(stage);
        }
    }

    /// Start the end-of-session card for the recorder on screen. Each
    /// recorder has its own, so several can be disconnected one after
    /// another (or while others are still recording).
    pub(super) fn begin_farewell(&mut self, target: Target) {
        let id = self.dev.id;
        let recorded = self.queue.iter().filter(|q| q.dev == id && q.state == JobState::Done).count();
        let name = match &self.dev.himd {
            Some(d) => d.device.clone().unwrap_or_else(|| self.dev.label.clone()),
            None => self.dev.label.clone(),
        };
        self.farewells.retain(|f| f.target != target);
        self.farewells.push(Farewell::new(target, name, recorded));
    }

    /// The recorders these cards are about (`which`) have gone from USB.
    pub(super) fn farewell_unplugged(&mut self, which: impl Fn(&Farewell) -> bool) {
        let mut lines = Vec::new();
        for f in self.farewells.iter_mut().filter(|f| which(f)) {
            if matches!(f.stage, Stage::Unplug | Stage::Finalising | Stage::Saving) {
                f.set(Stage::Unplugged);
                lines.push(format!("{} has been unplugged. All done: your music is on the disc, ready to play.", f.name));
            }
        }
        for l in lines {
            self.info(l);
        }
    }

    /// One card per recorder being disconnected; several sit a little apart.
    pub(super) fn farewell_window(&mut self, ctx: &egui::Context) {
        // "All done" closes by itself after a little while.
        let shot = self.shot.is_some();
        self.farewells.retain(|f| shot || f.stage != Stage::Unplugged || f.since.elapsed() <= std::time::Duration::from_secs(8));
        for k in (0..self.farewells.len()).rev() {
            self.farewell_card(ctx, k);
        }
    }

    fn farewell_card(&mut self, ctx: &egui::Context, k: usize) {
        let Some(f) = self.farewells.get(k) else { return };
        let t = ctx.input(|i| i.time) as f32;
        ctx.request_repaint_after(std::time::Duration::from_millis(33));
        let mut close = false;
        let mut retry = false;
        let mut finalised = false;
        let title = match &f.stage {
            Stage::Saving => "Ending the session",
            Stage::Finalising => "Finalising the disc",
            Stage::Unplug => "Ready to unplug",
            Stage::Unplugged => "All done",
            Stage::Failed(_) => "The recorder is still connected",
        };
        // With more than one card, each says which recorder it's about.
        let title = if self.farewells.len() > 1 { format!("{title}: {}", f.name) } else { title.to_string() };
        let target = f.target.clone();
        let shown = egui::Window::new(RichText::new(title).strong())
            .id(egui::Id::unique(("farewell", format!("{target:?}"))))
            .collapsible(false)
            .resizable(false)
            .title_bar(true)
            .fixed_size([440.0, 0.0])
            .pivot(egui::Align2::CENTER_CENTER)
            // Side by side when there are several (they can be dragged too).
            .default_pos(ctx.content_rect().center() + Vec2::new(460.0 * (k as f32 - (self.farewells.len() as f32 - 1.0) / 2.0), 0.0))
            .show(ctx, |ui| {
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::new(120.0, 96.0), Sense::hover());
                    let p = ui.painter();
                    match &f.stage {
                        Stage::Saving => draw_spinning_disc(p, Rect::from_center_size(r.center(), Vec2::splat(80.0)), t * 1.2, t),
                        Stage::Finalising => draw_accessing(p, r, t),
                        Stage::Unplug => draw_unplug(p, r, t),
                        Stage::Unplugged => draw_done(p, r, f.since.elapsed().as_secs_f32()),
                        Stage::Failed(_) => draw_still_connected(p, r),
                    }
                    ui.add_space(10.0);
                    ui.vertical(|ui| {
                        ui.set_width(290.0);
                        let (head, body): (String, String) = match &f.stage {
                            Stage::Saving => (
                                format!("Finishing up with {}", f.name),
                                "The recorder is saving everything and stopping its disc. This takes a few seconds: leave it plugged in for now.".into(),
                            ),
                            Stage::Finalising => (
                                format!("Please check {} has finished finalising the disc", f.name),
                                format!(
                                    "Disc Harbor has finished with it, and the recorder is now finalising the disc by itself. {} Leave it plugged in until that has gone, then press \"It's finished\" and you can safely unplug it.",
                                    finalise_hint(&f.target)
                                ),
                            ),
                            Stage::Unplug => (
                                "Your music is safely on the disc".into(),
                                format!(
                                    "You can unplug {} now.{} Plug it in again any time to send more music.",
                                    f.name,
                                    if matches!(f.target, Target::HiMd(_)) { " Its disc has stopped." } else { "" }
                                ),
                            ),
                            Stage::Unplugged => (format!("{} is unplugged", f.name), "Everything is saved on the disc, ready to play.".into()),
                            Stage::Failed(e) => ("It couldn't be stopped just yet".into(), e.clone()),
                        };
                        ui.label(RichText::new(head).size(15.0).strong().color(TEXT));
                        ui.add_space(2.0);
                        ui.add(egui::Label::new(RichText::new(body).color(DIM)).wrap());
                        let s = f.session_line();
                        if !s.is_empty() && !matches!(f.stage, Stage::Failed(_)) {
                            ui.add_space(4.0);
                            ui.label(RichText::new(s).size(12.0).color(GREEN));
                        }
                    });
                });
                ui.add_space(8.0);
                // The steps, with where things are: done, under way, still to come.
                let now = match &f.stage {
                    Stage::Saving | Stage::Failed(_) => 0,
                    Stage::Finalising => 1,
                    Stage::Unplug => 2,
                    Stage::Unplugged => 4,
                };
                let steps = [
                    "Save and stop the disc".to_string(),
                    format!("Please check {} has finished finalising the disc", f.name),
                    "Unplug the recorder".to_string(),
                    "All done".to_string(),
                ];
                egui::Frame::new().fill(PANEL2).corner_radius(CornerRadius::same(6)).inner_margin(Margin::symmetric(10, 6)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    for (k, text) in steps.iter().enumerate() {
                        let done = k < now || now == 4;
                        let under_way = k == now && now < 3;
                        let color = if done { GREEN } else if under_way { AMBER } else { DIM };
                        ui.horizontal(|ui| {
                            let mark = if done { "✔".to_string() } else { (k + 1).to_string() };
                            ui.add_sized([16.0, 18.0], egui::Label::new(RichText::new(mark).strong().color(color)));
                            let label = RichText::new(text).size(12.5).color(color);
                            ui.label(if under_way { label.strong() } else { label });
                            if under_way {
                                ui.add(egui::Spinner::new().size(11.0).color(AMBER));
                            }
                        });
                    }
                });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    match &f.stage {
                        Stage::Saving => {
                            ui.add(egui::Spinner::new().size(14.0));
                            ui.label(RichText::new("Working...").size(12.0).color(DIM));
                        }
                        Stage::Finalising => {
                            if ui
                                .add(egui::Button::new(RichText::new("It's finished").color(BG).strong()).fill(ACCENT).min_size(Vec2::new(110.0, 26.0)))
                                .on_hover_text("Press this once the recorder's screen no longer shows \"Accessing\"")
                                .clicked()
                            {
                                finalised = true;
                            }
                            let secs = f.since.elapsed().as_secs();
                            ui.label(RichText::new(format!("Waiting {}:{:02}", secs / 60, secs % 60)).size(12.0).color(DIM));
                        }
                        Stage::Unplug => {
                            if ui.add(egui::Button::new(RichText::new("Done").color(BG).strong()).fill(ACCENT).min_size(Vec2::new(80.0, 26.0))).clicked() {
                                close = true;
                            }
                            let hint = if f.seen_on_usb { "Disc Harbor notices when it's unplugged." } else { "Close this once it's unplugged." };
                            ui.label(RichText::new(hint).size(12.0).color(DIM));
                        }
                        Stage::Unplugged => {
                            if ui.add(egui::Button::new(RichText::new("Close").color(BG).strong()).fill(ACCENT).min_size(Vec2::new(80.0, 26.0))).clicked() {
                                close = true;
                            }
                        }
                        Stage::Failed(_) => {
                            let can = matches!(&f.target, Target::HiMd(root) if self.himd_drives.contains(root));
                            if can && ui.add(egui::Button::new(RichText::new("Try again").color(BG).strong()).fill(ACCENT)).clicked() {
                                retry = true;
                            }
                            if ui.button("Close").clicked() {
                                close = true;
                            }
                        }
                    }
                });
            });
        glass::title_icon(ctx, &shown, Icon::Plug, GREEN);
        if close {
            self.farewells.retain(|f| f.target != target);
        }
        if finalised {
            if let Some(f) = self.farewell_of(&target) {
                f.set(Stage::Unplug);
                crate::activity::info("Recorders", format!("{} has finalised its disc (as the person said)", f.name));
            }
        }
        if retry {
            if let Target::HiMd(root) = target {
                let found = self.all_devs().find(|d| d.kind == DevKind::HiMd(root.clone())).map(|d| d.id);
                if let Some(id) = found {
                    self.select_dev(id);
                    self.himd_disconnect();
                }
            }
        }
    }
}

/// A USB plug easing out of its socket, over and over.
fn draw_unplug(p: &egui::Painter, r: Rect, t: f32) {
    let c = r.center();
    // The recorder's socket on the left.
    let socket = Rect::from_center_size(c + Vec2::new(-34.0, 0.0), Vec2::new(26.0, 34.0));
    p.rect_filled(socket, CornerRadius::same(4), PANEL2);
    p.rect_stroke(socket, CornerRadius::same(4), Stroke::new(1.5, LINE), StrokeKind::Inside);
    p.rect_filled(Rect::from_center_size(socket.center(), Vec2::new(10.0, 18.0)), CornerRadius::same(2), Color32::from_rgb(0x10, 0x14, 0x18));
    // The plug moves out, pauses, and comes back.
    let phase = (t * 0.5).fract();
    let out = if phase < 0.45 { ease(phase / 0.45) } else if phase < 0.8 { 1.0 } else { 1.0 - ease((phase - 0.8) / 0.2) };
    let x = socket.right() - 4.0 + out * 26.0;
    let tip = Rect::from_min_size(Pos2::new(x - 10.0, c.y - 6.0), Vec2::new(14.0, 12.0));
    let body = Rect::from_min_size(Pos2::new(x + 4.0, c.y - 10.0), Vec2::new(22.0, 20.0));
    p.rect_filled(tip, CornerRadius::same(1), Color32::from_rgb(0xb8, 0xc0, 0xca));
    p.rect_filled(body, CornerRadius::same(4), ACCENT);
    // The cable.
    let start = Pos2::new(body.right(), c.y);
    let pts: Vec<Pos2> = (0..=12)
        .map(|k| {
            let s = k as f32 / 12.0;
            Pos2::new(start.x + s * (r.right() - start.x), c.y + (s * 3.0 + t).sin() * 3.0 * s)
        })
        .collect();
    p.add(egui::Shape::line(pts, Stroke::new(4.0, ACCENT.gamma_multiply(0.7))));
    // An arrow showing which way.
    let a = c.y + 26.0;
    let ax = socket.right() + 6.0;
    p.arrow(Pos2::new(ax, a), Vec2::new(30.0, 0.0), Stroke::new(2.0, GREEN.gamma_multiply(0.5 + 0.5 * out)));
}

/// The recorder's little screen, with "Accessing" blinking on it and the
/// disc turning slowly underneath.
fn draw_accessing(p: &egui::Painter, r: Rect, t: f32) {
    let c = r.center();
    // The recorder's body.
    let body = Rect::from_center_size(c, Vec2::new(104.0, 72.0));
    p.rect_filled(body, CornerRadius::same(10), Color32::from_rgb(0x2a, 0x30, 0x38));
    p.rect_stroke(body, CornerRadius::same(10), Stroke::new(1.5, LINE), StrokeKind::Inside);
    // Its screen.
    let lcd = Rect::from_min_size(body.min + Vec2::new(10.0, 10.0), Vec2::new(84.0, 26.0));
    p.rect_filled(lcd, CornerRadius::same(3), Color32::from_rgb(0x1d, 0x2b, 0x24));
    let on = (t * 2.0).fract() < 0.65;
    if on {
        p.text(lcd.center(), egui::Align2::CENTER_CENTER, "Accessing", egui::FontId::monospace(11.0), Color32::from_rgb(0x8c, 0xe0, 0xa8));
    }
    // A slowly turning disc below the screen.
    let dc = Pos2::new(body.left() + 26.0, body.bottom() - 16.0);
    p.circle_stroke(dc, 10.0, Stroke::new(1.5, AMBER.gamma_multiply(0.8)));
    let a = t * 1.5;
    p.line_segment([dc, dc + Vec2::new(a.cos(), a.sin()) * 9.0], Stroke::new(2.0, AMBER));
    p.circle_filled(dc, 2.5, AMBER);
    // The busy light.
    p.circle_filled(Pos2::new(body.right() - 16.0, body.bottom() - 16.0), 4.0, AMBER.gamma_multiply(0.4 + 0.6 * (0.5 + 0.5 * (t * 5.0).sin())));
}

/// A tick that draws itself in a circle.
fn draw_done(p: &egui::Painter, r: Rect, since: f32) {
    let c = r.center();
    let grow = ease((since / 0.5).min(1.0));
    p.circle_filled(c, 34.0 * (0.6 + 0.4 * grow), GREEN.gamma_multiply(0.18));
    p.circle_stroke(c, 34.0 * (0.6 + 0.4 * grow), Stroke::new(2.0, GREEN));
    let a = c + Vec2::new(-15.0, 1.0);
    let b = c + Vec2::new(-4.0, 12.0);
    let d = c + Vec2::new(16.0, -11.0);
    let s = ease(((since - 0.2) / 0.5).clamp(0.0, 1.0)) * 2.0;
    let stroke = Stroke::new(4.0, GREEN);
    if s > 0.0 {
        p.line_segment([a, a + (b - a) * s.min(1.0)], stroke);
    }
    if s > 1.0 {
        p.line_segment([b, b + (d - b) * (s - 1.0)], stroke);
    }
}

/// The plug still in, with a warning mark.
fn draw_still_connected(p: &egui::Painter, r: Rect) {
    let c = r.center();
    p.circle_filled(c, 32.0, AMBER.gamma_multiply(0.15));
    p.circle_stroke(c, 32.0, Stroke::new(2.0, AMBER));
    p.text(c, egui::Align2::CENTER_CENTER, "!", egui::FontId::proportional(34.0), AMBER);
}

fn ease(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}
