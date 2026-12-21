//! Finding the tracks in a recording from a record or tape: where the
//! quiet gaps between songs are, where a side ends, and (when the album is
//! known) which gap belongs to which track. Also the optional clean-ups
//! (clicks, mains hum). Works on the loudness of every 10 ms block (dB).

/// Blocks per second of the loudness list.
pub const PER_SEC: usize = 100;

/// A quiet stretch: blocks `start..end`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gap {
    pub start: usize,
    pub end: usize,
}

impl Gap {
    fn len(&self) -> usize {
        self.end - self.start
    }
    fn mid(&self) -> usize {
        (self.start + self.end) / 2
    }
}

/// How loud the quiet and the music are, and the line between them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Levels {
    /// Hiss or surface noise between songs (dB).
    pub floor: f32,
    /// Typical music level (dB).
    pub music: f32,
    /// Quieter than this counts as a gap.
    pub threshold: f32,
}

/// How a track's start was found.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CutKind {
    /// The start of the recording or of a side.
    Start,
    /// A quiet gap.
    Gap,
    /// No gap where the album's track lengths say one should be: cut there.
    ByLength,
    /// Moved by hand.
    Manual,
}

/// One track: blocks `start..end` of the recording.
#[derive(Clone, Debug, PartialEq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub kind: CutKind,
    /// Which side (0, 1...) of the recording it's on.
    pub side: usize,
    /// Recorded after the album being played had ended (a tape with more
    /// on it): found by its gaps, not one of the album's tracks.
    pub extra: bool,
    /// Which of the album's tracks (index into the expected list) it is.
    pub track: Option<usize>,
}

/// Settings for finding gaps.
#[derive(Clone, Copy, Debug)]
pub struct Options {
    /// The shortest quiet stretch that separates two songs (seconds).
    pub min_gap: f32,
    /// Quiet for this long means the side has ended (seconds).
    pub side_gap: f32,
    /// Bits shorter than this are joined to the song before (seconds).
    pub min_track: f32,
}

impl Default for Options {
    fn default() -> Self {
        Options { min_gap: 1.0, side_gap: 6.0, min_track: 20.0 }
    }
}

fn percentile(v: &[f32], p: f32) -> f32 {
    if v.is_empty() {
        return -100.0;
    }
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    s[((s.len() - 1) as f32 * p).round() as usize]
}

/// The noise floor and music level of a recording. Pure digital silence
/// (before the deck was started) is left out of the floor where possible.
pub fn levels(env: &[f32]) -> Levels {
    let live: Vec<f32> = env.iter().copied().filter(|d| *d > -90.0).collect();
    let src = if live.len() > env.len() / 4 { &live[..] } else { env };
    // Gaps are only a percent or two of a side, so the very quietest blocks.
    let floor = percentile(src, 0.01);
    let music = percentile(src, 0.6);
    let spread = music - floor;
    let threshold = floor + (spread * 0.3).clamp(6.0, 15.0).min(spread.max(0.0) * 0.6).max(3.0);
    Levels { floor, music, threshold }
}

/// The loudness smoothed with a 90 ms median, so a record's clicks and
/// crackle don't break up a quiet gap.
fn smooth(env: &[f32]) -> Vec<f32> {
    const R: usize = 4;
    let mut out = Vec::with_capacity(env.len());
    let mut win: Vec<f32> = Vec::with_capacity(2 * R + 1);
    for i in 0..env.len() {
        win.clear();
        win.extend_from_slice(&env[i.saturating_sub(R)..(i + R + 1).min(env.len())]);
        win.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        out.push(win[win.len() / 2]);
    }
    out
}

/// Every quiet stretch at least `min_secs` long, including any at the
/// very start or end.
pub fn quiet_runs(env: &[f32], lv: &Levels, min_secs: f32) -> Vec<Gap> {
    let s = smooth(env);
    let min = (min_secs * PER_SEC as f32).round().max(1.0) as usize;
    let mut out = Vec::new();
    let mut start = None;
    for (i, d) in s.iter().enumerate() {
        match (start, *d < lv.threshold) {
            (None, true) => start = Some(i),
            (Some(st), false) => {
                if i - st >= min {
                    out.push(Gap { start: st, end: i });
                }
                start = None;
            }
            _ => {}
        }
    }
    if let Some(st) = start {
        if s.len() - st >= min || st == 0 {
            out.push(Gap { start: st, end: s.len() });
        }
    }
    out
}

/// A side of the recording: music from `start` to `end` (blocks).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Side {
    pub start: usize,
    pub end: usize,
}

/// The sides: music separated by a long silence or by a pause in the
/// recording (`breaks`). Leading and trailing quiet is left out, and
/// anything shorter than 10 s (a needle drop, a click) isn't a side.
pub fn sides(env: &[f32], breaks: &[usize], lv: &Levels, opt: &Options) -> Vec<Side> {
    let long = quiet_runs(env, lv, opt.side_gap);
    // Cut points: the middle of each long silence and each pause.
    let mut cuts: Vec<usize> = long.iter().filter(|g| g.start > 0 && g.end < env.len()).map(|g| g.mid()).collect();
    cuts.extend(breaks.iter().copied().filter(|b| *b > 0 && *b < env.len()));
    cuts.sort_unstable();
    cuts.dedup();
    let mut bounds = vec![0];
    bounds.extend(cuts);
    bounds.push(env.len());
    let mut out = Vec::new();
    for w in bounds.windows(2) {
        let (a, b) = (w[0], w[1]);
        let s = smooth(&env[a..b]);
        let first = s.iter().position(|d| *d >= lv.threshold);
        let last = s.iter().rposition(|d| *d >= lv.threshold);
        if let (Some(f), Some(l)) = (first, last) {
            if l + 1 - f >= 10 * PER_SEC {
                out.push(Side { start: a + f, end: a + l + 1 });
            }
        }
    }
    out
}

/// How much quiet to keep before a song and after it (blocks).
const LEAD: usize = 30;
const TAIL: usize = 100;

fn span_from(cuts: &[(usize, Option<Gap>, CutKind)], side: &Side, n: usize, extra: bool) -> Vec<Span> {
    // cuts: (place, the gap it is in, how) for each track start after the first.
    let mut out = Vec::new();
    let mut start = side.start.saturating_sub(LEAD);
    let mut kind = CutKind::Start;
    for (place, gap, how) in cuts {
        let end = match gap {
            Some(g) => (g.start + TAIL).min(g.mid().max(g.start + 1)).max(g.start),
            None => *place,
        };
        out.push(Span { start, end: end.max(start + 1), kind, side: n, extra, track: None });
        start = match gap {
            Some(g) => g.end.saturating_sub(LEAD).max(g.mid()),
            None => *place,
        };
        kind = *how;
    }
    out.push(Span { start, end: (side.end + TAIL).max(start + 1), kind, side: n, extra, track: None });
    out
}

/// Tracks found by their gaps alone (the album isn't known, or this music
/// came after it: `extra`).
fn by_gaps(env: &[f32], lv: &Levels, side: &Side, n: usize, opt: &Options, extra: bool) -> Vec<Span> {
    let min_track = (opt.min_track * PER_SEC as f32) as usize;
    let gaps: Vec<Gap> = quiet_runs(&env[..side.end.min(env.len())], lv, opt.min_gap)
        .into_iter()
        .filter(|g| g.start > side.start && g.end < side.end)
        .collect();
    let mut cuts: Vec<(usize, Option<Gap>, CutKind)> = Vec::new();
    let mut last = side.start;
    for g in gaps {
        // A bit shorter than a song joins the one before it.
        if g.start - last < min_track {
            continue;
        }
        if side.end - g.end < min_track {
            break;
        }
        cuts.push((g.mid(), Some(g), CutKind::Gap));
        last = g.end;
    }
    span_from(&cuts, side, n, extra)
}

/// The best quiet gap in `gaps` near `want` (within `window` blocks): close
/// to it, and long and deep.
fn gap_near(gaps: &[Gap], want: f64, window: f64, after: usize) -> Option<Gap> {
    gaps.iter()
        .filter(|g| g.mid() > after && ((g.mid() as f64) - want).abs() <= window)
        .map(|g| {
            let dist = ((g.mid() as f64) - want).abs() / window;
            let strength = (g.len() as f64 / (2.0 * PER_SEC as f64)).min(1.0);
            (dist - 0.5 * strength, *g)
        })
        .min_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal))
        .map(|(_, g)| g)
}

/// How far a tape or turntable may run fast or slow.
const SPEED: f64 = 0.08;

/// Tracks on one side whose lengths are known (seconds, in order). When the
/// side has the album's last track (`last`) and goes on well past it (a
/// tape with another album after it), the album ends at the quiet gap
/// nearest where its length says and the rest is found by its gaps, as
/// extra tracks.
fn by_lengths(env: &[f32], lv: &Levels, side: &Side, n: usize, secs: &[f64], last: bool, opt: &Options) -> Vec<Span> {
    let total: f64 = secs.iter().sum();
    if total <= 0.0 {
        return by_gaps(env, lv, side, n, opt, false);
    }
    let natural = total * PER_SEC as f64;
    let music = (side.end - side.start) as f64;
    if last && music > natural * (1.0 + SPEED) && music - natural > 20.0 * PER_SEC as f64 {
        let want = side.start as f64 + natural;
        let window = 15.0 * PER_SEC as f64 + natural * 0.03;
        let gaps: Vec<Gap> = quiet_runs(&env[..side.end.min(env.len())], lv, opt.min_gap)
            .into_iter()
            .filter(|g| g.start > side.start && g.end < side.end)
            .collect();
        let (end, next) = match gap_near(&gaps, want, window, side.start + 5 * PER_SEC) {
            Some(g) => (g.start, g.end),
            None => (want as usize, want as usize),
        };
        if side.end.saturating_sub(next) >= 10 * PER_SEC && end > side.start {
            let mut out = fit(env, lv, &Side { start: side.start, end }, n, secs, true, opt);
            let rest = by_gaps(env, lv, &Side { start: next, end: side.end }, n, opt, true);
            if let (Some(last), Some(first)) = (out.last_mut(), rest.first()) {
                last.end = last.end.min(first.start).max(last.start + 1);
            }
            out.extend(rest);
            return out;
        }
    }
    fit(env, lv, side, n, secs, last, opt)
}

/// Each expected change of track goes to the best quiet gap near where the
/// lengths put it (allowing for a tape or turntable running a little fast
/// or slow), or, with no gap near, exactly there. The side with the
/// album's last track (`last`), when shorter than its tracks (still being
/// recorded, or stopped early), gets only the changes of track it has
/// reached; an earlier side has all its tracks, so they're fitted into it.
fn fit(env: &[f32], lv: &Levels, side: &Side, n: usize, secs: &[f64], last: bool, opt: &Options) -> Vec<Span> {
    if secs.len() <= 1 {
        return span_from(&[], side, n, false);
    }
    let total: f64 = secs.iter().sum();
    let music = (side.end - side.start) as f64;
    let ratio = music / (total * PER_SEC as f64);
    let complete = !last || ratio >= 1.0 - SPEED;
    let scale = if !last || (complete && ratio <= 1.0 + SPEED) { ratio } else { 1.0 };
    // Shorter gaps count too: a known album only needs the right one.
    let gaps: Vec<Gap> = quiet_runs(&env[..side.end.min(env.len())], lv, (opt.min_gap * 0.5).max(0.3))
        .into_iter()
        .filter(|g| g.start > side.start && g.end < side.end)
        .collect();
    let mut cuts: Vec<(usize, Option<Gap>, CutKind)> = Vec::new();
    let mut cum = 0.0;
    let mut after = side.start;
    let window = (8.0 * PER_SEC as f64 + music.min(total * PER_SEC as f64) * 0.03).max(3.0 * PER_SEC as f64);
    for (k, s) in secs[..secs.len() - 1].iter().enumerate() {
        cum += s;
        let want = side.start as f64 + cum * PER_SEC as f64 * scale;
        // Not reached yet.
        if !complete && want > side.end as f64 - 2.0 * PER_SEC as f64 {
            break;
        }
        // Score: near where it should be, and a long, deep gap.
        let best = gaps
            .iter()
            .filter(|g| g.mid() > after + PER_SEC * 5 && ((g.mid() as f64) - want).abs() <= window)
            .map(|g| {
                let dist = ((g.mid() as f64) - want).abs() / window;
                let strength = (g.len() as f64 / (2.0 * PER_SEC as f64)).min(1.0);
                (dist - 0.5 * strength, *g)
            })
            .min_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        // Leave room for the tracks still to come (once they've all played).
        let left: f64 = if complete { secs[k + 1..].iter().sum::<f64>() * PER_SEC as f64 * scale * 0.5 } else { 0.0 };
        match best {
            Some((_, g)) if (g.mid() as f64) < side.end as f64 - left => {
                cuts.push((g.mid(), Some(g), CutKind::Gap));
                after = g.end;
            }
            _ => {
                let at = (want as usize).max(after + PER_SEC).min(side.end.saturating_sub(PER_SEC));
                cuts.push((at, None, CutKind::ByLength));
                after = at;
            }
        }
    }
    span_from(&cuts, side, n, false)
}

/// One expected track: its length in seconds and its side's label ("A",
/// "B"; empty when the album doesn't say).
#[derive(Clone, Debug, PartialEq)]
pub struct Expected {
    pub secs: f64,
    pub side: String,
}

/// Which expected tracks go on each side found: by the album's side labels
/// when they match the sides recorded, else by where the running time
/// best fits each side change.
fn share_out(expected: &[Expected], sides: &[Side]) -> Vec<std::ops::Range<usize>> {
    let n = sides.len();
    if n <= 1 || expected.is_empty() {
        return vec![0..expected.len()];
    }
    let mut labels: Vec<&str> = Vec::new();
    for e in expected {
        if labels.last() != Some(&e.side.as_str()) {
            labels.push(&e.side);
        }
    }
    let music: Vec<f64> = sides.iter().map(|s| (s.end - s.start) as f64 / PER_SEC as f64).collect();
    if labels.len() == n && labels.iter().all(|l| !l.is_empty()) {
        let mut out = Vec::new();
        let mut i = 0;
        for l in &labels {
            let start = i;
            while i < expected.len() && expected[i].side == *l {
                i += 1;
            }
            out.push(start..i);
        }
        // Only when each side recorded is about as long as its label's
        // tracks: a pause part-way through a disc makes a "side" too, and
        // then the labels don't match the sides at all.
        let fits = out.iter().zip(&music).enumerate().all(|(si, (r, m))| {
            let want: f64 = expected[r.clone()].iter().map(|e| e.secs).sum();
            // The last side may still be being recorded.
            (m - want).abs() <= (want * 0.25).max(60.0) || (si + 1 == n && *m < want)
        });
        if fits {
            return out;
        }
    }
    // Lay the sides' music end to end: each track goes to the side its
    // middle falls in (allowing for a tape or turntable running a little
    // fast or slow). Tracks past the end all go to the last side (it may
    // still be being recorded); sides after the album's end get none (more
    // music on the tape).
    let total: f64 = expected.iter().map(|e| e.secs).sum();
    let ratio = music.iter().sum::<f64>() / total.max(1.0);
    let scale = if (1.0 - SPEED..=1.0 + SPEED).contains(&ratio) { ratio } else { 1.0 };
    let mut out = Vec::new();
    let mut k = 0;
    let mut cum = 0.0;
    let mut side_end = 0.0;
    for (si, m) in music.iter().enumerate() {
        side_end += m;
        let start = k;
        if si + 1 == n {
            k = expected.len();
        } else {
            while k < expected.len() && (cum + expected[k].secs / 2.0) * scale < side_end {
                cum += expected[k].secs;
                k += 1;
            }
        }
        out.push(start..k);
    }
    out
}

/// The tracks in a recording. With `expected` (the album's tracks being
/// played, in order) the cuts follow their lengths; without, the gaps.
pub fn find_tracks(env: &[f32], breaks: &[usize], expected: &[Expected], opt: &Options) -> Vec<Span> {
    if env.len() < PER_SEC {
        return Vec::new();
    }
    let lv = levels(env);
    let sides = sides(env, breaks, &lv, opt);
    if sides.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    if expected.is_empty() {
        for (n, s) in sides.iter().enumerate() {
            out.extend(by_gaps(env, &lv, s, n, opt, false));
        }
    } else {
        let shares = share_out(expected, &sides);
        for (n, (s, range)) in sides.iter().zip(shares).enumerate() {
            if range.is_empty() {
                // Music after the album: kept, split by its gaps.
                out.extend(by_gaps(env, &lv, s, n, opt, true));
                continue;
            }
            // Only the side with the album's last track can run on past it.
            let last = range.end == expected.len();
            let secs: Vec<f64> = expected[range.clone()].iter().map(|e| e.secs).collect();
            let mut spans = by_lengths(env, &lv, s, n, &secs, last, opt);
            // Each of the album's tracks found knows which it is, so its
            // name can't slip onto another.
            for (j, sp) in spans.iter_mut().filter(|sp| !sp.extra).enumerate() {
                sp.track = (j < range.len()).then_some(range.start + j);
            }
            out.extend(spans);
        }
    }
    // Keep within the recording.
    for s in &mut out {
        s.end = s.end.min(env.len());
        s.start = s.start.min(s.end.saturating_sub(1));
    }
    out
}

/// While recording: whether the music has stopped for a while after
/// playing (the side has ended), and for how long (seconds).
pub fn quiet_at_end(env: &[f32]) -> Option<f32> {
    if env.len() < 40 * PER_SEC {
        return None;
    }
    let lv = levels(env);
    let s = smooth(&env[env.len() - 2 * PER_SEC..]);
    if s.iter().any(|d| *d >= lv.threshold) {
        return None;
    }
    let quiet = env.iter().rev().take_while(|d| **d < lv.threshold + 1.0).count();
    // Only once there has been music before it.
    (quiet >= 3 * PER_SEC && env.len() - quiet >= 30 * PER_SEC).then_some(quiet as f32 / PER_SEC as f32)
}

// ---------------------------------------------------------------- clean-ups

/// Remove clicks and pops from a record: very short spikes that stand far
/// out from the sound around them are replaced by a smooth line. Music
/// itself (even drums) changes too slowly to be touched.
pub fn remove_clicks(samples: &mut [i16], rate: u32) {
    let frames = samples.len() / 2;
    if frames < 64 {
        return;
    }
    let max_len = (rate as usize / 1000).max(8) * 2; // about 2 ms
    for ch in 0..2 {
        let orig: Vec<f32> = samples.iter().skip(ch).step_by(2).map(|v| *v as f32).collect();
        let x = |i: usize| orig[i];
        // How sharp each sample is compared with its neighbours.
        let mut r = vec![0f32; frames];
        for i in 1..frames - 1 {
            r[i] = (x(i) - (x(i - 1) + x(i + 1)) * 0.5).abs();
        }
        // The usual sharpness around each point (1024 samples).
        const W: usize = 1024;
        let mut prefix = vec![0f64; frames + 1];
        for i in 0..frames {
            prefix[i + 1] = prefix[i] + r[i] as f64;
        }
        let local = |i: usize| {
            let a = i.saturating_sub(W / 2);
            let b = (i + W / 2).min(frames);
            ((prefix[b] - prefix[a]) / (b - a) as f64) as f32
        };
        let mut i = 1;
        while i < frames - 1 {
            let lim = (local(i) * 10.0).max(600.0);
            if r[i] <= lim {
                i += 1;
                continue;
            }
            // The click: from a little before to where it calms down.
            let a = i.saturating_sub(3).max(1);
            let mut b = i + 1;
            while b < frames - 1 && b - a < max_len * 2 && r[b] > lim * 0.3 {
                b += 1;
            }
            let b = (b + 3).min(frames - 1);
            if b - a <= max_len {
                let (ya, yb) = (x(a - 1), x(b));
                let n = (b - a + 1) as f32;
                for (k, j) in (a..b).enumerate() {
                    let y = ya + (yb - ya) * (k as f32 + 1.0) / n;
                    samples[j * 2 + ch] = y.round().clamp(-32768.0, 32767.0) as i16;
                }
            }
            i = b + 1;
        }
    }
}

/// Remove mains hum (50 or 60 Hz and its next two harmonics) with narrow
/// notch filters.
pub fn remove_hum(samples: &mut [i16], rate: u32, mains: f32) {
    for k in 1..=3 {
        let f = mains * k as f32;
        if f * 2.0 >= rate as f32 {
            break;
        }
        // RBJ notch, Q = 30.
        let w = 2.0 * std::f32::consts::PI * f / rate as f32;
        let alpha = w.sin() / (2.0 * 30.0);
        let (b0, b1, b2) = (1.0, -2.0 * w.cos(), 1.0);
        let (a0, a1, a2) = (1.0 + alpha, -2.0 * w.cos(), 1.0 - alpha);
        for ch in 0..2 {
            let (mut x1, mut x2, mut y1, mut y2) = (0f32, 0f32, 0f32, 0f32);
            for i in (ch..samples.len()).step_by(2) {
                let x0 = samples[i] as f32;
                let y0 = (b0 * x0 + b1 * x1 + b2 * x2 - a1 * y1 - a2 * y2) / a0;
                x2 = x1;
                x1 = x0;
                y2 = y1;
                y1 = y0;
                samples[i] = y0.round().clamp(-32768.0, 32767.0) as i16;
            }
        }
    }
}

/// A short fade at each end, so a cut never clicks.
pub fn fade_ends(samples: &mut [i16], rate: u32) {
    let n = (rate as usize / 200).min(samples.len() / 4); // 5 ms
    let frames = samples.len() / 2;
    for i in 0..n {
        let g = i as f32 / n as f32;
        for ch in 0..2 {
            let a = i * 2 + ch;
            let b = (frames - 1 - i) * 2 + ch;
            samples[a] = (samples[a] as f32 * g) as i16;
            samples[b] = (samples[b] as f32 * g) as i16;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A made-up side: songs of these lengths (s) at -15 dB with gaps of
    /// `gap` seconds of hiss at -55 dB, after 3 s of lead-in.
    fn side(songs: &[f64], gap: f64) -> Vec<f32> {
        let mut env = vec![-55.0; 3 * PER_SEC];
        for (i, s) in songs.iter().enumerate() {
            let n = (s * PER_SEC as f64) as usize;
            // Music isn't steady: some quieter passages, and a click or two.
            env.extend((0..n).map(|k| if k % 700 < 40 { -30.0 } else { -15.0 }));
            if i + 1 < songs.len() {
                let g = (gap * PER_SEC as f64) as usize;
                env.extend((0..g).map(|k| if k == g / 2 { -10.0 } else { -55.0 }));
            }
        }
        env.extend(vec![-55.0; 4 * PER_SEC]);
        env
    }

    fn secs(s: &Span) -> f64 {
        (s.end - s.start) as f64 / PER_SEC as f64
    }

    #[test]
    fn finds_songs_between_quiet_gaps() {
        let env = side(&[200.0, 180.0, 240.0, 150.0], 2.5);
        let lv = levels(&env);
        assert!(lv.floor < -50.0 && lv.music > -20.0, "{lv:?}");
        let t = find_tracks(&env, &[], &[], &Options::default());
        assert_eq!(t.len(), 4, "{t:?}");
        for (s, want) in t.iter().zip([200.0, 180.0, 240.0, 150.0]) {
            assert!((secs(s) - want).abs() < 3.0, "{} vs {want}", secs(s));
        }
        assert_eq!(t[0].kind, CutKind::Start);
        assert!(t[1..].iter().all(|s| s.kind == CutKind::Gap));
    }

    #[test]
    fn a_known_album_cuts_where_its_lengths_say_even_without_a_gap() {
        // Songs 2 and 3 run into each other (no gap), and the tape runs 2% slow.
        let mut env = side(&[200.0, 180.0], 2.5);
        env.truncate(env.len() - 4 * PER_SEC);
        env.extend(vec![-15.0; 240 * PER_SEC]);
        env.extend(vec![-55.0; 4 * PER_SEC]);
        let slow = 1.02;
        let expected: Vec<Expected> = [200.0 / slow, 180.0 / slow, 240.0 / slow].iter().map(|s| Expected { secs: *s, side: String::new() }).collect();
        let t = find_tracks(&env, &[], &expected, &Options::default());
        assert_eq!(t.len(), 3, "{t:?}");
        assert_eq!(t[1].kind, CutKind::Gap);
        assert_eq!(t[2].kind, CutKind::ByLength);
        assert!((secs(&t[2]) - 240.0).abs() < 8.0, "{}", secs(&t[2]));
        // Without the album, the two joined songs stay one track.
        assert_eq!(find_tracks(&env, &[], &[], &Options::default()).len(), 2);
    }

    #[test]
    fn a_long_silence_or_a_pause_starts_a_new_side() {
        let mut env = side(&[200.0, 180.0], 2.0);
        env.extend(vec![-55.0; 20 * PER_SEC]); // turning the record over
        env.extend(side(&[210.0, 190.0], 2.0));
        let t = find_tracks(&env, &[], &[], &Options::default());
        assert_eq!(t.len(), 4);
        assert_eq!(t.iter().map(|s| s.side).collect::<Vec<_>>(), [0, 0, 1, 1]);
        // With side labels, side A's tracks stay on side A.
        let ex = |s: f64, l: &str| Expected { secs: s, side: l.into() };
        let t = find_tracks(&env, &[], &[ex(200.0, "A"), ex(180.0, "A"), ex(210.0, "B"), ex(190.0, "B")], &Options::default());
        assert_eq!(t.iter().map(|s| s.side).collect::<Vec<_>>(), [0, 0, 1, 1]);
        // A pause in the recording counts as a side change too.
        let a = side(&[200.0], 2.0);
        let at = a.len();
        let mut env = a;
        env.extend(side(&[150.0], 2.0));
        assert_eq!(find_tracks(&env, &[at], &[], &Options::default()).len(), 2);
    }

    #[test]
    fn music_after_the_album_is_kept_as_extra_tracks() {
        let ex = |s: f64, l: &str| Expected { secs: s, side: l.into() };
        // A tape: the album's three songs, then two more from another album
        // with only the usual short gap between.
        let env = side(&[200.0, 180.0, 240.0, 150.0, 170.0], 2.5);
        let album = [ex(200.0, ""), ex(180.0, ""), ex(240.0, "")];
        let t = find_tracks(&env, &[], &album, &Options::default());
        assert_eq!(t.iter().map(|s| s.extra).collect::<Vec<_>>(), [false, false, false, true, true], "{t:?}");
        for (s, want) in t.iter().zip([200.0, 180.0, 240.0, 150.0, 170.0]) {
            assert!((secs(s) - want).abs() < 4.0, "{} vs {want}", secs(s));
        }
        // Sides A and B, then a third side the album hasn't got.
        let mut env = side(&[200.0, 180.0], 2.0);
        env.extend(vec![-55.0; 20 * PER_SEC]);
        env.extend(side(&[210.0, 190.0], 2.0));
        env.extend(vec![-55.0; 20 * PER_SEC]);
        env.extend(side(&[160.0, 220.0], 2.0));
        let album = [ex(200.0, "A"), ex(180.0, "A"), ex(210.0, "B"), ex(190.0, "B")];
        let t = find_tracks(&env, &[], &album, &Options::default());
        assert_eq!(t.iter().map(|s| (s.side, s.extra)).collect::<Vec<_>>(), [(0, false), (0, false), (1, false), (1, false), (2, true), (2, true)], "{t:?}");
    }

    #[test]
    fn a_pause_part_way_through_a_disc_doesnt_move_the_names() {
        let ex = |s: f64, l: &str| Expected { secs: s, side: l.into() };
        // A two-disc album (labels "1" and "2"). The recording was paused
        // after disc 1's second track, then ran on into disc 2 without a gap.
        let d1 = [200.0, 180.0, 240.0, 150.0, 210.0];
        let d2 = [190.0, 230.0, 170.0, 220.0];
        let a = side(&d1[..2], 2.5);
        let at = a.len();
        let mut env = a;
        let rest: Vec<f64> = d1[2..].iter().chain(&d2).copied().collect();
        env.extend(side(&rest, 2.5));
        let album: Vec<Expected> = d1.iter().map(|s| ex(*s, "1")).chain(d2.iter().map(|s| ex(*s, "2"))).collect();
        let t = find_tracks(&env, &[at], &album, &Options::default());
        assert_eq!(t.len(), 9, "{t:?}");
        assert!(t.iter().all(|s| !s.extra), "{t:?}");
        // Each piece knows which of the album's tracks it is.
        assert_eq!(t.iter().map(|s| s.track).collect::<Vec<_>>(), (0..9).map(Some).collect::<Vec<_>>());
        assert_eq!(t.iter().map(|s| s.side).collect::<Vec<_>>(), [0, 0, 1, 1, 1, 1, 1, 1, 1]);
        for (s, want) in t.iter().zip(d1.iter().chain(&d2)) {
            assert!((secs(s) - want).abs() < 4.0, "{} vs {want}", secs(s));
        }
    }

    #[test]
    fn a_recording_still_going_only_gets_the_tracks_it_has_reached() {
        let ex = |s: f64| Expected { secs: s, side: String::new() };
        let album = [ex(200.0), ex(180.0), ex(240.0), ex(150.0)];
        // 250 s in: the first song and part of the second.
        let mut env = side(&[200.0, 180.0], 2.5);
        env.truncate(3 * PER_SEC + 250 * PER_SEC);
        let t = find_tracks(&env, &[], &album, &Options::default());
        assert_eq!(t.len(), 2, "{t:?}");
        assert!((secs(&t[0]) - 200.0).abs() < 3.0, "{}", secs(&t[0]));
        assert!(t.iter().all(|s| !s.extra));
    }

    #[test]
    fn the_end_of_a_side_is_noticed_while_recording() {
        let mut env = side(&[60.0], 2.0);
        env.truncate(env.len() - 4 * PER_SEC);
        assert_eq!(quiet_at_end(&env), None);
        env.extend(vec![-55.0; 5 * PER_SEC]);
        assert!(quiet_at_end(&env).is_some_and(|s| s >= 4.5));
    }

    #[test]
    fn clicks_go_and_music_stays() {
        let rate = 44100;
        let mut s: Vec<i16> = (0..rate as usize).flat_map(|i| {
            let v = ((i as f32 * 440.0 * 2.0 * std::f32::consts::PI / rate as f32).sin() * 8000.0) as i16;
            [v, v]
        }).collect();
        let clean = s.clone();
        s[20000 * 2] = 30000;
        s[20001 * 2] = -25000;
        remove_clicks(&mut s, rate);
        assert!((s[20000 * 2] as i32 - clean[20000 * 2] as i32).abs() < 1500, "{}", s[20000 * 2]);
        // The rest is untouched.
        let changed = s.iter().zip(&clean).filter(|(a, b)| a != b).count();
        assert!(changed < 40, "{changed}");
    }

    #[test]
    fn hum_is_removed() {
        let rate = 44100;
        let hum = |i: usize| ((i as f32 * 50.0 * 2.0 * std::f32::consts::PI / rate as f32).sin() * 3000.0) as i16;
        let mut s: Vec<i16> = (0..rate as usize * 2).flat_map(|i| [hum(i), hum(i)]).collect();
        remove_hum(&mut s, rate, 50.0);
        let tail = &s[s.len() / 2..];
        let peak = tail.iter().map(|v| v.unsigned_abs()).max().unwrap();
        assert!(peak < 300, "{peak}");
    }
}
