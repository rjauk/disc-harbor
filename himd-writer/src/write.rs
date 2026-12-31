//! Writing tracks to a Hi-MD disc (recorder in Hi-MD mode, mounted as a drive).
//!
//! Ported from the open-source himd-js library by asivery (GPL-2.0-only),
//! the library behind Web MiniDisc Pro. It builds on the linux-minidisc
//! project's documentation of the Hi-MD format.
//!
//! Steps for each batch:
//! 1. A handshake with the recorder (Sony's disc commands, sent through
//!    Windows' SCSI pass-through) gives a session key.
//! 2. Each track's audio is encrypted with a fresh key and appended to the
//!    disc's audio file (ATDATAnn.HMA); its entry goes into the track list
//!    (TRKIDXnn.HMA) and its signature into the MAC list (MCLISTnn.HMA).
//! 3. The files move to the next "generation" and the new integrity value
//!    is signed and sent to the recorder.

use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use crate::crypto;
use crate::mp3;
use crate::scsi::{Drive, ScsiError};

const BLOCK_SIZE: usize = 0x4000;
const AUDIO_SIZE: usize = 0x3fc0;
const INDEX_SIZE: usize = 0x50000;
const MACS_SIZE: usize = 32000;

/// `progress(FINISHING, 0.0)`: every track has been written and the disc is
/// being finished (track list saved, the recorder saving to the disc, signing).
pub const FINISHING: usize = usize::MAX;

/// What a cancelled track reports (Disc Harbor checks for these words).
pub const CANCELLED: &str = "Cancelled";

/// The audio formats a track can be in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    /// 16-bit big-endian stereo at 44.1 kHz.
    Pcm,
    /// ATRAC3plus frames.
    Atrac3plus,
    /// ATRAC3 frames (LP2: 384-byte frames, LP4: 192-byte frames).
    Atrac3,
    /// An MP3 file, put on the disc as it is (see mp3.rs).
    Mp3,
}

/// A track ready to go onto the disc: audio already in the disc's format.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Prepared {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub format: Format,
    /// Bytes per audio frame.
    pub frame_size: usize,
    /// The raw frames, in a temporary file.
    pub data_file: PathBuf,
}

impl Prepared {
    /// The codec id and codec bytes for the track list, as himd-js writes them.
    fn codec(&self) -> (u8, [u8; 5]) {
        match self.format {
            Format::Pcm => (0x80, [6, 40, 7, 0, 0]),
            Format::Atrac3plus => (1, [0, 0x20 | 0x08, (self.frame_size / 8 - 1) as u8, 0, 0]),
            Format::Atrac3 => (0, [if self.frame_size == 192 { 2 } else { 0 }, 0x20, (self.frame_size / 8) as u8, 0, 0]),
            // Worked out from the file's frames when it's written.
            Format::Mp3 => (1, [3, 0, 0x80, 0, 0]),
        }
    }
}

/// Seconds since 1970.
fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// A title, artist or album name from the track list's string table:
/// chains of 14-byte pieces, the first byte giving the encoding.
fn string(tif: &[u8], idx: u16) -> String {
    let chunk = |i: usize| &tif[0x40000 + 0x10 * i..0x40000 + 0x10 * (i + 1)];
    let mut idx = idx as usize & 0xFFF;
    if idx == 0 || chunk(idx)[14] >> 4 < 8 {
        return String::new();
    }
    let mut raw = Vec::new();
    for n in 0..4096 {
        let c = chunk(idx);
        if n > 0 && c[14] >> 4 != 1 {
            break;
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
        0x90 => body.iter().map(|&b| if b < 0x80 { b as char } else { '?' }).collect(),
        _ => body.iter().map(|&b| b as char).collect(),
    };
    text.trim_end_matches('\0').trim().to_string()
}

fn be16(b: &[u8], at: usize) -> u16 {
    u16::from_be_bytes([b[at], b[at + 1]])
}
fn set16(b: &mut [u8], at: usize, v: u16) {
    b[at..at + 2].copy_from_slice(&v.to_be_bytes());
}
fn be32(b: &[u8], at: usize) -> u32 {
    u32::from_be_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

/// The disc's track list (TRKIDXnn.HMA), with the edits needed to add tracks.
pub struct Index {
    pub tif: Vec<u8>,
}

impl Index {
    pub fn new(tif: Vec<u8>) -> Result<Index, String> {
        if tif.len() != INDEX_SIZE || &tif[0..4] != b"TIF " {
            return Err("The Hi-MD track list isn't in the expected format".into());
        }
        Ok(Index { tif })
    }

    pub fn track_count(&self) -> u16 {
        be16(&self.tif, 0x100)
    }

    /// The slot the next new track will use (0 = the list is full).
    pub fn next_free_slot(&self) -> u16 {
        be16(&self.tif, 0x8000 + 38)
    }

    fn string_chunk(&self, i: usize) -> (u8, u16) {
        let at = 0x40000 + 0x10 * i;
        let flags = be16(&self.tif, at + 14);
        ((flags >> 12) as u8, flags & 0xfff)
    }

    fn free_string_chunks(&self) -> usize {
        let mut n = 0;
        let mut i = self.string_chunk(0).1 as usize;
        while i != 0 && n < 4096 {
            n += 1;
            i = self.string_chunk(i).1 as usize;
        }
        n
    }

    /// Encode text the way the disc stores it (Latin-1 if possible, else UTF-16).
    fn encode_text(s: &str) -> Vec<u8> {
        if s.chars().all(|c| (c as u32) < 0x100) {
            let mut v = vec![0x05];
            v.extend(s.chars().map(|c| c as u8));
            v
        } else {
            let mut v = vec![0x84];
            for u in s.encode_utf16() {
                v.extend_from_slice(&u.to_be_bytes());
            }
            v
        }
    }

    /// Store a title/artist/album string; returns its index (0 for empty).
    pub fn add_string(&mut self, s: &str, kind: u8) -> Result<u16, String> {
        let s = s.trim();
        if s.is_empty() {
            return Ok(0);
        }
        let enc = Self::encode_text(s);
        let slots = (enc.len() + 13) / 14;
        if self.free_string_chunks() < slots + 1 {
            return Err("The disc has no room left for more track names".into());
        }
        let start = self.string_chunk(0).1 as usize;
        let mut idx = start;
        for (n, piece) in enc.chunks(14).enumerate() {
            let at = 0x40000 + 0x10 * idx;
            let next = self.string_chunk(idx).1;
            self.tif[at..at + 14].fill(0);
            self.tif[at..at + piece.len()].copy_from_slice(piece);
            let ty = if n == 0 { kind } else { 1 };
            let link = if n == slots - 1 { 0 } else { next };
            set16(&mut self.tif, at + 14, ((ty as u16) << 12) | (link & 0xfff));
            idx = next as usize;
        }
        // The free list now starts after the chunks used.
        let head = 0x40000 + 14;
        let ty = self.tif[head] >> 4;
        set16(&mut self.tif, head, ((ty as u16) << 12) | (idx as u16 & 0xfff));
        Ok(start as u16)
    }

    /// Add a fragment (a run of audio blocks); returns its index.
    pub fn add_fragment(&mut self, key: &[u8; 8], first_block: u16, last_block: u16, last_frame: u8) -> Result<u16, String> {
        let new = be16(&self.tif, 0x30000 + 14) & 0xfff;
        if new == 0 {
            return Err("The disc's track list is full (no free fragments)".into());
        }
        let at = 0x30000 + 0x10 * new as usize;
        let next = be16(&self.tif, at + 14) & 0xfff;
        let ty = self.tif[0x30000 + 14] >> 4;
        set16(&mut self.tif, 0x30000 + 14, ((ty as u16) << 12) | next);
        self.tif[at..at + 8].copy_from_slice(key);
        set16(&mut self.tif, at + 8, first_block);
        set16(&mut self.tif, at + 10, last_block);
        self.tif[at + 12] = 0;
        self.tif[at + 13] = last_frame;
        set16(&mut self.tif, at + 14, 0);
        Ok(new)
    }

    /// Return a string's chunks to the free list (as himd-js's removeString).
    pub fn remove_string(&mut self, idx: u16) {
        let mut idx = (idx & 0xfff) as usize;
        if idx == 0 {
            return;
        }
        let head = 0x40000 + 14;
        let next_free = be16(&self.tif, head) & 0xfff;
        let ty0 = self.tif[head] >> 4;
        set16(&mut self.tif, head, ((ty0 as u16) << 12) | idx as u16);
        for _ in 0..4096 {
            let at = 0x40000 + 0x10 * idx;
            let link = be16(&self.tif, at + 14) & 0xfff;
            self.tif[at..at + 14].fill(0);
            if link == 0 {
                set16(&mut self.tif, at + 14, next_free);
                return;
            }
            set16(&mut self.tif, at + 14, link);
            idx = link as usize;
        }
    }

    /// Return a fragment to the free list, zeroed (as himd-js's removeFragment).
    fn remove_fragment(&mut self, idx: u16) {
        let next_free = be16(&self.tif, 0x30000 + 14) & 0xfff;
        let ty0 = self.tif[0x30000 + 14] >> 4;
        set16(&mut self.tif, 0x30000 + 14, ((ty0 as u16) << 12) | (idx & 0xfff));
        let at = 0x30000 + 0x10 * idx as usize;
        self.tif[at..at + 16].fill(0);
        set16(&mut self.tif, at + 14, next_free);
    }

    /// Return a track slot to the free list, zeroed (as himd-js's removeTrack).
    fn remove_slot(&mut self, slot: u16) {
        let next_free = be16(&self.tif, 0x8000 + 38);
        set16(&mut self.tif, 0x8000 + 38, slot);
        let at = 0x8000 + 0x50 * slot as usize;
        self.tif[at..at + 0x50].fill(0);
        set16(&mut self.tif, at + 38, next_free);
    }

    fn slot_of(&self, i: usize) -> u16 {
        be16(&self.tif, 0x102 + 2 * i)
    }

    /// Number of groups (group 0 is the disc title itself).
    fn group_count(&self) -> usize {
        for i in 1..256 {
            let at = 0x2100 + 8 * i;
            if be16(&self.tif, at) == 0 && be16(&self.tif, at + 2) == 0 && be16(&self.tif, at + 4) == 0 {
                return i - 1;
            }
        }
        255
    }

    /// The disc's title (empty if it has none).
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn disc_title(&self) -> String {
        string(&self.tif, be16(&self.tif, 0x2104))
    }

    /// Set (or clear, with "") the disc's title.
    pub fn set_disc_title(&mut self, title: &str) -> Result<(), String> {
        let old = be16(&self.tif, 0x2104);
        // Make sure the new one fits before removing the old one.
        let need = (Self::encode_text(title.trim()).len() + 13) / 14 + 1;
        let old_len = self.string_len(old);
        if !title.trim().is_empty() && self.free_string_chunks() + old_len < need {
            return Err("The disc has no room left for more names".into());
        }
        self.remove_string(old);
        let idx = self.add_string(title, 12)?;
        set16(&mut self.tif, 0x2104, idx);
        self.tif[0x2106] = 0x10;
        Ok(())
    }

    fn string_len(&self, idx: u16) -> usize {
        let mut i = (idx & 0xfff) as usize;
        let mut n = 0;
        while i != 0 && n < 4096 {
            n += 1;
            i = self.string_chunk(i).1 as usize;
        }
        n
    }

    /// Rename the track at this position in the play order.
    pub fn rename_track(&mut self, pos: usize, title: &str) -> Result<(), String> {
        if pos >= self.track_count() as usize {
            return Err("There's no such track on the disc".into());
        }
        let at = 0x8000 + 0x50 * self.slot_of(pos) as usize;
        let old = be16(&self.tif, at + 8);
        let need = (Self::encode_text(title.trim()).len() + 13) / 14 + 1;
        if !title.trim().is_empty() && self.free_string_chunks() + self.string_len(old) < need {
            return Err("The disc has no room left for more names".into());
        }
        self.remove_string(old);
        let idx = self.add_string(title, 8)?;
        set16(&mut self.tif, at + 8, idx);
        Ok(())
    }

    /// Remove every track, group and the disc title (the audio file is emptied separately).
    pub fn wipe(&mut self) {
        let count = self.track_count() as usize;
        for i in (0..count).rev() {
            let slot = self.slot_of(i);
            if slot == 0 || slot > 2047 {
                continue;
            }
            let at = 0x8000 + 0x50 * slot as usize;
            let mut frag = be16(&self.tif, at + 36) & 0xfff;
            let mut guard = 0;
            while frag != 0 && guard < 4096 {
                let next = be16(&self.tif, 0x30000 + 0x10 * frag as usize + 14) & 0xfff;
                self.remove_fragment(frag);
                frag = next;
                guard += 1;
            }
            for off in [12, 10, 8] {
                let s = be16(&self.tif, at + off);
                self.remove_string(s);
            }
            self.remove_slot(slot);
        }
        for i in 0..count {
            set16(&mut self.tif, 0x102 + 2 * i, 0);
        }
        set16(&mut self.tif, 0x100, 0);
        let groups = self.group_count();
        for g in 1..=groups {
            let at = 0x2100 + 8 * g;
            let s = be16(&self.tif, at + 4);
            self.remove_string(s);
            self.tif[at..at + 8].fill(0);
            self.tif[at + 6] = 0x10;
        }
        let t = be16(&self.tif, 0x2104);
        self.remove_string(t);
        set16(&mut self.tif, 0x2104, 0);
    }

    /// Put a finished track entry into the next free slot and at the end of the play order.
    pub fn add_track(&mut self, mut entry: [u8; 0x50]) -> Result<u16, String> {
        let slot = self.next_free_slot();
        if slot == 0 || slot > 2047 {
            return Err("The disc's track list is full".into());
        }
        let at = 0x8000 + 0x50 * slot as usize;
        let next = be16(&self.tif, at + 38);
        set16(&mut self.tif, 0x8000 + 38, next);
        let count = self.track_count();
        set16(&mut entry, 38, count + 1);
        self.tif[at..at + 0x50].copy_from_slice(&entry);
        set16(&mut self.tif, 0x102 + 2 * count as usize, slot);
        set16(&mut self.tif, 0x100, count + 1);
        Ok(slot)
    }

    /// The disc's groups (not the disc title), with 0-based track positions.
    /// The disc stores them 1-based, first and last track inclusive.
    pub fn groups(&self) -> Vec<Group> {
        let count = self.track_count() as usize;
        (1..=self.group_count())
            .filter_map(|g| {
                let at = 0x2100 + 8 * g;
                let (s, e) = (be16(&self.tif, at) as usize, be16(&self.tif, at + 2) as usize);
                (s >= 1 && e >= s && e <= count).then(|| Group { first: s - 1, last: e - 1, title: string(&self.tif, be16(&self.tif, at + 4)) })
            })
            .collect()
    }

    /// Replace all the groups (the disc title is kept). Groups mustn't
    /// overlap; they're stored in track order.
    pub fn set_groups(&mut self, groups: &[Group]) -> Result<(), String> {
        let count = self.track_count() as usize;
        let mut list: Vec<Group> = groups.to_vec();
        list.sort_by_key(|g| g.first);
        for g in &list {
            if g.first > g.last || g.last >= count {
                return Err("A group names tracks that aren't on the disc".into());
            }
        }
        if list.windows(2).any(|w| w[1].first <= w[0].last) {
            return Err("Groups can't overlap".into());
        }
        if list.len() > 254 {
            return Err("A Hi-MD disc holds at most 254 groups".into());
        }
        let old = self.group_count();
        let freed: usize = (1..=old).map(|g| self.string_len(be16(&self.tif, 0x2100 + 8 * g + 4))).sum();
        let need: usize = list.iter().filter(|g| !g.title.trim().is_empty()).map(|g| (Self::encode_text(g.title.trim()).len() + 13) / 14 + 1).sum();
        if self.free_string_chunks() + freed < need {
            return Err("The disc has no room left for more names".into());
        }
        for g in 1..=old {
            let at = 0x2100 + 8 * g;
            let s = be16(&self.tif, at + 4);
            self.remove_string(s);
            self.tif[at..at + 8].fill(0);
        }
        for (n, g) in list.iter().enumerate() {
            let at = 0x2100 + 8 * (n + 1);
            let title = self.add_string(&g.title, 12)?;
            set16(&mut self.tif, at, (g.first + 1) as u16);
            set16(&mut self.tif, at + 2, (g.last + 1) as u16);
            set16(&mut self.tif, at + 4, title);
            self.tif[at + 6] = 0x10;
        }
        Ok(())
    }

    /// Take tracks off the track list (positions in play order). Their names,
    /// fragments and slots go back to the free lists, and the groups close
    /// up around them. The audio itself stays in the audio file.
    pub fn delete_tracks(&mut self, positions: &[usize]) -> Result<(), String> {
        let count = self.track_count() as usize;
        let mut gone: Vec<usize> = positions.to_vec();
        gone.sort_unstable();
        gone.dedup();
        if gone.iter().any(|p| *p >= count) {
            return Err("There's no such track on the disc".into());
        }
        let groups: Vec<Group> = self
            .groups()
            .into_iter()
            .filter_map(|g| {
                let kept: Vec<usize> = (g.first..=g.last).filter(|t| !gone.contains(t)).map(|t| t - gone.iter().filter(|d| **d < t).count()).collect();
                Some(Group { first: *kept.first()?, last: *kept.last()?, title: g.title })
            })
            .collect();
        let mut ix = Index { tif: self.tif.clone() };
        for &p in gone.iter().rev() {
            let slot = ix.slot_of(p);
            if (1..=2047).contains(&slot) {
                let at = 0x8000 + 0x50 * slot as usize;
                let mut frag = be16(&ix.tif, at + 36) & 0xfff;
                let mut guard = 0;
                while frag != 0 && guard < 4096 {
                    let next = be16(&ix.tif, 0x30000 + 0x10 * frag as usize + 14) & 0xfff;
                    ix.remove_fragment(frag);
                    frag = next;
                    guard += 1;
                }
                for off in [12, 10, 8] {
                    let s = be16(&ix.tif, at + off);
                    ix.remove_string(s);
                }
                ix.remove_slot(slot);
            }
            let n = ix.track_count() as usize;
            for i in p..n - 1 {
                let next = ix.slot_of(i + 1);
                set16(&mut ix.tif, 0x102 + 2 * i, next);
            }
            set16(&mut ix.tif, 0x102 + 2 * (n - 1), 0);
            set16(&mut ix.tif, 0x100, (n - 1) as u16);
        }
        ix.set_groups(&groups)?;
        self.tif = ix.tif;
        Ok(())
    }

    /// Move a track to another place in the play order. Each group keeps
    /// the tracks it had, as far as they still sit together.
    pub fn move_track(&mut self, from: usize, to: usize) -> Result<(), String> {
        let count = self.track_count() as usize;
        if from >= count || to >= count {
            return Err("There's no such track on the disc".into());
        }
        if from == to {
            return Ok(());
        }
        let mut order: Vec<usize> = (0..count).collect();
        let t = order.remove(from);
        order.insert(to, t);
        let slots: Vec<u16> = order.iter().map(|&o| self.slot_of(o)).collect();
        let new_pos = |old: usize| order.iter().position(|o| *o == old).unwrap_or(old);
        let groups: Vec<Group> = self
            .groups()
            .into_iter()
            .filter_map(|g| {
                let mut at: Vec<usize> = (g.first..=g.last).map(new_pos).collect();
                at.sort_unstable();
                let (first, last) = longest_run(&at)?;
                Some(Group { first, last, title: g.title })
            })
            .collect();
        let mut ix = Index { tif: self.tif.clone() };
        for (i, s) in slots.iter().enumerate() {
            set16(&mut ix.tif, 0x102 + 2 * i, *s);
        }
        ix.set_groups(&groups)?;
        self.tif = ix.tif;
        Ok(())
    }

    /// The last audio block any track uses (None: no audio at all), or an
    /// error if the list of fragments doesn't make sense.
    pub fn last_block_used(&self) -> Result<Option<u16>, String> {
        let mut last: Option<u16> = None;
        for p in 0..self.track_count() as usize {
            let slot = self.slot_of(p);
            if !(1..=2047).contains(&slot) {
                continue;
            }
            let mut frag = be16(&self.tif, 0x8000 + 0x50 * slot as usize + 36) & 0xfff;
            let mut guard = 0;
            while frag != 0 {
                guard += 1;
                if guard > 4096 {
                    return Err("The disc's list of audio pieces loops".into());
                }
                let at = 0x30000 + 0x10 * frag as usize;
                let end = be16(&self.tif, at + 10);
                last = Some(last.map_or(end, |l| l.max(end)));
                frag = be16(&self.tif, at + 14) & 0xfff;
            }
        }
        Ok(last)
    }
}

/// A group of tracks on the disc: first and last track (0-based play-order
/// positions, inclusive) and its name.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Group {
    pub first: usize,
    pub last: usize,
    pub title: String,
}

/// The longest run of consecutive numbers in a sorted list, as (first, last).
fn longest_run(sorted: &[usize]) -> Option<(usize, usize)> {
    let mut best: Option<(usize, usize)> = None;
    let mut start = 0;
    for i in 0..sorted.len() {
        if i > 0 && sorted[i] != sorted[i - 1] + 1 {
            start = i;
        }
        let run = (sorted[start], sorted[i]);
        if best.is_none_or(|b| run.1 - run.0 > b.1 - b.0) {
            best = Some(run);
        }
    }
    best
}

/// Find a file in the HMDHIFI folder by name, ignoring upper/lower case.
fn find_file(dir: &Path, name: &str) -> Option<PathBuf> {
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(name))
        .map(|e| e.path())
}

fn named(stem: &str, num: u8) -> String {
    format!("{stem}{num:02X}.HMA")
}

/// The open disc: folder, file generation number and track list.
struct Disc {
    dir: PathBuf,
    datanum: u8,
    index: Index,
}

impl Disc {
    fn open(root: &Path) -> Result<Disc, String> {
        let dir = ["HMDHIFI", "hmdhifi"].iter().map(|n| root.join(n)).find(|p| p.is_dir()).ok_or("No Hi-MD disc in this drive")?;
        let datanum = std::fs::read_dir(&dir)
            .map_err(|e| format!("Couldn't open the Hi-MD folder: {e}"))?
            .flatten()
            .filter_map(|e| {
                let n = e.file_name().to_string_lossy().to_ascii_lowercase();
                let rest = n.strip_prefix("atdata")?.strip_suffix(".hma")?;
                (rest.len() == 2).then(|| u8::from_str_radix(rest, 16).ok()).flatten()
            })
            .max()
            .ok_or("This Hi-MD disc has no audio file (it may not be set up yet)")?;
        let tif_path = find_file(&dir, &named("TRKIDX", datanum)).ok_or("This Hi-MD disc has no track list")?;
        let tif = std::fs::read(&tif_path).map_err(|e| format!("Couldn't read the track list: {e}"))?;
        Ok(Disc { dir, datanum, index: Index::new(tif)? })
    }

    fn path(&self, stem: &str) -> PathBuf {
        find_file(&self.dir, &named(stem, self.datanum)).unwrap_or_else(|| self.dir.join(named(stem, self.datanum)))
    }

    /// The disc's id, kept in the MAC list.
    fn disc_id(&self) -> Result<[u8; 16], String> {
        let mut f = std::fs::File::open(self.path("MCLIST")).map_err(|e| format!("Couldn't open the disc's MAC list: {e}"))?;
        let mut id = [0u8; 16];
        f.seek(SeekFrom::Start(0x40)).and_then(|_| f.read_exact(&mut id)).map_err(|e| format!("Couldn't read the disc's id: {e}"))?;
        Ok(id)
    }

    fn save_index(&self) -> Result<(), String> {
        let mut f = std::fs::OpenOptions::new().write(true).open(self.path("TRKIDX")).map_err(|e| format!("Couldn't open the track list: {e}"))?;
        f.write_all(&self.index.tif).and_then(|_| f.sync_all()).map_err(|e| format!("Couldn't save the track list: {e}"))
    }

    /// Move the three files to the next generation's names.
    fn advance_generation(&mut self, generation: u32) -> Result<(), String> {
        let new = (generation % 16) as u8;
        if new == self.datanum {
            return Ok(());
        }
        for stem in ["ATDATA", "MCLIST", "TRKIDX"] {
            if let Some(existing) = find_file(&self.dir, &named(stem, new)) {
                let mut n = 0;
                let spare = loop {
                    let p = self.dir.join(format!("{n:08}.HJS"));
                    if !p.exists() {
                        break p;
                    }
                    n += 1;
                };
                std::fs::rename(&existing, &spare).map_err(|e| format!("Couldn't rename an old disc file: {e}"))?;
            }
            std::fs::rename(self.path(stem), self.dir.join(named(stem, new))).map_err(|e| format!("Couldn't rename a disc file: {e}"))?;
        }
        self.datanum = new;
        Ok(())
    }
}

/// The signing session with the recorder.
struct Session {
    disc_id: [u8; 16],
    session_key: [u8; 8],
    icv_header: [u8; 8],
    generation: u32,
    head_key: [u8; 16],
    body_key: [u8; 16],
    macs: Vec<u8>,
}

impl Session {
    fn start(drive: &Drive, disc: &Disc) -> Result<Session, ScsiError> {
        // The MAC list is read before the handshake: on a Mac the disc can't
        // be read while the recorder takes its commands.
        drive.use_files().map_err(ScsiError::Other)?;
        let mut f = std::fs::File::open(disc.path("MCLIST")).map_err(|e| ScsiError::Other(format!("Couldn't open the disc's MAC list: {e}")))?;
        let mut ml = Vec::new();
        f.read_to_end(&mut ml).map_err(|e| ScsiError::Other(format!("Couldn't read the disc's MAC list: {e}")))?;
        drop(f);
        if ml.len() < 0x70 + MACS_SIZE {
            return Err(ScsiError::Other("The disc's MAC list is too short".into()));
        }
        if ml[0x38..0x3c] != [0, 1, 0, 0x12] {
            return Err(ScsiError::Other("This disc was signed with a key set Disc Harbor doesn't know".into()));
        }
        let main = crypto::main_key();
        // Asked again here while the recorder is busy, so the MAC list isn't
        // read again each time (on a Mac that would mean handing the
        // recorder back to macOS and taking it over again).
        let shake = || -> Result<_, ScsiError> {
            let host_nonce = crypto::random8();
            let host_leaf = [0x02, 0x80, 0, 0, 0, 0, 0, 0];
            drive.write_host_leaf_id(&host_leaf, &host_nonce)?;
            let (s2, device_nonce) = drive.auth_stage2()?;
            let expect = crypto::retail_mac(&[&s2.disc_id[..], &host_nonce, &device_nonce].concat(), &main);
            if expect != s2.mac {
                return Err(ScsiError::Other("The recorder's handshake reply didn't check out".into()));
            }
            let host_mac = crypto::retail_mac(&[&s2.disc_id[..], &device_nonce, &host_nonce].concat(), &main);
            drive.auth_stage3(&host_mac)?;
            Ok((s2, host_mac, drive.read_icv()?))
        };
        let (s2, host_mac, icv) = when_ready("handshake", shake)?;
        let mut header = icv.header;
        header[1] = 0x20;
        let generation = be32(&header, 4).wrapping_add(1);
        header[4..8].copy_from_slice(&generation.to_be_bytes());
        let session_key = crypto::retail_mac(&[&s2.disc_id[..], &s2.mac, &host_mac].concat(), &main);
        drive.note_handshake();
        Ok(Session {
            disc_id: s2.disc_id,
            session_key,
            icv_header: header,
            generation,
            head_key: crypto::decrypt_maclist_key(&ml[0x10..0x20]),
            body_key: crypto::decrypt_maclist_key(&ml[0x60..0x70]),
            macs: ml[0x70..0x70 + MACS_SIZE].to_vec(),
        })
    }

    fn new_icv(&self) -> [u8; 16] {
        let mut head = Vec::with_capacity(64);
        head.extend_from_slice(&self.generation.to_be_bytes());
        head.extend_from_slice(&[0; 20]);
        head.extend_from_slice(&[0, 1, 0, 0x12]);
        head.extend_from_slice(&[0; 4]);
        head.extend_from_slice(&self.disc_id);
        head.extend_from_slice(&[0; 16]);
        let a = crypto::retail_mac(&head, &self.head_key);
        let b = crypto::retail_mac(&self.macs, &self.body_key);
        let mut icv = [0u8; 16];
        icv[..8].copy_from_slice(&a);
        icv[8..].copy_from_slice(&b);
        icv
    }

    fn finish(&self, drive: &Drive, disc: &mut Disc) -> Result<(), FinishError> {
        let t = std::time::Instant::now();
        self.finish_files(disc).map_err(FinishError::BeforeSigning)?;
        log(&format!("  saved the MAC list and the next generation's file names ({:.1} s)", t.elapsed().as_secs_f32()));
        let t = std::time::Instant::now();
        drive.flush();
        log(&format!("  the recorder has saved everything to the disc ({:.1} s)", t.elapsed().as_secs_f32()));
        let t = std::time::Instant::now();
        let r = self.sign(drive, disc).map_err(|e| FinishError::Signing(e.to_string()));
        log(&format!("  signing took {:.1} s", t.elapsed().as_secs_f32()));
        r
    }

    /// Send the new signature. The recorder is often still saving the music
    /// it was just sent, so wait while it says it's busy; if it then turns
    /// this session down, shake hands again and sign once more.
    fn sign(&self, drive: &Drive, disc: &Disc) -> Result<(), ScsiError> {
        let send = |s: &Session| {
            let icv = s.new_icv();
            let mac = crypto::icv_mac(&[&s.icv_header[..], &icv].concat(), &s.session_key);
            drive.write_icv(&s.icv_header, &icv, &mac)
        };
        // On a Mac the recorder has been given back to macOS for the file
        // work since the handshake, which ends its session: shake hands again.
        let renewed;
        let first = if drive.handshake_valid() {
            self
        } else {
            log("  shaking hands with the recorder again to sign (it was handed back to the computer for the file work)");
            renewed = when_ready("handshake", || Session::start(drive, disc))?;
            if renewed.generation != self.generation {
                return Err(ScsiError::Other(format!(
                    "The recorder now expects generation {} instead of {}",
                    renewed.generation, self.generation
                )));
            }
            &renewed
        };
        match when_ready("signing", || send(first)) {
            Ok(()) => Ok(()),
            Err(e @ (ScsiError::NeedsAdmin | ScsiError::Busy(_))) => Err(e),
            Err(e) => {
                log(&format!("  signing refused ({e}); starting a new handshake"));
                let again = when_ready("handshake", || Session::start(drive, disc))?;
                if again.generation != self.generation {
                    return Err(ScsiError::Other(format!(
                        "{e} (the recorder now expects generation {} instead of {})",
                        again.generation, self.generation
                    )));
                }
                when_ready("signing", || send(&again))
            }
        }
    }

    /// The file side of finishing: next generation's names and the MAC list.
    fn finish_files(&self, disc: &mut Disc) -> Result<(), String> {
        disc.advance_generation(self.generation)?;
        let mut f = std::fs::OpenOptions::new().write(true).open(disc.path("MCLIST")).map_err(|e| format!("Couldn't open the MAC list: {e}"))?;
        let mut save = || -> std::io::Result<()> {
            f.seek(SeekFrom::Start(0x20))?;
            f.write_all(&self.generation.to_be_bytes())?;
            f.seek(SeekFrom::Start(0x40))?;
            f.write_all(&self.disc_id)?;
            f.seek(SeekFrom::Start(0x70))?;
            f.write_all(&self.macs)?;
            f.sync_all()
        };
        save().map_err(|e| format!("Couldn't save the MAC list: {e}"))
    }
}

/// Where finishing a session went wrong.
enum FinishError {
    /// Before the recorder was asked to sign: the recorder still trusts the
    /// old files, so putting them back makes the disc readable again.
    BeforeSigning(String),
    /// Sending the new signature failed; it may or may not have arrived.
    Signing(String),
}

// ---------------------------------------------------------------------------
// Safety: a log of every Hi-MD session, a copy of the disc's small files on
// the computer before each change, and putting the disc back the way it was
// if the change can't be finished.

/// Where the log and the backups go (Disc Harbor passes its own folder,
/// %APPDATA%\DiscHarbor\himd, with each job).
static SAFETY_DIR: OnceLock<PathBuf> = OnceLock::new();

pub fn set_safety_dir(dir: PathBuf) {
    let _ = SAFETY_DIR.set(dir);
}

fn safety_dir() -> Option<PathBuf> {
    if cfg!(test) {
        return Some(std::env::temp_dir().join("dh-himd-test-safety"));
    }
    SAFETY_DIR.get().cloned()
}

/// "2026-12-06 08:22:26" (UTC) from seconds since 1970.
fn clock(secs: u64) -> String {
    let days = (secs / 86400) as i64;
    let rem = secs % 86400;
    // Civil date from days since 1970 (Howard Hinnant's method).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}", rem / 3600, rem % 3600 / 60, rem % 60)
}

/// Add a line to the Hi-MD log (kept so problems can be worked out later).
pub fn log(line: &str) {
    // Disc Harbor copies these into its activity log too.
    eprintln!("{line}");
    let Some(dir) = safety_dir() else { return };
    let _ = std::fs::create_dir_all(&dir);
    let p = dir.join("himd-log.txt");
    if std::fs::metadata(&p).map(|m| m.len() > 1 << 20).unwrap_or(false) {
        let _ = std::fs::rename(&p, dir.join("himd-log-old.txt"));
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&p) {
        let _ = writeln!(f, "{} UTC  {line}", clock(now_secs()));
    }
}

/// The disc's track list, MAC list and audio-file length before a change.
struct Snapshot {
    datanum: u8,
    tif: Vec<u8>,
    mclist: Vec<u8>,
    atdata_len: u64,
    backup: Option<PathBuf>,
}

impl Snapshot {
    fn take(disc: &Disc, what: &str) -> Result<Snapshot, String> {
        let tif = std::fs::read(disc.path("TRKIDX")).map_err(|e| format!("Couldn't read the track list: {e}"))?;
        let mclist = std::fs::read(disc.path("MCLIST")).map_err(|e| format!("Couldn't read the MAC list: {e}"))?;
        let atdata_len = std::fs::metadata(disc.path("ATDATA")).map_err(|e| format!("Couldn't read the audio file: {e}"))?.len();
        // A copy on the computer too, newest 20 kept.
        let backup = safety_dir().and_then(|dir| {
            let root = dir.join("backups");
            let b = root.join(format!("{}-{what}", clock(now_secs()).replace([':', ' '], "-")));
            std::fs::create_dir_all(&b).ok()?;
            std::fs::write(b.join(named("TRKIDX", disc.datanum)), &tif).ok()?;
            std::fs::write(b.join(named("MCLIST", disc.datanum)), &mclist).ok()?;
            let mut all: Vec<PathBuf> = std::fs::read_dir(&root).ok()?.flatten().map(|e| e.path()).collect();
            all.sort();
            for old in all.iter().take(all.len().saturating_sub(20)) {
                let _ = std::fs::remove_dir_all(old);
            }
            Some(b)
        });
        Ok(Snapshot { datanum: disc.datanum, tif, mclist, atdata_len, backup })
    }

    /// Put the files back as they were (names, track list, MAC list, audio length).
    fn restore(&self, disc: &mut Disc) -> Result<(), String> {
        if disc.datanum != self.datanum {
            for stem in ["ATDATA", "MCLIST", "TRKIDX"] {
                let back = disc.dir.join(named(stem, self.datanum));
                if !back.exists() {
                    std::fs::rename(disc.path(stem), &back).map_err(|e| format!("Couldn't rename {stem} back: {e}"))?;
                }
            }
            disc.datanum = self.datanum;
        }
        let put = |stem: &str, data: &[u8]| -> Result<(), String> {
            let mut f = std::fs::OpenOptions::new().write(true).truncate(true).open(disc.path(stem)).map_err(|e| format!("Couldn't open {stem}: {e}"))?;
            f.write_all(data).and_then(|_| f.sync_all()).map_err(|e| format!("Couldn't restore {stem}: {e}"))
        };
        put("TRKIDX", &self.tif)?;
        put("MCLIST", &self.mclist)?;
        let f = std::fs::OpenOptions::new().write(true).open(disc.path("ATDATA")).map_err(|e| format!("Couldn't open ATDATA: {e}"))?;
        if f.metadata().map(|m| m.len() > self.atdata_len).unwrap_or(false) {
            f.set_len(self.atdata_len).and_then(|_| f.sync_all()).map_err(|e| format!("Couldn't restore ATDATA: {e}"))?;
        }
        disc.index = Index::new(self.tif.clone())?;
        Ok(())
    }
}

/// Note the state of the disc and recorder at the start of a session.
fn log_start(what: &str, root: &Path, disc: &Disc, session: &Session) {
    let list_gen = std::fs::read(disc.path("MCLIST")).ok().filter(|m| m.len() >= 0x24).map(|m| be32(&m, 0x20));
    let rec_gen = session.generation.wrapping_sub(1);
    log(&format!(
        "{what} on {}: files {:02X}, MAC list generation {}, recorder generation {rec_gen}, new generation {}, {} tracks on disc",
        root.display(),
        disc.datanum,
        list_gen.map(|g| g.to_string()).unwrap_or_else(|| "?".into()),
        session.generation,
        disc.index.track_count()
    ));
    if list_gen.is_some_and(|g| g != rec_gen) {
        log("  note: the MAC list and the recorder disagree about the generation");
    }
}

/// How long to keep asking a busy recorder before giving up.
const BUSY_LIMIT: std::time::Duration = std::time::Duration::from_secs(180);

/// Run a recorder command, asking again while the recorder says it's busy
/// (it answers "not ready, operation in progress" while it saves music to
/// the disc, which can go on for a while after Windows has sent it all).
fn when_ready<T>(what: &str, mut f: impl FnMut() -> Result<T, ScsiError>) -> Result<T, ScsiError> {
    let start = std::time::Instant::now();
    let mut pause = 1;
    let mut waited = false;
    loop {
        match f() {
            Err(ScsiError::Busy(e)) if start.elapsed() < BUSY_LIMIT => {
                if !waited {
                    log(&format!("  recorder busy ({what}: {e}); waiting"));
                    waited = true;
                }
                std::thread::sleep(std::time::Duration::from_secs(pause));
                pause = (pause + 1).min(5);
            }
            r => {
                if waited {
                    let how = if r.is_ok() { "ready" } else { "still not ready" };
                    log(&format!("  recorder {how} after {} s", start.elapsed().as_secs()));
                }
                return r;
            }
        }
    }
}

// Discs whose last change the recorder hasn't confirmed (signed) yet, by the
// disc id in their MAC list, so the app can offer to finish them.

fn unfinished_file() -> Option<PathBuf> {
    safety_dir().map(|d| d.join("unfinished-discs.txt"))
}

/// The disc's id as stored in its MAC list (readable without admin rights).
fn disc_key(disc: &Disc) -> Option<String> {
    let mut f = std::fs::File::open(disc.path("MCLIST")).ok()?;
    let mut id = [0u8; 16];
    f.seek(SeekFrom::Start(0x40)).ok()?;
    f.read_exact(&mut id).ok()?;
    Some(id.iter().map(|b| format!("{b:02x}")).collect())
}

fn mark_unfinished(disc: &Disc, unfinished: bool) {
    let (Some(p), Some(key)) = (unfinished_file(), disc_key(disc)) else { return };
    let mut keys: Vec<String> = std::fs::read_to_string(&p).unwrap_or_default().lines().map(str::to_string).filter(|k| *k != key && !k.is_empty()).collect();
    if unfinished {
        keys.push(key);
    }
    let _ = std::fs::create_dir_all(p.parent().unwrap_or(Path::new(".")));
    let _ = std::fs::write(&p, keys.join("\n"));
}

/// The last change to the Hi-MD disc in this drive wasn't confirmed by the
/// recorder, so its new tracks may not play until it's finished.
pub fn needs_finishing(root: &Path) -> bool {
    let Some(p) = unfinished_file() else { return false };
    let Ok(list) = std::fs::read_to_string(p) else { return false };
    let Some(key) = Disc::open(root).ok().as_ref().and_then(disc_key) else { return false };
    list.lines().any(|k| k == key)
}

/// Sign the disc as it is now, without changing anything: finishes a
/// change the recorder didn't confirm last time.
pub fn finish_disc(root: &Path) -> Result<(), BatchError> {
    let mut disc = Disc::open(root).map_err(BatchError::Failed)?;
    let drive = match Drive::open(root) {
        Ok(d) => d,
        Err(ScsiError::NeedsAdmin) => return Err(BatchError::NeedsAdmin),
        Err(e) => return Err(BatchError::Failed(e.to_string())),
    };
    let session = match when_ready("handshake", || Session::start(&drive, &disc)) {
        Ok(s) => s,
        Err(ScsiError::NeedsAdmin) => return Err(BatchError::NeedsAdmin),
        Err(e) => {
            log(&format!("finish on {}: handshake failed: {e}", root.display()));
            return Err(BatchError::Failed(e.to_string()));
        }
    };
    drive.use_files().map_err(BatchError::Failed)?;
    log_start("finish", root, &disc, &session);
    let snap = Snapshot::take(&disc, "finish").map_err(BatchError::Failed)?;
    finish_or_undo(&drive, &mut disc, &session, &snap).map_err(BatchError::Failed)
}

/// Save the track list and sign; if that can't be finished, put the disc
/// back the way it was (when the recorder still trusts the old files).
fn finish_or_undo(drive: &Drive, disc: &mut Disc, session: &Session, snap: &Snapshot) -> Result<(), String> {
    let t = std::time::Instant::now();
    let r = disc.save_index().map_err(FinishError::BeforeSigning).and_then(|_| {
        log(&format!("  saved the track list ({:.1} s)", t.elapsed().as_secs_f32()));
        session.finish(drive, disc)
    });
    // What follows uses the disc's files (on a Mac, the recorder goes back to macOS).
    let hand_back = || {
        if let Err(e) = drive.use_files() {
            log(&format!("  {e}"));
        }
    };
    let (e, undo) = match r {
        Ok(()) => {
            log(&format!("  signed: generation {} written to the recorder; files are now {:02X}", session.generation, disc.datanum));
            hand_back();
            mark_unfinished(disc, false);
            return Ok(());
        }
        Err(FinishError::BeforeSigning(e)) => {
            log(&format!("  failed before signing: {e}"));
            (e, true)
        }
        Err(FinishError::Signing(e)) => {
            log(&format!("  signing failed: {e}"));
            // Did the new signature arrive anyway?
            match when_ready("checking the signature", || drive.read_icv()) {
                Ok(icv) if be32(&icv.header, 4) == session.generation => {
                    log("  the recorder has the new signature after all; keeping the new files");
                    hand_back();
                    mark_unfinished(disc, false);
                    return Ok(());
                }
                Ok(icv) => {
                    log(&format!("  the recorder still has generation {}", be32(&icv.header, 4)));
                    (e, true)
                }
                Err(e2) => {
                    log(&format!("  couldn't ask the recorder which signature it has: {e2}"));
                    (e, false)
                }
            }
        }
    };
    hand_back();
    let saved = snap.backup.as_ref().map(|b| format!(" A copy of the disc's track list is in {}.", b.display())).unwrap_or_default();
    if !undo {
        mark_unfinished(disc, true);
        return Err(format!(
            "{e}. The recorder was still busy and didn't confirm the change, so the new tracks may not play yet. \
             Leave the recorder plugged in and press \"Finish the disc\" (or send more music) to finish it.{saved}"
        ));
    }
    match snap.restore(disc) {
        Ok(()) => {
            log("  put the disc back the way it was");
            Err(format!("{e}. The disc was put back the way it was before."))
        }
        Err(e2) => {
            log(&format!("  putting the disc back failed: {e2}"));
            Err(format!("{e}. Putting the disc back also failed ({e2}).{saved}"))
        }
    }
}

/// How a batch went.
pub enum BatchError {
    /// Nothing was changed; Windows wants admin rights for the recorder's commands.
    NeedsAdmin,
    /// Nothing was changed.
    Failed(String),
}

/// Bytes of free space on the drive.
pub fn free_space(root: &Path) -> Option<u64> {
    disk_space(root).map(|(free, _)| free)
}

/// (free, total) bytes on the drive.
pub fn disk_space(root: &Path) -> Option<(u64, u64)> {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
        let w: Vec<u16> = root.display().to_string().encode_utf16().chain(Some(0)).collect();
        let mut free = 0u64;
        let mut total = 0u64;
        let ok = unsafe { GetDiskFreeSpaceExW(w.as_ptr(), &mut free, &mut total, std::ptr::null_mut()) };
        return (ok != 0).then_some((free, total));
    }
    #[allow(unreachable_code)]
    {
        let _ = root;
        None
    }
}

/// Write an MP3 track as it is: its frames packed into blocks, scrambled
/// with the track's key, and its entry in the track list (as himd-js's
/// uploadMP3Track). MP3 tracks aren't signed. Returns the track's slot.
fn write_mp3_track(disc: &mut Disc, root: &Path, t: &Prepared, progress: &mut dyn FnMut(f32), cancelled: &dyn Fn() -> bool) -> Result<u16, String> {
    let file = std::fs::read(&t.data_file).map_err(|e| format!("Couldn't read the MP3 file: {e}"))?;
    let frames = mp3::frames(&file)?;
    let groups = mp3::blocks(&frames, AUDIO_SIZE);
    let blocks = groups.len();
    if let Some(free) = free_space(root) {
        if (blocks * BLOCK_SIZE) as u64 + (1 << 20) > free {
            return Err("Not enough space left on the Hi-MD disc".into());
        }
    }
    let slot = disc.index.next_free_slot();
    if slot == 0 || slot > 2047 {
        return Err("The disc's track list is full".into());
    }
    let key = mp3::track_key(slot, &disc.disc_id()?);
    let codec = mp3::codec_bytes(&frames);
    let rate = mp3::RATES[(codec[2] >> 6) as usize % 3] as f64;
    let secs = (frames.len() as f64 * mp3::SAMPLES_PER_FRAME as f64 / rate).min(65535.0) as u16;
    let mut content_id = [0u8; 20];
    content_id[..4].copy_from_slice(&[2, 3, 0, 0]);
    content_id[4..12].copy_from_slice(&crypto::random8());
    content_id[12..20].copy_from_slice(&crypto::random8());
    let lo32 = be32(&content_id, 16);

    let mut f = std::fs::OpenOptions::new().read(true).write(true).open(disc.path("ATDATA")).map_err(|e| format!("Couldn't open the disc's audio file: {e}"))?;
    let len = f.seek(SeekFrom::End(0)).map_err(|e| format!("Couldn't use the disc's audio file: {e}"))? as usize;
    if len % BLOCK_SIZE != 0 {
        return Err("The disc's audio file has an unexpected size; not writing to it".into());
    }
    let first_block = len / BLOCK_SIZE;
    if first_block + blocks > 0xffff {
        return Err("The Hi-MD disc is full".into());
    }
    let undo = |f: &std::fs::File, why: String| -> String {
        match f.set_len(len as u64).and_then(|_| f.sync_all()) {
            Ok(()) => why,
            Err(e) => format!("{why} (tidying up the disc's audio file also failed: {e})"),
        }
    };
    if let Err(e) = f.set_len((len + blocks * BLOCK_SIZE) as u64) {
        return Err(undo(&f, disc_error("Making room on the disc failed", &e)));
    }
    if let Err(e) = f.seek(SeekFrom::Start(len as u64)) {
        return Err(undo(&f, disc_error("Writing to the disc failed", &e)));
    }
    const RUN: usize = 64;
    let mut run: Vec<u8> = Vec::with_capacity(RUN * BLOCK_SIZE);
    let mut block = vec![0u8; BLOCK_SIZE];
    let mut pace = crate::mounts::Pace::new(len as u64);
    let mut last_frames = 0usize;
    for (n, group) in groups.iter().enumerate() {
        if cancelled() {
            return Err(undo(&f, CANCELLED.into()));
        }
        block.fill(0);
        let mut at = 32;
        for fr in group.iter() {
            block[at..at + fr.len].copy_from_slice(&file[fr.start..fr.start + fr.len]);
            at += fr.len;
        }
        let size = at - 32;
        mp3::scramble(&mut block[32..32 + AUDIO_SIZE], size, &key);
        last_frames = group.len();
        block[0..4].copy_from_slice(b"SMPA");
        set16(&mut block, 4, group.len() as u16);
        set16(&mut block, 6, 3);
        set16(&mut block, 8, size as u16);
        block[12..16].copy_from_slice(&(n as u32).to_be_bytes());
        block[16368..16372].copy_from_slice(b"SMPA");
        set16(&mut block, 16374, 3);
        block[16376..16380].copy_from_slice(&lo32.to_be_bytes());
        block[16380..16384].copy_from_slice(&(n as u32).to_be_bytes());
        run.extend_from_slice(&block);
        if run.len() >= RUN * BLOCK_SIZE || n + 1 == blocks {
            if let Err(e) = f.write_all(&run) {
                return Err(undo(&f, disc_error("Writing to the disc failed", &e)));
            }
            pace.wrote(&f, run.len());
            run.clear();
            progress(((n + 1) as f32 / blocks as f32).min(0.99));
        }
    }
    if let Err(e) = f.sync_all() {
        return Err(undo(&f, disc_error("Writing to the disc failed", &e)));
    }
    if last_frames > 255 {
        return Err(undo(&f, "This MP3's frames are too small for the disc's format".into()));
    }
    let last_block = first_block + blocks - 1;

    let mut entry = [0u8; 0x50];
    entry[14] = 1; // number on its album
    entry[32] = 1; // ATRAC3plus or MPEG
    entry[33..36].copy_from_slice(&[3, 0, codec[0]]);
    entry[44..46].copy_from_slice(&codec[1..]);
    set16(&mut entry, 40, secs);
    entry[42] = 0x10; // lt
    entry[43] = 1; // dest
    entry[48..68].copy_from_slice(&content_id);
    entry[76] = 1; // xcc
    entry[77] = 0; // ct
    entry[78] = 0x40; // cc
    entry[79] = 0; // cn
    let before = disc.index.tif.clone();
    let mut add = || -> Result<(), String> {
        // himd-js gives an MP3 fragment's last frame as the last block's frame count.
        let frag = disc.index.add_fragment(&[0; 8], first_block as u16, last_block as u16, last_frames as u8)?;
        set16(&mut entry, 36, frag);
        let title = disc.index.add_string(&t.title, 8)?;
        let artist = disc.index.add_string(&t.artist, 9)?;
        let album = disc.index.add_string(&t.album, 10)?;
        set16(&mut entry, 8, title);
        set16(&mut entry, 10, artist);
        set16(&mut entry, 12, album);
        disc.index.add_track(entry)?;
        Ok(())
    };
    if let Err(e) = add() {
        disc.index = Index::new(before)?;
        return Err(undo(&f, e));
    }
    drop(f);
    progress(1.0);
    Ok(slot)
}

/// Write one track's blocks and add it to the track list.
fn write_track(disc: &mut Disc, session: &mut Session, root: &Path, t: &Prepared, progress: &mut dyn FnMut(f32), cancelled: &dyn Fn() -> bool) -> Result<(), String> {
    if t.format == Format::Mp3 {
        // Not signed: its place in the MAC list is cleared.
        let slot = write_mp3_track(disc, root, t, progress, cancelled)?;
        session.macs[(slot as usize - 1) * 8..(slot as usize) * 8].fill(0);
        return Ok(());
    }
    let data = std::fs::read(&t.data_file).map_err(|e| format!("Couldn't read the prepared audio: {e}"))?;
    let fs = t.frame_size;
    if fs == 0 {
        return Err("The prepared audio has no frame size".into());
    }
    let (codec_id, codec_info) = t.codec();
    let (kind, mcode, max_bytes): (&[u8; 4], u16, usize) = match codec_id {
        0x80 => (b"LPCM", 0x0124, AUDIO_SIZE),
        0x00 => (b"A3D ", 3, AUDIO_SIZE - 1),
        _ => (b"ATX ", 3, AUDIO_SIZE - 1),
    };
    let frames_per_block = max_bytes / fs;
    let total_frames = data.len() / fs;
    let blocks = total_frames.div_ceil(frames_per_block);
    if let Some(free) = free_space(root) {
        if (blocks * BLOCK_SIZE) as u64 + (1 << 20) > free {
            return Err("Not enough space left on the Hi-MD disc".into());
        }
    }
    let slot = disc.index.next_free_slot();
    if slot == 0 || slot > 2047 {
        return Err("The disc's track list is full".into());
    }

    // The track's entry and signature.
    let (spf, rate) = match codec_id {
        0x80 => (16.0, 44100.0),
        0x00 => (1024.0, 44100.0),
        _ => (2048.0, 44100.0),
    };
    let secs = ((data.len().div_ceil(fs)) as f64 * spf / rate).min(65535.0) as u16;
    let content_id: [u8; 20] = [1, 15, 80, 0, 0, 4, 0, 0, 0, 21, 109, 95, 56, 45, 48, 211, 105, 13, 174, 166];
    let mut entry = [0u8; 0x50];
    entry[4..8].copy_from_slice(&0x0001_0012u32.to_be_bytes());
    entry[32] = codec_id;
    entry[33..36].copy_from_slice(&codec_info[..3]);
    entry[44..46].copy_from_slice(&codec_info[3..]);
    set16(&mut entry, 38, slot);
    set16(&mut entry, 40, secs);
    entry[42] = 1; // lt
    entry[43] = 0; // dest
    entry[48..68].copy_from_slice(&content_id);
    entry[76] = 1; // xcc
    entry[77] = 0; // ct
    entry[78] = 68; // cc
    entry[79] = 0; // cn
    let track_key = crypto::random8();
    let mac = crypto::track_mac(&track_key, &entry[0x28..0x50]);
    entry[16..24].copy_from_slice(&crypto::encrypt_track_key(&track_key));
    entry[24..32].copy_from_slice(&mac);

    // The audio, appended to the disc's audio file.
    let mut f = std::fs::OpenOptions::new().read(true).write(true).open(disc.path("ATDATA")).map_err(|e| format!("Couldn't open the disc's audio file: {e}"))?;
    let len = f.seek(SeekFrom::End(0)).map_err(|e| format!("Couldn't use the disc's audio file: {e}"))? as usize;
    if len % BLOCK_SIZE != 0 {
        return Err("The disc's audio file has an unexpected size; not writing to it".into());
    }
    let first_block = len / BLOCK_SIZE;
    if first_block + blocks > 0xffff {
        return Err("The Hi-MD disc is full".into());
    }
    let fragment_key = crypto::random8();
    let lo32 = be32(&content_id, 16);
    let mut last_frame = 0usize;
    // Take the half-written audio off again (the track list is untouched),
    // after a cancel or a write error.
    let undo = |f: &std::fs::File, why: String| -> String {
        match f.set_len(len as u64).and_then(|_| f.sync_all()) {
            Ok(()) => why,
            Err(e) => format!("{why} (tidying up the disc's audio file also failed: {e})"),
        }
    };
    // Make the file its full size first, so the disc's file table is
    // updated once instead of after every block (much less wear and seeking).
    if let Err(e) = f.set_len((len + blocks * BLOCK_SIZE) as u64) {
        return Err(undo(&f, disc_error("Making room on the disc failed", &e)));
    }
    if let Err(e) = f.seek(SeekFrom::Start(len as u64)) {
        return Err(undo(&f, disc_error("Writing to the disc failed", &e)));
    }
    // Blocks go out in 1 MB runs, in step with the disc.
    const RUN: usize = 64;
    let mut run: Vec<u8> = Vec::with_capacity(RUN * BLOCK_SIZE);
    let mut block = vec![0u8; BLOCK_SIZE];
    let mut pace = crate::mounts::Pace::new(len as u64);
    for (n, chunk) in data[..total_frames * fs].chunks(frames_per_block * fs).enumerate() {
        if cancelled() {
            return Err(undo(&f, CANCELLED.into()));
        }
        let frames = chunk.len() / fs;
        last_frame = frames - 1;
        let block_key = crypto::random8();
        let iv = [0u8; 8];
        let enc = crypto::encrypt_block(&track_key, &fragment_key, &block_key, &iv, chunk);
        block.fill(0);
        block[0..4].copy_from_slice(kind);
        set16(&mut block, 6, mcode);
        block[12..16].copy_from_slice(&(n as u32).to_be_bytes());
        block[16..24].copy_from_slice(&block_key);
        block[24..32].copy_from_slice(&iv);
        block[32..32 + enc.len()].copy_from_slice(&enc);
        block[16368..16372].copy_from_slice(kind);
        set16(&mut block, 16374, mcode);
        block[16376..16380].copy_from_slice(&lo32.to_be_bytes());
        block[16380..16384].copy_from_slice(&(n as u32).to_be_bytes());
        run.extend_from_slice(&block);
        if run.len() >= RUN * BLOCK_SIZE || n + 1 == blocks {
            if let Err(e) = f.write_all(&run) {
                return Err(undo(&f, disc_error("Writing to the disc failed", &e)));
            }
            pace.wrote(&f, run.len());
            run.clear();
            // Just under 100% until the track is in the track list.
            progress(((n + 1) as f32 / blocks as f32).min(0.99));
        }
    }
    if let Err(e) = f.sync_all() {
        return Err(undo(&f, disc_error("Writing to the disc failed", &e)));
    }
    let last_block = first_block + blocks - 1;

    // The track list entry (if it doesn't fit, the audio comes off again).
    let before = disc.index.tif.clone();
    let mut add = || -> Result<(), String> {
        let frag = disc.index.add_fragment(&fragment_key, first_block as u16, last_block as u16, last_frame as u8)?;
        set16(&mut entry, 36, frag);
        let title = disc.index.add_string(&t.title, 8)?;
        let artist = disc.index.add_string(&t.artist, 9)?;
        let album = disc.index.add_string(&t.album, 10)?;
        set16(&mut entry, 8, title);
        set16(&mut entry, 10, artist);
        set16(&mut entry, 12, album);
        let used = disc.index.add_track(entry)?;
        debug_assert_eq!(used, slot);
        Ok(())
    };
    if let Err(e) = add() {
        disc.index = Index::new(before)?;
        return Err(undo(&f, e));
    }
    drop(f);
    session.macs[(slot as usize - 1) * 8..(slot as usize) * 8].copy_from_slice(&mac);
    progress(1.0);
    Ok(())
}

/// A clearer message for the errors a worn or damaged disc gives.
fn disc_error(what: &str, e: &std::io::Error) -> String {
    match e.raw_os_error() {
        // "corrupted and unreadable", data error (CRC), I/O device error, bad block-ish errors
        Some(1392) | Some(23) | Some(1117) | Some(483) | Some(27) | Some(30) => format!(
            "{what}: the disc has a bad spot that the recorder can't write to ({e}). The tracks before this one are safe. Try a different disc"
        ),
        Some(112) => format!("{what}: the disc is full"),
        _ => format!("{what}: {e}"),
    }
}

/// The error was the disc itself (bad spot, full), so later tracks would fail too.
fn is_disc_problem(e: &str) -> bool {
    e.contains("bad spot") || e.contains("the disc is full")
}

/// Write a batch of prepared tracks. Returns one result per track, or an
/// error if nothing could be done.
/// `cancelled(i)` says whether track i should be skipped or stopped.
pub fn write_batch(root: &Path, tracks: &[Prepared], progress: &mut dyn FnMut(usize, f32), cancelled: &dyn Fn(usize) -> bool) -> Result<Vec<Result<(), String>>, BatchError> {
    if !tracks.is_empty() && tracks.iter().all(|t| t.format == Format::Mp3) {
        return write_mp3_batch(root, tracks, progress, cancelled);
    }
    let mut disc = Disc::open(root).map_err(|e| {
        log(&format!("write on {}: couldn't open the disc: {e}", root.display()));
        BatchError::Failed(e)
    })?;
    let drive = match Drive::open(root) {
        Ok(d) => d,
        Err(ScsiError::NeedsAdmin) => {
            log(&format!("write on {}: the recorder's commands need more rights", root.display()));
            return Err(BatchError::NeedsAdmin);
        }
        Err(e) => {
            log(&format!("write on {}: couldn't open the recorder: {e}", root.display()));
            return Err(BatchError::Failed(e.to_string()));
        }
    };
    log(&format!("write on {}: starting the handshake with the recorder", root.display()));
    let mut session = match when_ready("handshake", || Session::start(&drive, &disc)) {
        Ok(s) => s,
        Err(ScsiError::NeedsAdmin) => {
            log(&format!("write on {}: the handshake needs more rights", root.display()));
            return Err(BatchError::NeedsAdmin);
        }
        Err(e) => {
            log(&format!("write on {}: handshake failed: {e}", root.display()));
            return Err(BatchError::Failed(e.to_string()));
        }
    };
    // The tracks go into the disc's files (on a Mac, the recorder goes back to macOS first).
    if let Err(e) = drive.use_files() {
        log(&format!("write on {}: {e}", root.display()));
        return Err(BatchError::Failed(e));
    }
    log_start(&format!("write of {} track(s)", tracks.len()), root, &disc, &session);
    let snap = Snapshot::take(&disc, "write").map_err(|e| {
        log(&format!("  stopped: {e}"));
        BatchError::Failed(e)
    })?;
    let mut results = Vec::new();
    let mut stop: Option<String> = None;
    for (i, t) in tracks.iter().enumerate() {
        if cancelled(i) {
            results.push(Err(CANCELLED.to_string()));
            continue;
        }
        if let Some(why) = &stop {
            // Don't keep working a damaged disc: later tracks hit the same spot.
            results.push(Err(format!("Not written: {why}")));
            log(&format!("  track {}: skipped", i + 1));
            continue;
        }
        let r = write_track(&mut disc, &mut session, root, t, &mut |f| progress(i, f), &|| cancelled(i));
        log(&format!("  track {}: {}", i + 1, match &r {
            Ok(()) => "written".to_string(),
            Err(e) => e.clone(),
        }));
        if let Err(e) = &r {
            if is_disc_problem(e) {
                stop = Some(if e.contains("full") { "the disc is full".into() } else { "an earlier track hit a bad spot on the disc".into() });
            }
        }
        results.push(r);
    }
    // Save the track list and sign the disc, even if some tracks failed.
    progress(FINISHING, 0.0);
    if let Err(e) = finish_or_undo(&drive, &mut disc, &session, &snap) {
        let msg = format!("Finishing the disc failed: {e}");
        return Ok(results.into_iter().map(|r| r.and(Err(msg.clone()))).collect());
    }
    Ok(results)
}

/// A batch of MP3 tracks only. They aren't signed, so there's no handshake
/// with the recorder (and Windows doesn't ask for an administrator): the
/// audio goes into the audio file and the entries into the track list.
fn write_mp3_batch(root: &Path, tracks: &[Prepared], progress: &mut dyn FnMut(usize, f32), cancelled: &dyn Fn(usize) -> bool) -> Result<Vec<Result<(), String>>, BatchError> {
    let mut disc = Disc::open(root).map_err(BatchError::Failed)?;
    log(&format!("MP3 write of {} track(s) on {}: files {:02X}, {} tracks before", tracks.len(), root.display(), disc.datanum, disc.index.track_count()));
    let snap = Snapshot::take(&disc, "write").map_err(|e| {
        log(&format!("  stopped: {e}"));
        BatchError::Failed(e)
    })?;
    let mut results = Vec::new();
    let mut stop: Option<String> = None;
    for (i, t) in tracks.iter().enumerate() {
        if cancelled(i) {
            results.push(Err(CANCELLED.to_string()));
            continue;
        }
        if let Some(why) = &stop {
            results.push(Err(format!("Not written: {why}")));
            continue;
        }
        let r = write_mp3_track(&mut disc, root, t, &mut |f| progress(i, f), &|| cancelled(i)).map(|_| ());
        log(&format!("  track {}: {}", i + 1, match &r {
            Ok(()) => "written".to_string(),
            Err(e) => e.clone(),
        }));
        if let Err(e) = &r {
            if is_disc_problem(e) {
                stop = Some(if e.contains("full") { "the disc is full".into() } else { "an earlier track hit a bad spot on the disc".into() });
            }
        }
        results.push(r);
    }
    progress(FINISHING, 0.0);
    if let Err(e) = disc.save_index() {
        log(&format!("  saving the track list failed: {e}"));
        let msg = match snap.restore(&mut disc) {
            Ok(()) => format!("Saving the track list failed: {e}. The disc was put back the way it was before."),
            Err(e2) => format!("Saving the track list failed: {e}. Putting the disc back also failed ({e2})."),
        };
        return Ok(results.into_iter().map(|r| r.and(Err(msg.clone()))).collect());
    }
    log("  track list saved");
    Ok(results)
}

/// Rename the disc (only the track list changes; no signing needed).
pub fn rename_disc(root: &Path, title: &str) -> Result<(), String> {
    let mut disc = Disc::open(root)?;
    disc.index.set_disc_title(title)?;
    disc.save_index()
}

/// Rename the track at this position in the play order.
pub fn rename_track(root: &Path, pos: usize, title: &str) -> Result<(), String> {
    let mut disc = Disc::open(root)?;
    disc.index.rename_track(pos, title)?;
    disc.save_index()
}

/// Rename several tracks (and the disc, when given) in one go.
pub fn rename_many(root: &Path, disc_title: Option<&str>, names: &[(usize, String)]) -> Result<(), String> {
    let mut disc = Disc::open(root)?;
    if let Some(t) = disc_title {
        disc.index.set_disc_title(t)?;
    }
    for (pos, title) in names {
        disc.index.rename_track(*pos, title)?;
    }
    disc.save_index()
}

/// Replace the disc's groups (only the track list changes; no signing).
pub fn set_groups(root: &Path, groups: &[Group]) -> Result<(), String> {
    let mut disc = Disc::open(root)?;
    disc.index.set_groups(groups)?;
    disc.save_index()?;
    log(&format!("groups on {}: now {}", root.display(), groups.len()));
    Ok(())
}

/// Move a track in the play order (only the track list changes).
pub fn move_track(root: &Path, from: usize, to: usize) -> Result<(), String> {
    let mut disc = Disc::open(root)?;
    disc.index.move_track(from, to)?;
    disc.save_index()
}

/// Delete tracks. Only the track list changes: the recorder's signature
/// covers the MAC list, which is left as it is, so no handshake (or admin
/// rights on Windows) is needed. The audio of tracks at the end of the audio
/// file is cut off it, which gives their space back; the audio of tracks
/// further in stays where it is (unused) until the disc is erased.
pub fn delete_tracks(root: &Path, positions: &[usize]) -> Result<(), String> {
    let mut disc = Disc::open(root)?;
    let before = disc.index.track_count();
    let snap = Snapshot::take(&disc, "delete")?;
    disc.index.delete_tracks(positions)?;
    if let Err(e) = disc.save_index() {
        log(&format!("delete on {}: saving the track list failed: {e}", root.display()));
        let _ = snap.restore(&mut disc);
        return Err(e);
    }
    log(&format!("delete on {}: {} track(s) taken off, {} left (was {before})", root.display(), positions.len(), disc.index.track_count()));
    // Give back the space at the end of the audio file no track uses now.
    let keep = match disc.index.last_block_used() {
        Ok(Some(b)) => (b as u64 + 1) * BLOCK_SIZE as u64,
        Ok(None) => 0,
        Err(e) => {
            log(&format!("  left the audio file as it is: {e}"));
            return Ok(());
        }
    };
    let path = disc.path("ATDATA");
    if let Ok(f) = std::fs::OpenOptions::new().write(true).open(&path) {
        let len = f.metadata().map(|m| m.len()).unwrap_or(0);
        if len > keep {
            match f.set_len(keep).and_then(|_| f.sync_all()) {
                Ok(()) => log(&format!("  freed {:.1} MB at the end of the audio file", (len - keep) as f64 / 1_048_576.0)),
                Err(e) => log(&format!("  couldn't shorten the audio file: {e}")),
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Copying tracks back to the computer: each track's blocks are read from the
// audio file, decrypted (or, for MP3, unscrambled) and saved in a file other
// programs can open: PCM as a WAV, ATRAC3 (LP2/LP4) as an ATRAC3 WAV,
// ATRAC3plus as an OMA file and MP3 as the MP3 it was.

/// One track to copy back: its place in the play order and the file to make.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Export {
    pub pos: usize,
    pub file: PathBuf,
}

/// The kinds of audio on a Hi-MD disc, as far as copying back goes.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Pcm,
    Atrac3 { frame: usize, joint: bool },
    Atrac3plus { frame: usize },
    Mp3,
}

impl Kind {
    fn of(entry: &[u8]) -> Result<Kind, String> {
        let ci = [entry[33], entry[34], entry[35]];
        Ok(match entry[32] {
            0x80 => Kind::Pcm,
            0x00 => Kind::Atrac3 { frame: ci[2] as usize * 8, joint: ci[0] & 2 != 0 },
            0x01 if ci[0] & 3 == 3 => Kind::Mp3,
            0x01 => Kind::Atrac3plus { frame: ((((ci[1] as usize) << 8) | ci[2] as usize) & 0x3ff) * 8 + 8 },
            id => return Err(format!("This track's format ({id}) can't be copied back")),
        })
    }

    /// The four letters at the start of each of its blocks.
    fn block_kind(self) -> &'static [u8; 4] {
        match self {
            Kind::Pcm => b"LPCM",
            Kind::Atrac3 { .. } => b"A3D ",
            Kind::Atrac3plus { .. } => b"ATX ",
            Kind::Mp3 => b"SMPA",
        }
    }

    fn frame(self) -> usize {
        match self {
            Kind::Pcm => 64,
            Kind::Atrac3 { frame, .. } | Kind::Atrac3plus { frame } => frame,
            Kind::Mp3 => 1,
        }
    }

    /// Frames in a full block, as the writer packs them.
    fn frames_per_block(self) -> usize {
        match self {
            Kind::Pcm => AUDIO_SIZE / 64,
            _ => (AUDIO_SIZE - 1) / self.frame().max(1),
        }
    }
}

/// A WAV header for 16-bit stereo 44.1 kHz audio.
fn pcm_wav_header(data_len: u32) -> Vec<u8> {
    let mut h = Vec::with_capacity(44);
    h.extend_from_slice(b"RIFF");
    h.extend_from_slice(&(data_len + 36).to_le_bytes());
    h.extend_from_slice(b"WAVEfmt ");
    h.extend_from_slice(&16u32.to_le_bytes());
    h.extend_from_slice(&1u16.to_le_bytes());
    h.extend_from_slice(&2u16.to_le_bytes());
    h.extend_from_slice(&44100u32.to_le_bytes());
    h.extend_from_slice(&(44100u32 * 4).to_le_bytes());
    h.extend_from_slice(&4u16.to_le_bytes());
    h.extend_from_slice(&16u16.to_le_bytes());
    h.extend_from_slice(b"data");
    h.extend_from_slice(&data_len.to_le_bytes());
    h
}

/// A WAV header for ATRAC3 frames (format 0x270), as other programs expect it.
fn atrac3_wav_header(frame: usize, joint: bool, data_len: u32) -> Vec<u8> {
    let mode = joint as u16;
    let mut h = Vec::with_capacity(60);
    h.extend_from_slice(b"RIFF");
    h.extend_from_slice(&(data_len + 52).to_le_bytes());
    h.extend_from_slice(b"WAVEfmt ");
    h.extend_from_slice(&32u32.to_le_bytes());
    h.extend_from_slice(&0x0270u16.to_le_bytes());
    h.extend_from_slice(&2u16.to_le_bytes());
    h.extend_from_slice(&44100u32.to_le_bytes());
    h.extend_from_slice(&((frame as u32 * 44100) / 1024).to_le_bytes());
    h.extend_from_slice(&(frame as u16).to_le_bytes());
    h.extend_from_slice(&0u16.to_le_bytes());
    h.extend_from_slice(&14u16.to_le_bytes());
    h.extend_from_slice(&1u16.to_le_bytes());
    h.extend_from_slice(&0x1000u32.to_le_bytes());
    h.extend_from_slice(&mode.to_le_bytes());
    h.extend_from_slice(&mode.to_le_bytes());
    h.extend_from_slice(&1u16.to_le_bytes());
    h.extend_from_slice(&0u16.to_le_bytes());
    h.extend_from_slice(b"data");
    h.extend_from_slice(&data_len.to_le_bytes());
    h
}

/// The start of an OMA file: an "ea3" tag with the names, then the 96-byte
/// header whose codec bytes are the same as the track list's.
fn oma_header(codec_id: u8, ci: [u8; 3], title: &str, artist: &str, album: &str) -> Vec<u8> {
    let mut frames = Vec::new();
    for (id, text) in [(b"TIT2", title), (b"TPE1", artist), (b"TALB", album)] {
        if text.is_empty() {
            continue;
        }
        let mut body = vec![1u8, 0xFE, 0xFF];
        for u in text.encode_utf16() {
            body.extend_from_slice(&u.to_be_bytes());
        }
        frames.extend_from_slice(id);
        frames.extend_from_slice(&(body.len() as u32).to_be_bytes());
        frames.extend_from_slice(&[0, 0]);
        frames.extend_from_slice(&body);
    }
    // The tag is padded to 3 KB, as Sony's own files have it.
    let size = frames.len().max(3072 - 10);
    frames.resize(size, 0);
    let mut h = b"ea3\x03\x00\x00".to_vec();
    h.extend_from_slice(&[(size >> 21) as u8 & 0x7f, (size >> 14) as u8 & 0x7f, (size >> 7) as u8 & 0x7f, size as u8 & 0x7f]);
    h.extend_from_slice(&frames);
    let mut ea3 = [0u8; 96];
    ea3[0..3].copy_from_slice(b"EA3");
    ea3[3] = 1;
    ea3[5] = 96;
    ea3[6] = 0xff; // not encrypted
    ea3[7] = 0xff;
    ea3[32] = codec_id;
    ea3[33..36].copy_from_slice(&ci);
    h.extend_from_slice(&ea3);
    h
}

/// Copy tracks back to the computer. One result per track.
pub fn export_tracks(root: &Path, items: &[Export], progress: &mut dyn FnMut(usize, f32), cancelled: &dyn Fn(usize) -> bool) -> Result<Vec<Result<(), String>>, String> {
    let disc = Disc::open(root)?;
    log(&format!("copying {} track(s) back from {}", items.len(), root.display()));
    let mut out = Vec::new();
    for (i, x) in items.iter().enumerate() {
        if cancelled(i) {
            out.push(Err(CANCELLED.to_string()));
            continue;
        }
        let part = x.file.with_extension("part");
        let r = export_track(&disc, x.pos, &part, &mut |f| progress(i, f), &|| cancelled(i)).and_then(|()| {
            let _ = std::fs::remove_file(&x.file);
            std::fs::rename(&part, &x.file).map_err(|e| format!("Couldn't name the saved file: {e}"))
        });
        if r.is_err() {
            let _ = std::fs::remove_file(&part);
        }
        log(&format!("  track {}: {}", x.pos + 1, match &r {
            Ok(()) => format!("saved as {}", x.file.display()),
            Err(e) => e.clone(),
        }));
        out.push(r);
    }
    Ok(out)
}

fn export_track(disc: &Disc, pos: usize, file: &Path, progress: &mut dyn FnMut(f32), cancelled: &dyn Fn() -> bool) -> Result<(), String> {
    let ix = &disc.index;
    if pos >= ix.track_count() as usize {
        return Err("There's no such track on the disc".into());
    }
    let slot = ix.slot_of(pos);
    if !(1..=2047).contains(&slot) {
        return Err("This track's entry on the disc is damaged".into());
    }
    let entry = ix.tif[0x8000 + 0x50 * slot as usize..0x8000 + 0x50 * (slot as usize + 1)].to_vec();
    let kind = Kind::of(&entry)?;
    let track_key = if kind == Kind::Mp3 {
        [0; 8]
    } else {
        if be32(&entry, 4) != 0x0001_0012 {
            return Err("This track is protected with a key set Disc Harbor can't read".into());
        }
        crypto::decrypt_track_key(&entry[16..24])
    };
    let mp3_key = if kind == Kind::Mp3 { Some(mp3::track_key(slot, &disc.disc_id()?)) } else { None };
    // The track's pieces: (key, first block, last block, first frame, last frame).
    let mut pieces = Vec::new();
    let mut frag = be16(&entry, 36) & 0xfff;
    while frag != 0 {
        if pieces.len() > 4096 {
            return Err("The disc's list of audio pieces loops".into());
        }
        let at = 0x30000 + 0x10 * frag as usize;
        let f = &ix.tif[at..at + 16];
        let mut key = [0u8; 8];
        key.copy_from_slice(&f[..8]);
        let (first, last) = (be16(f, 8) as u64, be16(f, 10) as u64);
        if last < first {
            return Err("The disc's list of audio pieces is damaged".into());
        }
        pieces.push((key, first, last, f[12] as usize, f[13] as usize));
        frag = be16(f, 14) & 0xfff;
    }
    if pieces.is_empty() {
        return Err("This track has no audio".into());
    }
    let total: u64 = pieces.iter().map(|p| p.2 - p.1 + 1).sum();
    let mut audio_file = std::fs::File::open(disc.path("ATDATA")).map_err(|e| format!("Couldn't open the disc's audio file: {e}"))?;
    let mut out = std::fs::File::create(file).map_err(|e| format!("Couldn't create {}: {e}", file.display()))?;
    let title = string(&ix.tif, be16(&entry, 8));
    let header = match kind {
        Kind::Pcm => pcm_wav_header(0),
        Kind::Atrac3 { frame, joint } => atrac3_wav_header(frame, joint, 0),
        Kind::Atrac3plus { .. } => oma_header(1, [entry[33], entry[34], entry[35]], &title, &string(&ix.tif, be16(&entry, 10)), &string(&ix.tif, be16(&entry, 12))),
        Kind::Mp3 => Vec::new(),
    };
    let write_err = |e: std::io::Error| format!("Couldn't save the file: {e}");
    out.write_all(&header).map_err(write_err)?;
    let fs = kind.frame();
    let mut data_len: u64 = 0;
    let mut done = 0u64;
    let mut run = Vec::new();
    for (key, first, last, first_frame, last_frame) in pieces {
        // Read in runs of up to 64 blocks (1 MB).
        let mut b = first;
        while b <= last {
            if cancelled() {
                return Err(CANCELLED.into());
            }
            let n = (last - b + 1).min(64);
            run.resize((n as usize) * BLOCK_SIZE, 0);
            audio_file
                .seek(SeekFrom::Start(b * BLOCK_SIZE as u64))
                .and_then(|_| audio_file.read_exact(&mut run))
                .map_err(|e| disc_error("Reading the disc failed", &e))?;
            let mut music = Vec::with_capacity(run.len());
            for (k, blk) in run.chunks_exact(BLOCK_SIZE).enumerate() {
                let here = b + k as u64;
                if &blk[0..4] != kind.block_kind() {
                    return Err(format!("Block {here} of the audio file doesn't belong to this track's format; not copying it"));
                }
                if let Some(mk) = &mp3_key {
                    let size = (be16(blk, 8) as usize).min(AUDIO_SIZE);
                    let mut a = blk[32..32 + AUDIO_SIZE].to_vec();
                    mp3::scramble(&mut a, size, mk);
                    music.extend_from_slice(&a[..size]);
                    continue;
                }
                let in_block = match be16(blk, 4) as usize {
                    0 => kind.frames_per_block(),
                    n => n,
                }
                .min(AUDIO_SIZE / fs);
                let from = if here == first { first_frame.min(in_block) } else { 0 };
                let to = if here == last { (last_frame + 1).min(in_block) } else { in_block };
                if to <= from {
                    continue;
                }
                let mut bk = [0u8; 8];
                let mut iv = [0u8; 8];
                bk.copy_from_slice(&blk[16..24]);
                iv.copy_from_slice(&blk[24..32]);
                let plain = crypto::decrypt_block(&track_key, &key, &bk, &iv, &blk[32..32 + to * fs]);
                music.extend_from_slice(&plain[from * fs..to * fs]);
            }
            if kind == Kind::Pcm {
                // The disc has big-endian samples; WAV files little-endian.
                for s in music.chunks_exact_mut(2) {
                    s.swap(0, 1);
                }
            }
            out.write_all(&music).map_err(write_err)?;
            data_len += music.len() as u64;
            done += n;
            progress((done as f32 / total as f32).min(0.99));
            b += n;
        }
    }
    let len32 = u32::try_from(data_len).map_err(|_| "The track is too long for a WAV file".to_string())?;
    let fixed = match kind {
        Kind::Pcm => Some(pcm_wav_header(len32)),
        Kind::Atrac3 { frame, joint } => Some(atrac3_wav_header(frame, joint, len32)),
        _ => None,
    };
    if let Some(h) = fixed {
        out.seek(SeekFrom::Start(0)).and_then(|_| out.write_all(&h)).map_err(write_err)?;
    }
    out.sync_all().map_err(write_err)?;
    progress(1.0);
    Ok(())
}

/// Erase every track on the disc. Other files stored on the disc are kept.
pub fn wipe(root: &Path) -> Result<(), BatchError> {
    let mut disc = Disc::open(root).map_err(BatchError::Failed)?;
    let drive = match Drive::open(root) {
        Ok(d) => d,
        Err(ScsiError::NeedsAdmin) => return Err(BatchError::NeedsAdmin),
        Err(e) => return Err(BatchError::Failed(e.to_string())),
    };
    let mut session = match when_ready("handshake", || Session::start(&drive, &disc)) {
        Ok(s) => s,
        Err(ScsiError::NeedsAdmin) => return Err(BatchError::NeedsAdmin),
        Err(e) => {
            log(&format!("erase on {}: handshake failed: {e}", root.display()));
            return Err(BatchError::Failed(e.to_string()));
        }
    };
    drive.use_files().map_err(BatchError::Failed)?;
    log_start("erase", root, &disc, &session);
    let snap = Snapshot::take(&disc, "erase").map_err(BatchError::Failed)?;
    disc.index.wipe();
    session.macs.fill(0);
    finish_or_undo(&drive, &mut disc, &session, &snap).map_err(BatchError::Failed)?;
    // Only once the recorder has signed the empty track list is the audio
    // thrown away (until then, putting the disc back keeps the music).
    let f = std::fs::OpenOptions::new().write(true).open(disc.path("ATDATA")).map_err(|e| BatchError::Failed(format!("Couldn't open the disc's audio file: {e}")))?;
    f.set_len(0).and_then(|_| f.sync_all()).map_err(|e| BatchError::Failed(format!("The disc was erased, but its space couldn't be freed: {e}")))?;
    log("  audio file emptied");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A track as read back from a track list.
    struct ReadBack {
        title: String,
        artist: String,
        /// The first three codec bytes.
        ci: [u8; 3],
    }

    /// The tracks in play order, read straight from the track list bytes.
    fn read_back(tif: &[u8]) -> Vec<ReadBack> {
        let count = (be16(tif, 0x100) as usize).min(2047);
        (0..count)
            .filter_map(|i| {
                let slot = be16(tif, 0x102 + 2 * i) as usize;
                if slot == 0 || slot > 2047 {
                    return None;
                }
                let t = &tif[0x8000 + 0x50 * slot..0x8000 + 0x50 * (slot + 1)];
                (be16(t, 36) != 0).then(|| ReadBack { title: string(tif, be16(t, 8)), artist: string(tif, be16(t, 10)), ci: [t[33], t[34], t[35]] })
            })
            .collect()
    }

    fn read_disc(root: &Path) -> Vec<ReadBack> {
        read_back(&std::fs::read(Disc::open(root).unwrap().path("TRKIDX")).unwrap())
    }

    /// An empty track list as a freshly formatted disc has it: free lists
    /// chaining slots 1.., fragments 1.. and string chunks 1...
    pub fn blank_index() -> Index {
        let mut t = vec![0u8; INDEX_SIZE];
        t[0..4].copy_from_slice(b"TIF ");
        for s in 0..2047u16 {
            set16(&mut t, 0x8000 + 0x50 * s as usize + 38, s + 1);
        }
        for f in 0..4095u16 {
            set16(&mut t, 0x30000 + 0x10 * f as usize + 14, f + 1);
        }
        for c in 0..4095u16 {
            set16(&mut t, 0x40000 + 0x10 * c as usize + 14, c + 1);
        }
        Index::new(t).unwrap()
    }

    fn cbc_decrypt(key: &[u8], iv: &[u8], data: &[u8]) -> Vec<u8> {
        let mut prev: Vec<u8> = iv.to_vec();
        let mut out = Vec::new();
        for c in data.chunks_exact(8) {
            let p = crypto::des_decrypt(key, c);
            out.extend(p.iter().zip(&prev).map(|(a, b)| a ^ b));
            prev = c.to_vec();
        }
        out
    }

    /// Writes a track to a simulated disc folder (no recorder), then reads it
    /// back the way libhimd does: unwrap the track key, combine it with the
    /// fragment key, and decrypt each block.
    #[test]
    fn cancelling_part_way_leaves_the_disc_as_it_was() {
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("dh-himd-cancel-{stamp}"));
        let dir = root.join("HMDHIFI");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("TRKIDX00.HMA"), &blank_index().tif).unwrap();
        std::fs::write(dir.join("ATDATA00.HMA"), []).unwrap();
        std::fs::write(dir.join("MCLIST00.HMA"), vec![0u8; 0x70 + MACS_SIZE]).unwrap();
        // Enough audio for several blocks.
        let audio: Vec<u8> = (0..384 * 3000).map(|i| (i % 251) as u8).collect();
        let data_file = root.join("audio.bin");
        std::fs::write(&data_file, &audio).unwrap();
        let t = Prepared {
            title: "Cancelled".into(),
            artist: String::new(),
            album: String::new(),
            format: Format::Atrac3,
            frame_size: 384,
            data_file,
        };
        let mut disc = Disc::open(&root).unwrap();
        let mut s = Session { disc_id: [0; 16], session_key: [0; 8], icv_header: [0; 8], generation: 1, head_key: [1; 16], body_key: [2; 16], macs: vec![0; MACS_SIZE] };
        // Stop after the first 1 MB run has gone out (over 64 blocks of audio).
        let blocks = std::cell::Cell::new(0);
        let r = write_track(&mut disc, &mut s, &root, &t, &mut |_| blocks.set(blocks.get() + 1), &|| blocks.get() >= 1);
        assert_eq!(r.unwrap_err(), CANCELLED);
        assert_eq!(blocks.get(), 1, "one run was written before the cancel");
        assert_eq!(std::fs::metadata(dir.join("ATDATA00.HMA")).unwrap().len(), 0, "half-written audio removed");
        disc.save_index().unwrap();
        assert!(read_disc(&root).is_empty(), "no track added");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn remembers_discs_that_need_finishing() {
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("dh-himd-unfinished-{stamp}"));
        let dir = root.join("HMDHIFI");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("TRKIDX04.HMA"), &blank_index().tif).unwrap();
        std::fs::write(dir.join("ATDATA04.HMA"), []).unwrap();
        let mut ml = vec![0u8; 0x70 + MACS_SIZE];
        ml[0x40..0x50].copy_from_slice(&stamp.to_be_bytes());
        std::fs::write(dir.join("MCLIST04.HMA"), &ml).unwrap();
        let disc = Disc::open(&root).unwrap();
        assert!(!needs_finishing(&root));
        mark_unfinished(&disc, true);
        assert!(needs_finishing(&root));
        mark_unfinished(&disc, false);
        assert!(!needs_finishing(&root));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn waits_while_the_recorder_is_busy() {
        let tries = std::cell::Cell::new(0);
        let r = when_ready("test", || {
            tries.set(tries.get() + 1);
            if tries.get() < 2 { Err(ScsiError::Busy("busy".into())) } else { Ok(7) }
        });
        assert_eq!(r.ok(), Some(7));
        assert_eq!(tries.get(), 2);
        // Other refusals aren't retried.
        let tries = std::cell::Cell::new(0);
        let r: Result<(), ScsiError> = when_ready("test", || {
            tries.set(tries.get() + 1);
            Err(ScsiError::Other("no".into()))
        });
        assert!(r.is_err());
        assert_eq!(tries.get(), 1);
    }

    #[test]
    fn a_failed_finish_puts_the_disc_back() {
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("dh-himd-undo-{stamp}"));
        let dir = root.join("HMDHIFI");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("TRKIDX01.HMA"), &blank_index().tif).unwrap();
        std::fs::write(dir.join("ATDATA01.HMA"), vec![7u8; BLOCK_SIZE]).unwrap();
        let mut ml = vec![0u8; 0x70 + MACS_SIZE];
        ml[0x23] = 1;
        std::fs::write(dir.join("MCLIST01.HMA"), &ml).unwrap();
        let audio: Vec<u8> = (0..384 * 200).map(|i| (i % 251) as u8).collect();
        let data_file = root.join("audio.bin");
        std::fs::write(&data_file, &audio).unwrap();
        let t = Prepared { title: "Undo".into(), artist: String::new(), album: String::new(), format: Format::Atrac3, frame_size: 384, data_file };
        let mut disc = Disc::open(&root).unwrap();
        let snap = Snapshot::take(&disc, "test").unwrap();
        let mut s = Session { disc_id: [9; 16], session_key: [0; 8], icv_header: [0; 8], generation: 2, head_key: [1; 16], body_key: [2; 16], macs: vec![0; MACS_SIZE] };
        write_track(&mut disc, &mut s, &root, &t, &mut |_| {}, &|| false).unwrap();
        disc.save_index().unwrap();
        // Files renamed to generation 02 and the MAC list rewritten, then signing "fails".
        s.finish_files(&mut disc).unwrap();
        assert!(dir.join("MCLIST02.HMA").exists());
        snap.restore(&mut disc).unwrap();
        assert_eq!(std::fs::read(dir.join("MCLIST01.HMA")).unwrap(), ml);
        assert_eq!(std::fs::read(dir.join("TRKIDX01.HMA")).unwrap(), blank_index().tif);
        assert_eq!(std::fs::read(dir.join("ATDATA01.HMA")).unwrap(), vec![7u8; BLOCK_SIZE]);
        assert!(!dir.join("MCLIST02.HMA").exists());
        assert!(read_disc(&root).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// An MP3 goes on as it is, with no recorder handshake: its blocks
    /// unscramble back to exactly the file's music frames.
    #[test]
    fn writes_an_mp3_as_it_is() {
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("dh-himd-mp3-{stamp}"));
        let dir = root.join("HMDHIFI");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("TRKIDX03.HMA"), &blank_index().tif).unwrap();
        std::fs::write(dir.join("ATDATA03.HMA"), vec![5u8; BLOCK_SIZE]).unwrap();
        let mut ml = vec![0u8; 0x70 + MACS_SIZE];
        ml[0x40..0x50].copy_from_slice(&[0xA5; 16]);
        std::fs::write(dir.join("MCLIST03.HMA"), &ml).unwrap();
        let mp3 = mp3::tests::sample_mp3(100);
        let data_file = root.join("song.mp3");
        std::fs::write(&data_file, &mp3).unwrap();
        let t = Prepared { title: "As it is".into(), artist: "Disc Harbor".into(), album: "Tests".into(), format: Format::Mp3, frame_size: 0, data_file };
        // No recorder: an all-MP3 batch doesn't need one.
        let r = write_batch(&root, &[t], &mut |_, _| {}, &|_| false).unwrap_or_else(|_| panic!("batch failed"));
        assert!(r[0].is_ok(), "{:?}", r[0]);
        assert_eq!(std::fs::read(dir.join("MCLIST03.HMA")).unwrap(), ml, "MAC list untouched");

        let list = read_disc(&root);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].title, "As it is");
        assert_eq!(list[0].ci, [3, 0, 0x80]);
        let tif = std::fs::read(dir.join("TRKIDX03.HMA")).unwrap();
        let e = &tif[0x8000 + 0x50..0x8000 + 0xa0];
        assert_eq!(e[32], 1);
        assert_eq!(&e[44..46], &[0xD9, 0x10]);
        assert_eq!(be16(e, 40), (100.0 * 1152.0 / 44100.0) as u16);
        assert_eq!(&e[48..52], &[2, 3, 0, 0]);
        assert_eq!(&e[16..32], &[0; 16], "no key or signature");
        let frag = be16(e, 36) as usize;
        let f = &tif[0x30000 + 0x10 * frag..0x30000 + 0x10 * frag + 16];
        let (first, last) = (be16(f, 8) as usize, be16(f, 10) as usize);
        assert_eq!((first, last), (1, 3), "after the block already there");
        let key = mp3::track_key(1, &[0xA5; 16]);
        let at = std::fs::read(dir.join("ATDATA03.HMA")).unwrap();
        let mut back = Vec::new();
        let mut frames = 0;
        for b in first..=last {
            let mut blk = at[b * BLOCK_SIZE..(b + 1) * BLOCK_SIZE].to_vec();
            assert_eq!(&blk[0..4], b"SMPA");
            assert_eq!(&blk[16368..16372], b"SMPA");
            let size = be16(&blk, 8) as usize;
            frames += be16(&blk, 4) as usize;
            mp3::scramble(&mut blk[32..32 + AUDIO_SIZE], size, &key);
            back.extend_from_slice(&blk[32..32 + size]);
        }
        assert_eq!(f[13] as usize, 100 - 2 * 39, "frames in the last block");
        assert_eq!(frames, 100);
        let music: Vec<u8> = mp3::frames(&mp3).unwrap().iter().flat_map(|fr| mp3[fr.start..fr.start + fr.len].to_vec()).collect();
        assert_eq!(back, music);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn writes_a_track_that_decrypts() {
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("dh-himd-test-{stamp}"));
        let dir = root.join("HMDHIFI");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("TRKIDX00.HMA"), &blank_index().tif).unwrap();
        std::fs::write(dir.join("ATDATA00.HMA"), []).unwrap();
        std::fs::write(dir.join("MCLIST00.HMA"), vec![0u8; 0x70 + MACS_SIZE]).unwrap();

        let audio: Vec<u8> = (0..384 * 100).map(|i| (i * 7 % 251) as u8).collect();
        let data_file = root.join("audio.bin");
        std::fs::write(&data_file, &audio).unwrap();
        let t = Prepared {
            title: "Test tone".into(),
            artist: "Disc Harbor".into(),
            album: String::new(),
            format: Format::Atrac3,
            frame_size: 384,
            data_file,
        };
        let mut disc = Disc::open(&root).unwrap();
        let mut s = Session {
            disc_id: [0; 16],
            session_key: [0; 8],
            icv_header: [0; 8],
            generation: 1,
            head_key: [1; 16],
            body_key: [2; 16],
            macs: vec![0; MACS_SIZE],
        };
        write_track(&mut disc, &mut s, &root, &t, &mut |_| {}, &|| false).unwrap();
        disc.save_index().unwrap();

        let list = read_disc(&root);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].title, "Test tone");
        assert_eq!(list[0].artist, "Disc Harbor");
        assert_eq!(list[0].ci, [0, 0x20, 48]);

        let tif = std::fs::read(dir.join("TRKIDX00.HMA")).unwrap();
        let e = &tif[0x8000 + 0x50..0x8000 + 0xa0];
        assert_eq!(&s.macs[0..8], &e[24..32], "signature stored for slot 1");
        // Unwrap the track key (3DES decrypt with the root key).
        let tk = crypto::decrypt_maclist_key(&[&e[16..24], &e[16..24]].concat());
        let frag = be16(e, 36) as usize;
        let f = &tif[0x30000 + 0x10 * frag..0x30000 + 0x10 * frag + 16];
        let (first, last) = (be16(f, 8) as usize, be16(f, 10) as usize);
        let at = std::fs::read(dir.join("ATDATA00.HMA")).unwrap();
        assert_eq!(at.len() % BLOCK_SIZE, 0);
        let per_block = (AUDIO_SIZE - 1) / 384;
        let mut back = Vec::new();
        for b in first..=last {
            let blk = &at[b * BLOCK_SIZE..(b + 1) * BLOCK_SIZE];
            assert_eq!(&blk[0..4], b"A3D ");
            let mut k = [0u8; 8];
            for i in 0..8 {
                k[i] = tk[i] ^ f[i];
            }
            let main = crypto::des_encrypt(&k, &blk[16..24]);
            let frames = if b == last { f[13] as usize + 1 } else { per_block };
            back.extend(cbc_decrypt(&main, &blk[24..32], &blk[32..32 + frames * 384]));
        }
        assert_eq!(back, audio);

        s.finish_files_for_test(&mut disc);
        assert!(dir.join("TRKIDX01.HMA").exists() && dir.join("ATDATA01.HMA").exists() && dir.join("MCLIST01.HMA").exists());
        let ml = std::fs::read(dir.join("MCLIST01.HMA")).unwrap();
        assert_eq!(&ml[0x70..0x78], &s.macs[0..8]);
        let _ = std::fs::remove_dir_all(&root);
    }

    impl Session {
        /// The file part of finishing (everything except talking to the recorder).
        fn finish_files_for_test(&self, disc: &mut Disc) {
            disc.advance_generation(self.generation).unwrap();
            let mut f = std::fs::OpenOptions::new().write(true).open(disc.path("MCLIST")).unwrap();
            f.seek(SeekFrom::Start(0x70)).unwrap();
            f.write_all(&self.macs).unwrap();
        }
    }

    fn add_simple_track(ix: &mut Index, title: &str) -> u16 {
        let frag = ix.add_fragment(&[1; 8], 0, 3, 10).unwrap();
        let frag2 = ix.add_fragment(&[2; 8], 4, 5, 10).unwrap();
        // Chain two fragments, as a track recorded in two pieces would be.
        let at = 0x30000 + 0x10 * frag as usize;
        set16(&mut ix.tif, at + 14, frag2);
        let t = ix.add_string(title, 8).unwrap();
        let a = ix.add_string("Some artist with a long name", 9).unwrap();
        let mut e = [0u8; 0x50];
        e[33..36].copy_from_slice(&[0, 0x20, 48]);
        set16(&mut e, 36, frag);
        set16(&mut e, 40, 100);
        set16(&mut e, 8, t);
        set16(&mut e, 10, a);
        ix.add_track(e).unwrap()
    }

    #[test]
    fn renames_and_wipes() {
        let mut ix = blank_index();
        let free_strings = ix.free_string_chunks();
        add_simple_track(&mut ix, "One");
        add_simple_track(&mut ix, "Two");
        ix.set_disc_title("My Hi-MD disc").unwrap();
        assert_eq!(ix.disc_title(), "My Hi-MD disc");
        ix.set_disc_title("Renamed \u{65e5}\u{672c}").unwrap();
        assert_eq!(ix.disc_title(), "Renamed \u{65e5}\u{672c}");
        ix.rename_track(1, "Second song, renamed").unwrap();
        let list = read_back(&ix.tif);
        assert_eq!(list[1].title, "Second song, renamed");
        assert_eq!(list[0].title, "One");

        ix.wipe();
        assert_eq!(read_back(&ix.tif).len(), 0);
        assert_eq!(ix.disc_title(), "");
        assert_eq!(ix.free_string_chunks(), free_strings, "all names returned to the free list");
        // The disc takes new tracks again afterwards.
        add_simple_track(&mut ix, "After wipe");
        let list = read_back(&ix.tif);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].title, "After wipe");
    }

    #[test]
    fn adds_tracks_that_read_back() {
        let mut ix = blank_index();
        for (n, title) in ["First song", "A much longer second song title that spans chunks"].iter().enumerate() {
            let frag = ix.add_fragment(&[1; 8], 10 * n as u16, 10 * n as u16 + 9, 40).unwrap();
            let t = ix.add_string(title, 8).unwrap();
            let a = ix.add_string("Caf\u{e9} \u{65e5}\u{672c}", 9).unwrap();
            let mut e = [0u8; 0x50];
            e[32] = 0;
            e[33..36].copy_from_slice(&[0, 0x20, 48]);
            set16(&mut e, 36, frag);
            set16(&mut e, 40, 200);
            set16(&mut e, 8, t);
            set16(&mut e, 10, a);
            let slot = ix.add_track(e).unwrap();
            assert_eq!(slot, n as u16 + 1);
        }
        let list = read_back(&ix.tif);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].title, "First song");
        assert_eq!(list[1].title, "A much longer second song title that spans chunks");
        assert_eq!(list[1].artist, "Caf\u{e9} \u{65e5}\u{672c}");
        assert_eq!(list[1].ci, [0, 0x20, 48]);
        assert_eq!(ix.next_free_slot(), 3);
    }

    fn titles(ix: &Index) -> Vec<String> {
        read_back(&ix.tif).into_iter().map(|t| t.title).collect()
    }

    fn g(first: usize, last: usize, title: &str) -> Group {
        Group { first, last, title: title.into() }
    }

    #[test]
    fn groups_are_stored_one_based_and_read_back() {
        let mut ix = blank_index();
        for t in ["A", "B", "C", "D", "E"] {
            add_simple_track(&mut ix, t);
        }
        ix.set_disc_title("Disc").unwrap();
        let free = ix.free_string_chunks();
        ix.set_groups(&[g(3, 4, "Second"), g(0, 1, "First")]).unwrap();
        assert_eq!(ix.groups(), vec![g(0, 1, "First"), g(3, 4, "Second")]);
        assert_eq!((be16(&ix.tif, 0x2108), be16(&ix.tif, 0x210a)), (1, 2), "1-based on the disc");
        assert_eq!(ix.group_count(), 2);
        assert_eq!(ix.disc_title(), "Disc", "the disc title is kept");
        assert!(ix.set_groups(&[g(0, 2, "x"), g(2, 3, "y")]).is_err(), "no overlaps");
        assert!(ix.set_groups(&[g(0, 9, "x")]).is_err(), "only tracks on the disc");
        ix.set_groups(&[]).unwrap();
        assert!(ix.groups().is_empty());
        assert_eq!(ix.free_string_chunks(), free, "group names returned to the free list");
    }

    #[test]
    fn deleting_tracks_closes_up_the_list_and_groups() {
        let mut ix = blank_index();
        let free_strings = ix.free_string_chunks();
        for t in ["A", "B", "C", "D", "E"] {
            add_simple_track(&mut ix, t);
        }
        ix.set_groups(&[g(0, 1, "AB"), g(2, 4, "CDE")]).unwrap();
        ix.delete_tracks(&[1, 3]).unwrap();
        assert_eq!(titles(&ix), ["A", "C", "E"]);
        assert_eq!(ix.groups(), vec![g(0, 0, "AB"), g(1, 2, "CDE")]);
        // A group that loses all its tracks goes.
        ix.delete_tracks(&[0]).unwrap();
        assert_eq!(titles(&ix), ["C", "E"]);
        assert_eq!(ix.groups(), vec![g(0, 1, "CDE")]);
        assert!(ix.delete_tracks(&[5]).is_err());
        ix.delete_tracks(&[0, 1]).unwrap();
        assert!(titles(&ix).is_empty());
        assert!(ix.groups().is_empty());
        assert_eq!(ix.free_string_chunks(), free_strings, "every name returned");
        assert_eq!(ix.last_block_used(), Ok(None));
        // Slots and fragments are free again for new tracks.
        add_simple_track(&mut ix, "New");
        assert_eq!(titles(&ix), ["New"]);
    }

    #[test]
    fn moving_a_track_keeps_its_group() {
        let mut ix = blank_index();
        for t in ["A", "B", "C", "D"] {
            add_simple_track(&mut ix, t);
        }
        ix.set_groups(&[g(1, 2, "BC")]).unwrap();
        ix.move_track(2, 3).unwrap();
        assert_eq!(titles(&ix), ["A", "B", "D", "C"]);
        assert_eq!(ix.groups(), vec![g(1, 1, "BC")], "the longest run that's still together");
        ix.move_track(3, 0).unwrap();
        assert_eq!(titles(&ix), ["C", "A", "B", "D"]);
        ix.move_track(1, 1).unwrap();
        assert!(ix.move_track(0, 4).is_err());
    }

    /// A disc folder with an empty track list and MAC list, for tests.
    fn test_disc(name: &str) -> (PathBuf, PathBuf) {
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("dh-himd-{name}-{stamp}"));
        let dir = root.join("HMDHIFI");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("TRKIDX00.HMA"), &blank_index().tif).unwrap();
        std::fs::write(dir.join("ATDATA00.HMA"), []).unwrap();
        let mut ml = vec![0u8; 0x70 + MACS_SIZE];
        ml[0x40..0x50].copy_from_slice(&[0x3C; 16]);
        std::fs::write(dir.join("MCLIST00.HMA"), ml).unwrap();
        (root, dir)
    }

    fn test_session() -> Session {
        Session { disc_id: [0; 16], session_key: [0; 8], icv_header: [0; 8], generation: 1, head_key: [1; 16], body_key: [2; 16], macs: vec![0; MACS_SIZE] }
    }

    /// Every format written comes back as it went in.
    #[test]
    fn tracks_copy_back_as_they_were_written() {
        let (root, dir) = test_disc("export");
        let mut disc = Disc::open(&root).unwrap();
        let mut s = test_session();
        let pcm: Vec<u8> = (0..64 * 600).map(|i| (i * 13 % 256) as u8).collect();
        let lp4: Vec<u8> = (0..192 * 200).map(|i| (i * 7 % 251) as u8).collect();
        let a3p: Vec<u8> = (0..1488 * 30).map(|i| (i * 3 % 241) as u8).collect();
        let mut add = |name: &str, format, frame_size, data: &[u8]| {
            let data_file = root.join(name);
            std::fs::write(&data_file, data).unwrap();
            let t = Prepared { title: name.into(), artist: "Artist".into(), album: "Album".into(), format, frame_size, data_file };
            write_track(&mut disc, &mut s, &root, &t, &mut |_| {}, &|| false).unwrap();
        };
        add("pcm", Format::Pcm, 64, &pcm);
        add("lp4", Format::Atrac3, 192, &lp4);
        add("a3p", Format::Atrac3plus, 1488, &a3p);
        let mp3 = mp3::tests::sample_mp3(60);
        add("mp3", Format::Mp3, 0, &mp3);
        disc.save_index().unwrap();

        let out = root.join("out");
        std::fs::create_dir_all(&out).unwrap();
        let items: Vec<Export> = ["1.wav", "2.wav", "3.oma", "4.mp3"].iter().enumerate().map(|(pos, f)| Export { pos, file: out.join(f) }).collect();
        let r = export_tracks(&root, &items, &mut |_, _| {}, &|_| false).unwrap();
        assert!(r.iter().all(|x| x.is_ok()), "{r:?}");

        let wav = std::fs::read(out.join("1.wav")).unwrap();
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(wav.len(), 44 + pcm.len());
        let swapped: Vec<u8> = pcm.chunks_exact(2).flat_map(|s| [s[1], s[0]]).collect();
        assert_eq!(&wav[44..], &swapped[..], "little-endian samples");

        let a3 = std::fs::read(out.join("2.wav")).unwrap();
        assert_eq!(u16::from_le_bytes([a3[20], a3[21]]), 0x270);
        assert_eq!(u16::from_le_bytes([a3[32], a3[33]]), 192, "LP4 frames");
        assert_eq!(u16::from_le_bytes([a3[44], a3[45]]), 1, "LP4 is joint stereo");
        assert_eq!(&a3[60..], &lp4[..]);

        let oma = std::fs::read(out.join("3.oma")).unwrap();
        assert_eq!(&oma[0..3], b"ea3");
        assert_eq!(&oma[3072..3075], b"EA3");
        assert_eq!(oma[3072 + 32], 1, "ATRAC3plus");
        assert_eq!(((((oma[3072 + 34] as usize) << 8) | oma[3072 + 35] as usize) & 0x3ff) * 8 + 8, 1488);
        assert_eq!(&oma[3072 + 96..], &a3p[..]);

        let back = std::fs::read(out.join("4.mp3")).unwrap();
        let music: Vec<u8> = mp3::frames(&mp3).unwrap().iter().flat_map(|fr| mp3[fr.start..fr.start + fr.len].to_vec()).collect();
        assert_eq!(back, music);
        assert!(!out.join("1.part").exists());

        // Cancelled and missing tracks say so, and leave no file behind.
        let r = export_tracks(&root, &[Export { pos: 9, file: out.join("x.wav") }, Export { pos: 0, file: out.join("y.wav") }], &mut |_, _| {}, &|i| i == 1).unwrap();
        assert!(r[0].is_err());
        assert_eq!(r[1].as_ref().unwrap_err(), CANCELLED);
        assert!(!out.join("x.wav").exists() && !out.join("y.wav").exists());
        let _ = std::fs::remove_dir_all(&root);
        let _ = dir;
    }

    #[test]
    fn deleting_the_last_tracks_gives_their_space_back() {
        let (root, dir) = test_disc("delete");
        let mut disc = Disc::open(&root).unwrap();
        let mut s = test_session();
        for name in ["one", "two", "three"] {
            let data_file = root.join(name);
            std::fs::write(&data_file, vec![7u8; 64 * 600]).unwrap();
            let t = Prepared { title: name.into(), artist: String::new(), album: String::new(), format: Format::Pcm, frame_size: 64, data_file };
            write_track(&mut disc, &mut s, &root, &t, &mut |_| {}, &|| false).unwrap();
        }
        disc.save_index().unwrap();
        let ml = std::fs::read(dir.join("MCLIST00.HMA")).unwrap();
        let size = || std::fs::metadata(dir.join("ATDATA00.HMA")).unwrap().len();
        let per_track = size() / 3;
        // A track in the middle: its audio stays (nothing after it moves).
        delete_tracks(&root, &[1]).unwrap();
        assert_eq!(read_disc(&root).iter().map(|t| t.title.clone()).collect::<Vec<_>>(), ["one", "three"]);
        assert_eq!(size(), 3 * per_track);
        // The last one: the end of the audio file goes, up to the last track still there.
        delete_tracks(&root, &[1]).unwrap();
        assert_eq!(size(), per_track);
        assert_eq!(std::fs::read(dir.join("MCLIST00.HMA")).unwrap(), ml, "MAC list untouched: no signing needed");
        let r = export_tracks(&root, &[Export { pos: 0, file: root.join("one.wav") }], &mut |_, _| {}, &|_| false).unwrap();
        assert!(r[0].is_ok(), "the track left still reads back");
        delete_tracks(&root, &[0]).unwrap();
        assert_eq!(size(), 0);
        let _ = std::fs::remove_dir_all(&root);
    }
}
