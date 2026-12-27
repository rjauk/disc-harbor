//! "Fill, whole picture": the cover is shown whole (nothing cut off, so
//! lettering at its edges stays), and the gaps it leaves on a front of a
//! different shape are filled with its own edges, stretched out and
//! blurred, the picture fading into them.

use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

use image::{imageops, imageops::FilterType, RgbImage};

/// Gaps smaller than this share of the box aren't worth filling (the
/// picture is simply cut to fit; nothing noticeable is lost).
const TINY: f32 = 0.004;
/// The biggest picture made, in pixels across its longer side.
const MAX_SIDE: u32 = 1800;

/// Where the whole picture `iw` × `ih` sits inside a `bw` × `bh` box
/// (centred, as big as fits): x, y, width, height.
pub fn fit_inside(iw: u32, ih: u32, bw: u32, bh: u32) -> (u32, u32, u32, u32) {
    let s = (bw as f32 / iw.max(1) as f32).min(bh as f32 / ih.max(1) as f32);
    let (pw, ph) = (((iw as f32 * s).round() as u32).clamp(1, bw), ((ih as f32 * s).round() as u32).clamp(1, bh));
    ((bw - pw) / 2, (bh - ph) / 2, pw, ph)
}

/// The picture for a box `w` × `h` (mm) showing all of `src` (`iw` × `ih`
/// pixels) with its gaps blended in, made once and kept. None when the
/// picture already fits the box (so cutting loses nothing) or can't be read.
pub fn blended(src: &Path, iw: u32, ih: u32, w: f32, h: f32) -> Option<PathBuf> {
    if iw == 0 || ih == 0 || w <= 0.0 || h <= 0.0 {
        return None;
    }
    let (a, want) = (iw as f32 / ih as f32, w / h);
    if (a - want).abs() / want < TINY {
        return None;
    }
    // Named after the picture (and its date and size) and the box's shape.
    let mut hs = std::collections::hash_map::DefaultHasher::new();
    src.hash(&mut hs);
    if let Ok(m) = std::fs::metadata(src) {
        m.len().hash(&mut hs);
        m.modified().ok().hash(&mut hs);
    }
    ((want * 10_000.0).round() as u32).hash(&mut hs);
    let dir = super::dir()?.join("blended");
    let out = dir.join(format!("{:016x}.jpg", hs.finish()));
    if out.is_file() {
        return Some(out);
    }
    let img = image::open(src).ok()?.to_rgb8();
    let made = blend(&img, want);
    std::fs::create_dir_all(&dir).ok()?;
    let mut file = std::io::BufWriter::new(std::fs::File::create(&out).ok()?);
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut file, 94).encode_image(&made).ok()?;
    Some(out)
}

/// `img` whole, on a box of shape `want` (width / height), the gaps filled.
pub fn blend(img: &RgbImage, want: f32) -> RgbImage {
    let (iw, ih) = img.dimensions();
    // The box at the picture's own sharpness (no bigger than MAX_SIDE).
    let (mut bw, mut bh) = if iw as f32 / ih as f32 > want { (iw, (iw as f32 / want).round() as u32) } else { ((ih as f32 * want).round() as u32, ih) };
    let shrink = (MAX_SIDE as f32 / bw.max(bh) as f32).min(1.0);
    bw = ((bw as f32 * shrink).round() as u32).max(8);
    bh = ((bh as f32 * shrink).round() as u32).max(8);
    let (ox, oy, pw, ph) = fit_inside(iw, ih, bw, bh);
    let pic = if (pw, ph) == (iw, ih) { img.clone() } else { imageops::resize(img, pw, ph, FilterType::Lanczos3) };

    // The backdrop, worked out small: each point takes the picture's colour
    // at the nearest spot on it (so the edges run outwards), then all of it
    // blurred well, so it reads as soft light in the picture's colours.
    let k = 8u32;
    let (sw, sh) = ((bw / k).max(4), (bh / k).max(4));
    let (sox, soy) = (ox as f32 * sw as f32 / bw as f32, oy as f32 * sh as f32 / bh as f32);
    let (spw, sph) = (((pw as f32 * sw as f32 / bw as f32).round() as u32).max(1), ((ph as f32 * sh as f32 / bh as f32).round() as u32).max(1));
    let small = imageops::resize(img, spw, sph, FilterType::Triangle);
    let mut back = RgbImage::from_fn(sw, sh, |x, y| {
        let sx = (x as f32 - sox).round().clamp(0.0, (spw - 1) as f32) as u32;
        let sy = (y as f32 - soy).round().clamp(0.0, (sph - 1) as f32) as u32;
        *small.get_pixel(sx, sy)
    });
    let sigma = (sw.max(sh) as f32 * 0.035).max(1.5);
    back = imageops::blur(&back, sigma);
    // A touch darker, so the picture itself stands out from what's around it.
    for p in back.pixels_mut() {
        for c in p.0.iter_mut() {
            *c = (*c as f32 * 0.88) as u8;
        }
    }
    let mut out = imageops::resize(&back, bw, bh, FilterType::Triangle);

    // The picture over it, fading out over its last few per cent on the
    // sides that have a gap (the others meet the box's edge).
    let feather = (pw.min(ph) as f32 * 0.045).max(2.0);
    let (gap_x, gap_y) = (ox > 0, oy > 0);
    for y in 0..ph {
        for x in 0..pw {
            let mut d = f32::MAX;
            if gap_x {
                d = d.min(x as f32 + 0.5).min((pw - x) as f32 - 0.5);
            }
            if gap_y {
                d = d.min(y as f32 + 0.5).min((ph - y) as f32 - 0.5);
            }
            let t = (d / feather).clamp(0.0, 1.0);
            let a = t * t * (3.0 - 2.0 * t);
            let s = pic.get_pixel(x, y);
            let b = out.get_pixel_mut(x + ox, y + oy);
            for c in 0..3 {
                b.0[c] = (s.0[c] as f32 * a + b.0[c] as f32 * (1.0 - a)).round() as u8;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_whole_picture_fits_inside_with_even_gaps() {
        // A square picture on a tall box: gaps above and below.
        assert_eq!(fit_inside(100, 100, 100, 120), (0, 10, 100, 100));
        // A square picture on a wide box: gaps at the sides.
        assert_eq!(fit_inside(100, 100, 120, 100), (10, 0, 100, 100));
    }

    #[test]
    fn the_blend_has_the_box_shape_and_keeps_the_middle() {
        // A red square with a white middle, on a wide box.
        let img = RgbImage::from_fn(200, 200, |x, y| if (60..140).contains(&x) && (60..140).contains(&y) { image::Rgb([255, 255, 255]) } else { image::Rgb([200, 0, 0]) });
        let out = blend(&img, 68.0 / 60.0);
        let (w, h) = out.dimensions();
        assert_eq!(h, 200);
        assert!((w as f32 / h as f32 - 68.0 / 60.0).abs() < 0.01);
        // The middle is the picture, untouched.
        assert_eq!(out.get_pixel(w / 2, h / 2).0, [255, 255, 255]);
        // The gap at the side is the edge's red, softened: reddish, not black or white.
        let g = out.get_pixel(2, h / 2).0;
        assert!(g[0] > 120 && g[1] < 60 && g[2] < 60, "{g:?}");
    }
}
