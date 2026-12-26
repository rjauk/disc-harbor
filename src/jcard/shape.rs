//! Outlines as polygons (in mm, y downwards): boxes with rounded corners,
//! the main disc label with its cut-out for the shutter, cutting a polygon
//! to a rectangle, and splitting one into triangles for drawing on screen.
//! Curves are made of short straight pieces, too small to see in print.

pub type Pt = [f32; 2];

/// Straight pieces per quarter circle.
const STEPS: usize = 10;

/// Points along a circle's arc around (cx, cy), from angle `a0` to `a1`
/// degrees (0 is right, 90 down: y grows downwards). A radius of 0 gives
/// just the centre.
fn arc(out: &mut Vec<Pt>, cx: f32, cy: f32, r: f32, a0: f32, a1: f32) {
    if r <= 0.001 {
        out.push([cx, cy]);
        return;
    }
    for i in 0..=STEPS {
        let a = (a0 + (a1 - a0) * i as f32 / STEPS as f32).to_radians();
        out.push([cx + r * a.cos(), cy + r * a.sin()]);
    }
}

/// A box with rounded corners: radii top-left, top-right, bottom-right,
/// bottom-left.
pub fn rounded(x: f32, y: f32, w: f32, h: f32, r: [f32; 4]) -> Vec<Pt> {
    let r = r.map(|v| v.clamp(0.0, w.min(h) / 2.0));
    let mut p = Vec::new();
    arc(&mut p, x + r[0], y + r[0], r[0], 180.0, 270.0);
    arc(&mut p, x + w - r[1], y + r[1], r[1], 270.0, 360.0);
    arc(&mut p, x + w - r[2], y + h - r[2], r[2], 0.0, 90.0);
    arc(&mut p, x + r[3], y + h - r[3], r[3], 90.0, 180.0);
    tidy(p)
}

/// A box `w` × `h` with all corners rounded by `r`, with a cut-out from its
/// right edge between `top` and `bottom`, reaching in to `left`; the
/// cut-out's own corners are rounded by `nr`.
pub fn notched(w: f32, h: f32, r: f32, left: f32, top: f32, bottom: f32, nr: f32) -> Vec<Pt> {
    let r = r.clamp(0.0, w.min(h) / 2.0);
    // Keep the cut-out clear of the outer corners.
    let (top, bottom) = (top.max(r), bottom.min(h - r));
    let left = left.clamp(0.0, w);
    if bottom - top < 0.5 || w - left < 0.5 {
        return rounded(0.0, 0.0, w, h, [r; 4]);
    }
    let nr = nr.clamp(0.0, ((bottom - top) / 2.0).min(w - left));
    let mut p = Vec::new();
    arc(&mut p, r, r, r, 180.0, 270.0);
    arc(&mut p, w - r, r, r, 270.0, 360.0);
    p.push([w, top]);
    // Into the cut-out and back: its corners turn the other way.
    arc(&mut p, left + nr, top + nr, nr, 270.0, 180.0);
    arc(&mut p, left + nr, bottom - nr, nr, 180.0, 90.0);
    p.push([w, bottom]);
    arc(&mut p, w - r, h - r, r, 0.0, 90.0);
    arc(&mut p, r, h - r, r, 90.0, 180.0);
    tidy(p)
}

/// Without points repeated one after another.
fn tidy(mut p: Vec<Pt>) -> Vec<Pt> {
    p.dedup_by(|a, b| (a[0] - b[0]).abs() < 1e-4 && (a[1] - b[1]).abs() < 1e-4);
    while p.len() > 1 && {
        let (a, b) = (p[0], p[p.len() - 1]);
        (a[0] - b[0]).abs() < 1e-4 && (a[1] - b[1]).abs() < 1e-4
    } {
        p.pop();
    }
    p
}

pub fn moved(p: &[Pt], dx: f32, dy: f32) -> Vec<Pt> {
    p.iter().map(|q| [q[0] + dx, q[1] + dy]).collect()
}

/// The part of a polygon inside the rectangle [x0, y0, x1, y1]
/// (Sutherland-Hodgman: right for any polygon cut by a rectangle).
pub fn clip(poly: &[Pt], r: [f32; 4]) -> Vec<Pt> {
    let mut p = poly.to_vec();
    // Each side of the rectangle: which coordinate, the limit, and whether
    // inside is below it.
    for (axis, limit, below) in [(0, r[0], false), (0, r[2], true), (1, r[1], false), (1, r[3], true)] {
        if p.is_empty() {
            break;
        }
        let inside = |q: &Pt| if below { q[axis] <= limit } else { q[axis] >= limit };
        let mut out = Vec::new();
        for i in 0..p.len() {
            let (a, b) = (p[i], p[(i + 1) % p.len()]);
            let (ia, ib) = (inside(&a), inside(&b));
            if ia {
                out.push(a);
            }
            if ia != ib {
                let t = (limit - a[axis]) / (b[axis] - a[axis]);
                out.push([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]);
            }
        }
        p = out;
    }
    let p = tidy(p);
    if p.len() < 3 || area(&p).abs() < 1e-3 { Vec::new() } else { p }
}

/// Signed area (positive when the points run clockwise on screen).
pub fn area(p: &[Pt]) -> f32 {
    (0..p.len()).map(|i| {
        let (a, b) = (p[i], p[(i + 1) % p.len()]);
        a[0] * b[1] - b[0] * a[1]
    }).sum::<f32>() / 2.0
}

/// The polygon split into triangles (by cutting off "ears"), as indices.
pub fn triangles(p: &[Pt]) -> Vec<[u32; 3]> {
    let n = p.len();
    if n < 3 {
        return Vec::new();
    }
    let turn = if area(p) >= 0.0 { 1.0 } else { -1.0 };
    let cross = |a: Pt, b: Pt, c: Pt| ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])) * turn;
    let inside = |q: Pt, a: Pt, b: Pt, c: Pt| cross(a, b, q) > 1e-6 && cross(b, c, q) > 1e-6 && cross(c, a, q) > 1e-6;
    let mut idx: Vec<usize> = (0..n).collect();
    let mut out = Vec::with_capacity(n - 2);
    let mut guard = 0;
    while idx.len() > 3 && guard < n * n {
        guard += 1;
        let m = idx.len();
        let mut cut = None;
        for i in 0..m {
            let (ia, ib, ic) = (idx[(i + m - 1) % m], idx[i], idx[(i + 1) % m]);
            let (a, b, c) = (p[ia], p[ib], p[ic]);
            if cross(a, b, c) <= 1e-7 {
                continue;
            }
            if idx.iter().any(|&j| j != ia && j != ib && j != ic && inside(p[j], a, b, c)) {
                continue;
            }
            cut = Some(i);
            out.push([ia as u32, ib as u32, ic as u32]);
            break;
        }
        match cut {
            Some(i) => {
                idx.remove(i);
            }
            // Only straight-on or doubled-back points left: drop one.
            None => {
                let i = (0..m).find(|&i| cross(p[idx[(i + m - 1) % m]], p[idx[i]], p[idx[(i + 1) % m]]).abs() <= 1e-7).unwrap_or(0);
                idx.remove(i);
            }
        }
    }
    if idx.len() == 3 {
        out.push([idx[0] as u32, idx[1] as u32, idx[2] as u32]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tri_area(p: &[Pt], t: &[[u32; 3]]) -> f32 {
        t.iter().map(|[a, b, c]| area(&[p[*a as usize], p[*b as usize], p[*c as usize]]).abs()).sum()
    }

    #[test]
    fn a_rounded_box_has_the_right_area() {
        let p = rounded(0.0, 0.0, 70.0, 65.0, [3.0; 4]);
        let want = 70.0 * 65.0 - 4.0 * (9.0 - std::f32::consts::PI * 9.0 / 4.0);
        assert!((area(&p).abs() - want).abs() < 0.2, "{}", area(&p));
        assert!((tri_area(&p, &triangles(&p)) - area(&p).abs()).abs() < 0.01);
    }

    #[test]
    fn the_cut_out_is_taken_away() {
        let full = area(&rounded(0.0, 0.0, 70.0, 65.0, [3.0; 4])).abs();
        let p = notched(70.0, 65.0, 3.0, 43.0, 20.0, 58.5, 0.0);
        assert!((full - area(&p).abs() - 27.0 * 38.5).abs() < 0.2);
        // It's not convex, and still splits into triangles that cover it.
        assert!((tri_area(&p, &triangles(&p)) - area(&p).abs()).abs() < 0.05);
    }

    #[test]
    fn cutting_to_a_rectangle() {
        let p = notched(70.0, 65.0, 3.0, 43.0, 20.0, 58.5, 2.0);
        // A band across the bottom, through the cut-out: an L shape.
        let band = clip(&p, [0.0, 53.0, 70.0, 65.0]);
        let a = area(&band).abs();
        assert!(a > 70.0 * 12.0 - 27.0 * 5.5 - 10.0 && a < 70.0 * 12.0 - 27.0 * 5.5 + 1.0, "{a}");
        assert!(clip(&p, [100.0, 0.0, 120.0, 10.0]).is_empty());
    }
}
