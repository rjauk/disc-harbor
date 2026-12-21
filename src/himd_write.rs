//! Writing tracks to a Hi-MD disc (recorder in Hi-MD mode, mounted as a drive).
//!
//! Ported from the open-source himd-js library by asivery (GPL-2.0), the
//! library behind Web MiniDisc Pro. It builds on the linux-minidisc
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

use serde::{Deserialize, Serialize};

use crate::himd_crypto as crypto;
use crate::himd_scsi::{Drive, ScsiError};

const BLOCK_SIZE: usize = 0x4000;
/// Hi-MD writing is part of this build.
pub const AVAILABLE: bool = true;

const AUDIO_SIZE: usize = 0x3fc0;
const INDEX_SIZE: usize = 0x50000;
const MACS_SIZE: usize = 32000;

/// The formats Disc Harbor can write to Hi-MD.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum HimdMode {
    /// Uncompressed CD quality.
    Pcm,
    /// ATRAC3plus at 352 kbps.
    Atrac3Plus352,
    /// ATRAC3 at 132 kbps.
    Lp2,
    /// ATRAC3 at 66 kbps.
    Lp4,
}

impl HimdMode {
    pub const ALL: [HimdMode; 4] = [HimdMode::Pcm, HimdMode::Atrac3Plus352, HimdMode::Lp2, HimdMode::Lp4];

    pub fn short(self) -> &'static str {
        match self {
            HimdMode::Pcm => "PCM",
            HimdMode::Atrac3Plus352 => "ATRAC3plus 352",
            HimdMode::Lp2 => "LP2",
            HimdMode::Lp4 => "LP4",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            HimdMode::Pcm => "PCM (lossless, CD quality)",
            HimdMode::Atrac3Plus352 => "ATRAC3plus 352 kbps",
            HimdMode::Lp2 => "LP2 (ATRAC3 132 kbps)",
            HimdMode::Lp4 => "LP4 (ATRAC3 66 kbps)",
        }
    }
    pub fn note(self) -> &'static str {
        match self {
            HimdMode::Pcm => "Lossless, about 94 min per 1 GB disc",
            HimdMode::Atrac3Plus352 => "Near-CD, about 6.5 h per 1 GB disc",
            HimdMode::Lp2 => "About 17 h per 1 GB disc",
            HimdMode::Lp4 => "About 34 h per 1 GB disc",
        }
    }
    /// Bytes of disc per second of music (for estimates).
    pub fn bytes_per_sec(self) -> f64 {
        match self {
            HimdMode::Pcm => 176_400.0,
            HimdMode::Atrac3Plus352 => 44_100.0,
            HimdMode::Lp2 => 16_538.0,
            HimdMode::Lp4 => 8_269.0,
        }
    }
    pub fn needs_encoder(self) -> bool {
        self != HimdMode::Pcm
    }
}

/// A track ready to go onto the disc: audio already in the disc's format.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Prepared {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub codec_id: u8,
    pub codec_info: [u8; 5],
    pub frame_size: usize,
    /// Raw frames (PCM: 16-bit big-endian stereo), in a temporary file.
    pub data_file: PathBuf,
}

/// Turn a music file into the format for the disc.
pub fn prepare(path: &Path, mode: HimdMode, title: &str, artist: &str, album: &str, encoder: &str) -> Result<Prepared, String> {
    let pcm = crate::audio::decode_to_cd_pcm(path)?;
    let (codec_id, codec_info, frame_size, data) = match mode {
        HimdMode::Pcm => {
            let mut b = Vec::with_capacity(pcm.len() * 2);
            for s in &pcm {
                b.extend_from_slice(&s.to_be_bytes());
            }
            // Codec bytes as himd-js writes them for PCM.
            (0x80, [6, 40, 7, 0, 0], 64, b)
        }
        HimdMode::Atrac3Plus352 => {
            let e = crate::encoder::encode_pcm_codec(&pcm, "atrac3plus", encoder)?;
            if e.codec != 1 {
                return Err("The encoder didn't produce ATRAC3plus".into());
            }
            let ci = [0, 0x20 | 0x08, (e.frame_size / 8 - 1) as u8, 0, 0];
            (1, ci, e.frame_size, e.data)
        }
        HimdMode::Lp2 | HimdMode::Lp4 => {
            let codec = if mode == HimdMode::Lp2 { "atrac3" } else { "atrac3_lp4" };
            let e = crate::encoder::encode_pcm_codec(&pcm, codec, encoder)?;
            if e.codec != 0 {
                return Err("The encoder didn't produce ATRAC3".into());
            }
            let ci = [if e.frame_size == 192 { 2 } else { 0 }, 0x20, (e.frame_size / 8) as u8, 0, 0];
            (0, ci, e.frame_size, e.data)
        }
    };
    if data.len() < frame_size {
        return Err("The track is too short".into());
    }
    let dir = std::env::temp_dir().join("disc-harbor");
    let _ = std::fs::create_dir_all(&dir);
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let data_file = dir.join(format!("himd-{stamp}.bin"));
    std::fs::write(&data_file, &data).map_err(|e| format!("Couldn't write a temporary file: {e}"))?;
    Ok(Prepared {
        title: title.to_string(),
        artist: artist.to_string(),
        album: album.to_string(),
        codec_id,
        codec_info,
        frame_size,
        data_file,
    })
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
        crate::himd::string(&self.tif, be16(&self.tif, 0x2104))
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
        let main = crypto::main_key();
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
        let icv = drive.read_icv()?;
        let mut header = icv.header;
        header[1] = 0x20;
        let generation = be32(&header, 4).wrapping_add(1);
        header[4..8].copy_from_slice(&generation.to_be_bytes());
        let session_key = crypto::retail_mac(&[&s2.disc_id[..], &s2.mac, &host_mac].concat(), &main);

        let mut f = std::fs::File::open(disc.path("MCLIST")).map_err(|e| ScsiError::Other(format!("Couldn't open the disc's MAC list: {e}")))?;
        let mut ml = Vec::new();
        f.read_to_end(&mut ml).map_err(|e| ScsiError::Other(format!("Couldn't read the disc's MAC list: {e}")))?;
        if ml.len() < 0x70 + MACS_SIZE {
            return Err(ScsiError::Other("The disc's MAC list is too short".into()));
        }
        if ml[0x38..0x3c] != [0, 1, 0, 0x12] {
            return Err(ScsiError::Other("This disc was signed with a key set Disc Harbor doesn't know".into()));
        }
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
        self.finish_files(disc).map_err(FinishError::BeforeSigning)?;
        drive.flush();
        let mac = crypto::icv_mac(&[&self.icv_header[..], &self.new_icv()].concat(), &self.session_key);
        drive.write_icv(&self.icv_header, &self.new_icv(), &mac).map_err(|e| FinishError::Signing(e.to_string()))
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

/// %APPDATA%\DiscHarbor\himd (the log and the backups).
pub fn safety_dir() -> Option<PathBuf> {
    if cfg!(test) {
        return Some(std::env::temp_dir().join("dh-himd-test-safety"));
    }
    dirs::config_dir().map(|d| d.join("DiscHarbor").join("himd"))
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
    let Some(dir) = safety_dir() else { return };
    let _ = std::fs::create_dir_all(&dir);
    let p = dir.join("himd-log.txt");
    if std::fs::metadata(&p).map(|m| m.len() > 1 << 20).unwrap_or(false) {
        let _ = std::fs::rename(&p, dir.join("himd-log-old.txt"));
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&p) {
        let _ = writeln!(f, "{} UTC  {line}", clock(crate::library::now_secs()));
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
            let b = root.join(format!("{}-{what}", clock(crate::library::now_secs()).replace([':', ' '], "-")));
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

/// Save the track list and sign; if that can't be finished, put the disc
/// back the way it was (when the recorder still trusts the old files).
fn finish_or_undo(drive: &Drive, disc: &mut Disc, session: &Session, snap: &Snapshot) -> Result<(), String> {
    let r = disc.save_index().map_err(FinishError::BeforeSigning).and_then(|_| session.finish(drive, disc));
    let (e, undo) = match r {
        Ok(()) => {
            log(&format!("  signed: generation {} written to the recorder; files are now {:02X}", session.generation, disc.datanum));
            return Ok(());
        }
        Err(FinishError::BeforeSigning(e)) => {
            log(&format!("  failed before signing: {e}"));
            (e, true)
        }
        Err(FinishError::Signing(e)) => {
            log(&format!("  signing failed: {e}"));
            // Did the new signature arrive anyway?
            match drive.read_icv() {
                Ok(icv) if be32(&icv.header, 4) == session.generation => {
                    log("  the recorder has the new signature after all; keeping the new files");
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
    let saved = snap.backup.as_ref().map(|b| format!(" A copy of the disc's track list is in {}.", b.display())).unwrap_or_default();
    if !undo {
        return Err(format!("{e}. Don't record anything else on this disc until it's been checked in the recorder.{saved}"));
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

/// Write one track's blocks and add it to the track list.
fn write_track(disc: &mut Disc, session: &mut Session, root: &Path, t: &Prepared, progress: &mut dyn FnMut(f32), cancelled: &dyn Fn() -> bool) -> Result<(), String> {
    let data = std::fs::read(&t.data_file).map_err(|e| format!("Couldn't read the prepared audio: {e}"))?;
    let fs = t.frame_size;
    let (kind, mcode, max_bytes): (&[u8; 4], u16, usize) = match t.codec_id {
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
    let (spf, rate) = match t.codec_id {
        0x80 => (16.0, 44100.0),
        0x00 => (1024.0, 44100.0),
        _ => (2048.0, 44100.0),
    };
    let secs = ((data.len().div_ceil(fs)) as f64 * spf / rate).min(65535.0) as u16;
    let content_id: [u8; 20] = [1, 15, 80, 0, 0, 4, 0, 0, 0, 21, 109, 95, 56, 45, 48, 211, 105, 13, 174, 166];
    let mut entry = [0u8; 0x50];
    entry[4..8].copy_from_slice(&0x0001_0012u32.to_be_bytes());
    entry[32] = t.codec_id;
    entry[33..36].copy_from_slice(&t.codec_info[..3]);
    entry[44..46].copy_from_slice(&t.codec_info[3..]);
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
    // Blocks go out in 1 MB runs.
    const RUN: usize = 64;
    let mut run: Vec<u8> = Vec::with_capacity(RUN * BLOCK_SIZE);
    let mut block = vec![0u8; BLOCK_SIZE];
    for (n, chunk) in data[..total_frames * fs].chunks(frames_per_block * fs).enumerate() {
        if cancelled() {
            return Err(undo(&f, crate::device::CANCELLED.into()));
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
    let mut disc = Disc::open(root).map_err(BatchError::Failed)?;
    let drive = match Drive::open(root) {
        Ok(d) => d,
        Err(ScsiError::NeedsAdmin) => return Err(BatchError::NeedsAdmin),
        Err(e) => return Err(BatchError::Failed(e.to_string())),
    };
    let mut session = match Session::start(&drive, &disc) {
        Ok(s) => s,
        Err(ScsiError::NeedsAdmin) => return Err(BatchError::NeedsAdmin),
        Err(e) => {
            log(&format!("write on {}: handshake failed: {e}", root.display()));
            return Err(BatchError::Failed(e.to_string()));
        }
    };
    log_start(&format!("write of {} track(s)", tracks.len()), root, &disc, &session);
    let snap = Snapshot::take(&disc, "write").map_err(|e| {
        log(&format!("  stopped: {e}"));
        BatchError::Failed(e)
    })?;
    let mut results = Vec::new();
    let mut stop: Option<String> = None;
    for (i, t) in tracks.iter().enumerate() {
        if cancelled(i) {
            results.push(Err(crate::device::CANCELLED.to_string()));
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
    if let Err(e) = finish_or_undo(&drive, &mut disc, &session, &snap) {
        let msg = format!("Finishing the disc failed: {e}");
        return Ok(results.into_iter().map(|r| r.and(Err(msg.clone()))).collect());
    }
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

/// Erase every track on the disc. Other files stored on the disc are kept.
pub fn wipe(root: &Path) -> Result<(), BatchError> {
    let mut disc = Disc::open(root).map_err(BatchError::Failed)?;
    let drive = match Drive::open(root) {
        Ok(d) => d,
        Err(ScsiError::NeedsAdmin) => return Err(BatchError::NeedsAdmin),
        Err(e) => return Err(BatchError::Failed(e.to_string())),
    };
    let mut session = match Session::start(&drive, &disc) {
        Ok(s) => s,
        Err(ScsiError::NeedsAdmin) => return Err(BatchError::NeedsAdmin),
        Err(e) => {
            log(&format!("erase on {}: handshake failed: {e}", root.display()));
            return Err(BatchError::Failed(e.to_string()));
        }
    };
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

/// Erase the disc from a second copy of the app with admin rights.
#[cfg(target_os = "windows")]
pub fn wipe_elevated(root: &Path) -> Result<(), String> {
    run_elevated(&mut Job { root: root.to_path_buf(), tracks: Vec::new(), wipe: true, cancel_file: None }, &|_| false).map(|_| ())
}

/// Run a batch in a second copy of the app with admin rights (Windows asks first).
/// Cancelled tracks are passed on to it through a small file it keeps checking.
#[cfg(target_os = "windows")]
pub fn write_batch_elevated(root: &Path, tracks: &[Prepared], cancelled: &dyn Fn(usize) -> bool) -> Result<Vec<Result<(), String>>, String> {
    let r = run_elevated(&mut Job { root: root.to_path_buf(), tracks: tracks.to_vec(), wipe: false, cancel_file: None }, cancelled)?;
    Ok(r.into_iter()
        .map(|e| match e {
            None => Ok(()),
            Some(m) => Err(m),
        })
        .collect())
}

#[cfg(target_os = "windows")]
fn run_elevated(job: &mut Job, cancelled: &dyn Fn(usize) -> bool) -> Result<Vec<Option<String>>, String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, WAIT_TIMEOUT};
    use windows_sys::Win32::System::Threading::WaitForSingleObject;
    use windows_sys::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};

    let dir = std::env::temp_dir().join("disc-harbor");
    let _ = std::fs::create_dir_all(&dir);
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    let job_file = dir.join(format!("himd-job-{stamp}.json"));
    let result_file = dir.join(format!("himd-result-{stamp}.json"));
    let cancel_file = dir.join(format!("himd-cancel-{stamp}.txt"));
    job.cancel_file = Some(cancel_file.clone());
    std::fs::write(&job_file, serde_json::to_vec(job).unwrap_or_default()).map_err(|e| format!("Couldn't write a temporary file: {e}"))?;

    let exe = std::env::current_exe().map_err(|e| format!("Couldn't find the app's own program file: {e}"))?;
    let params = format!("--himd-write \"{}\" \"{}\"", job_file.display(), result_file.display());
    let wide = |s: &std::ffi::OsStr| s.encode_wide().chain(Some(0)).collect::<Vec<u16>>();
    let verb = wide("runas".as_ref());
    let file = wide(exe.as_os_str());
    let args = wide(params.as_ref());
    unsafe {
        let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_NOCLOSEPROCESS;
        info.lpVerb = verb.as_ptr();
        info.lpFile = file.as_ptr();
        info.lpParameters = args.as_ptr();
        info.nShow = 0;
        if ShellExecuteExW(&mut info) == 0 {
            let _ = std::fs::remove_file(&job_file);
            let err = GetLastError();
            return Err(if err == 1223 {
                "Writing to the Hi-MD disc was cancelled (Windows asked for permission and it wasn't given).".into()
            } else {
                format!("Couldn't start the Hi-MD writer (Windows error {err}).")
            });
        }
        if !info.hProcess.is_null() {
            let mut told = 0usize;
            while WaitForSingleObject(info.hProcess, 300) == WAIT_TIMEOUT {
                let list: Vec<String> = (0..job.tracks.len()).filter(|i| cancelled(*i)).map(|i| i.to_string()).collect();
                if list.len() != told {
                    told = list.len();
                    let _ = std::fs::write(&cancel_file, list.join("\n"));
                }
            }
            CloseHandle(info.hProcess);
        }
    }
    let _ = std::fs::remove_file(&job_file);
    let _ = std::fs::remove_file(&cancel_file);
    let out = std::fs::read(&result_file).map_err(|_| "The Hi-MD writer didn't report back.".to_string())?;
    let _ = std::fs::remove_file(&result_file);
    let r: Result<Vec<Option<String>>, String> = serde_json::from_slice(&out).map_err(|_| "The Hi-MD writer's report was unreadable.".to_string())?;
    r
}

#[derive(Serialize, Deserialize)]
struct Job {
    root: PathBuf,
    tracks: Vec<Prepared>,
    #[serde(default)]
    wipe: bool,
    /// Lists the cancelled tracks (one position per line), written by the app.
    #[serde(default)]
    cancel_file: Option<PathBuf>,
}

/// Reads the cancel file at most a few times a second.
struct CancelFile {
    path: Option<PathBuf>,
    last: std::cell::Cell<Option<std::time::Instant>>,
    seen: std::cell::RefCell<std::collections::HashSet<usize>>,
}

impl CancelFile {
    fn is(&self, i: usize) -> bool {
        let Some(p) = &self.path else { return false };
        let due = self.last.get().map(|t| t.elapsed() > std::time::Duration::from_millis(250)).unwrap_or(true);
        if due {
            self.last.set(Some(std::time::Instant::now()));
            if let Ok(s) = std::fs::read_to_string(p) {
                self.seen.borrow_mut().extend(s.lines().filter_map(|l| l.trim().parse::<usize>().ok()));
            }
        }
        self.seen.borrow().contains(&i)
    }
}

/// Runs in the elevated helper process.
pub fn helper_main(job_file: &str, result_file: &str) -> i32 {
    let out: Result<Vec<Option<String>>, String> = match std::fs::read(job_file).ok().and_then(|b| serde_json::from_slice::<Job>(&b).ok()) {
        None => Err("The Hi-MD writer couldn't read its job.".into()),
        Some(job) if job.wipe => match wipe(&job.root) {
            Ok(()) => Ok(Vec::new()),
            Err(BatchError::NeedsAdmin) => Err("Windows refused access to the recorder even with permission.".into()),
            Err(BatchError::Failed(e)) => Err(e),
        },
        Some(job) => match {
            let cf = CancelFile { path: job.cancel_file.clone(), last: Default::default(), seen: Default::default() };
            write_batch(&job.root, &job.tracks, &mut |_, _| {}, &|i| cf.is(i))
        } {
            Ok(v) => Ok(v.into_iter().map(|r| r.err()).collect()),
            Err(BatchError::NeedsAdmin) => Err("Windows refused access to the recorder even with permission.".into()),
            Err(BatchError::Failed(e)) => Err(e),
        },
    };
    let code = if out.is_ok() { 0 } else { 1 };
    let _ = std::fs::write(result_file, serde_json::to_vec(&out).unwrap_or_default());
    code
}

#[cfg(test)]
mod tests {
    use super::*;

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
            codec_id: 0,
            codec_info: [0, 0x20, 48, 0, 0],
            frame_size: 384,
            data_file,
        };
        let mut disc = Disc::open(&root).unwrap();
        let mut s = Session { disc_id: [0; 16], session_key: [0; 8], icv_header: [0; 8], generation: 1, head_key: [1; 16], body_key: [2; 16], macs: vec![0; MACS_SIZE] };
        // Stop after the first 1 MB run has gone out (over 64 blocks of audio).
        let blocks = std::cell::Cell::new(0);
        let r = write_track(&mut disc, &mut s, &root, &t, &mut |_| blocks.set(blocks.get() + 1), &|| blocks.get() >= 1);
        assert_eq!(r.unwrap_err(), crate::device::CANCELLED);
        assert_eq!(blocks.get(), 1, "one run was written before the cancel");
        assert_eq!(std::fs::metadata(dir.join("ATDATA00.HMA")).unwrap().len(), 0, "half-written audio removed");
        disc.save_index().unwrap();
        assert!(crate::himd::open(&root).unwrap().tracks.is_empty(), "no track added");
        let _ = std::fs::remove_dir_all(&root);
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
        let t = Prepared { title: "Undo".into(), artist: String::new(), album: String::new(), codec_id: 0, codec_info: [0, 0x20, 48, 0, 0], frame_size: 384, data_file };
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
        assert!(crate::himd::open(&root).unwrap().tracks.is_empty());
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
            codec_id: 0,
            codec_info: [0, 0x20, 48, 0, 0],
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

        let list = crate::himd::open(&root).unwrap().tracks;
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].title, "Test tone");
        assert_eq!(list[0].artist, "Disc Harbor");
        assert_eq!(list[0].format(), "LP2");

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
        let list = crate::himd::parse_index(&ix.tif).unwrap();
        assert_eq!(list[1].title, "Second song, renamed");
        assert_eq!(list[0].title, "One");

        ix.wipe();
        assert_eq!(crate::himd::parse_index(&ix.tif).unwrap().len(), 0);
        assert_eq!(ix.disc_title(), "");
        assert_eq!(ix.free_string_chunks(), free_strings, "all names returned to the free list");
        // The disc takes new tracks again afterwards.
        add_simple_track(&mut ix, "After wipe");
        let list = crate::himd::parse_index(&ix.tif).unwrap();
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
        let list = crate::himd::parse_index(&ix.tif).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].title, "First song");
        assert_eq!(list[1].title, "A much longer second song title that spans chunks");
        assert_eq!(list[1].artist, "Caf\u{e9} \u{65e5}\u{672c}");
        assert_eq!(list[1].format(), "LP2");
        assert_eq!(ix.next_free_slot(), 3);
    }
}
