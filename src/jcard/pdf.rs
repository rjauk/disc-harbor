//! Pages of cards written as a PDF: true to size, with the typeface and
//! pictures inside, so any PDF viewer prints it the same.

use std::collections::HashMap;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;

use super::font::Face;
use super::layout::{Fill, Group, Prim};

/// Points per millimetre.
const K: f32 = 72.0 / 25.4;

/// One page: its size (mm) and what's on it.
pub struct Page {
    pub w: f32,
    pub h: f32,
    pub groups: Vec<Group>,
}

fn n(v: f32) -> String {
    let s = format!("{v:.3}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" || s.is_empty() { "0".into() } else { s.to_string() }
}

fn zip(data: &[u8]) -> Vec<u8> {
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    let _ = z.write_all(data);
    z.finish().unwrap_or_default()
}

/// A typeface face used in the document.
struct UsedFace {
    face_of: (Arc<super::font::Fonts>, bool),
    /// Each glyph used: its width (per 1000 em) and the character it shows.
    glyphs: std::collections::BTreeMap<u16, (f32, char)>,
}

impl UsedFace {
    fn face(&self) -> &Face {
        self.face_of.0.face(self.face_of.1)
    }
}

/// Write the pages as a PDF.
pub fn write(pages: &[Page]) -> Result<Vec<u8>, String> {
    let mut faces: Vec<UsedFace> = Vec::new();
    let mut images: Vec<(PathBuf, [u32; 4])> = Vec::new();
    let mut contents: Vec<String> = Vec::new();
    for page in pages {
        let mut c = String::new();
        let y = |v: f32| (page.h - v) * K;
        for g in &page.groups {
            for p in &g.prims {
                match p {
                    Prim::Rect { x, y: top, w, h, colour } => {
                        c += &format!("{} rg {} {} {} {} re f\n", rgb(colour), n(x * K), n(y(top + h)), n(w * K), n(h * K));
                    }
                    Prim::Line { a, b, width, colour, dashed } => {
                        let dash = if *dashed { format!("[{} {}] 0 d ", n(0.9 * K), n(0.7 * K)) } else { String::new() };
                        c += &format!("{dash}{} w {} RG {} {} m {} {} l S{}\n", n(width * K), rgb(colour), n(a[0] * K), n(y(a[1])), n(b[0] * K), n(y(b[1])), if *dashed { " [] 0 d" } else { "" });
                    }
                    Prim::Image { x, y: top, w, h, path, uv } => {
                        let i = image_index(&mut images, path, uv);
                        c += &format!("q {} 0 0 {} {} {} cm /Im{} Do Q\n", n(w * K), n(h * K), n(x * K), n(y(top + h)), i + 1);
                    }
                    Prim::Rounded { x, y: top, w, h, r, fill } => {
                        let path = rounded_path(*x, *top, *w, *h, r, page.h);
                        match fill {
                            Fill::Colour(colour) => c += &format!("{} rg {path} f\n", rgb(colour)),
                            Fill::Outline(width, colour) => c += &format!("{} w {} RG {path} S\n", n(width * K), rgb(colour)),
                            Fill::Picture(p, uv) => {
                                let i = image_index(&mut images, p, uv);
                                // Cut to the rounded shape.
                                c += &format!("q {path} W n {} 0 0 {} {} {} cm /Im{} Do Q\n", n(w * K), n(h * K), n(x * K), n(y(top + h)), i + 1);
                            }
                        }
                    }
                    Prim::Text { x, y: base, size, bold, colour, text, angle } => {
                        // One copy of each typeface, however many cards use it.
                        let want = g.fonts.face(*bold);
                        let i = faces.iter().position(|f| f.face().name == want.name && f.face().bytes.len() == want.bytes.len()).unwrap_or_else(|| {
                            faces.push(UsedFace { face_of: (g.fonts.clone(), *bold), glyphs: Default::default() });
                            faces.len() - 1
                        });
                        let mut hex = String::new();
                        for ch in text.chars() {
                            let (gid, adv) = faces[i].face().glyph(ch);
                            let upem = faces[i].face().upem;
                            faces[i].glyphs.entry(gid).or_insert((adv * 1000.0 / upem, ch));
                            hex += &format!("{gid:04X}");
                        }
                        let (s, co) = angle.to_radians().sin_cos();
                        c += &format!(
                            "BT /F{} {} Tf {} rg {} {} {} {} {} {} Tm <{hex}> Tj ET\n",
                            i + 1,
                            n(size * K),
                            rgb(colour),
                            n(co),
                            n(-s),
                            n(s),
                            n(co),
                            n(x * K),
                            n(y(*base))
                        );
                    }
                }
            }
        }
        contents.push(c);
    }

    // Objects: 1 catalog, 2 page tree, then the rest.
    let mut objs: Vec<Vec<u8>> = vec![Vec::new(), Vec::new()];
    let add = |o: Vec<u8>, objs: &mut Vec<Vec<u8>>| {
        objs.push(o);
        objs.len()
    };
    let stream = |dict: String, data: &[u8]| {
        let mut o = format!("<< {dict} /Length {} >>\nstream\n", data.len()).into_bytes();
        o.extend_from_slice(data);
        o.extend_from_slice(b"\nendstream");
        o
    };

    let mut font_res = String::new();
    for (i, f) in faces.iter().enumerate() {
        let face = f.face();
        let k = 1000.0 / face.upem;
        let base: String = format!("{}{}", face.name, i).chars().filter(|c| c.is_ascii_alphanumeric()).collect();
        let file = add(stream(format!("/Filter /FlateDecode /Length1 {}", face.bytes.len()), &zip(&face.bytes)), &mut objs);
        let b = face.bbox.map(|v| n(v * k));
        let desc = add(
            format!(
                "<< /Type /FontDescriptor /FontName /{base} /Flags 32 /FontBBox [{} {} {} {}] /ItalicAngle 0 /Ascent {} /Descent {} /CapHeight {} /StemV 80 /FontFile2 {file} 0 R >>",
                b[0],
                b[1],
                b[2],
                b[3],
                n(face.ascent * k),
                n(face.descent * k),
                n(face.cap_height * k)
            )
            .into_bytes(),
            &mut objs,
        );
        let widths: String = f.glyphs.iter().map(|(g, (w, _))| format!("{g} [{}]", n(*w))).collect::<Vec<_>>().join(" ");
        let cid = add(
            format!(
                "<< /Type /Font /Subtype /CIDFontType2 /BaseFont /{base} /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> /FontDescriptor {desc} 0 R /DW 500 /W [{widths}] /CIDToGIDMap /Identity >>"
            )
            .into_bytes(),
            &mut objs,
        );
        let unicode = add(stream(String::new(), to_unicode(f).as_bytes()), &mut objs);
        let font = add(
            format!("<< /Type /Font /Subtype /Type0 /BaseFont /{base} /Encoding /Identity-H /DescendantFonts [{cid} 0 R] /ToUnicode {unicode} 0 R >>").into_bytes(),
            &mut objs,
        );
        font_res += &format!("/F{} {font} 0 R ", i + 1);
    }

    let mut image_res = String::new();
    let mut decoded: HashMap<PathBuf, image::RgbImage> = HashMap::new();
    for (i, (path, uv)) in images.iter().enumerate() {
        if !decoded.contains_key(path) {
            let img = image::open(path).map_err(|e| format!("Couldn't read the picture {}: {e}", path.display()))?.to_rgb8();
            decoded.insert(path.clone(), img);
        }
        let img = &decoded[path];
        let (w, h) = img.dimensions();
        let [u0, v0, u1, v1] = uv.map(|v| v as f32 / 10000.0);
        let (x0, y0) = ((u0 * w as f32).round() as u32, (v0 * h as f32).round() as u32);
        let (cw, ch) = (((u1 - u0) * w as f32).round().max(1.0) as u32, ((v1 - v0) * h as f32).round().max(1.0) as u32);
        let mut part = image::imageops::crop_imm(img, x0.min(w - 1), y0.min(h - 1), cw.min(w - x0.min(w - 1)), ch.min(h - y0.min(h - 1))).to_image();
        // About 600 dpi for a 68 mm cover is plenty.
        if part.width().max(part.height()) > 1600 {
            part = image::imageops::thumbnail(&part, 1600 * part.width() / part.width().max(part.height()), 1600 * part.height() / part.width().max(part.height()));
        }
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 92).encode_image(&part).map_err(|e| format!("Couldn't prepare the picture: {e}"))?;
        let o = add(
            stream(format!("/Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode", part.width(), part.height()), &jpeg),
            &mut objs,
        );
        image_res += &format!("/Im{} {o} 0 R ", i + 1);
    }
    let resources = format!("<< /Font << {font_res}>> /XObject << {image_res}>> >>");

    let mut kids = Vec::new();
    for (page, c) in pages.iter().zip(&contents) {
        let content = add(stream("/Filter /FlateDecode".into(), &zip(c.as_bytes())), &mut objs);
        let p = add(
            format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {} {}] /Resources {resources} /Contents {content} 0 R >>", n(page.w * K), n(page.h * K)).into_bytes(),
            &mut objs,
        );
        kids.push(format!("{p} 0 R"));
    }
    objs[0] = b"<< /Type /Catalog /Pages 2 0 R >>".to_vec();
    objs[1] = format!("<< /Type /Pages /Kids [{}] /Count {} >>", kids.join(" "), kids.len()).into_bytes();

    let mut out = b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n".to_vec();
    let mut offsets = Vec::new();
    for (i, o) in objs.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
        out.extend_from_slice(o);
        out.extend_from_slice(b"\nendobj\n");
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
    for o in offsets {
        out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R /Info << /Producer (Disc Harbor) /Title (MiniDisc J-cards) >> >>\nstartxref\n{xref}\n%%EOF\n", objs.len() + 1).as_bytes());
    Ok(out)
}

/// The number of a picture (the part `uv` of it) in the document, added if new.
fn image_index(images: &mut Vec<(PathBuf, [u32; 4])>, path: &std::path::Path, uv: &[f32; 4]) -> usize {
    let key = (path.to_path_buf(), uv.map(|v| (v * 10000.0).round() as u32));
    images.iter().position(|k| *k == key).unwrap_or_else(|| {
        images.push(key);
        images.len() - 1
    })
}

/// The outline of a box with rounded corners (radii: top-left, top-right,
/// bottom-right, bottom-left), as PDF path operators. Measured in mm from
/// the top of a page `page_h` tall.
fn rounded_path(x: f32, top: f32, w: f32, h: f32, r: &[f32; 4], page_h: f32) -> String {
    // How far along a corner's straight edges a curve's handles go, for a
    // quarter circle.
    const ARC: f32 = 0.552_284_8;
    let p = |px: f32, py: f32| format!("{} {}", n(px * K), n((page_h - py) * K));
    let r = r.map(|v| v.clamp(0.0, w.min(h) / 2.0));
    let (l, t, rt, b) = (x, top, x + w, top + h);
    let mut s = format!("{} m ", p(l + r[0], t));
    // Each corner: a straight edge to the curve's start, then the curve.
    let corners = [
        ((rt - r[1], t), (rt, t), (rt, t + r[1])),
        ((rt, b - r[2]), (rt, b), (rt - r[2], b)),
        ((l + r[3], b), (l, b), (l, b - r[3])),
        ((l, t + r[0]), (l, t), (l + r[0], t)),
    ];
    for (start, corner, end) in corners {
        s += &format!("{} l ", p(start.0, start.1));
        if start != end {
            let c1 = (start.0 + (corner.0 - start.0) * ARC, start.1 + (corner.1 - start.1) * ARC);
            let c2 = (end.0 + (corner.0 - end.0) * ARC, end.1 + (corner.1 - end.1) * ARC);
            s += &format!("{} {} {} c ", p(c1.0, c1.1), p(c2.0, c2.1), p(end.0, end.1));
        }
    }
    s + "h"
}

fn rgb(c: &[u8; 3]) -> String {
    format!("{} {} {}", n(c[0] as f32 / 255.0), n(c[1] as f32 / 255.0), n(c[2] as f32 / 255.0))
}

/// Which characters the glyphs stand for, so text can be searched and copied.
fn to_unicode(f: &UsedFace) -> String {
    let map: Vec<(u16, char)> = f.glyphs.iter().map(|(g, (_, ch))| (*g, *ch)).collect();
    let mut s = String::from("/CIDInit /ProcSet findresource begin 12 dict begin begincmap /CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def /CMapName /Adobe-Identity-UCS def /CMapType 2 def 1 begincodespacerange <0000> <FFFF> endcodespacerange\n");
    for chunk in map.chunks(100) {
        s += &format!("{} beginbfchar\n", chunk.len());
        for (g, ch) in chunk {
            let mut buf = [0u16; 2];
            let units: String = ch.encode_utf16(&mut buf).iter().map(|u| format!("{u:04X}")).collect();
            s += &format!("<{g:04X}> <{units}>\n");
        }
        s += "endbfchar\n";
    }
    s += "endcmap CMapName currentdict /CMap defineresource pop end end";
    s
}

#[cfg(test)]
mod tests {
    use super::super::font;
    use super::*;

    #[test]
    fn writes_a_pdf_that_hangs_together() {
        let fonts = font::load("");
        let prims = vec![
            Prim::Rect { x: 10.0, y: 10.0, w: 84.5, h: 73.0, colour: [30, 36, 51] },
            Prim::Line { a: [21.0, 10.0], b: [21.0, 83.0], width: 0.12, colour: [150, 150, 150], dashed: true },
            Prim::Text { x: 30.0, y: 40.0, size: 3.0, bold: true, colour: [255, 255, 255], text: "Harbour Lights".into(), angle: 0.0 },
            Prim::Text { x: 15.0, y: 20.0, size: 2.0, bold: false, colour: [255, 255, 255], text: "SP · 47:12".into(), angle: 90.0 },
        ];
        let again = Group { fonts: font::load(""), prims: prims.clone() };
        let pdf = write(&[Page { w: 210.0, h: 297.0, groups: vec![Group { fonts: fonts.clone(), prims }, again] }]).unwrap();
        let has = |s: &str| pdf.windows(s.len()).any(|w| w == s.as_bytes());
        assert!(pdf.starts_with(b"%PDF-1.4"));
        assert!(has("/MediaBox [0 0 595.276 841.89]"));
        assert!(has("/FontFile2"));
        // Two cards, regular and bold: two typefaces, not four.
        assert_eq!(pdf.windows(10).filter(|w| *w == b"/FontFile2").count(), 2);
        assert!(pdf.ends_with(b"%%EOF\n"));
        // Every object starts where the cross-reference table says (the
        // table and trailer are plain text after the last stream).
        let tail_at = pdf.windows(6).rposition(|w| w == b"\nxref\n").unwrap() + 1;
        let tail = std::str::from_utf8(&pdf[tail_at..]).unwrap();
        let xref_at: usize = tail.rsplit("startxref\n").next().unwrap().lines().next().unwrap().parse().unwrap();
        assert_eq!(xref_at, tail_at);
        let table: Vec<&str> = tail.lines().skip(3).take_while(|l| l.ends_with(" n ")).collect();
        assert!(table.len() >= 8);
        for (i, line) in table.iter().enumerate() {
            let at: usize = line[..10].parse().unwrap();
            assert!(pdf[at..].starts_with(format!("{} 0 obj", i + 1).as_bytes()), "object {}", i + 1);
        }
    }
}
