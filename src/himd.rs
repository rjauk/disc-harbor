//! Reading Hi-MD discs.
//!
//! When a Hi-MD Walkman has a Hi-MD-formatted disc in it, it shows up on the
//! computer as a drive. The music lives in a hidden HMDHIFI folder: a track
//! index (TRKIDXnn.HMA) with the titles, artists, albums, formats and lengths,
//! and one big audio file (ATDATAnn.HMA).
//!
//! This module reads the track index, to show what's on the disc; adding
//! tracks is in himd_write. The layout follows the public documentation of
//! the format in the open-source linux-minidisc project (libhimd).

use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::time::Duration;

/// Size of a valid track index file.
const INDEX_SIZE: usize = 0x50000;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Codec {
    Atrac3,
    Atrac3Plus,
    Pcm,
    Mp3,
    Other(u8),
}

#[derive(Clone, Debug)]
pub struct HimdTrack {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub codec: Codec,
    pub kbps: u32,
    pub secs: f64,
    /// Recording date, as YYYY-MM-DD, when the disc has one.
    pub date: Option<String>,
    /// Encrypted with Sony's copy protection (everything except MP3).
    pub protected: bool,
    /// Its place in the disc's play order (what the Hi-MD writer is told).
    pub pos: usize,
}

/// A group of tracks: first and last track (indexes into the track list
/// shown, inclusive) and its name.
#[derive(Clone, Debug, PartialEq)]
pub struct HimdGroup {
    pub title: String,
    pub first: usize,
    pub last: usize,
}

impl HimdTrack {
    /// The format as the recorder names it.
    pub fn format(&self) -> String {
        match self.codec {
            Codec::Pcm => "PCM".into(),
            Codec::Mp3 => format!("MP3 {}k", self.kbps),
            Codec::Atrac3Plus => match self.kbps {
                255..=257 => "Hi-SP".into(),
                63..=65 => "Hi-LP".into(),
                k => format!("ATRAC3plus {k}k"),
            },
            Codec::Atrac3 => match self.kbps {
                131..=133 => "LP2".into(),
                65..=67 => "LP4".into(),
                k => format!("ATRAC3 {k}k"),
            },
            Codec::Other(id) => format!("format {id}"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DiscKind {
    /// A 1 GB Hi-MD disc (always used in Hi-MD mode).
    HiMd1Gb,
    /// A standard MiniDisc that has been formatted as Hi-MD.
    StandardAsHiMd,
    Unknown,
}

#[derive(Clone, Debug)]
pub struct HimdDisc {
    /// The drive the disc shows up as (e.g. E:\).
    pub root: PathBuf,
    /// The disc's own title (empty if it has none).
    pub title: String,
    pub tracks: Vec<HimdTrack>,
    /// The disc's groups, in track order.
    pub groups: Vec<HimdGroup>,
    /// Free space on the disc, when the system can tell.
    pub free_bytes: Option<u64>,
    /// The disc's whole capacity, when the system can tell.
    pub total_bytes: Option<u64>,
    /// The recorder's model, when it can be recognised from its USB id.
    pub device: Option<String>,
}

/// USB ids of recorders in Hi-MD mode (from the himd-js project's list).
pub const HIMD_IDS: &[(u16, u16, &str)] = &[
    (0x054c, 0x017f, "Sony MZ-NH1"),
    (0x054c, 0x0181, "Sony MZ-NH3D"),
    (0x054c, 0x0183, "Sony MZ-NH900"),
    (0x054c, 0x0185, "Sony MZ-NH700"),
    (0x054c, 0x0187, "Sony MZ-NH600"),
    (0x054c, 0x018b, "Sony LAM"),
    (0x054c, 0x01ea, "Sony MZ-DH10P"),
    (0x054c, 0x021a, "Sony MZ-RH10"),
    (0x054c, 0x021c, "Sony MZ-RH910"),
    (0x054c, 0x022d, "Sony CMT-AH10"),
    (0x054c, 0x023d, "Sony DS-HMD1"),
    (0x054c, 0x0287, "Sony MZ-RH1"),
    (0x0411, 0x007f, "Buffalo MD-HUSB"),
];

/// The model of a plugged-in recorder in Hi-MD mode, if one is recognised.
pub fn device_name() -> Option<String> {
    crate::usbdriver::list_usb().into_iter().find_map(|e| {
        let (v, p) = (e.vid?, e.pid?);
        HIMD_IDS.iter().find(|(a, b, _)| *a == v && *b == p).map(|x| x.2.to_string())
    })
}

impl HimdDisc {
    pub fn drive_name(&self) -> String {
        let s = self.root.display().to_string();
        let s = s.trim_end_matches(['\\', '/']);
        if s.is_empty() { "/".into() } else { s.to_string() }
    }
    /// "Sony MZ-NH700 - Hi-MD mode, drive E:" or "Hi-MD recorder - drive E:".
    pub fn status_name(&self) -> String {
        match &self.device {
            Some(d) => format!("{d} - Hi-MD mode, drive {}", self.drive_name()),
            None => format!("Hi-MD recorder - drive {}", self.drive_name()),
        }
    }
    /// What kind of disc this is, judged by its size: a 1 GB Hi-MD disc, or a
    /// standard 60/74/80-minute MiniDisc that was formatted as Hi-MD (which
    /// gives roughly 180-305 MB).
    pub fn disc_kind(&self) -> DiscKind {
        match self.total_bytes {
            Some(t) if t >= 600_000_000 => DiscKind::HiMd1Gb,
            Some(t) if t >= 100_000_000 => DiscKind::StandardAsHiMd,
            _ => DiscKind::Unknown,
        }
    }
    pub fn total_secs(&self) -> f64 {
        self.tracks.iter().map(|t| t.secs).sum()
    }
    /// The group a track (index into the list shown) is in.
    pub fn group_of(&self, i: usize) -> Option<&HimdGroup> {
        self.groups.iter().find(|g| (g.first..=g.last).contains(&i))
    }
}

fn be16(b: &[u8], at: usize) -> u16 {
    u16::from_be_bytes([b[at], b[at + 1]])
}
fn be32(b: &[u8], at: usize) -> u32 {
    u32::from_be_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

/// The HMDHIFI folder on a drive, if it has one.
fn hifi_dir(root: &Path) -> Option<PathBuf> {
    ["HMDHIFI", "hmdhifi"].iter().map(|n| root.join(n)).find(|p| p.is_dir())
}

#[cfg(target_os = "windows")]
fn candidates() -> Vec<PathBuf> {
    use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};
    const DRIVE_REMOVABLE: u32 = 2;
    let mask = unsafe { GetLogicalDrives() };
    (2..26u32) // C: onwards; A: and B: are floppy drives
        .filter(|i| mask & (1 << i) != 0)
        .filter_map(|i| {
            let root = format!("{}:\\", (b'A' + i as u8) as char);
            let wide: Vec<u16> = root.encode_utf16().chain(Some(0)).collect();
            // Hi-MD Walkmans show up as removable drives; skipping network
            // and other drives keeps this quick.
            (unsafe { GetDriveTypeW(wide.as_ptr()) } == DRIVE_REMOVABLE).then(|| PathBuf::from(root))
        })
        .collect()
}

#[cfg(not(target_os = "windows"))]
fn candidates() -> Vec<PathBuf> {
    let mut out = Vec::new();
    let list = |dir: &Path, out: &mut Vec<PathBuf>| {
        if let Ok(rd) = std::fs::read_dir(dir) {
            out.extend(rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()));
        }
    };
    if cfg!(target_os = "macos") {
        list(Path::new("/Volumes"), &mut out);
    } else {
        for base in ["/media", "/run/media"] {
            let mut users = Vec::new();
            list(Path::new(base), &mut users);
            for u in &users {
                list(u, &mut out);
            }
            out.extend(users);
        }
        list(Path::new("/mnt"), &mut out);
    }
    out
}

/// The track index file: TRKIDXnn.HMA, where nn matches the ATDATAnn.HMA file.
fn index_file(dir: &Path) -> Result<PathBuf, String> {
    let names: Vec<String> = std::fs::read_dir(dir)
        .map_err(|e| format!("Couldn't open the Hi-MD folder: {e}"))?
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    let num = |prefix: &str, name: &str| -> Option<u8> {
        let l = name.to_ascii_lowercase();
        let rest = l.strip_prefix(prefix)?.strip_suffix(".hma")?;
        (rest.len() == 2).then(|| u8::from_str_radix(rest, 16).ok()).flatten()
    };
    let data = names.iter().filter_map(|n| num("atdata", n)).max();
    let pick = names
        .iter()
        .filter_map(|n| num("trkidx", n).map(|k| (k, n)))
        .filter(|(k, _)| data.map(|d| d == *k).unwrap_or(true))
        .max_by_key(|(k, _)| *k)
        .map(|(_, n)| dir.join(n));
    pick.ok_or_else(|| "This Hi-MD disc has no track list (it may be empty or not set up yet)".into())
}

/// Read the list of tracks on the Hi-MD disc in this drive.
pub fn open(root: &Path) -> Result<HimdDisc, String> {
    let dir = hifi_dir(root).ok_or("No Hi-MD disc in this drive")?;
    let file = index_file(&dir)?;
    let data = std::fs::read(&file).map_err(|e| format!("Couldn't read the Hi-MD track list: {e}"))?;
    let tracks = parse_index(&data)?;
    let groups = parse_groups(&data, &tracks);
    let title = string(&data, be16(&data, 0x2104));
    let space = crate::himd_write::disk_space(root);
    Ok(HimdDisc {
        root: root.to_path_buf(),
        title,
        tracks,
        groups,
        free_bytes: space.map(|s| s.0),
        total_bytes: space.map(|s| s.1),
        device: device_name(),
    })
}

/// The track list, in play order, from the contents of a track index file.
pub fn parse_index(tif: &[u8]) -> Result<Vec<HimdTrack>, String> {
    if tif.len() != INDEX_SIZE || &tif[0..4] != b"TIF " {
        return Err("The Hi-MD track list isn't in the expected format".into());
    }
    let count = (be16(tif, 0x100) as usize).min(2047);
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let slot = be16(tif, 0x102 + 2 * i) as usize;
        if slot == 0 || slot > 2047 {
            continue;
        }
        let t = &tif[0x8000 + 0x50 * slot..0x8000 + 0x50 * (slot + 1)];
        if be16(t, 36) == 0 {
            continue; // no audio: an empty slot
        }
        let ekb = be32(t, 4);
        let codec_id = t[32];
        let ci = [t[33], t[34], t[35], t[44], t[45]];
        let codec = match codec_id {
            0x00 => Codec::Atrac3,
            0x01 if ci[0] & 3 == 3 => Codec::Mp3,
            0x01 => Codec::Atrac3Plus,
            0x80 => Codec::Pcm,
            id => Codec::Other(id),
        };
        out.push(HimdTrack {
            title: string(tif, be16(t, 8)),
            artist: string(tif, be16(t, 10)),
            album: string(tif, be16(t, 12)),
            codec,
            kbps: kbps(codec, &ci),
            secs: be16(t, 40) as f64,
            date: dos_date(be16(t, 0)),
            protected: codec != Codec::Mp3 && ekb != 0,
            pos: i,
        });
    }
    Ok(out)
}

/// The groups, from the track index: entries of 8 bytes from 0x2100 (the
/// first is the disc's own title), holding the first and last track
/// (1-based, in play order) and the name. The list ends at an empty entry.
pub fn parse_groups(tif: &[u8], tracks: &[HimdTrack]) -> Vec<HimdGroup> {
    let shown = |pos: usize| tracks.iter().position(|t| t.pos == pos);
    let mut out: Vec<HimdGroup> = Vec::new();
    for g in 1..256 {
        let at = 0x2100 + 8 * g;
        let (s, e, name) = (be16(tif, at) as usize, be16(tif, at + 2) as usize, be16(tif, at + 4));
        if s == 0 && e == 0 && name == 0 {
            break;
        }
        if s == 0 || e < s {
            continue;
        }
        // The tracks shown that fall in it (all of them, normally).
        let inside: Vec<usize> = (s - 1..e).filter_map(shown).collect();
        let (Some(&first), Some(&last)) = (inside.first(), inside.last()) else { continue };
        if out.last().is_some_and(|p| p.last >= first) {
            continue; // overlaps the one before: not a group the recorder would make
        }
        out.push(HimdGroup { title: string(tif, name), first, last });
    }
    out
}

fn kbps(codec: Codec, ci: &[u8; 5]) -> u32 {
    const RATES: [u32; 8] = [32000, 44100, 48000, 88200, 96000, 0, 0, 0];
    let atrac = |frame_bytes: u32, samples: u32| {
        let rate = RATES[(ci[1] >> 5) as usize];
        if samples == 0 { 0 } else { ((frame_bytes as u64 * rate as u64) / (125 * samples as u64)) as u32 }
    };
    match codec {
        Codec::Atrac3 => atrac(ci[2] as u32 * 8, 1024),
        Codec::Atrac3Plus => atrac(((((ci[1] as u32) << 8) | ci[2] as u32) & 0x3ff) * 8 + 8, 2048),
        Codec::Pcm => 1411,
        Codec::Mp3 => {
            const V1L3: [u32; 16] = [0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 0];
            const V1L2: [u32; 16] = [0, 32, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384, 0];
            const V1L1: [u32; 16] = [0, 32, 64, 96, 128, 160, 192, 224, 256, 288, 320, 352, 384, 416, 448, 0];
            const V2L1: [u32; 16] = [0, 32, 48, 56, 64, 80, 96, 112, 128, 144, 160, 176, 192, 224, 256, 0];
            const V2L23: [u32; 16] = [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160, 0];
            let h = ci[3];
            let layer = (h & 0x30) >> 4; // 3 = layer I, 2 = II, 1 = III
            if h & 0xC0 == 0x40 || layer == 0 {
                return 0;
            }
            let mpeg1 = h & 0x40 != 0;
            let table = match (mpeg1, layer) {
                (true, 3) => &V1L1,
                (true, 2) => &V1L2,
                (true, _) => &V1L3,
                (false, 3) => &V2L1,
                (false, _) => &V2L23,
            };
            table[(h & 0xF) as usize]
        }
        Codec::Other(_) => 0,
    }
}

/// A date in the MS-DOS format the disc uses.
fn dos_date(d: u16) -> Option<String> {
    let (day, month, year) = (d & 0x1F, (d >> 5) & 0xF, 1980 + (d >> 9));
    (day >= 1 && (1..=12).contains(&month)).then(|| format!("{year}-{month:02}-{day:02}"))
}

/// A title, artist or album name from the string table.
/// Strings are chains of 14-byte pieces; the first byte gives the encoding.
pub(crate) fn string(tif: &[u8], idx: u16) -> String {
    let chunk = |i: usize| &tif[0x40000 + 0x10 * i..0x40000 + 0x10 * (i + 1)];
    let mut idx = idx as usize & 0xFFF;
    if idx == 0 || chunk(idx)[14] >> 4 < 8 {
        return String::new();
    }
    let mut raw = Vec::new();
    for n in 0..4096 {
        let c = chunk(idx);
        if n > 0 && c[14] >> 4 != 1 {
            break; // the chain is broken; keep what we have
        }
        raw.extend_from_slice(&c[..14]);
        idx = (be16(c, 14) & 0xFFF) as usize;
        if idx == 0 {
            break;
        }
    }
    let Some((&enc, body)) = raw.split_first() else { return String::new() };
    let text = match enc {
        0x84 => {
            let units: Vec<u16> = body.chunks_exact(2).map(|p| u16::from_be_bytes([p[0], p[1]])).collect();
            String::from_utf16_lossy(&units)
        }
        // Latin-1 (5), and the plain-ASCII part of Shift-JIS (0x90).
        0x90 => body.iter().map(|&b| if b < 0x80 { b as char } else { '?' }).collect(),
        _ => body.iter().map(|&b| b as char).collect(),
    };
    text.trim_end_matches('\0').trim().to_string()
}

/// Watch for Hi-MD discs being plugged in or changed, every few seconds.
/// Sends the disc found (or None when it goes away).
/// Every Hi-MD drive plugged in, each read (or why it couldn't be). A new
/// list is sent whenever a drive comes, goes or its track list changes.
pub type HimdScan = Vec<Result<HimdDisc, (PathBuf, String)>>;

///
/// It keeps its hands off the discs: every few seconds it only checks which
/// drives there are (which doesn't touch them). A drive is looked inside when
/// it first appears (and for a minute after, while a recorder finishes
/// mounting), and a Hi-MD disc's track list is read once, or again after a
/// read failed. Reading a disc every few seconds would keep a Hi-MD
/// recorder spinning it the whole time it's plugged in. Changes Disc Harbor
/// makes itself are re-read by the app straight after.
pub fn watch(ctx: eframe::egui::Context) -> Receiver<HimdScan> {
    let (tx, rx) = channel();
    std::thread::Builder::new()
        .name("himd-watch".into())
        .spawn(move || {
            let mut seen = std::collections::HashMap::new();
            let mut last: Option<Vec<PathBuf>> = None;
            let mut failed: Vec<PathBuf> = Vec::new();
            loop {
                let drives = candidates();
                let now = settle(&mut seen, &drives, std::time::Instant::now(), |r| hifi_dir(r).is_some());
                if last.as_ref() != Some(&now) || !failed.is_empty() {
                    let list: HimdScan = now.iter().map(|root| open(root).map_err(|e| (root.clone(), e))).collect();
                    failed = list.iter().filter_map(|r| r.as_ref().err().map(|(root, _)| root.clone())).collect();
                    let changed = last.as_ref() != Some(&now);
                    last = Some(now);
                    // A failed read is retried quietly; only news is sent.
                    if changed || failed.is_empty() {
                        if tx.send(list).is_err() {
                            return;
                        }
                        ctx.request_repaint();
                    }
                }
                std::thread::sleep(Duration::from_secs(3));
            }
        })
        .ok();
    rx
}

/// What the watcher knows about a drive: whether it holds a Hi-MD disc, and
/// when it was first seen.
struct Seen {
    himd: bool,
    since: std::time::Instant,
}

/// How long a new drive that isn't (yet) a Hi-MD disc keeps being looked at:
/// a recorder can take a while to show its files after its drive appears.
const SETTLING: Duration = Duration::from_secs(60);

/// Update what's known about the drives present now, looking inside a drive
/// (`is_himd`) only while it's new; gives the Hi-MD drives, sorted.
fn settle(seen: &mut std::collections::HashMap<PathBuf, Seen>, drives: &[PathBuf], now: std::time::Instant, is_himd: impl Fn(&Path) -> bool) -> Vec<PathBuf> {
    seen.retain(|r, _| drives.contains(r));
    for r in drives {
        let s = seen.entry(r.clone()).or_insert(Seen { himd: false, since: now });
        if !s.himd && now.duration_since(s.since) <= SETTLING {
            s.himd = is_himd(r);
        }
    }
    let mut out: Vec<PathBuf> = seen.iter().filter(|(_, s)| s.himd).map(|(r, _)| r.clone()).collect();
    out.sort();
    out
}

/// Show a drive in the system's file browser.
pub fn open_in_file_browser(p: &Path) {
    let prog = if cfg!(target_os = "windows") {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let _ = std::process::Command::new(prog).arg(p).spawn();
}

/// A made-up Hi-MD disc for the preview picture.
pub fn sample_disc() -> HimdDisc {
    let t = |title: &str, artist: &str, album: &str, codec, kbps, secs: f64| HimdTrack {
        title: title.into(),
        artist: artist.into(),
        album: album.into(),
        codec,
        kbps,
        secs,
        date: Some("2026-11-28".into()),
        protected: codec != Codec::Mp3,
        pos: 0,
    };
    HimdDisc {
        root: PathBuf::from(if cfg!(target_os = "windows") { "E:\\" } else { "/Volumes/HI-MD" }),
        title: "Road Trip Mix".into(),
        tracks: vec![
            t("Harbour Lights", "Mira Okafor", "Tidelines", Codec::Atrac3Plus, 256, 241.0),
            t("Salt Road", "Mira Okafor", "Tidelines", Codec::Atrac3Plus, 256, 198.0),
            t("Paper Moons", "The Lantern Club", "Night Market", Codec::Atrac3Plus, 64, 225.0),
            t("Signal Fires", "The Lantern Club", "Night Market", Codec::Mp3, 192, 263.0),
            t("Live at the Pier", "", "", Codec::Pcm, 1411, 412.0),
        ]
        .into_iter()
        .enumerate()
        .map(|(i, t)| HimdTrack { pos: i, ..t })
        .collect(),
        groups: vec![HimdGroup { title: "Tidelines".into(), first: 0, last: 1 }, HimdGroup { title: "Night Market".into(), first: 2, last: 3 }],
        free_bytes: Some(212_000_000),
        total_bytes: Some(291_000_000),
        device: Some("Sony MZ-NH700".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put16(b: &mut [u8], at: usize, v: u16) {
        b[at..at + 2].copy_from_slice(&v.to_be_bytes());
    }

    /// Store a string as a chain of 14-byte pieces starting at `first`.
    fn put_string(b: &mut [u8], first: usize, kind: u8, enc: u8, s: &[u8]) {
        let mut raw = vec![enc];
        raw.extend_from_slice(s);
        let pieces: Vec<&[u8]> = raw.chunks(14).collect();
        for (n, p) in pieces.iter().enumerate() {
            let at = 0x40000 + 0x10 * (first + n);
            b[at..at + p.len()].copy_from_slice(p);
            let next = if n + 1 < pieces.len() { (first + n + 1) as u16 } else { 0 };
            let ty = if n == 0 { kind } else { 1 };
            put16(b, at + 14, ((ty as u16) << 12) | next);
        }
    }

    #[test]
    fn reads_a_track_list() {
        let mut b = vec![0u8; INDEX_SIZE];
        b[0..4].copy_from_slice(b"TIF ");
        put16(&mut b, 0x100, 2); // two tracks, in slots 5 and 3
        put16(&mut b, 0x102, 5);
        put16(&mut b, 0x104, 3);
        put_string(&mut b, 10, 8, 5, b"A rather long song title");
        put_string(&mut b, 20, 9, 5, b"Artist");
        let units: Vec<u8> = "Caf\u{e9}".encode_utf16().flat_map(|u| u.to_be_bytes()).collect();
        put_string(&mut b, 30, 8, 0x84, &units);

        let t = 0x8000 + 0x50 * 5;
        put16(&mut b, t, (46 << 9) | (11 << 5) | 28); // 2026-11-28
        b[t + 4..t + 8].copy_from_slice(&0x10012u32.to_be_bytes());
        put16(&mut b, t + 8, 10);
        put16(&mut b, t + 10, 20);
        b[t + 32] = 0x01; // ATRAC3plus at 44.1 kHz, 1488-byte frames = 256 kbps
        b[t + 33] = 0x00;
        b[t + 34] = 1 << 5;
        b[t + 35] = 0xB9;
        put16(&mut b, t + 36, 1);
        put16(&mut b, t + 40, 241);

        let t = 0x8000 + 0x50 * 3;
        put16(&mut b, t + 8, 30);
        b[t + 32] = 0x01; // MP3, MPEG-1 layer III, 192 kbps
        b[t + 33] = 0x03;
        b[t + 44] = 0xC0 | 0x10 | 0x0B;
        put16(&mut b, t + 36, 2);
        put16(&mut b, t + 40, 100);

        let list = parse_index(&b).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].title, "A rather long song title");
        assert_eq!(list[0].artist, "Artist");
        assert_eq!(list[0].codec, Codec::Atrac3Plus);
        assert_eq!(list[0].format(), "Hi-SP");
        assert_eq!(list[0].date.as_deref(), Some("2026-11-28"));
        assert!(list[0].protected);
        assert_eq!(list[1].title, "Caf\u{e9}");
        assert_eq!(list[1].format(), "MP3 192k");
        assert!(!list[1].protected);
        assert_eq!(list[1].secs, 100.0);
    }

    #[test]
    fn reads_the_groups() {
        let mut b = vec![0u8; INDEX_SIZE];
        b[0..4].copy_from_slice(b"TIF ");
        put16(&mut b, 0x100, 4);
        for (i, slot) in [1u16, 2, 3, 4].iter().enumerate() {
            put16(&mut b, 0x102 + 2 * i, *slot);
            put16(&mut b, 0x8000 + 0x50 * *slot as usize + 36, *slot);
        }
        put_string(&mut b, 40, 12, 5, b"Side A");
        put16(&mut b, 0x2108, 1); // group 1: tracks 1-2
        put16(&mut b, 0x210a, 2);
        put16(&mut b, 0x210c, 40);
        put16(&mut b, 0x2110, 4); // group 2: track 4, no name
        put16(&mut b, 0x2112, 4);
        let tracks = parse_index(&b).unwrap();
        let groups = parse_groups(&b, &tracks);
        assert_eq!(groups, vec![HimdGroup { title: "Side A".into(), first: 0, last: 1 }, HimdGroup { title: String::new(), first: 3, last: 3 }]);
    }

    #[test]
    fn rejects_other_files() {
        assert!(parse_index(b"not a track list").is_err());
    }

    #[test]
    fn looking_for_drives_works() {
        let _ = candidates();
    }

    /// Drives are looked inside only while new, so a plugged-in Hi-MD
    /// recorder is left alone (and can spin its disc down).
    #[test]
    fn leaves_known_drives_alone() {
        let looks = std::cell::Cell::new(0);
        let mut seen = std::collections::HashMap::new();
        let (e, f) = (PathBuf::from("E:\\"), PathBuf::from("F:\\"));
        let t0 = std::time::Instant::now();
        let is_himd = |r: &Path| {
            looks.set(looks.get() + 1);
            r == Path::new("F:\\")
        };
        assert_eq!(settle(&mut seen, &[e.clone(), f.clone()], t0, is_himd), vec![f.clone()]);
        assert_eq!(looks.get(), 2);
        // The Hi-MD drive isn't looked at again; the other only while it's new.
        settle(&mut seen, &[e.clone(), f.clone()], t0 + Duration::from_secs(3), is_himd);
        assert_eq!(looks.get(), 3);
        settle(&mut seen, &[e.clone(), f.clone()], t0 + Duration::from_secs(120), is_himd);
        assert_eq!(looks.get(), 3, "no more looking after a minute");
        // Unplugged: forgotten. Plugged in again: looked at once more.
        assert!(settle(&mut seen, &[e.clone()], t0 + Duration::from_secs(130), is_himd).is_empty());
        assert_eq!(settle(&mut seen, &[e, f.clone()], t0 + Duration::from_secs(133), is_himd), vec![f]);
        assert_eq!(looks.get(), 4);
    }
}
