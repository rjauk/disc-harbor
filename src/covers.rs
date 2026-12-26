//! Album covers: finding an album's picture (a picture file in its folder,
//! or one stored inside its tracks), small copies of them for browsing,
//! loaded in the background, and a stand-in picture for albums without one.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};

use eframe::egui;

/// Picture files that count as covers.
const PICTURE_EXT: [&str; 3] = ["jpg", "jpeg", "png"];

/// Size of the small copies kept for browsing (pixels, longest side).
const THUMB: u32 = 320;

fn is_picture(p: &Path) -> bool {
    p.extension().is_some_and(|e| PICTURE_EXT.contains(&e.to_string_lossy().to_lowercase().as_str()))
}

/// "Disc 2", "CD1", "disk_3": a folder that is one CD of a set.
pub fn disc_folder(dir: &Path) -> bool {
    let name = dir.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    let rest = ["disc", "disk", "cd"].iter().find_map(|p| name.strip_prefix(p)).map(|r| r.trim_start_matches([' ', '_', '-']));
    rest.is_some_and(|r| !r.is_empty() && r.chars().all(|c| c.is_ascii_digit()))
}

/// The best cover picture in `dir`: names like "cover", "folder" or
/// "front" first, then any picture except backs and disc scans.
pub fn picture_in(dir: &Path) -> Option<PathBuf> {
    let mut pics: Vec<PathBuf> = std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).filter(|p| is_picture(p) && p.is_file()).collect();
    pics.sort();
    let name = |p: &PathBuf| p.file_stem().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
    let rank = |p: &PathBuf| {
        let n = name(p);
        let words: Vec<&str> = n.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
        let not_front = words.iter().any(|w| {
            ["back", "inlay", "inside", "tray", "booklet"].iter().any(|k| w.starts_with(k))
                || ["cd", "disc", "disk"].iter().any(|k| w.strip_prefix(k).is_some_and(|r| r.chars().all(|c| c.is_ascii_digit())))
        });
        if ["cover", "folder", "front", "albumart"].iter().any(|k| n.contains(k)) && !not_front {
            0
        } else if not_front {
            2
        } else {
            1
        }
    };
    pics.into_iter().filter(|p| rank(p) < 2).min_by_key(|p| rank(p))
}

/// The picture stored inside a music file (its front cover if one is marked).
pub fn embedded_picture(track: &Path) -> Option<Vec<u8>> {
    use lofty::file::TaggedFileExt;
    use lofty::picture::PictureType;
    let file = lofty::probe::Probe::open(track).ok()?.read().ok()?;
    let mut best: Option<(u8, Vec<u8>)> = None;
    for tag in file.tags() {
        for pic in tag.pictures() {
            let rank = if pic.pic_type() == PictureType::CoverFront { 0 } else { 1 };
            // Only real pictures (some taggers saved a web page's text instead).
            let d = pic.data();
            let picture = d.len() > 100 && (d.starts_with(&[0xFF, 0xD8]) || d.starts_with(&[0x89, b'P', b'N', b'G']));
            if picture && best.as_ref().is_none_or(|(r, _)| rank < *r) {
                best = Some((rank, pic.data().to_vec()));
            }
        }
    }
    best.map(|(_, d)| d)
}

/// Where an album's cover comes from.
#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    File(PathBuf),
    /// Inside this track.
    Embedded(PathBuf),
}

/// The cover of the album `track` belongs to: a picture in its folder (or,
/// for a "Disc 2" folder, the folder above), else one inside the track.
pub fn cover_source(track: &Path) -> Option<Source> {
    let dir = track.parent()?;
    let mut dirs = vec![dir.to_path_buf()];
    if disc_folder(dir) {
        dirs.extend(dir.parent().map(|d| d.to_path_buf()));
    }
    for d in dirs {
        if let Some(p) = picture_in(&d) {
            return Some(Source::File(p));
        }
    }
    embedded_picture(track).map(|_| Source::Embedded(track.to_path_buf()))
}

pub fn read_source(s: &Source) -> Option<Vec<u8>> {
    match s {
        Source::File(p) => std::fs::read(p).ok(),
        Source::Embedded(p) => embedded_picture(p),
    }
}

fn modified(p: &Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

/// Where the small copies are kept.
fn thumb_dir() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("DiscHarbor").join("covers"))
}

fn thumb_path(key: &str) -> Option<PathBuf> {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    key.hash(&mut h);
    thumb_dir().map(|d| d.join(format!("{:016x}.jpg", h.finish())))
}

/// The album's cover, small, ready to show (None: it has none).
fn load_thumb(key: &str, track: &Path) -> Option<egui::ColorImage> {
    let source = cover_source(track)?;
    let src_file = match &source {
        Source::File(p) | Source::Embedded(p) => p.clone(),
    };
    // Named after the album and the picture's source, so a new cover is never
    // mistaken for the old one's small copy.
    let thumb = thumb_path(&format!("{key}|{}", src_file.display()));
    // The small copy kept last time, if the cover hasn't changed since.
    if let Some(t) = &thumb {
        if let (Some(tm), Some(sm)) = (modified(t), modified(&src_file)) {
            if tm >= sm {
                if let Ok(img) = image::open(t) {
                    return Some(to_color_image(&img));
                }
            }
        }
    }
    let bytes = read_source(&source)?;
    let img = image::load_from_memory(&bytes).ok()?.thumbnail(THUMB, THUMB);
    if let Some(t) = &thumb {
        if let Some(d) = t.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = image::DynamicImage::ImageRgb8(img.to_rgb8()).save_with_format(t, image::ImageFormat::Jpeg);
    }
    Some(to_color_image(&img))
}

fn to_color_image(img: &image::DynamicImage) -> egui::ColorImage {
    let rgba = img.to_rgba8();
    egui::ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], rgba.as_raw())
}

enum Slot {
    Loading,
    Missing,
    Ready(egui::TextureHandle),
}

/// Covers for the Cover Art view, loaded in the background as they come
/// into view (the newest asked for first, so flicking through is quick).
pub struct Covers {
    /// (album key, a track of it) waiting to be loaded.
    pending: Arc<Mutex<Vec<(String, PathBuf)>>>,
    wake: Sender<()>,
    done: Receiver<(String, Option<egui::ColorImage>)>,
    slots: HashMap<String, Slot>,
    generic: Option<egui::TextureHandle>,
}

impl Covers {
    pub fn new(ctx: egui::Context) -> Self {
        let pending: Arc<Mutex<Vec<(String, PathBuf)>>> = Arc::default();
        let (wake, wake_rx) = std::sync::mpsc::channel::<()>();
        let (done_tx, done) = std::sync::mpsc::channel();
        let queue = Arc::clone(&pending);
        std::thread::Builder::new()
            .name("covers".into())
            .spawn(move || {
                while wake_rx.recv().is_ok() {
                    loop {
                        let next = queue.lock().ok().and_then(|mut q| q.pop());
                        let Some((key, track)) = next else { break };
                        let img = load_thumb(&key, &track);
                        if done_tx.send((key, img)).is_err() {
                            return;
                        }
                        ctx.request_repaint();
                    }
                }
            })
            .ok();
        Covers { pending, wake, done, slots: HashMap::new(), generic: None }
    }

    /// Take in covers that finished loading.
    pub fn poll(&mut self, ctx: &egui::Context) {
        while let Ok((key, img)) = self.done.try_recv() {
            let slot = match img {
                Some(img) => Slot::Ready(ctx.load_texture(format!("cover:{key}"), img, egui::TextureOptions::LINEAR)),
                None => Slot::Missing,
            };
            self.slots.insert(key, slot);
        }
    }

    /// The album's cover if it is loaded; starts loading it otherwise.
    /// `Err(true)` while loading, `Err(false)` when it has none.
    pub fn get(&mut self, key: &str, track: Option<&Path>) -> Result<egui::TextureHandle, bool> {
        match self.slots.get(key) {
            Some(Slot::Ready(t)) => return Ok(t.clone()),
            Some(Slot::Missing) => return Err(false),
            Some(Slot::Loading) => return Err(true),
            None => {}
        }
        let Some(track) = track else {
            self.slots.insert(key.to_string(), Slot::Missing);
            return Err(false);
        };
        self.slots.insert(key.to_string(), Slot::Loading);
        if let Ok(mut q) = self.pending.lock() {
            q.push((key.to_string(), track.to_path_buf()));
            // Ones flicked past long ago are dropped; they load again when seen.
            if q.len() > 48 {
                let extra = q.len() - 48;
                let dropped: Vec<String> = q.drain(..extra).map(|(k, _)| k).collect();
                for k in dropped {
                    self.slots.remove(&k);
                }
            }
        }
        let _ = self.wake.send(());
        Err(true)
    }

    /// Look at every album's cover again as it comes into view (after the
    /// clean-up added covers, moved albums, or undid that). Unchanged covers
    /// come quickly from the small copies kept.
    pub fn refresh(&mut self) {
        self.slots.retain(|_, s| matches!(s, Slot::Loading));
    }

    /// The stand-in for albums without a cover.
    pub fn generic(&mut self, ctx: &egui::Context) -> egui::TextureHandle {
        self.generic
            .get_or_insert_with(|| {
                let n = 256;
                let img = egui::ColorImage::from_rgba_unmultiplied([n, n], &generic_rgba(n as u32));
                ctx.load_texture("cover:generic", img, egui::TextureOptions::LINEAR)
            })
            .clone()
    }
}

/// A plain sleeve with a record on it, for albums without a cover.
pub fn generic_rgba(size: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    let s = size as f32;
    for y in 0..size {
        for x in 0..size {
            let (fx, fy) = (x as f32 / s, y as f32 / s);
            // Sleeve: a dark slate gradient.
            let g = 0.16 + 0.07 * (1.0 - fy) + 0.03 * fx;
            let mut c = [g * 0.85, g * 0.95, g * 1.12];
            // The record, with grooves and a label.
            let d = ((fx - 0.5).powi(2) + (fy - 0.5).powi(2)).sqrt();
            if d < 0.36 {
                let groove = ((d * 260.0).sin() * 0.5 + 0.5) * 0.035;
                let sheen = (0.06 * (1.0 - ((fx - fy).abs() * 3.0).min(1.0))).max(0.0);
                let v = 0.07 + groove + sheen;
                c = [v, v, v * 1.05];
                if d < 0.12 {
                    // Label: the app's blue.
                    c = [0.22, 0.62, 0.86];
                    if d < 0.018 {
                        c = [0.10, 0.11, 0.13];
                    }
                }
            }
            // A soft edge round the record.
            if (0.355..0.365).contains(&d) {
                c = [c[0] * 0.6, c[1] * 0.6, c[2] * 0.6];
            }
            let to = |v: f32| (v.clamp(0.0, 1.0) * 255.0) as u8;
            out.extend([to(c[0]), to(c[1]), to(c[2]), 255]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_front_cover_in_a_folder() {
        let root = std::env::temp_dir().join(format!("dh-covers-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let album = root.join("Band").join("First");
        let disc = album.join("CD2");
        std::fs::create_dir_all(&disc).unwrap();
        for f in ["back.jpg", "Folder.JPG", "01.mp3"] {
            std::fs::write(album.join(f), b"x").unwrap();
        }
        std::fs::write(disc.join("01.mp3"), b"x").unwrap();
        assert_eq!(picture_in(&album), Some(album.join("Folder.JPG")));
        // A disc folder without a picture uses the set's cover above it.
        assert_eq!(cover_source(&disc.join("01.mp3")), Some(Source::File(album.join("Folder.JPG"))));
        // Only a back cover: no cover.
        let other = root.join("Band").join("Second");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("back.jpg"), b"x").unwrap();
        assert_eq!(picture_in(&other), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Where real albums' covers come from, and that they load.
    /// Run: cargo test --release real_covers -- --ignored --nocapture
    #[test]
    #[ignore]
    fn real_covers() {
        let lib = crate::library::load_cache();
        let mut seen = std::collections::HashSet::new();
        let (mut file, mut inside, mut none) = (0, 0, 0);
        for t in lib.iter().filter(|t| seen.insert(crate::library::album_folder(t))).take(40) {
            let p = t.path.as_deref().unwrap();
            let t0 = std::time::Instant::now();
            let src = cover_source(p);
            match &src {
                Some(Source::File(_)) => file += 1,
                Some(Source::Embedded(_)) => inside += 1,
                None => none += 1,
            }
            let img = load_thumb(&format!("test|{}", p.display()), p);
            println!("{} - {}: {:?} -> {:?} ({:.2}s)", t.artist, t.album, src, img.map(|i| i.resolution()), t0.elapsed().as_secs_f32());
        }
        println!("picture file {file}, inside the tracks {inside}, none {none}");
        if let Ok(p) = std::env::var("DISC_HARBOR_COVER_FILE") {
            let b = embedded_picture(Path::new(&p)).unwrap_or_default();
            println!("{p}: {} bytes, starts {:02x?}, decodes: {:?}", b.len(), &b[..b.len().min(12)], image::load_from_memory(&b).map(|i| (i.width(), i.height())));
        }
    }

    #[test]
    fn the_stand_in_cover_is_square_and_solid() {
        let px = generic_rgba(32);
        assert_eq!(px.len(), 32 * 32 * 4);
        assert!(px.chunks(4).all(|p| p[3] == 255));
    }
}
