//! The small left and right level meters beside the music player, so you
//! can see the sound as it plays.

use super::*;
use std::time::{Duration, Instant};

/// The meters' quietest point (dB): anything quieter shows nothing.
const FLOOR_DB: f32 = -48.0;
/// How fast a bar falls back once the sound gets quieter (of the full
/// height per second), and how long the peak mark stays put.
const FALL: f32 = 1.6;
const HOLD: Duration = Duration::from_millis(1200);

pub(super) struct VuMeter {
    /// What each bar shows (left, right), 0..1 of its length.
    level: [f32; 2],
    /// The highest point lately and when it was reached.
    peak: [(f32, Instant); 2],
    last: Instant,
    /// For screenshots: held still at made-up levels.
    frozen: bool,
}

impl Default for VuMeter {
    fn default() -> Self {
        let now = Instant::now();
        VuMeter { level: [0.0; 2], peak: [(0.0, now); 2], last: now, frozen: false }
    }
}

/// A sample's size (0..1) as a place on the meter (0..1), in decibels.
fn on_scale(v: f32) -> f32 {
    if v <= 0.0 {
        return 0.0;
    }
    ((20.0 * v.log10() - FLOOR_DB) / -FLOOR_DB).clamp(0.0, 1.0)
}

impl VuMeter {
    /// Take in the loudest sound since the last frame (left, right; 0..1).
    pub(super) fn update(&mut self, peaks: [f32; 2], playing: bool) {
        if self.frozen {
            return;
        }
        let now = Instant::now();
        let dt = now.duration_since(self.last).as_secs_f32().min(0.25);
        self.last = now;
        for ch in 0..2 {
            let target = if playing { on_scale(peaks[ch]) } else { 0.0 };
            // Up at once, down gently.
            self.level[ch] = target.max(self.level[ch] - FALL * dt);
            let (p, at) = self.peak[ch];
            if self.level[ch] >= p {
                self.peak[ch] = (self.level[ch], now);
            } else if now.duration_since(at) > HOLD {
                self.peak[ch] = ((p - FALL * dt).max(self.level[ch]), at);
            }
        }
    }

    /// Still settling (falling back after the music stopped).
    pub(super) fn moving(&self) -> bool {
        !self.frozen && self.level.iter().chain(self.peak.iter().map(|(p, _)| p)).any(|v| *v > 0.001)
    }

    /// For screenshots: lit as if music were playing.
    pub(super) fn preview() -> Self {
        let now = Instant::now();
        VuMeter { level: [0.82, 0.66], peak: [(0.95, now), (0.78, now)], last: now, frozen: true }
    }

    /// Two thin bars, L over R: green, then amber near the top, red at the
    /// very top, with a mark where the sound peaked lately.
    pub(super) fn draw(&self, ui: &mut egui::Ui) {
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(86.0, 22.0), Sense::hover());
        let p = ui.painter_at(rect);
        let label_w = 10.0;
        let bar_h = 6.0;
        for (ch, name) in ["L", "R"].iter().enumerate() {
            let y = rect.top() + 3.0 + ch as f32 * (bar_h + 4.0);
            p.text(Pos2::new(rect.left(), y + bar_h / 2.0), Align2::LEFT_CENTER, *name, FontId::proportional(9.0), DIM);
            let track = Rect::from_min_size(Pos2::new(rect.left() + label_w, y), Vec2::new(rect.width() - label_w, bar_h));
            p.rect_filled(track, CornerRadius::same(2), PANEL);
            // Lit in small segments, like a hi-fi's meter.
            let segs = 18;
            let gap = 1.0;
            let seg_w = (track.width() - gap * (segs - 1) as f32) / segs as f32;
            for i in 0..segs {
                let at = (i as f32 + 0.5) / segs as f32;
                if at > self.level[ch] {
                    break;
                }
                let col = if at > 0.92 {
                    RED
                } else if at > 0.75 {
                    AMBER
                } else {
                    GREEN
                };
                let x = track.left() + i as f32 * (seg_w + gap);
                p.rect_filled(Rect::from_min_size(Pos2::new(x, track.top()), Vec2::new(seg_w, bar_h)), CornerRadius::same(1), col);
            }
            let peak = self.peak[ch].0;
            if peak > 0.02 {
                let x = track.left() + track.width() * peak;
                let col = if peak > 0.92 { RED } else { TEXT };
                p.line_segment([Pos2::new(x, track.top()), Pos2::new(x, track.bottom())], Stroke::new(1.5, col));
            }
        }
        resp.on_hover_text("How loud the music playing is, left and right (green is comfortable, red is as loud as it goes)");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_meter_jumps_up_and_falls_back_gently() {
        assert_eq!(on_scale(0.0), 0.0);
        assert_eq!(on_scale(1.0), 1.0);
        assert!((on_scale(0.0631) - 0.5).abs() < 0.01, "-24 dB is half way");
        let mut m = VuMeter::default();
        m.update([1.0, 0.0631], true);
        assert!(m.level[0] > 0.99 && (m.level[1] - 0.5).abs() < 0.01);
        // Stopped: it falls rather than vanishing, then settles.
        m.last -= Duration::from_millis(100);
        m.update([0.0, 0.0], false);
        assert!(m.level[0] > 0.7 && m.level[0] < 0.95, "{}", m.level[0]);
        for _ in 0..40 {
            m.last -= Duration::from_millis(100);
            m.peak = m.peak.map(|(p, at)| (p, at - Duration::from_millis(100)));
            m.update([0.0, 0.0], false);
        }
        assert!(!m.moving());
    }
}
