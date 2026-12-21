//! Tags in Windows Media Audio (.wma) files, which keep them in the file's
//! "ASF" header: the title and artist in one part of it, the album, track
//! and CD number ("WM/AlbumTitle", "WM/TrackNumber", "WM/PartOfSet"...) in
//! another. Disc Harbor can't play WMA, but the library clean-up reads and
//! writes these so WMA albums get sorted and tagged like the rest.

use std::io::Read;
use std::path::Path;

/// The parts of the header this needs, as they're stored on disk.
const HEADER: [u8; 16] = [0x30, 0x26, 0xB2, 0x75, 0x8E, 0x66, 0xCF, 0x11, 0xA6, 0xD9, 0x00, 0xAA, 0x00, 0x62, 0xCE, 0x6C];
const CONTENT: [u8; 16] = [0x33, 0x26, 0xB2, 0x75, 0x8E, 0x66, 0xCF, 0x11, 0xA6, 0xD9, 0x00, 0xAA, 0x00, 0x62, 0xCE, 0x6C];
const EXTENDED: [u8; 16] = [0x40, 0xA4, 0xD0, 0xD2, 0x07, 0xE3, 0xD2, 0x11, 0x97, 0xF0, 0x00, 0xA0, 0xC9, 0x5E, 0xA8, 0x50];
const FILE_PROPS: [u8; 16] = [0xA1, 0xDC, 0xAB, 0x8C, 0x47, 0xA9, 0xCF, 0x11, 0x8E, 0xE4, 0x00, 0xC0, 0x0C, 0x20, 0x53, 0x65];
const HEADER_EXT: [u8; 16] = [0xB5, 0x03, 0xBF, 0x5F, 0x2E, 0xA9, 0xCF, 0x11, 0x8E, 0xE3, 0x00, 0xC0, 0x0C, 0x20, 0x53, 0x65];
const META_LIBRARY: [u8; 16] = [0x94, 0x1C, 0x23, 0x44, 0x98, 0x94, 0xD1, 0x49, 0xA1, 0x41, 0x1D, 0x13, 0x4E, 0x45, 0x70, 0x54];
const META: [u8; 16] = [0xEA, 0xCB, 0xF8, 0xC5, 0xAF, 0x5B, 0x77, 0x48, 0x84, 0x67, 0xAA, 0x8C, 0x44, 0xFA, 0x4C, 0xCA];

/// The five texts of the content description, in their order on disk.
const CONTENT_NAMES: [&str; 5] = ["Title", "Author", "Copyright", "Description", "Rating"];

/// Every tag of one file: (name, value as text), in the file's order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tags {
    pub items: Vec<(String, String)>,
    /// How long it plays, in seconds (0 if the header doesn't say).
    pub secs: f64,
}

impl Tags {
    /// The first value of `name` (any case), if it has one.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.items.iter().find(|(n, v)| n.eq_ignore_ascii_case(name) && !v.trim().is_empty()).map(|(_, v)| v.as_str())
    }
}

/// A Windows Media file, by its name.
pub fn is_wma(p: &Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("wma"))
}

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}
fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}
fn u64_at(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(at..at + 8)?.try_into().ok()?))
}

fn utf16(b: &[u8]) -> String {
    let units: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    String::from_utf16_lossy(&units).trim_end_matches('\0').to_string()
}

fn to_utf16(s: &str) -> Vec<u8> {
    let mut out: Vec<u8> = s.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    out.extend([0, 0]);
    out
}

/// A value as text: strings as they are, numbers in digits, pictures and
/// other bytes left out (None).
fn value_text(kind: u16, data: &[u8]) -> Option<String> {
    match kind {
        0 => Some(utf16(data)),
        2 => Some((data.iter().any(|b| *b != 0)).to_string()),
        3 => u32_at(data, 0).map(|n| n.to_string()),
        4 => u64_at(data, 0).map(|n| n.to_string()),
        5 => u16_at(data, 0).map(|n| n.to_string()),
        _ => None,
    }
}

/// The header object: everything before the music.
struct Header {
    /// Its children: (id, body without the 24-byte id and size).
    children: Vec<([u8; 16], Vec<u8>)>,
    /// The two bytes after the child count, kept as they were.
    reserved: [u8; 2],
    /// How long the header is in the file.
    len: usize,
}

fn read_header(file: &mut impl Read) -> Result<Header, String> {
    let mut head = [0u8; 30];
    file.read_exact(&mut head).map_err(|_| "the file is too short to be WMA".to_string())?;
    if head[..16] != HEADER {
        return Err("it isn't a Windows Media file inside".into());
    }
    let len = u64_at(&head, 16).unwrap_or(0) as usize;
    let count = u32_at(&head, 24).unwrap_or(0) as usize;
    if !(30..=64 << 20).contains(&len) {
        return Err("its header is damaged".into());
    }
    let mut body = vec![0u8; len - 30];
    file.read_exact(&mut body).map_err(|_| "its header is cut short".to_string())?;
    let mut children = Vec::new();
    let mut at = 0;
    for _ in 0..count {
        let id: [u8; 16] = body.get(at..at + 16).and_then(|b| b.try_into().ok()).ok_or("its header is damaged")?;
        let size = u64_at(&body, at + 16).ok_or("its header is damaged")? as usize;
        if size < 24 || at + size > body.len() {
            return Err("its header is damaged".into());
        }
        children.push((id, body[at + 24..at + size].to_vec()));
        at += size;
    }
    Ok(Header { children, reserved: [head[28], head[29]], len })
}

/// The content description's five texts.
fn content_texts(body: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    let mut at = 10;
    for i in 0..5 {
        let n = u16_at(body, i * 2).unwrap_or(0) as usize;
        out.push(body.get(at..at + n).map(utf16).unwrap_or_default());
        at += n;
    }
    out
}

/// The extended content description: (name, type, value bytes).
fn extended_items(body: &[u8]) -> Vec<(String, u16, Vec<u8>)> {
    let mut out = Vec::new();
    let count = u16_at(body, 0).unwrap_or(0);
    let mut at = 2;
    for _ in 0..count {
        let Some(nl) = u16_at(body, at).map(|n| n as usize) else { break };
        let Some(name) = body.get(at + 2..at + 2 + nl).map(utf16) else { break };
        at += 2 + nl;
        let (Some(kind), Some(vl)) = (u16_at(body, at), u16_at(body, at + 2).map(|n| n as usize)) else { break };
        let Some(data) = body.get(at + 4..at + 4 + vl) else { break };
        out.push((name, kind, data.to_vec()));
        at += 4 + vl;
    }
    out
}

/// The names in the header extension's metadata lists (WMA files with large
/// pictures or many tags keep some there).
fn metadata_items(ext: &[u8]) -> Vec<(String, u16, Vec<u8>)> {
    let mut out = Vec::new();
    // 16-byte id, 2 bytes, 4-byte size, then objects.
    let mut at = 22;
    while at + 24 <= ext.len() {
        let id = &ext[at..at + 16];
        let size = u64_at(ext, at + 16).unwrap_or(0) as usize;
        if size < 24 || at + size > ext.len() {
            break;
        }
        if id == META_LIBRARY || id == META {
            let body = &ext[at + 24..at + size];
            let count = u16_at(body, 0).unwrap_or(0);
            let mut p = 2;
            for _ in 0..count {
                let (Some(nl), Some(kind), Some(dl)) = (u16_at(body, p + 4), u16_at(body, p + 6), u32_at(body, p + 8)) else { break };
                let (nl, dl) = (nl as usize, dl as usize);
                let Some(name) = body.get(p + 12..p + 12 + nl).map(utf16) else { break };
                let Some(data) = body.get(p + 12 + nl..p + 12 + nl + dl) else { break };
                // In these lists a yes/no takes two bytes, not four.
                out.push((name, if kind == 2 { 5 } else { kind }, data.to_vec()));
                p += 12 + nl + dl;
            }
        }
        at += size;
    }
    out
}

/// Read a WMA file's tags (only its header is read).
pub fn read(path: &Path) -> Result<Tags, String> {
    let file = std::fs::File::open(path).map_err(|e| format!("couldn't open it ({e})"))?;
    let header = read_header(&mut std::io::BufReader::new(file))?;
    Ok(tags_of(&header))
}

fn tags_of(header: &Header) -> Tags {
    let mut tags = Tags::default();
    for (id, body) in &header.children {
        if *id == CONTENT {
            for (name, text) in CONTENT_NAMES.iter().zip(content_texts(body)) {
                tags.items.push((name.to_string(), text));
            }
        } else if *id == EXTENDED {
            for (name, kind, data) in extended_items(body) {
                if let Some(v) = value_text(kind, &data) {
                    tags.items.push((name, v));
                }
            }
        } else if *id == HEADER_EXT {
            for (name, kind, data) in metadata_items(body) {
                if let Some(v) = value_text(kind, &data) {
                    tags.items.push((name, v));
                }
            }
        } else if *id == FILE_PROPS {
            // After the file id (16), size, date and packet count (8 each).
            let play = u64_at(body, 40).unwrap_or(0) as f64 / 1e7;
            let preroll = u64_at(body, 56).unwrap_or(0) as f64 / 1000.0;
            tags.secs = (play - preroll).max(0.0);
        }
    }
    tags
}

/// Change tags of a WMA file in place: each (name, value) is set, or
/// removed when the value is None. "Title" and "Author" (the artist) go in
/// the content description, the rest ("WM/AlbumTitle"...) as text in the
/// extended one. The music after the header is copied unchanged.
pub fn write(path: &Path, changes: &[(&str, Option<String>)]) -> Result<(), String> {
    let bytes = std::fs::read(path).map_err(|e| format!("couldn't read it ({e})"))?;
    let mut header = read_header(&mut &bytes[..])?;
    // A tag also kept in the metadata lists would be shown instead of the
    // new one by some players: leave those files alone.
    if let Some((_, ext)) = header.children.iter().find(|(id, _)| *id == HEADER_EXT) {
        let also: Vec<String> = metadata_items(ext).into_iter().map(|(n, _, _)| n).filter(|n| changes.iter().any(|(c, _)| c.eq_ignore_ascii_case(n))).collect();
        if !also.is_empty() {
            return Err(format!("its {} tag is kept in a second place Disc Harbor doesn't change", also.join(", ")));
        }
    }
    let content: Vec<_> = changes.iter().filter(|(n, _)| CONTENT_NAMES.iter().any(|c| c.eq_ignore_ascii_case(n))).collect();
    let extended: Vec<_> = changes.iter().filter(|(n, _)| !CONTENT_NAMES.iter().any(|c| c.eq_ignore_ascii_case(n))).collect();
    if !content.is_empty() {
        let at = header.children.iter().position(|(id, _)| *id == CONTENT);
        let mut texts = at.map(|i| content_texts(&header.children[i].1)).unwrap_or_else(|| vec![String::new(); 5]);
        for (name, value) in &content {
            let i = CONTENT_NAMES.iter().position(|c| c.eq_ignore_ascii_case(name)).unwrap_or(0);
            texts[i] = value.clone().unwrap_or_default();
        }
        let enc: Vec<Vec<u8>> = texts.iter().map(|t| if t.is_empty() { Vec::new() } else { to_utf16(t) }).collect();
        let mut body = Vec::new();
        for e in &enc {
            body.extend((e.len() as u16).to_le_bytes());
        }
        for e in &enc {
            body.extend(e);
        }
        match at {
            Some(i) => header.children[i].1 = body,
            None => header.children.push((CONTENT, body)),
        }
    }
    if !extended.is_empty() {
        let at = header.children.iter().position(|(id, _)| *id == EXTENDED);
        let mut items = at.map(|i| extended_items(&header.children[i].1)).unwrap_or_default();
        for (name, value) in &extended {
            // Where the old one was, so the order stays the same.
            let place = items.iter().position(|(n, _, _)| n.eq_ignore_ascii_case(name));
            items.retain(|(n, _, _)| !n.eq_ignore_ascii_case(name));
            if let Some(v) = value.as_ref().filter(|v| !v.is_empty()) {
                let item = (name.to_string(), 0u16, to_utf16(v));
                match place {
                    Some(p) if p <= items.len() => items.insert(p, item),
                    _ => items.push(item),
                }
            }
        }
        let mut body = (items.len() as u16).to_le_bytes().to_vec();
        for (name, kind, data) in &items {
            let n = to_utf16(name);
            body.extend((n.len() as u16).to_le_bytes());
            body.extend(&n);
            body.extend(kind.to_le_bytes());
            body.extend((data.len() as u16).to_le_bytes());
            body.extend(data);
        }
        match at {
            Some(i) => header.children[i].1 = body,
            None => header.children.push((EXTENDED, body)),
        }
    }
    let mut kids = Vec::new();
    for (id, body) in &header.children {
        kids.extend(id);
        kids.extend(((body.len() + 24) as u64).to_le_bytes());
        kids.extend(body);
    }
    let new_len = 30 + kids.len();
    // The file's size, as the file properties give it, changes by as much.
    let grow = new_len as i64 - header.len as i64;
    if let Some(at) = find_child(&kids, FILE_PROPS) {
        let p = at + 24 + 16;
        if let Some(old) = u64_at(&kids, p).filter(|n| *n > 0) {
            kids[p..p + 8].copy_from_slice(&((old as i64 + grow).max(0) as u64).to_le_bytes());
        }
    }
    let mut out = Vec::with_capacity(bytes.len() + 512);
    out.extend(HEADER);
    out.extend((new_len as u64).to_le_bytes());
    out.extend((header.children.len() as u32).to_le_bytes());
    out.extend(header.reserved);
    out.extend(kids);
    out.extend(&bytes[header.len..]);
    std::fs::write(path, out).map_err(|e| format!("couldn't write it ({e})"))
}

/// Where the child `id` starts in serialised children.
fn find_child(kids: &[u8], id: [u8; 16]) -> Option<usize> {
    let mut at = 0;
    while at + 24 <= kids.len() {
        if kids[at..at + 16] == id {
            return Some(at);
        }
        at += u64_at(kids, at + 16)? as usize;
    }
    None
}

/// The first number in a track or CD number ("3", "3/12", "03").
pub fn number(s: Option<&str>) -> u32 {
    s.map(|s| s.trim().chars().take_while(|c| c.is_ascii_digit()).collect::<String>()).and_then(|d| d.parse().ok()).unwrap_or(0)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A tiny WMA-shaped file: a header with file properties, a content
    /// description and an extended one, then some "music" bytes.
    pub(crate) fn sample(title: &str, artist: &str, album: &str, track: u32) -> Vec<u8> {
        let mut props = vec![0u8; 80];
        props[40..48].copy_from_slice(&(1_800_000_000u64 + 30_000_000).to_le_bytes()); // 3 min + 3 s preroll
        props[56..64].copy_from_slice(&3000u64.to_le_bytes());
        let mut header = Header { children: vec![(FILE_PROPS, props)], reserved: [1, 2], len: 0 };
        let mut content = Vec::new();
        let (t, a) = (to_utf16(title), to_utf16(artist));
        for n in [t.len(), a.len(), 0, 0, 0] {
            content.extend((n as u16).to_le_bytes());
        }
        content.extend(&t);
        content.extend(&a);
        header.children.push((CONTENT, content));
        let mut ext = 2u16.to_le_bytes().to_vec();
        for (name, kind, data) in [("WM/AlbumTitle", 0u16, to_utf16(album)), ("WM/TrackNumber", 3, track.to_le_bytes().to_vec())] {
            let n = to_utf16(name);
            ext.extend((n.len() as u16).to_le_bytes());
            ext.extend(&n);
            ext.extend(kind.to_le_bytes());
            ext.extend((data.len() as u16).to_le_bytes());
            ext.extend(data);
        }
        header.children.push((EXTENDED, ext));
        let mut kids = Vec::new();
        for (id, body) in &header.children {
            kids.extend(id);
            kids.extend(((body.len() + 24) as u64).to_le_bytes());
            kids.extend(body);
        }
        let mut out = HEADER.to_vec();
        out.extend(((30 + kids.len()) as u64).to_le_bytes());
        out.extend((header.children.len() as u32).to_le_bytes());
        out.extend([1, 2]);
        out.extend(kids);
        out.extend(b"MUSIC-DATA-UNCHANGED");
        out
    }

    #[test]
    fn reads_and_writes_wma_tags_keeping_the_music() {
        let dir = std::env::temp_dir().join(format!("dh-asf-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("01 Loneliness.wma");
        std::fs::write(&p, sample("Loneliness", "Tomcraft", "Extreme Euphoria CD1", 1)).unwrap();
        let t = read(&p).unwrap();
        assert_eq!(t.get("title"), Some("Loneliness"));
        assert_eq!(t.get("Author"), Some("Tomcraft"));
        assert_eq!(t.get("WM/AlbumTitle"), Some("Extreme Euphoria CD1"));
        assert_eq!(number(t.get("WM/TrackNumber")), 1);
        assert!((t.secs - 180.0).abs() < 0.01, "{}", t.secs);
        write(&p, &[("WM/AlbumTitle", Some("Extreme Euphoria".into())), ("WM/PartOfSet", Some("1".into())), ("Author", Some("Tomcraft & Co".into()))]).unwrap();
        let t = read(&p).unwrap();
        assert_eq!(t.get("WM/AlbumTitle"), Some("Extreme Euphoria"));
        assert_eq!(t.get("WM/PartOfSet"), Some("1"));
        assert_eq!(t.get("Author"), Some("Tomcraft & Co"));
        assert_eq!(t.get("Title"), Some("Loneliness"));
        assert_eq!(number(t.get("WM/TrackNumber")), 1);
        assert!(std::fs::read(&p).unwrap().ends_with(b"MUSIC-DATA-UNCHANGED"));
        write(&p, &[("WM/PartOfSet", None)]).unwrap();
        assert_eq!(read(&p).unwrap().get("WM/PartOfSet"), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Lists the tags of the WMA files in DISC_HARBOR_WMA (a folder; only reads).
    #[test]
    #[ignore]
    fn tags_of_my_wma_files() {
        let dir = std::env::var("DISC_HARBOR_WMA").unwrap_or_default();
        let mut files: Vec<_> = std::fs::read_dir(&dir).map(|r| r.flatten().map(|e| e.path()).filter(|p| is_wma(p)).collect()).unwrap_or_default();
        files.sort();
        for p in files.iter().filter(|p| std::env::var("DISC_HARBOR_SHOW").map_or(true, |s| p.to_string_lossy().contains(&s))).take(40) {
            match read(p) {
                Ok(t) => println!("{}: {:.0}s {:?}", p.display(), t.secs, t.items),
                Err(e) => println!("{}: {e}", p.display()),
            }
        }
    }
}
