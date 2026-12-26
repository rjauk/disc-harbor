//! The typeface used on cards: the same font file is measured for the
//! layout, shown in the preview and put inside the PDF, so what's printed
//! matches what's on screen.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use skrifa::instance::{LocationRef, Size};
use skrifa::{FontRef, MetadataProvider};

/// A typeface that can be chosen: its name and where its regular and bold
/// files usually are on each system.
pub struct Choice {
    pub name: &'static str,
    regular: &'static [&'static str],
    bold: &'static [&'static str],
}

const CHOICES: &[Choice] = &[
    // Windows
    Choice { name: "Arial", regular: &["C:\\Windows\\Fonts\\arial.ttf", "/System/Library/Fonts/Supplemental/Arial.ttf"], bold: &["C:\\Windows\\Fonts\\arialbd.ttf", "/System/Library/Fonts/Supplemental/Arial Bold.ttf"] },
    Choice { name: "Segoe UI", regular: &["C:\\Windows\\Fonts\\segoeui.ttf"], bold: &["C:\\Windows\\Fonts\\segoeuib.ttf"] },
    Choice { name: "Calibri", regular: &["C:\\Windows\\Fonts\\calibri.ttf"], bold: &["C:\\Windows\\Fonts\\calibrib.ttf"] },
    Choice { name: "Verdana", regular: &["C:\\Windows\\Fonts\\verdana.ttf", "/System/Library/Fonts/Supplemental/Verdana.ttf"], bold: &["C:\\Windows\\Fonts\\verdanab.ttf", "/System/Library/Fonts/Supplemental/Verdana Bold.ttf"] },
    Choice { name: "Trebuchet MS", regular: &["C:\\Windows\\Fonts\\trebuc.ttf", "/System/Library/Fonts/Supplemental/Trebuchet MS.ttf"], bold: &["C:\\Windows\\Fonts\\trebucbd.ttf", "/System/Library/Fonts/Supplemental/Trebuchet MS Bold.ttf"] },
    Choice { name: "Georgia", regular: &["C:\\Windows\\Fonts\\georgia.ttf", "/System/Library/Fonts/Supplemental/Georgia.ttf"], bold: &["C:\\Windows\\Fonts\\georgiab.ttf", "/System/Library/Fonts/Supplemental/Georgia Bold.ttf"] },
    Choice { name: "Impact", regular: &["C:\\Windows\\Fonts\\impact.ttf", "/System/Library/Fonts/Supplemental/Impact.ttf"], bold: &["C:\\Windows\\Fonts\\impact.ttf", "/System/Library/Fonts/Supplemental/Impact.ttf"] },
    Choice { name: "Courier New", regular: &["C:\\Windows\\Fonts\\cour.ttf", "/System/Library/Fonts/Supplemental/Courier New.ttf"], bold: &["C:\\Windows\\Fonts\\courbd.ttf", "/System/Library/Fonts/Supplemental/Courier New Bold.ttf"] },
    // Linux
    Choice {
        name: "DejaVu Sans",
        regular: &["/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf", "/usr/share/fonts/TTF/DejaVuSans.ttf", "/usr/share/fonts/dejavu/DejaVuSans.ttf"],
        bold: &["/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf", "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf", "/usr/share/fonts/dejavu/DejaVuSans-Bold.ttf"],
    },
    Choice {
        name: "Liberation Sans",
        regular: &["/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf", "/usr/share/fonts/liberation/LiberationSans-Regular.ttf", "/usr/share/fonts/TTF/LiberationSans-Regular.ttf"],
        bold: &["/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf", "/usr/share/fonts/liberation/LiberationSans-Bold.ttf", "/usr/share/fonts/TTF/LiberationSans-Bold.ttf"],
    },
    Choice {
        name: "Liberation Serif",
        regular: &["/usr/share/fonts/truetype/liberation/LiberationSerif-Regular.ttf", "/usr/share/fonts/liberation/LiberationSerif-Regular.ttf", "/usr/share/fonts/TTF/LiberationSerif-Regular.ttf"],
        bold: &["/usr/share/fonts/truetype/liberation/LiberationSerif-Bold.ttf", "/usr/share/fonts/liberation/LiberationSerif-Bold.ttf", "/usr/share/fonts/TTF/LiberationSerif-Bold.ttf"],
    },
    Choice {
        name: "Ubuntu",
        regular: &["/usr/share/fonts/truetype/ubuntu/Ubuntu-R.ttf", "/usr/share/fonts/truetype/ubuntu/Ubuntu[wdth,wght].ttf"],
        bold: &["/usr/share/fonts/truetype/ubuntu/Ubuntu-B.ttf", "/usr/share/fonts/truetype/ubuntu/Ubuntu[wdth,wght].ttf"],
    },
];

/// The typeface that comes with Disc Harbor (always there).
pub const BUILT_IN: &str = "Disc Harbor's own";

fn first_file(paths: &[&str]) -> Option<PathBuf> {
    paths.iter().map(PathBuf::from).find(|p| p.is_file())
}

/// The typefaces on this computer, best first, then the built-in one.
pub fn choices() -> Vec<&'static str> {
    let mut v: Vec<&'static str> = CHOICES.iter().filter(|c| first_file(c.regular).is_some()).map(|c| c.name).collect();
    v.push(BUILT_IN);
    v
}

/// One font file, measured.
pub struct Face {
    pub name: String,
    pub bytes: Arc<Vec<u8>>,
    pub upem: f32,
    /// In font units.
    pub ascent: f32,
    pub descent: f32,
    pub cap_height: f32,
    pub bbox: [f32; 4],
    cache: Mutex<HashMap<char, (u16, f32)>>,
}

impl Face {
    pub fn new(name: &str, bytes: Vec<u8>) -> Option<Face> {
        let f = FontRef::new(&bytes).ok()?;
        let m = f.metrics(Size::unscaled(), LocationRef::default());
        let bbox = m.bounds.map(|b| [b.x_min, b.y_min, b.x_max, b.y_max]).unwrap_or([-200.0, -300.0, 1200.0, 1000.0]);
        let upem = m.units_per_em as f32;
        let cap_height = m.cap_height.unwrap_or(m.ascent * 0.7);
        Some(Face { name: name.to_string(), upem, ascent: m.ascent, descent: m.descent, cap_height, bbox, bytes: Arc::new(bytes), cache: Mutex::new(HashMap::new()) })
    }

    /// The glyph for a character and its advance (font units). A character
    /// the font doesn't have becomes "?".
    pub fn glyph(&self, ch: char) -> (u16, f32) {
        if let Some(g) = self.cache.lock().ok().and_then(|c| c.get(&ch).copied()) {
            return g;
        }
        let g = (|| {
            let f = FontRef::new(&self.bytes).ok()?;
            let gid = f.charmap().map(ch).or_else(|| f.charmap().map('?'))?;
            let adv = f.glyph_metrics(Size::unscaled(), LocationRef::default()).advance_width(gid).unwrap_or(self.upem * 0.5);
            Some((gid.to_u32().min(u16::MAX as u32) as u16, adv))
        })()
        .unwrap_or((0, self.upem * 0.5));
        if let Ok(mut c) = self.cache.lock() {
            c.insert(ch, g);
        }
        g
    }

    /// The width of `text` at `size` (both in mm).
    pub fn width(&self, text: &str, size: f32) -> f32 {
        text.chars().map(|c| self.glyph(c).1).sum::<f32>() / self.upem * size
    }

    /// The height of capital letters at `size`.
    pub fn cap(&self, size: f32) -> f32 {
        self.cap_height / self.upem * size
    }
}

/// A typeface's regular and bold.
pub struct Fonts {
    pub name: String,
    pub regular: Face,
    pub bold: Face,
}

impl Fonts {
    pub fn face(&self, bold: bool) -> &Face {
        if bold { &self.bold } else { &self.regular }
    }
}

/// The typeface called `name`, or the first one there is.
pub fn load(name: &str) -> Arc<Fonts> {
    let pick = CHOICES.iter().find(|c| c.name == name && first_file(c.regular).is_some()).or_else(|| {
        if name == BUILT_IN {
            None
        } else {
            CHOICES.iter().find(|c| first_file(c.regular).is_some())
        }
    });
    if let Some(c) = pick {
        let read = |paths| first_file(paths).and_then(|p| std::fs::read(p).ok());
        if let Some(r) = read(c.regular).and_then(|b| Face::new(c.name, b)) {
            let b = read(c.bold).and_then(|b| Face::new(&format!("{} Bold", c.name), b));
            if let Some(b) = b {
                return Arc::new(Fonts { name: c.name.to_string(), regular: r, bold: b });
            }
            let again = Face::new(c.name, r.bytes.to_vec()).expect("read once already");
            return Arc::new(Fonts { name: c.name.to_string(), regular: r, bold: again });
        }
    }
    built_in()
}

/// The font that comes inside the program (egui's), for regular and bold.
fn built_in() -> Arc<Fonts> {
    let defs = eframe::egui::FontDefinitions::default();
    let bytes = defs.font_data.get("Ubuntu-Light").map(|d| (*d.font).as_ref().to_vec()).unwrap_or_default();
    let face = |n: &str| Face::new(n, bytes.clone()).expect("the built-in font reads");
    Arc::new(Fonts { name: BUILT_IN.into(), regular: face("Ubuntu Light"), bold: face("Ubuntu Light") })
}

/// `text` cut to fit `width` at `size`, ending with "…" if it was cut.
pub fn fit(face: &Face, text: &str, size: f32, width: f32) -> String {
    if face.width(text, size) <= width {
        return text.to_string();
    }
    let dots = face.width("…", size);
    let mut out = String::new();
    let mut w = 0.0;
    for c in text.chars() {
        let cw = face.glyph(c).1 / face.upem * size;
        if w + cw + dots > width {
            break;
        }
        out.push(c);
        w += cw;
    }
    format!("{}…", out.trim_end())
}

/// The biggest size from `max` down to `min` at which `text` fits `width`.
pub fn size_to_fit(face: &Face, text: &str, max: f32, min: f32, width: f32) -> f32 {
    let w = face.width(text, 1.0);
    if w <= 0.0 { max } else { (width / w).clamp(min, max) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_built_in_font_measures_text() {
        let f = built_in();
        let w = f.regular.width("MiniDisc", 3.0);
        assert!(w > 5.0 && w < 25.0, "{w}");
        assert!(f.regular.width("MiniDisc MiniDisc", 3.0) > 2.0 * w);
        let cut = fit(&f.regular, "A very long track title that won't fit", 3.0, 20.0);
        assert!(cut.ends_with('…') && f.regular.width(&cut, 3.0) <= 20.0, "{cut}");
        assert!((size_to_fit(&f.regular, "MiniDisc", 10.0, 1.0, w) - 3.0).abs() < 0.01);
    }

    #[test]
    fn some_typeface_is_always_there() {
        assert!(choices().contains(&BUILT_IN));
        let f = load("No such font");
        assert!(f.regular.upem > 0.0);
    }
}
