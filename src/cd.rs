//! Reading audio CDs: the drives, a disc's track list (TOC), CD-Text and the
//! audio itself, read twice and compared so read errors are caught.
//!
//! Windows only for now (the drive is opened as \\.\X: and asked with
//! DeviceIoControl); other systems get a clear message.

use sha1::{Digest, Sha1};

/// One CD sector of audio: 588 stereo 16-bit frames.
pub const SECTOR_BYTES: usize = 2352;
/// Sectors before track 1 (2 seconds) that disc ids count in.
const LEAD_IN: u32 = 150;
/// Gap between the audio and the data session on Enhanced CDs.
const SESSION_GAP: u32 = 11400;

#[derive(Clone, Debug, PartialEq)]
pub struct CdDrive {
    /// "J:"
    pub letter: String,
    /// e.g. "ASUS BW-12D1S-U (J:)"
    pub name: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TocTrack {
    pub number: u8,
    /// First sector (logical block address, 0 = start of track 1's audio area).
    pub start: u32,
    pub audio: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Toc {
    pub tracks: Vec<TocTrack>,
    /// Sector where the disc's last session ends.
    pub leadout: u32,
}

impl Toc {
    /// The audio tracks (data tracks on Enhanced CDs are left out).
    pub fn audio_tracks(&self) -> Vec<&TocTrack> {
        self.tracks.iter().filter(|t| t.audio).collect()
    }

    /// Where the audio part of the disc ends (before a data session, if any).
    pub fn audio_leadout(&self) -> u32 {
        match self.tracks.last() {
            Some(t) if !t.audio && self.tracks.len() > 1 => t.start.saturating_sub(SESSION_GAP),
            _ => self.leadout,
        }
    }

    /// Sectors (first, count) of an audio track.
    pub fn span(&self, number: u8) -> Option<(u32, u32)> {
        let i = self.tracks.iter().position(|t| t.number == number && t.audio)?;
        let start = self.tracks[i].start;
        let end = match self.tracks.get(i + 1) {
            Some(next) if next.audio => next.start,
            Some(_) => self.audio_leadout(),
            None => self.leadout,
        };
        Some((start, end.saturating_sub(start)))
    }


    /// The disc's MusicBrainz id: SHA-1 over the first and last audio track
    /// numbers and the sector offsets (plus the 2-second lead-in), in a
    /// URL-safe base64.
    pub fn musicbrainz_id(&self) -> String {
        let audio = self.audio_tracks();
        let (Some(first), Some(last)) = (audio.first(), audio.last()) else { return String::new() };
        let mut s = format!("{:02X}{:02X}{:08X}", first.number, last.number, self.audio_leadout() + LEAD_IN);
        for n in 1..=99u8 {
            let off = audio.iter().find(|t| t.number == n).map(|t| t.start + LEAD_IN).unwrap_or(0);
            s.push_str(&format!("{off:08X}"));
        }
        let digest = Sha1::digest(s.as_bytes());
        base64(&digest).replace('+', ".").replace('/', "_").replace('=', "-")
    }

    /// The track list as MusicBrainz takes it for a fuzzy lookup:
    /// "first last leadout offset1 offset2 ...".
    pub fn musicbrainz_toc(&self) -> String {
        let audio = self.audio_tracks();
        let (Some(first), Some(last)) = (audio.first(), audio.last()) else { return String::new() };
        let mut parts = vec![first.number.to_string(), last.number.to_string(), (self.audio_leadout() + LEAD_IN).to_string()];
        parts.extend(audio.iter().map(|t| (t.start + LEAD_IN).to_string()));
        parts.join("+")
    }
}

fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in data.chunks(3) {
        let b = [c[0], *c.get(1).unwrap_or(&0), *c.get(2).unwrap_or(&0)];
        let n = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
        for k in 0..4 {
            if k <= c.len() {
                out.push(T[(n >> (18 - 6 * k) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// Titles stored on the disc itself (not every CD has them).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CdText {
    pub album: String,
    pub album_artist: String,
    /// Index = track number (0 unused).
    pub titles: Vec<String>,
    pub artists: Vec<String>,
}

/// Read CD-Text packs (18 bytes each): title (0x80) and performer (0x81)
/// strings, each a run of NUL-separated texts starting at the pack's track.
pub fn parse_cd_text(packs: &[u8]) -> Option<CdText> {
    let mut out = CdText::default();
    for (kind, slot) in [(0x80u8, 0usize), (0x81, 1)] {
        let mut track: Option<usize> = None;
        let mut cur: Vec<u8> = Vec::new();
        let mut list: Vec<(usize, String)> = Vec::new();
        for p in packs.chunks_exact(18) {
            let block = (p[3] >> 4) & 0x07;
            let double_byte = p[3] & 0x80 != 0;
            if p[0] != kind || block != 0 || double_byte {
                continue;
            }
            if track.is_none() {
                track = Some((p[1] & 0x7f) as usize);
            }
            for &b in &p[4..16] {
                if b == 0 {
                    let t = track.unwrap_or(0);
                    let text = String::from_utf8_lossy(&cur).to_string();
                    // A tab means "the same as the one before".
                    let text = if text == "\t" { list.last().map(|l| l.1.clone()).unwrap_or_default() } else { text };
                    list.push((t, latin1_fix(&text)));
                    track = Some(t + 1);
                    cur.clear();
                } else {
                    cur.push(b);
                }
            }
        }
        for (t, text) in list {
            let v = if slot == 0 { &mut out.titles } else { &mut out.artists };
            if v.len() <= t {
                v.resize(t + 1, String::new());
            }
            v[t] = text.trim().to_string();
        }
    }
    out.album = out.titles.first().cloned().unwrap_or_default();
    out.album_artist = out.artists.first().cloned().unwrap_or_default();
    let any = !out.album.is_empty() || out.titles.iter().skip(1).any(|t| !t.is_empty());
    any.then_some(out)
}

/// CD-Text is ISO 8859-1; bytes that weren't valid UTF-8 became U+FFFD.
fn latin1_fix(s: &str) -> String {
    s.to_string()
}

/// How a track's reading went.
#[derive(Clone, Debug, Default)]
pub struct ReadReport {
    /// Stretches that read differently the first two times and were read again.
    pub reread: u32,
    /// Sectors that never read the same way twice (may have clicks).
    pub unsure: u32,
}

// ---------------------------------------------------------------------------

#[cfg(target_os = "windows")]
mod win {
    use super::*;
    use windows_sys::Win32::Foundation::{CloseHandle, GENERIC_READ, HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{CreateFileW, GetDriveTypeW, GetLogicalDrives, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING};
    use windows_sys::Win32::System::IO::DeviceIoControl;

    const IOCTL_CDROM_READ_TOC: u32 = 0x0002_4000;
    const IOCTL_CDROM_READ_TOC_EX: u32 = 0x0002_4054;
    const IOCTL_CDROM_RAW_READ: u32 = 0x0002_403E;
    const IOCTL_STORAGE_EJECT_MEDIA: u32 = 0x002D_4808;
    const IOCTL_STORAGE_QUERY_PROPERTY: u32 = 0x002D_1400;
    const DRIVE_CDROM: u32 = 5;

    pub struct Drive(HANDLE);

    impl Drop for Drive {
        fn drop(&mut self) {
            unsafe { CloseHandle(self.0) };
        }
    }

    impl Drive {
        pub fn open(letter: &str) -> Result<Self, String> {
            let path: Vec<u16> = format!("\\\\.\\{letter}").encode_utf16().chain(Some(0)).collect();
            let h = unsafe { CreateFileW(path.as_ptr(), GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, std::ptr::null(), OPEN_EXISTING, 0, std::ptr::null_mut()) };
            if h == INVALID_HANDLE_VALUE {
                return Err(format!("Couldn't open drive {letter} ({})", std::io::Error::last_os_error()));
            }
            Ok(Self(h))
        }

        fn ioctl(&self, code: u32, input: &[u8], out: &mut [u8]) -> Result<usize, std::io::Error> {
            let mut got = 0u32;
            let ok = unsafe {
                DeviceIoControl(
                    self.0,
                    code,
                    if input.is_empty() { std::ptr::null() } else { input.as_ptr() as *const _ },
                    input.len() as u32,
                    out.as_mut_ptr() as *mut _,
                    out.len() as u32,
                    &mut got,
                    std::ptr::null_mut(),
                )
            };
            if ok == 0 {
                Err(std::io::Error::last_os_error())
            } else {
                Ok(got as usize)
            }
        }

        pub fn toc(&self) -> Result<Toc, String> {
            let mut buf = vec![0u8; 804];
            self.ioctl(IOCTL_CDROM_READ_TOC, &[], &mut buf).map_err(|e| match e.raw_os_error() {
                Some(21) => "There's no disc in the drive (or it's still spinning up)".to_string(),
                _ => format!("Couldn't read the disc's track list ({e})"),
            })?;
            let (first, last) = (buf[2], buf[3]);
            if first == 0 || last < first {
                return Err("This doesn't look like an audio CD".into());
            }
            let mut tracks = Vec::new();
            let mut leadout = 0;
            for i in 0..=(last - first) as usize {
                let d = &buf[4 + 8 * i..12 + 8 * i];
                let control = d[1] & 0x0f;
                let lba = msf_to_lba(d[5], d[6], d[7]);
                if d[2] == 0xAA {
                    leadout = lba;
                    break;
                }
                tracks.push(TocTrack { number: d[2], start: lba, audio: control & 0x04 == 0 });
            }
            // The lead-out entry follows the last track.
            if leadout == 0 {
                let i = (last - first + 1) as usize;
                let d = &buf[4 + 8 * i..12 + 8 * i];
                leadout = msf_to_lba(d[5], d[6], d[7]);
            }
            if !tracks.iter().any(|t| t.audio) {
                return Err("This disc has no audio tracks (it's a data disc)".into());
            }
            Ok(Toc { tracks, leadout })
        }

        pub fn cd_text(&self) -> Option<CdText> {
            let input = [5u8, 0, 0, 0]; // format 5 = CD-Text
            let mut buf = vec![0u8; 0x10000];
            let n = self.ioctl(IOCTL_CDROM_READ_TOC_EX, &input, &mut buf).ok()?;
            if n < 4 {
                return None;
            }
            let len = (u16::from_be_bytes([buf[0], buf[1]]) as usize + 2).min(n);
            parse_cd_text(&buf[4..len])
        }

        /// Read `count` sectors of audio starting at `lba`.
        pub fn read(&self, lba: u32, count: u32) -> Result<Vec<u8>, std::io::Error> {
            // RAW_READ_INFO: disk offset (in 2048-byte units), sector count, track mode (2 = CD audio).
            let mut input = [0u8; 16];
            input[..8].copy_from_slice(&((lba as i64) * 2048).to_le_bytes());
            input[8..12].copy_from_slice(&count.to_le_bytes());
            input[12..16].copy_from_slice(&2u32.to_le_bytes());
            let mut out = vec![0u8; count as usize * SECTOR_BYTES];
            let got = self.ioctl(IOCTL_CDROM_RAW_READ, &input, &mut out)?;
            out.truncate(got);
            if got != count as usize * SECTOR_BYTES {
                return Err(std::io::Error::other("short read"));
            }
            Ok(out)
        }

        pub fn eject(&self) -> Result<(), String> {
            self.ioctl(IOCTL_STORAGE_EJECT_MEDIA, &[], &mut []).map(|_| ()).map_err(|e| format!("Couldn't eject ({e})"))
        }

        /// The drive's maker and model.
        fn product(&self) -> Option<String> {
            let query = [0u8; 12]; // StorageDeviceProperty, standard query
            let mut buf = vec![0u8; 1024];
            let n = self.ioctl(IOCTL_STORAGE_QUERY_PROPERTY, &query, &mut buf).ok()?;
            let field = |off: usize| -> String {
                let at = u32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]]) as usize;
                if at == 0 || at >= n {
                    return String::new();
                }
                let end = buf[at..n].iter().position(|b| *b == 0).map(|e| at + e).unwrap_or(n);
                String::from_utf8_lossy(&buf[at..end]).trim().to_string()
            };
            let s = format!("{} {}", field(12), field(16)).trim().to_string();
            (!s.is_empty()).then_some(s)
        }
    }

    fn msf_to_lba(m: u8, s: u8, f: u8) -> u32 {
        ((m as u32 * 60 + s as u32) * 75 + f as u32).saturating_sub(LEAD_IN)
    }

    pub fn drives() -> Vec<CdDrive> {
        let mask = unsafe { GetLogicalDrives() };
        let mut out = Vec::new();
        for i in 0..26u32 {
            if mask & (1 << i) == 0 {
                continue;
            }
            let letter = format!("{}:", (b'A' + i as u8) as char);
            let root: Vec<u16> = format!("{letter}\\").encode_utf16().chain(Some(0)).collect();
            if unsafe { GetDriveTypeW(root.as_ptr()) } != DRIVE_CDROM {
                continue;
            }
            let product = Drive::open(&letter).ok().and_then(|d| d.product());
            let name = match product {
                Some(p) => format!("{p} ({letter})"),
                None => format!("CD drive ({letter})"),
            };
            out.push(CdDrive { letter, name });
        }
        out
    }
}

/// The CD / DVD drives on this computer.
pub fn drives() -> Vec<CdDrive> {
    #[cfg(target_os = "windows")]
    {
        win::drives()
    }
    #[cfg(not(target_os = "windows"))]
    {
        Vec::new()
    }
}

#[cfg(not(target_os = "windows"))]
const NOT_HERE: &str = "Ripping CDs works on Windows for now";

/// The disc's track list and, if the disc has them, its CD-Text titles.
pub fn read_disc(letter: &str) -> Result<(Toc, Option<CdText>), String> {
    #[cfg(target_os = "windows")]
    {
        let d = win::Drive::open(letter)?;
        let toc = d.toc()?;
        Ok((toc, d.cd_text()))
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = letter;
        Err(NOT_HERE.into())
    }
}

pub fn eject(letter: &str) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        win::Drive::open(letter)?.eject()
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = letter;
        Err(NOT_HERE.into())
    }
}

/// Sectors per read request (well under the 64 KB many drives allow).
const CHUNK: u32 = 20;

/// Read one track as interleaved 16-bit stereo samples. With `verify`, the
/// whole track is read twice and compared; stretches that differ are read
/// again until two reads agree. `progress(0..1)`; `cancelled()` stops it.
pub fn rip_track(letter: &str, start: u32, count: u32, verify: bool, progress: &mut dyn FnMut(&str, f32), cancelled: &dyn Fn() -> bool) -> Result<(Vec<i16>, ReadReport), String> {
    #[cfg(target_os = "windows")]
    {
        let d = win::Drive::open(letter)?;
        let read = |lba: u32, n: u32| -> Result<Vec<u8>, String> {
            // A failed read is tried again a few times before giving up.
            let mut last = String::new();
            for _ in 0..4 {
                match d.read(lba, n) {
                    Ok(b) => return Ok(b),
                    Err(e) => last = e.to_string(),
                }
            }
            Err(format!("The drive couldn't read sector {lba} ({last})"))
        };
        let mut report = ReadReport::default();
        let passes = if verify { 2 } else { 1 };
        let chunks: Vec<(u32, u32)> = (0..count).step_by(CHUNK as usize).map(|o| (start + o, CHUNK.min(count - o))).collect();
        let mut first = Vec::with_capacity(count as usize * SECTOR_BYTES);
        for (k, (lba, n)) in chunks.iter().enumerate() {
            if cancelled() {
                return Err(crate::device::CANCELLED.into());
            }
            first.extend(read(*lba, *n)?);
            progress(if verify { "Reading" } else { "Reading" }, (k + 1) as f32 / chunks.len() as f32 / passes as f32);
        }
        if verify {
            let mut pos = 0usize;
            for (k, (lba, n)) in chunks.iter().enumerate() {
                if cancelled() {
                    return Err(crate::device::CANCELLED.into());
                }
                let len = *n as usize * SECTOR_BYTES;
                let second = read(*lba, *n)?;
                if second != first[pos..pos + len] {
                    report.reread += 1;
                    // Per sector, keep a version that comes back twice.
                    let mut versions: Vec<Vec<u8>> = vec![first[pos..pos + len].to_vec(), second];
                    for _ in 0..8 {
                        versions.push(read(*lba, *n)?);
                        if agree_all(&versions, *n as usize) {
                            break;
                        }
                    }
                    let (best, unsure) = majority(&versions, *n as usize);
                    report.unsure += unsure;
                    first[pos..pos + len].copy_from_slice(&best);
                }
                pos += len;
                progress("Checking", 0.5 + (k + 1) as f32 / chunks.len() as f32 / 2.0);
            }
        }
        let samples = first.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
        Ok((samples, report))
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (letter, start, count, verify, progress, cancelled);
        Err(NOT_HERE.into())
    }
}

/// Every sector has at least two reads that agree.
#[allow(dead_code)]
fn agree_all(versions: &[Vec<u8>], sectors: usize) -> bool {
    (0..sectors).all(|s| {
        let r = s * SECTOR_BYTES..(s + 1) * SECTOR_BYTES;
        versions.iter().enumerate().any(|(i, a)| versions[i + 1..].iter().any(|b| a[r.clone()] == b[r.clone()]))
    })
}

/// Per sector, the version read most often; also how many sectors never
/// read the same way twice.
#[allow(dead_code)]
fn majority(versions: &[Vec<u8>], sectors: usize) -> (Vec<u8>, u32) {
    let mut out = Vec::with_capacity(sectors * SECTOR_BYTES);
    let mut unsure = 0;
    for s in 0..sectors {
        let r = s * SECTOR_BYTES..(s + 1) * SECTOR_BYTES;
        let mut best = versions.last().unwrap()[r.clone()].to_vec();
        let mut best_n = 1;
        for a in versions {
            let n = versions.iter().filter(|b| b[r.clone()] == a[r.clone()]).count();
            if n > best_n {
                best_n = n;
                best = a[r.clone()].to_vec();
            }
        }
        if best_n < 2 {
            unsure += 1;
        }
        out.extend(best);
    }
    (out, unsure)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The example disc from the MusicBrainz disc id documentation.
    fn example() -> Toc {
        let offsets = [150u32, 15363, 32314, 46592, 63414, 80489];
        Toc {
            tracks: offsets.iter().enumerate().map(|(i, o)| TocTrack { number: i as u8 + 1, start: o - 150, audio: true }).collect(),
            leadout: 95462 - 150,
        }
    }

    #[test]
    fn musicbrainz_disc_id() {
        assert_eq!(example().musicbrainz_id(), "49HHV7Eb8UKF3aQiNmu1GR8vKTY-");
        assert_eq!(example().musicbrainz_toc(), "1+6+95462+150+15363+32314+46592+63414+80489");
    }

    #[test]
    fn enhanced_cd_leaves_out_the_data_track() {
        let mut t = example();
        t.tracks.push(TocTrack { number: 7, start: 100_000, audio: false });
        t.leadout = 120_000;
        assert_eq!(t.audio_leadout(), 100_000 - 11400);
        assert_eq!(t.span(6), Some((80489 - 150, 100_000 - 11400 - (80489 - 150))));
        assert_eq!(t.audio_tracks().len(), 6);
    }

    #[test]
    fn reads_cd_text() {
        // Title packs: album "Album", then tracks "One", "Two".
        let mut packs = Vec::new();
        let mut text = b"Album\0One\0Two\0".to_vec();
        text.resize(24, 0);
        for (i, chunk) in text.chunks(12).enumerate() {
            let mut p = vec![0x80u8, if i == 0 { 0 } else { 1 }, i as u8, 0];
            p.extend_from_slice(chunk);
            p.extend_from_slice(&[0, 0]);
            packs.extend(p);
        }
        let t = parse_cd_text(&packs).unwrap();
        assert_eq!(t.album, "Album");
        assert_eq!(&t.titles[1..3], &["One".to_string(), "Two".to_string()]);
    }

    #[test]
    fn majority_picks_the_agreeing_reads() {
        let a = vec![1u8; SECTOR_BYTES];
        let b = vec![2u8; SECTOR_BYTES];
        let (best, unsure) = majority(&[a.clone(), b.clone(), b.clone()], 1);
        assert_eq!((best, unsure), (b, 0));
        assert!(!agree_all(&[a.clone(), vec![3u8; SECTOR_BYTES]], 1));
    }
}

#[cfg(test)]
mod hardware {
    /// Lists this computer's CD drives and reads the disc in each (read-only).
    #[test]
    #[ignore]
    fn reads_the_cd_drives() {
        for d in super::drives() {
            match super::read_disc(&d.letter) {
                Ok((toc, text)) => println!("{}: {} tracks, id {}, cd-text {:?}", d.name, toc.audio_tracks().len(), toc.musicbrainz_id(), text.map(|t| t.album)),
                Err(e) => println!("{}: {e}", d.name),
            }
        }
    }
}
