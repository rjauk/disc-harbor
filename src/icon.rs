//! The app's icon: a portable MiniDisc recorder seen from the front (a
//! brushed-silver body, a wide teal display, a row of round buttons, a
//! record slider with a red catch, and two side buttons; no makers' names
//! or logos). Drawn in code, so it is sharp at every size and needs no image
//! files. Also used by build.rs for the program file's own icon, so it
//! must not use anything outside the standard library.

/// The icon as `size` x `size` RGBA pixels (straight alpha).
pub fn minidisc_rgba(size: u32) -> Vec<u8> {
    // Designed on a 256 x 256 grid; each pixel averages 4 x 4 samples so
    // the edges are smooth.
    const SS: u32 = 4;
    let scale = 256.0 / size as f32;
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let mut acc = [0f32; 4];
            for sy in 0..SS {
                for sx in 0..SS {
                    let px = (x as f32 + (sx as f32 + 0.5) / SS as f32) * scale;
                    let py = (y as f32 + (sy as f32 + 0.5) / SS as f32) * scale;
                    let [r, g, b, a] = shade(px, py);
                    acc[0] += r * a;
                    acc[1] += g * a;
                    acc[2] += b * a;
                    acc[3] += a;
                }
            }
            let n = (SS * SS) as f32;
            let a = acc[3] / n;
            let un = |c: f32| if a > 0.0 { (c / n / a * 255.0).round().clamp(0.0, 255.0) as u8 } else { 0 };
            out.extend([un(acc[0]), un(acc[1]), un(acc[2]), (a * 255.0).round() as u8]);
        }
    }
    out
}

fn rgb(hex: u32) -> [f32; 3] {
    [((hex >> 16) & 0xff) as f32 / 255.0, ((hex >> 8) & 0xff) as f32 / 255.0, (hex & 0xff) as f32 / 255.0]
}

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    let t = t.clamp(0.0, 1.0);
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

/// Inside a rectangle with rounded corners.
fn in_round_rect(x: f32, y: f32, x0: f32, y0: f32, x1: f32, y1: f32, r: f32) -> bool {
    if x < x0 || x > x1 || y < y0 || y > y1 {
        return false;
    }
    let cx = x.clamp(x0 + r, x1 - r);
    let cy = y.clamp(y0 + r, y1 - r);
    (x - cx).powi(2) + (y - cy).powi(2) <= r * r
}

fn circle(x: f32, y: f32, cx: f32, cy: f32) -> f32 {
    ((x - cx).powi(2) + (y - cy).powi(2)).sqrt()
}

/// The colour (and coverage) at one point of the 256 x 256 design.
fn shade(x: f32, y: f32) -> [f32; 4] {
    // The player's body: brushed silver, a little darker towards the bottom,
    // with a darker rim round the edge and a bright lip along the top.
    let (x0, y0, x1, y1) = (14.0, 22.0, 242.0, 234.0);
    if !in_round_rect(x, y, x0, y0, x1, y1, 24.0) {
        return [0.0; 4];
    }
    let grain = ((x * 0.9 + y * 1.7).sin() * (x * 2.3 - y * 0.6).sin()) * 0.012;
    let mut c = mix(rgb(0xe4e8ec), rgb(0xa7adb5), (y - y0) / (y1 - y0) * 0.9 + (x - x0) / (x1 - x0) * 0.1);
    c = [c[0] + grain, c[1] + grain, c[2] + grain];
    if !in_round_rect(x, y, x0 + 5.0, y0 + 5.0, x1 - 5.0, y1 - 5.0, 20.0) {
        c = mix(c, rgb(0x7f8790), 0.55);
    } else if y < y0 + 12.0 {
        c = mix(c, rgb(0xffffff), 0.45);
    }

    // The display: a pale bezel holding a wide teal screen with a few
    // dim figures on it.
    if in_round_rect(x, y, 34.0, 46.0, 204.0, 106.0, 10.0) {
        c = mix(rgb(0xd3d8de), rgb(0xb8bec6), (y - 46.0) / 60.0);
        if in_round_rect(x, y, 42.0, 54.0, 196.0, 98.0, 5.0) {
            c = mix(rgb(0x4fb9bb), rgb(0x2a8a8e), (y - 54.0) / 44.0);
            if y < 60.0 {
                c = mix(c, rgb(0x1d5f63), 0.5);
            }
            let figures = in_round_rect(x, y, 58.0, 68.0, 84.0, 86.0, 2.0)
                || in_round_rect(x, y, 92.0, 68.0, 104.0, 86.0, 2.0)
                || in_round_rect(x, y, 112.0, 68.0, 138.0, 86.0, 2.0)
                || in_round_rect(x, y, 146.0, 74.0, 180.0, 80.0, 2.0);
            if figures {
                c = mix(c, rgb(0x15484b), 0.55);
            }
        }
    }

    // The play arrow beside the display.
    if x > 212.0 && x < 232.0 && (y - 76.0).abs() < (x - 212.0) * 0.55 {
        c = rgb(0x30353c);
    }

    // A row of small round buttons, each in a shallow silver dip.
    for bx in [52.0, 84.0, 116.0, 214.0] {
        let d = circle(x, y, bx, 134.0);
        if d < 13.5 {
            c = mix(rgb(0xc9ced4), rgb(0x8e959e), (y - 121.0) / 27.0);
        }
        if d < 9.5 {
            c = mix(rgb(0x5a616a), rgb(0x23272d), (y - 125.0) / 19.0);
        }
    }

    // The record slider: a dark slot with a red catch and a silver knob.
    if in_round_rect(x, y, 136.0, 122.0, 198.0, 146.0, 12.0) {
        c = rgb(0x2a2e34);
        if in_round_rect(x, y, 144.0, 128.0, 160.0, 140.0, 3.0) {
            c = rgb(0xd8333b);
        }
        if in_round_rect(x, y, 164.0, 126.0, 190.0, 142.0, 4.0) {
            c = mix(rgb(0xeef1f4), rgb(0xa3a9b1), (y - 126.0) / 16.0);
        }
    }

    // Two buttons down the right-hand side.
    for by in [174.0, 206.0] {
        let d = circle(x, y, 214.0, by);
        if d < 12.5 {
            c = mix(rgb(0xc9ced4), rgb(0x8e959e), (y - by + 12.5) / 25.0);
        }
        if d < 8.5 {
            c = mix(rgb(0x5a616a), rgb(0x23272d), (y - by + 8.5) / 17.0);
        }
    }

    // A disc pressed into the lower front, as a quiet badge.
    let d = circle(x, y, 90.0, 192.0);
    if d < 30.0 {
        c = mix(c, rgb(0x7d8690), if d > 26.0 { 0.55 } else { 0.18 });
        if d < 9.0 {
            c = mix(c, rgb(0x5d6670), 0.5);
        }
    }
    [c[0], c[1], c[2], 1.0]
}

/// A Windows icon file (.ico) holding the icon at the usual sizes, each
/// stored as PNG-free 32-bit bitmaps so every Windows version can read it.
#[allow(dead_code)]
pub fn ico_file() -> Vec<u8> {
    let sizes = [16u32, 24, 32, 48, 64, 128, 256];
    let images: Vec<Vec<u8>> = sizes.iter().map(|s| bmp_entry(*s)).collect();
    let mut out = Vec::new();
    out.extend(0u16.to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend((sizes.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * sizes.len() as u32;
    for (s, img) in sizes.iter().zip(&images) {
        out.extend(dir_entry(*s, img.len() as u32));
        out.extend(offset.to_le_bytes());
        offset += img.len() as u32;
    }
    for img in images {
        out.extend(img);
    }
    out
}

/// The first 12 bytes of an icon directory entry (size, colours, planes,
/// bits, data length); the data's position follows in the .ico, or its id
/// in a program's resources.
pub fn dir_entry(size: u32, len: u32) -> Vec<u8> {
    let b = if size >= 256 { 0 } else { size as u8 };
    let mut e = vec![b, b, 0, 0];
    e.extend(1u16.to_le_bytes());
    e.extend(32u16.to_le_bytes());
    e.extend(len.to_le_bytes());
    e
}

/// One icon image as Windows stores it: a bitmap header, the pixels bottom
/// row first in BGRA, then a 1-bit mask (all clear: the alpha decides).
pub fn bmp_entry(size: u32) -> Vec<u8> {
    let rgba = minidisc_rgba(size);
    let mask_row = size.div_ceil(32) * 4;
    let mut out = Vec::new();
    out.extend(40u32.to_le_bytes());
    out.extend((size as i32).to_le_bytes());
    out.extend((size as i32 * 2).to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend(32u16.to_le_bytes());
    out.extend(0u32.to_le_bytes());
    out.extend((size * size * 4 + mask_row * size).to_le_bytes());
    out.extend([0u8; 16]);
    for row in (0..size).rev() {
        for col in 0..size {
            let i = ((row * size + col) * 4) as usize;
            out.extend([rgba[i + 2], rgba[i + 1], rgba[i], rgba[i + 3]]);
        }
    }
    out.extend(std::iter::repeat_n(0u8, (mask_row * size) as usize));
    out
}

#[cfg(test)]
mod tests {
    /// Writes the icon file to target/ so it can be looked at.
    /// Run: cargo test icon_preview -- --ignored
    #[test]
    #[ignore]
    fn icon_preview() {
        std::fs::write(concat!(env!("CARGO_MANIFEST_DIR"), "/target/icon-preview.ico"), super::ico_file()).unwrap();
    }
}
