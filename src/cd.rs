//! Reading audio CDs: the drives, a disc's track list (TOC), CD-Text and the
//! audio itself, read twice and compared so read errors are caught.
//!
//! Windows (the drive is opened as \\.\X: and asked with DeviceIoControl),
//! Linux (/dev/sr0, asked with the kernel's CD-ROM requests) and macOS
//! (drives found with drutil, the disc read through /dev/rdiskN); other
//! systems get a clear message.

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

// ---------------------------------------------------------------------------
// Linux: the drive is /dev/sr0 (sr1...), asked with the kernel's CD-ROM
// requests (the same ones cdparanoia and the CD players use). The disc's
// CD-Text comes from a READ TOC command sent straight to the drive.

#[cfg(target_os = "linux")]
mod lin {
    use super::*;
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;

    const CDROMREADTOCHDR: libc::c_ulong = 0x5305;
    const CDROMREADTOCENTRY: libc::c_ulong = 0x5306;
    const CDROMREADAUDIO: libc::c_ulong = 0x530e;
    const CDROMEJECT: libc::c_ulong = 0x5309;
    const CDROM_DRIVE_STATUS: libc::c_ulong = 0x5326;
    const CDROM_LOCKDOOR: libc::c_ulong = 0x5329;
    const SG_IO: libc::c_ulong = 0x2285;
    const CDROM_LBA: u8 = 0x01;
    const CDROM_LEADOUT: u8 = 0xAA;
    const CDS_NO_DISC: libc::c_int = 1;
    const CDS_TRAY_OPEN: libc::c_int = 2;
    const CDS_DRIVE_NOT_READY: libc::c_int = 3;

    #[repr(C)]
    #[derive(Default)]
    struct TocHeader {
        first: u8,
        last: u8,
    }

    #[repr(C)]
    #[derive(Default)]
    struct TocEntry {
        track: u8,
        /// Low nibble: ADR; high nibble: control (bit 2 = data track).
        adr_ctrl: u8,
        format: u8,
        /// With CDROM_LBA: the track's first sector.
        lba: i32,
        datamode: u8,
    }

    #[repr(C)]
    struct ReadAudio {
        lba: i32,
        addr_format: u8,
        nframes: libc::c_int,
        buf: *mut u8,
    }

    #[repr(C)]
    struct SgIoHdr {
        interface_id: libc::c_int,
        dxfer_direction: libc::c_int,
        cmd_len: u8,
        mx_sb_len: u8,
        iovec_count: u16,
        dxfer_len: libc::c_uint,
        dxferp: *mut libc::c_void,
        cmdp: *const u8,
        sbp: *mut u8,
        timeout: libc::c_uint,
        flags: libc::c_uint,
        pack_id: libc::c_int,
        usr_ptr: *mut libc::c_void,
        status: u8,
        masked_status: u8,
        msg_status: u8,
        sb_len_wr: u8,
        host_status: u16,
        driver_status: u16,
        resid: libc::c_int,
        duration: libc::c_uint,
        info: libc::c_uint,
    }

    pub struct Drive(std::fs::File);

    impl Drive {
        pub fn open(dev: &str) -> Result<Self, String> {
            // Non-blocking, so an empty drive still opens (and can say so).
            std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(dev)
                .map(Drive)
                .map_err(|e| match e.raw_os_error() {
                    Some(libc::EACCES) | Some(libc::EPERM) => format!("Linux won't let Disc Harbor read {dev}: add yourself to the \"cdrom\" group (sudo usermod -aG cdrom $USER), then log out and back in"),
                    Some(libc::ENOMEDIUM) => "There's no disc in the drive".to_string(),
                    _ => format!("Couldn't open the drive {dev} ({e})"),
                })
        }

        fn ioctl<T>(&self, req: libc::c_ulong, arg: *mut T) -> Result<libc::c_int, std::io::Error> {
            let r = unsafe { libc::ioctl(self.0.as_raw_fd(), req as _, arg) };
            if r < 0 {
                Err(std::io::Error::last_os_error())
            } else {
                Ok(r)
            }
        }

        pub fn toc(&self) -> Result<Toc, String> {
            let status = unsafe { libc::ioctl(self.0.as_raw_fd(), CDROM_DRIVE_STATUS as _, libc::c_long::from(i32::MAX)) };
            match status {
                CDS_NO_DISC => return Err("There's no disc in the drive".into()),
                CDS_TRAY_OPEN => return Err("The drive's tray is open: put a CD in and close it".into()),
                CDS_DRIVE_NOT_READY => return Err("The disc is still spinning up: press Look again in a moment".into()),
                _ => {}
            }
            let mut h = TocHeader::default();
            self.ioctl(CDROMREADTOCHDR, &mut h).map_err(|e| match e.raw_os_error() {
                Some(libc::ENOMEDIUM) => "There's no disc in the drive".to_string(),
                _ => format!("Couldn't read the disc's track list ({e})"),
            })?;
            if h.first == 0 || h.last < h.first {
                return Err("This doesn't look like an audio CD".into());
            }
            let entry = |track: u8| -> Result<TocEntry, String> {
                let mut e = TocEntry { track, format: CDROM_LBA, ..Default::default() };
                self.ioctl(CDROMREADTOCENTRY, &mut e).map_err(|err| format!("Couldn't read the disc's track list ({err})"))?;
                Ok(e)
            };
            let mut tracks = Vec::new();
            for n in h.first..=h.last {
                let e = entry(n)?;
                let control = e.adr_ctrl >> 4;
                tracks.push(TocTrack { number: n, start: e.lba.max(0) as u32, audio: control & 0x04 == 0 });
            }
            let leadout = entry(CDROM_LEADOUT)?.lba.max(0) as u32;
            if !tracks.iter().any(|t| t.audio) {
                return Err("This disc has no audio tracks (it's a data disc)".into());
            }
            Ok(Toc { tracks, leadout })
        }

        /// A command sent straight to the drive, reading `out.len()` bytes.
        fn command(&self, cdb: &[u8], out: &mut [u8]) -> Option<usize> {
            let mut sense = [0u8; 32];
            let mut hdr = SgIoHdr {
                interface_id: b'S' as libc::c_int,
                dxfer_direction: -3, // from the drive
                cmd_len: cdb.len() as u8,
                mx_sb_len: sense.len() as u8,
                iovec_count: 0,
                dxfer_len: out.len() as libc::c_uint,
                dxferp: out.as_mut_ptr() as *mut _,
                cmdp: cdb.as_ptr(),
                sbp: sense.as_mut_ptr(),
                timeout: 10_000,
                flags: 0,
                pack_id: 0,
                usr_ptr: std::ptr::null_mut(),
                status: 0,
                masked_status: 0,
                msg_status: 0,
                sb_len_wr: 0,
                host_status: 0,
                driver_status: 0,
                resid: 0,
                duration: 0,
                info: 0,
            };
            self.ioctl(SG_IO, &mut hdr).ok()?;
            if hdr.status != 0 || hdr.host_status != 0 || (hdr.driver_status & 0x0f) != 0 {
                return None;
            }
            Some(out.len().saturating_sub(hdr.resid.max(0) as usize))
        }

        pub fn cd_text(&self) -> Option<CdText> {
            // READ TOC/PMA/ATIP, format 5 (CD-Text).
            let mut buf = vec![0u8; 0x8000];
            let len = buf.len() as u16;
            let cdb = [0x43u8, 0x00, 0x05, 0, 0, 0, 0, (len >> 8) as u8, len as u8, 0];
            let n = self.command(&cdb, &mut buf)?;
            if n < 4 {
                return None;
            }
            let len = (u16::from_be_bytes([buf[0], buf[1]]) as usize + 2).min(n);
            parse_cd_text(&buf[4..len])
        }

        /// Read `count` sectors of audio starting at `lba`.
        pub fn read(&self, lba: u32, count: u32) -> Result<Vec<u8>, std::io::Error> {
            let mut out = vec![0u8; count as usize * SECTOR_BYTES];
            let mut req = ReadAudio { lba: lba as i32, addr_format: CDROM_LBA, nframes: count as libc::c_int, buf: out.as_mut_ptr() };
            self.ioctl(CDROMREADAUDIO, &mut req)?;
            Ok(out)
        }

        pub fn eject(&self) -> Result<(), String> {
            // Some desktops lock the tray while a disc is in; unlock it first.
            let _ = unsafe { libc::ioctl(self.0.as_raw_fd(), CDROM_LOCKDOOR as _, 0 as libc::c_long) };
            self.ioctl(CDROMEJECT, std::ptr::null_mut::<u8>()).map(|_| ()).map_err(|e| format!("Couldn't eject ({e})"))
        }
    }

    fn sys_text(dev: &str, what: &str) -> String {
        std::fs::read_to_string(format!("/sys/block/{dev}/device/{what}")).map(|s| s.trim().to_string()).unwrap_or_default()
    }

    /// The requests' layouts match the kernel's (linux/cdrom.h, scsi/sg.h).
    #[test]
    fn request_layouts_match_the_kernel() {
        use std::mem::{offset_of, size_of};
        assert_eq!(size_of::<TocEntry>(), 12);
        assert_eq!(offset_of!(TocEntry, lba), 4);
        assert_eq!(offset_of!(ReadAudio, nframes), 4 + 4);
        if size_of::<usize>() == 8 {
            assert_eq!(size_of::<ReadAudio>(), 24);
            assert_eq!(size_of::<SgIoHdr>(), 88);
        }
    }

    pub fn drives() -> Vec<CdDrive> {
        let mut names: Vec<String> = std::fs::read_dir("/sys/block")
            .map(|rd| rd.flatten().map(|e| e.file_name().to_string_lossy().to_string()).filter(|n| n.starts_with("sr")).collect())
            .unwrap_or_default();
        names.sort_by_key(|n| n[2..].parse::<u32>().unwrap_or(0));
        names
            .into_iter()
            // Sony's own players that show up as a drive aren't CD drives.
            .filter(|n| !super::atrac_audio_device(&sys_text(n, "vendor"), &sys_text(n, "model")))
            .map(|n| {
                let product = format!("{} {}", sys_text(&n, "vendor"), sys_text(&n, "model")).split_whitespace().collect::<Vec<_>>().join(" ");
                let letter = format!("/dev/{n}");
                let name = if product.is_empty() { format!("CD drive ({letter})") } else { format!("{product} ({letter})") };
                CdDrive { letter, name }
            })
            .collect()
    }
}

// ---------------------------------------------------------------------------
// macOS: a CD drive only becomes a device (/dev/diskN) while a disc is in
// it, so drives are listed, and their disc found, with macOS's own drutil
// tool; a drive is known by its number in that list ("drive 1"). The disc
// is then read with the CD requests of macOS's storage drivers
// (IOCDMediaBSDClient.h) on the raw device /dev/rdiskN, which macOS lets
// the person at the computer read while the disc is in.

#[cfg(target_os = "macos")]
mod mac {
    use super::mac_text::*;
    use super::*;
    use std::os::fd::AsRawFd;

    /// "User data" of a sector: all 2352 bytes of an audio sector.
    const SECTOR_AREA_USER: u8 = 0x10;
    const SECTOR_TYPE_CDDA: u8 = 0x01;
    /// READ TOC formats: the full TOC (every session) and CD-Text.
    const TOC_FORMAT_FULL: u8 = 0x02;
    const TOC_FORMAT_TEXT: u8 = 0x05;

    #[repr(C)]
    struct CdRead {
        /// Byte offset: sector * 2352.
        offset: u64,
        sector_area: u8,
        sector_type: u8,
        reserved: [u8; 10],
        buffer_length: u32,
        buffer: *mut u8,
    }

    #[repr(C)]
    struct CdReadToc {
        format: u8,
        format_as_time: u8,
        reserved1: [u8; 5],
        /// Session or track.
        address: u8,
        reserved2: [u8; 6],
        buffer_length: u16,
        buffer: *mut u8,
    }

    /// _IOWR('d', n, T) from <sys/ioccom.h>.
    const fn iowr(n: u8, size: usize) -> libc::c_ulong {
        (0x8000_0000u32 | 0x4000_0000 | (((size as u32) & 0x1fff) << 16) | ((b'd' as u32) << 8) | n as u32) as libc::c_ulong
    }
    const DKIOCCDREAD: libc::c_ulong = iowr(96, std::mem::size_of::<CdRead>());
    const DKIOCCDREADTOC: libc::c_ulong = iowr(100, std::mem::size_of::<CdReadToc>());

    // The layouts and request numbers match macOS's header (64-bit),
    // checked when the Mac version is built.
    const _: () = {
        use std::mem::{offset_of, size_of};
        assert!(size_of::<CdRead>() == 32);
        assert!(offset_of!(CdRead, buffer_length) == 20);
        assert!(offset_of!(CdRead, buffer) == 24);
        assert!(size_of::<CdReadToc>() == 24);
        assert!(offset_of!(CdReadToc, buffer_length) == 14);
        assert!(offset_of!(CdReadToc, buffer) == 16);
        assert!(DKIOCCDREAD == 0xC020_6460);
        assert!(DKIOCCDREADTOC == 0xC018_6464);
    };

    fn drutil(args: &[&str]) -> Result<String, String> {
        let out = std::process::Command::new("/usr/bin/drutil")
            .args(args)
            .output()
            .map_err(|e| format!("Couldn't ask macOS about CD drives ({e})"))?;
        Ok(String::from_utf8_lossy(&out.stdout).to_string())
    }

    /// The disc's device in a drive, from `drutil status`.
    fn disc_device(letter: &str) -> Result<String, String> {
        let status = drutil(&["-drive", number(letter), "status"])?;
        disc_device_in(&status)
    }

    pub struct Drive(std::fs::File);

    impl Drive {
        pub fn open(letter: &str) -> Result<Self, String> {
            let dev = disc_device(letter)?;
            std::fs::File::open(&dev).map(Drive).map_err(|e| match e.raw_os_error() {
                Some(libc::EACCES) | Some(libc::EPERM) => format!("macOS won't let Disc Harbor read the disc ({dev})"),
                Some(libc::EBUSY) => "The disc is in use by another program (such as Music): quit it and press Look again".to_string(),
                _ => format!("Couldn't open the disc ({dev}: {e})"),
            })
        }

        fn read_toc(&self, format: u8) -> Result<Vec<u8>, std::io::Error> {
            let mut buf = vec![0u8; 0xFFFE];
            let mut req = CdReadToc {
                format,
                format_as_time: 0,
                reserved1: [0; 5],
                address: 0,
                reserved2: [0; 6],
                buffer_length: buf.len() as u16,
                buffer: buf.as_mut_ptr(),
            };
            let r = unsafe { libc::ioctl(self.0.as_raw_fd(), DKIOCCDREADTOC, &mut req) };
            if r < 0 {
                return Err(std::io::Error::last_os_error());
            }
            buf.truncate(req.buffer_length as usize);
            Ok(buf)
        }

        pub fn toc(&self) -> Result<Toc, String> {
            let raw = self.read_toc(TOC_FORMAT_FULL).map_err(|e| format!("Couldn't read the disc's track list ({e})"))?;
            parse_full_toc(&raw)
        }

        pub fn cd_text(&self) -> Option<CdText> {
            let buf = self.read_toc(TOC_FORMAT_TEXT).ok()?;
            if buf.len() < 4 {
                return None;
            }
            let len = (u16::from_be_bytes([buf[0], buf[1]]) as usize + 2).min(buf.len());
            parse_cd_text(&buf[4..len])
        }

        /// Read `count` sectors of audio starting at `lba`.
        pub fn read(&self, lba: u32, count: u32) -> Result<Vec<u8>, std::io::Error> {
            let mut out = vec![0u8; count as usize * SECTOR_BYTES];
            let mut req = CdRead {
                offset: lba as u64 * SECTOR_BYTES as u64,
                sector_area: SECTOR_AREA_USER,
                sector_type: SECTOR_TYPE_CDDA,
                reserved: [0; 10],
                buffer_length: out.len() as u32,
                buffer: out.as_mut_ptr(),
            };
            let r = unsafe { libc::ioctl(self.0.as_raw_fd(), DKIOCCDREAD, &mut req) };
            if r < 0 {
                return Err(std::io::Error::last_os_error());
            }
            if (req.buffer_length as usize) < out.len() {
                return Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "short read"));
            }
            Ok(out)
        }
    }

    pub fn eject(letter: &str) -> Result<(), String> {
        let out = std::process::Command::new("/usr/bin/drutil")
            .args(["-drive", number(letter), "eject"])
            .output()
            .map_err(|e| format!("Couldn't eject ({e})"))?;
        if out.status.success() {
            Ok(())
        } else {
            Err(format!("Couldn't eject ({})", String::from_utf8_lossy(&out.stderr).trim()))
        }
    }

    pub fn drives() -> Vec<CdDrive> {
        drutil(&["list"]).map(|s| drives_in(&s)).unwrap_or_default()
    }
}

/// Reading what macOS's tools and the drive say (no Mac needed, so it's
/// tested everywhere).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod mac_text {
    use super::*;

    /// The drive's number from "drive 1".
    pub fn number(letter: &str) -> &str {
        letter.trim_start_matches("drive").trim()
    }

    /// The disc's raw device, from `drutil status` ("Name: /dev/disk4").
    pub fn disc_device_in(status: &str) -> Result<String, String> {
        if let Some(i) = status.find("Name:") {
            let name: String = status[i + 5..].split_whitespace().next().unwrap_or("").to_string();
            if let Some(disk) = name.strip_prefix("/dev/disk") {
                return Ok(format!("/dev/rdisk{disk}"));
            }
        }
        if status.contains("No Media") {
            Err("There's no disc in the drive".into())
        } else if status.trim().is_empty() {
            Err("macOS didn't find that CD drive: is it still plugged in?".into())
        } else {
            Err("The disc is still spinning up: press Look again in a moment".into())
        }
    }

    /// The full TOC (READ TOC format 2, as the drive sends it): a 4-byte
    /// header, then 11 bytes per entry: session, ADR/control, TNO, point,
    /// time (M S F), zero, start (M S F). Points 1-99 are tracks; A2 is a
    /// session's lead-out.
    pub fn parse_full_toc(raw: &[u8]) -> Result<Toc, String> {
        if raw.len() < 4 {
            return Err("This doesn't look like an audio CD".into());
        }
        let len = (u16::from_be_bytes([raw[0], raw[1]]) as usize + 2).min(raw.len());
        let lba = |m: u8, s: u8, f: u8| ((m as u32 * 60 + s as u32) * 75 + f as u32).saturating_sub(LEAD_IN);
        let mut tracks: Vec<TocTrack> = Vec::new();
        let mut leadout = 0u32;
        for d in raw[4..len].chunks_exact(11) {
            let control = d[1] & 0x0f;
            let point = d[3];
            let start = lba(d[8], d[9], d[10]);
            match point {
                1..=99 => {
                    if !tracks.iter().any(|t| t.number == point) {
                        tracks.push(TocTrack { number: point, start, audio: control & 0x04 == 0 });
                    }
                }
                // The last session's lead-out ends the disc.
                0xA2 => leadout = leadout.max(start),
                _ => {}
            }
        }
        tracks.sort_by_key(|t| t.number);
        if tracks.is_empty() || leadout == 0 {
            return Err("This doesn't look like an audio CD".into());
        }
        if !tracks.iter().any(|t| t.audio) {
            return Err("This disc has no audio tracks (it's a data disc)".into());
        }
        Ok(Toc { tracks, leadout })
    }

    /// The drives in `drutil list`: a heading line (Vendor, Product, Rev...)
    /// then one numbered line per drive, in columns under the headings.
    pub fn drives_in(list: &str) -> Vec<CdDrive> {
        let mut lines = list.lines();
        let Some(head) = lines.find(|l| l.contains("Vendor") && l.contains("Product")) else { return Vec::new() };
        let col = |name: &str| head.find(name);
        let (vendor, product, rev) = (col("Vendor"), col("Product"), col("Rev"));
        // A column boundary, moved on to the next space so a word that runs
        // past its heading isn't split.
        let snap = |l: &str, b: Option<usize>| -> usize {
            let bytes = l.as_bytes();
            let mut b = b.unwrap_or(l.len()).min(l.len());
            while b > 0 && b < l.len() && !bytes[b - 1].is_ascii_whitespace() {
                b += 1;
            }
            b
        };
        let cut = |l: &str, a: Option<usize>, b: Option<usize>| -> String {
            let a = if a == vendor { a.unwrap_or(0).min(l.len()) } else { snap(l, a) };
            let b = snap(l, b).max(a);
            l.get(a..b).unwrap_or("").split_whitespace().collect::<Vec<_>>().join(" ")
        };
        lines
            .filter_map(|l| {
                let n: String = l.trim_start().chars().take_while(|c| c.is_ascii_digit()).collect();
                if n.is_empty() {
                    return None;
                }
                let product = format!("{} {}", cut(l, vendor, product), cut(l, product, rev)).trim().to_string();
                let letter = format!("drive {n}");
                let name = if product.is_empty() { format!("CD drive ({letter})") } else { format!("{product} ({letter})") };
                Some(CdDrive { letter, name })
            })
            .collect()
    }

    #[test]
    fn reads_drutil() {
        let list = "   Vendor   Product           Rev   Bus       SupportLevel\n1  ASUS     BW-12D1S-U        1.00  USB       Unsupported\n2  MATSHITA DVD-R   UJ-85J    FM0S  ATAPI     Apple Shipping Drive\n";
        let d = drives_in(list);
        assert_eq!(d.len(), 2);
        assert_eq!(d[0], CdDrive { letter: "drive 1".into(), name: "ASUS BW-12D1S-U (drive 1)".into() });
        assert_eq!(d[1].name, "MATSHITA DVD-R UJ-85J (drive 2)");
        // Columns a little out of line still don't split a name.
        let skew = " Vendor   Product           Rev\n2  MATSHITA DVD-R   UJ-85J    FM0S\n";
        assert_eq!(drives_in(skew)[0].name, "MATSHITA DVD-R UJ-85J (drive 2)");
        assert_eq!(number("drive 2"), "2");
        let status = " Vendor   Product           Rev\n ASUS     BW-12D1S-U        1.00\n\n           Type: CD-ROM               Name: /dev/disk4\n       Sessions: 1                  Tracks: 12\n";
        assert_eq!(disc_device_in(status).unwrap(), "/dev/rdisk4");
        assert!(disc_device_in("           Type: No Media Inserted\n").unwrap_err().contains("no disc"));
    }

    #[test]
    fn reads_a_full_toc() {
        // Two audio tracks and a data track in a second session.
        let entry = |session: u8, ctrl: u8, point: u8, m: u8, s: u8, f: u8| vec![session, 0x10 | ctrl, 0, point, 0, 0, 0, 0, m, s, f];
        let mut body = Vec::new();
        body.extend(entry(1, 0, 0xA0, 1, 0, 0));
        body.extend(entry(1, 0, 0xA1, 2, 0, 0));
        body.extend(entry(1, 0, 0xA2, 10, 0, 0));
        body.extend(entry(1, 0, 1, 0, 2, 0));
        body.extend(entry(1, 0, 2, 4, 2, 0));
        body.extend(entry(2, 4, 3, 13, 0, 0));
        body.extend(entry(2, 4, 0xA2, 20, 0, 0));
        let mut raw = vec![0u8, 0, 1, 2];
        let len = (body.len() + 2) as u16;
        raw[..2].copy_from_slice(&len.to_be_bytes());
        raw.extend(body);
        let toc = parse_full_toc(&raw).unwrap();
        assert_eq!(toc.tracks.len(), 3);
        assert_eq!(toc.tracks[0], TocTrack { number: 1, start: 0, audio: true });
        assert_eq!(toc.tracks[1].start, 4 * 60 * 75);
        assert!(!toc.tracks[2].audio);
        assert_eq!(toc.leadout, 20 * 60 * 75 - 150);
        assert_eq!(toc.audio_tracks().len(), 2);
    }
}

/// A Sony "ATRAC Audio Device" (a player that shows up as a drive, not a
/// CD drive), from the drive's own identification: SonicStage's device
/// monitor (SSAAD.exe, 0x404ec0) asks the drive (SCSI INQUIRY, 56 bytes)
/// and takes it as one when the maker (bytes 8-15, NULs read as spaces) is
/// "Sony" and the product (bytes 16-31) starts with ATRACHD1, ATRACAD1 or
/// ATRACAD2, ignoring case.
#[allow(dead_code)]
pub fn atrac_audio_device(vendor: &str, product: &str) -> bool {
    let vendor = vendor.replace('\0', " ");
    let product: String = product.replace('\0', " ").chars().take(8).collect();
    vendor.trim().eq_ignore_ascii_case("Sony") && ["ATRACHD1", "ATRACAD1", "ATRACAD2"].iter().any(|p| product.eq_ignore_ascii_case(p))
}

#[cfg(target_os = "windows")]
use win as sys;
#[cfg(target_os = "linux")]
use lin as sys;
#[cfg(target_os = "macos")]
use mac as sys;

/// The CD / DVD drives on this computer.
pub fn drives() -> Vec<CdDrive> {
    #[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
    {
        sys::drives()
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
    {
        Vec::new()
    }
}

/// Ripping CDs works here.
pub const SUPPORTED: bool = cfg!(any(target_os = "windows", target_os = "linux", target_os = "macos"));

#[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
const NOT_HERE: &str = "Ripping CDs works on Windows, Linux and Mac";

/// The disc's track list and, if the disc has them, its CD-Text titles.
pub fn read_disc(letter: &str) -> Result<(Toc, Option<CdText>), String> {
    #[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
    {
        let d = sys::Drive::open(letter)?;
        let toc = d.toc()?;
        Ok((toc, d.cd_text()))
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
    {
        let _ = letter;
        Err(NOT_HERE.into())
    }
}

pub fn eject(letter: &str) -> Result<(), String> {
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    {
        sys::Drive::open(letter)?.eject()
    }
    // macOS ejects through drutil, which also lets go of the mounted disc.
    #[cfg(target_os = "macos")]
    {
        sys::eject(letter)
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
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
    #[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
    {
        let d = sys::Drive::open(letter)?;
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
    #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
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
    fn sony_players_are_told_from_cd_drives() {
        assert!(atrac_audio_device("Sony    ", "ATRACAD1        "));
        assert!(atrac_audio_device("SONY", "atrachd1"));
        assert!(!atrac_audio_device("Sony", "DVD RW DRU-870S"));
        assert!(!atrac_audio_device("ASUS", "ATRACAD1"));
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
