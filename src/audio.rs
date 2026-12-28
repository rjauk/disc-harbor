//! Reading music files: tags, length, decoding to CD-quality PCM, and
//! recognising files that are already ATRAC3 (LP2 / LP4) encoded.

use std::fs::File;
use std::path::{Path, PathBuf};

use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{DecoderOptions, CODEC_TYPE_NULL};
use symphonia::core::errors::Error as SymError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::{MetadataOptions, StandardTagKey, Tag};
use symphonia::core::probe::Hint;

pub const AUDIO_EXTENSIONS: &[&str] = &[
    "mp3", "flac", "wav", "ogg", "oga", "m4a", "aac", "mp4", "alac", "oma", "aea",
];

/// Long-play formats that MiniDisc recorders accept already encoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum AtracKind {
    Lp2,
    Lp4,
}

#[derive(Clone, Debug, Default)]
pub struct TrackMeta {
    pub title: String,
    pub artist: String,
    pub album: String,
    /// Which CD of a multi-CD album (0: not known).
    pub disc_no: u32,
    pub track_no: u32,
    pub secs: f64,
    /// The album's artist as tagged ("Various Artists" on most compilations).
    pub album_artist: String,
    /// The "part of a compilation" flag is set.
    pub compilation: bool,
}

/// A yes/no tag that says yes ("1", "true", "yes").
pub fn flag_on(v: &str) -> bool {
    matches!(v.trim().to_lowercase().as_str(), "1" | "true" | "yes" | "y")
}

fn apply_tags(meta: &mut TrackMeta, album_artist: &mut String, tags: &[Tag]) {
    for tag in tags {
        let value = clean_text(&tag.value.to_string());
        if value.is_empty() {
            continue;
        }
        // The compilation flag: iTunes' "TCMP" / "cpil", "COMPILATION" elsewhere.
        let key = tag.key.to_lowercase();
        if matches!(tag.std_key, Some(StandardTagKey::Compilation)) || matches!(key.as_str(), "tcmp" | "cpil" | "compilation" | "itunescompilation") {
            meta.compilation |= flag_on(&value);
            continue;
        }
        match tag.std_key {
            Some(StandardTagKey::TrackTitle) if meta.title.is_empty() => meta.title = value,
            Some(StandardTagKey::Artist) if meta.artist.is_empty() => meta.artist = value,
            // Only used when there is no track artist, wherever it comes in the file.
            Some(StandardTagKey::AlbumArtist) if album_artist.is_empty() => *album_artist = value,
            Some(StandardTagKey::Album) if meta.album.is_empty() => meta.album = value,
            Some(StandardTagKey::TrackNumber) if meta.track_no == 0 => {
                meta.track_no = value
                    .split('/')
                    .next()
                    .and_then(|v| v.trim().parse().ok())
                    .unwrap_or(0)
            }
            Some(StandardTagKey::DiscNumber) if meta.disc_no == 0 => meta.disc_no = first_number(&value),
            _ if meta.disc_no == 0 => {
                // Other ways taggers store the CD: "SET" = "Set 2", "PART" = "CD 1"...
                let key = tag.key.to_lowercase().replace([' ', '_'], "");
                if ["disc", "disk", "discnumber", "disknumber", "set", "setnumber", "part", "partnumber", "cd"].contains(&key.as_str()) {
                    meta.disc_no = first_number(&value);
                } else if matches!(tag.std_key, Some(StandardTagKey::DiscSubtitle)) {
                    meta.disc_no = disc_from_name(&value);
                }
            }
            _ => {}
        }
    }
}

/// The first whole number in a text: "1/2" -> 1, "Set 2" -> 2, "CD03" -> 3.
fn first_number(s: &str) -> u32 {
    let digits: String = s.chars().skip_while(|c| !c.is_ascii_digit()).take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok().filter(|n| *n < 1000).unwrap_or(0)
}

/// The CD number in a name such as "CD2", "Disc 1", "Set 2" or "Disk_3"
/// (0 if there isn't one).
pub fn disc_from_name(name: &str) -> u32 {
    let l = name.to_lowercase();
    let bytes = l.as_bytes();
    for word in ["cd", "disc", "disk", "set"] {
        let mut from = 0;
        while let Some(i) = l[from..].find(word) {
            let start = from + i;
            let end = start + word.len();
            from = end;
            // A whole word only: "set" in "sunset" doesn't count.
            if start > 0 && bytes[start - 1].is_ascii_alphanumeric() {
                continue;
            }
            let rest = l[end..].trim_start_matches([' ', '_', '-', '.', '#']);
            let n: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            if let Ok(n) = n.parse::<u32>() {
                if (1..100).contains(&n) {
                    return n;
                }
            }
        }
    }
    0
}

/// Tidy a tag value: drop padding, and repair text some taggers saved as
/// two-byte characters in the wrong byte order ("Little" read back as
/// "䰀椀琀琀氀攀"). Every character of such text has a zero low byte, which
/// real words practically never do.
pub fn clean_text(s: &str) -> String {
    // Only padding is dropped before the check: a swapped "0" looks like a
    // wide space and must not be trimmed away.
    let s = s.trim_matches('\0');
    let chars: Vec<u32> = s.chars().map(|c| c as u32).collect();
    let swapped = chars.len() >= 2
        && chars.iter().all(|&c| c <= 0xFFFF && c & 0xFF == 0 && (0x20..=0xFF).contains(&(c >> 8)) && c >> 8 != 0x7F);
    if swapped {
        let fixed: String = chars.iter().filter_map(|&c| char::from_u32(c >> 8)).collect();
        return fixed.trim().to_string();
    }
    s.trim().to_string()
}

/// The old-style (ID3v1) tag some MP3s carry in their last 128 bytes:
/// title, artist, album and (v1.1) the track number.
fn read_id3v1(path: &Path) -> Option<TrackMeta> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = File::open(path).ok()?;
    if f.metadata().ok()?.len() < 128 {
        return None;
    }
    f.seek(SeekFrom::End(-128)).ok()?;
    let mut b = [0u8; 128];
    f.read_exact(&mut b).ok()?;
    parse_id3v1(&b)
}

fn parse_id3v1(b: &[u8; 128]) -> Option<TrackMeta> {
    if &b[0..3] != b"TAG" {
        return None;
    }
    // Latin-1: each byte is the character with the same number.
    let field = |r: std::ops::Range<usize>| -> String {
        let raw = &b[r];
        let end = raw.iter().position(|&c| c == 0).unwrap_or(raw.len());
        raw[..end].iter().map(|&c| c as char).collect::<String>().trim().to_string()
    };
    let track_no = if b[125] == 0 && b[126] != 0 { b[126] as u32 } else { 0 };
    Some(TrackMeta { title: field(3..33), artist: field(33..63), album: field(63..93), disc_no: 0, track_no, ..Default::default() })
}

/// For files without tags: "...\Artist\Album\song.mp3" suggests the album
/// (and artist), as most music folders are laid out that way. Folder names
/// that are only placeholders ("Unknown Album", "Music") are not used.
fn guess_from_folders(path: &Path) -> (String, String) {
    let name = |p: Option<&Path>| -> Option<String> {
        let n = p?.file_name()?.to_string_lossy().trim().to_string();
        let l = n.to_lowercase();
        let placeholder = n.is_empty()
            || l.starts_with("unknown")
            || l.starts_with("various")
            || ["music", "my music", "mp3", "mp3s", "audio", "downloads", "desktop", "new folder", "misc"].contains(&l.as_str());
        (!placeholder).then_some(n)
    };
    let album_dir = path.parent();
    let artist_dir = album_dir.and_then(|d| d.parent());
    // A folder straight under a drive root (e.g. M:\Album, /Album) or at the
    // start of a relative path has no artist folder. (On Linux and macOS
    // "M:" is an ordinary folder name whose parent is the empty path.)
    let under_root = artist_dir.and_then(|d| d.parent()).is_none_or(|p| p.as_os_str().is_empty());
    let artist = if under_root { None } else { name(artist_dir) };
    (name(album_dir).unwrap_or_default(), artist.unwrap_or_default())
}

fn file_stem(path: &Path) -> String {
    path.file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "Untitled".into())
}

/// The compilation flag of an MP3 (iTunes' "TCMP" frame, which the audio
/// library skips). Hops from frame to frame without reading their contents,
/// so a big cover picture isn't loaded.
fn id3_compilation(path: &Path) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut f) = File::open(path) else { return false };
    let mut head = [0u8; 10];
    if f.read_exact(&mut head).is_err() || &head[..3] != b"ID3" || !(3..=4).contains(&head[3]) || head[5] & 0x40 != 0 {
        return false; // No tag, an old version, or an extended header: leave it.
    }
    let syncsafe = |b: &[u8]| b.iter().fold(0u64, |a, x| (a << 7) | (*x as u64 & 0x7f));
    let end = 10 + syncsafe(&head[6..10]);
    let mut at = 10u64;
    while at + 10 <= end {
        let mut fh = [0u8; 10];
        if f.seek(SeekFrom::Start(at)).is_err() || f.read_exact(&mut fh).is_err() || fh[0] == 0 {
            return false;
        }
        let size = if head[3] == 4 { syncsafe(&fh[4..8]) } else { u32::from_be_bytes([fh[4], fh[5], fh[6], fh[7]]) as u64 };
        if &fh[..4] == b"TCMP" {
            let mut body = vec![0u8; size.min(64) as usize];
            if f.read_exact(&mut body).is_err() {
                return false;
            }
            // An encoding byte, then the text ("1"), maybe as UTF-16.
            let text: String = body.iter().skip(1).filter(|b| b.is_ascii_alphanumeric()).map(|b| *b as char).collect();
            return flag_on(&text);
        }
        at += 10 + size;
    }
    false
}

/// Every tag the audio library reads from a file: (key, standard key, value).
#[cfg(test)]
pub fn all_tags(path: &Path) -> Vec<(String, Option<StandardTagKey>, String)> {
    let Ok(file) = File::open(path) else { return Vec::new() };
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension() {
        hint.with_extension(&ext.to_string_lossy());
    }
    let Ok(mut probed) = symphonia::default::get_probe().format(&hint, mss, &FormatOptions::default(), &MetadataOptions::default()) else { return Vec::new() };
    let mut out = Vec::new();
    if let Some(m) = probed.metadata.get() {
        if let Some(rev) = m.current() {
            out.extend(rev.tags().iter().map(|t| (t.key.clone(), t.std_key, t.value.to_string())));
        }
    }
    if let Some(rev) = probed.format.metadata().current() {
        out.extend(rev.tags().iter().map(|t| (t.key.clone(), t.std_key, t.value.to_string())));
    }
    out
}

/// Read the title, artist, album and length of a music file.
pub fn read_meta(path: &Path) -> Option<TrackMeta> {
    if let Some((kind, data_len)) = peek_atrac(path) {
        // ATRAC3: 1 frame of LP2 (384 bytes) or LP4 (192 bytes) = 1024 samples at 44.1 kHz.
        let frame = match kind {
            AtracKind::Lp2 => 384.0,
            AtracKind::Lp4 => 192.0,
        };
        let secs = data_len as f64 / frame * 1024.0 / 44100.0;
        return Some(TrackMeta {
            title: file_stem(path),
            secs,
            ..Default::default()
        });
    }

    let file = File::open(path).ok()?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension() {
        hint.with_extension(&ext.to_string_lossy());
    }
    let mut probed = symphonia::default::get_probe()
        .format(&hint, mss, &FormatOptions::default(), &MetadataOptions::default())
        .ok()?;

    let mut meta = TrackMeta::default();
    let mut album_artist = String::new();
    if let Some(m) = probed.metadata.get() {
        if let Some(rev) = m.current() {
            apply_tags(&mut meta, &mut album_artist, rev.tags());
        }
    }
    if let Some(rev) = probed.format.metadata().current() {
        apply_tags(&mut meta, &mut album_artist, rev.tags());
    }
    meta.album_artist = album_artist.clone();
    if !meta.compilation && path.extension().is_some_and(|e| e.eq_ignore_ascii_case("mp3")) {
        meta.compilation = id3_compilation(path);
    }
    if meta.artist.is_empty() {
        meta.artist = album_artist;
    }
    let track = probed.format.default_track()?;
    let params = &track.codec_params;
    if let (Some(frames), Some(rate)) = (params.n_frames, params.sample_rate) {
        meta.secs = frames as f64 / rate as f64;
    }
    // The audio library skips the old-style tag at the end of MP3s; fill
    // in whatever is still missing from it.
    if meta.title.is_empty() || meta.artist.is_empty() || meta.album.is_empty() || meta.track_no == 0 {
        if let Some(v1) = read_id3v1(path) {
            let fill = |dst: &mut String, src: String| {
                if dst.is_empty() {
                    *dst = clean_text(&src);
                }
            };
            fill(&mut meta.title, v1.title);
            fill(&mut meta.artist, v1.artist);
            fill(&mut meta.album, v1.album);
            if meta.track_no == 0 {
                meta.track_no = v1.track_no;
            }
        }
    }
    // No disc number tag: a "CD2" / "Disc 2" folder or file name says it.
    if meta.disc_no == 0 {
        let folder = path.parent().and_then(|d| d.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        meta.disc_no = disc_from_name(&folder);
        if meta.disc_no == 0 {
            meta.disc_no = disc_from_name(&file_stem(path));
        }
    }
    // Still no album or artist: go by the folders the file is in.
    if meta.album.is_empty() || meta.artist.is_empty() {
        let (album, artist) = guess_from_folders(path);
        if meta.album.is_empty() {
            meta.album = album;
        }
        if meta.artist.is_empty() {
            meta.artist = artist;
        }
    }
    if meta.title.trim().is_empty() {
        meta.title = file_stem(path);
    }
    Some(meta)
}

/// How long to wait before each new try after a read error: a network that
/// drops out for a moment (Wi-Fi, a NAS waking up) gets about half a minute
/// to come back.
const RETRY_WAITS: [u64; 5] = [1, 2, 4, 8, 15];

/// Read a whole file, start to end. Music on a network folder can fail
/// part-way with a passing error ("Invalid argument", "The specified network
/// name is no longer available") or crawl for a while; a plain read from
/// start to finish is what such folders handle best, and after an error the
/// file is opened again and the read carries on where it stopped, waiting
/// longer each time (see `RETRY_WAITS`). If the file was read ahead (see
/// `read_ahead`) it comes from memory, or this waits for that read to finish.
/// `progress(done, size)` is told how far the read has got.
pub fn read_whole_with(path: &Path, progress: &mut dyn FnMut(u64, Option<u64>)) -> Result<Vec<u8>, String> {
    if let Some(r) = ahead::take(path, progress) {
        return r;
    }
    read_from_disk(path, progress)
}

fn read_from_disk(path: &Path, progress: &mut dyn FnMut(u64, Option<u64>)) -> Result<Vec<u8>, String> {
    use std::io::{Read, Seek, SeekFrom};
    let timer = crate::activity::Timer::start();
    let size = std::fs::metadata(path).map(|m| m.len()).ok();
    let mut data: Vec<u8> = Vec::with_capacity(size.unwrap_or(0).min(1 << 30) as usize);
    let mut retries = 0usize;
    let mut file: Option<File> = None;
    let mut chunk = vec![0u8; 1 << 20];
    progress(0, size);
    loop {
        let step = match &mut file {
            Some(f) => f.read(&mut chunk),
            None => File::open(path).and_then(|mut f| {
                if !data.is_empty() {
                    f.seek(SeekFrom::Start(data.len() as u64))?;
                }
                file = Some(f);
                Err(std::io::ErrorKind::Interrupted.into())
            }),
        };
        match step {
            Ok(0) => break,
            Ok(n) => {
                data.extend_from_slice(&chunk[..n]);
                progress(data.len() as u64, size);
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            // Network folders on Linux answer "Invalid argument" instead of
            // "nothing more" when asked to read at the very end of a file.
            Err(e) if file.is_some() && size.is_some_and(|s| data.len() as u64 >= s) => {
                crate::activity::debug("Reading", format!("Reached the end of {} (the folder said \"{e}\" there)", path.display()));
                break;
            }
            // Not there at all: no point waiting.
            Err(e) if file.is_none() && data.is_empty() && e.kind() == std::io::ErrorKind::NotFound => {
                return Err(format!("Could not open the file: {e}"));
            }
            Err(e) => {
                let Some(wait) = RETRY_WAITS.get(retries) else {
                    let network = if is_network_path(path) { " The file is in a network folder: check the connection to it, or copy the music to this computer." } else { "" };
                    crate::activity::error("Reading", format!("Gave up reading {} after {} tries: {e}", path.display(), retries + 1));
                    return Err(format!("Reading the file failed: {e}.{network}"));
                };
                retries += 1;
                crate::activity::warn(
                    "Reading",
                    format!(
                        "Reading {} failed at {} of {} bytes: {e}. Trying again in {wait} s ({retries} of {})",
                        path.display(),
                        data.len(),
                        size.map(|s| s.to_string()).unwrap_or("?".into()),
                        RETRY_WAITS.len()
                    ),
                );
                file = None;
                std::thread::sleep(std::time::Duration::from_secs(*wait));
            }
        }
    }
    let secs = timer.elapsed().as_secs_f64();
    let rate = data.len() as f64 / 1024.0 / secs.max(0.001);
    let line = format!("Read {} ({} KB, {}, {rate:.0} KB/s)", path.display(), data.len() / 1024, timer.took());
    if secs > 5.0 && rate < 1024.0 {
        crate::activity::info("Reading", format!("{line}: slow, the folder it's in is answering slowly at the moment"));
    } else {
        crate::activity::debug("Reading", line);
    }
    Ok(data)
}

/// A file in a network folder (as far as can be told from its path,
/// and on Windows from what kind of drive it's on).
pub fn is_network_path(path: &Path) -> bool {
    let s = path.to_string_lossy();
    if s.starts_with("\\\\") || s.starts_with("//") || s.contains("/gvfs/") {
        return true;
    }
    #[cfg(target_os = "windows")]
    {
        use std::path::Component;
        if let Some(Component::Prefix(p)) = path.components().next() {
            let root: Vec<u16> = format!("{}\\", p.as_os_str().to_string_lossy()).encode_utf16().chain(Some(0)).collect();
            // SAFETY: a null-terminated drive root.
            let kind = unsafe { windows_sys::Win32::Storage::FileSystem::GetDriveTypeW(root.as_ptr()) };
            return kind == 4; // DRIVE_REMOTE: a mapped network drive
        }
    }
    false
}

/// Read the music for the next tracks to be sent in the background, so a
/// slow network folder is read while the track before is being converted or
/// recorded, rather than holding everything up. Files are read in order,
/// with at most two waiting in memory (a few hundred MB at the very most);
/// `read_whole` takes them from there.
pub fn read_ahead(paths: Vec<PathBuf>) {
    ahead::add(paths);
}

/// A track that won't be sent after all: drop its read-ahead copy.
pub fn forget_read_ahead(path: &Path) {
    ahead::forget(path);
}

mod ahead {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::{Condvar, Mutex, OnceLock};
    use std::time::{Duration, Instant};

    /// Files read and waiting to be used.
    const MAX_READY: usize = 2;
    const MAX_READY_BYTES: usize = 400 << 20;
    /// Read-ahead copies nobody has asked for after this long are dropped.
    const STALE: Duration = Duration::from_secs(600);

    #[derive(Default)]
    struct State {
        pending: VecDeque<PathBuf>,
        reading: Option<(PathBuf, u64, Option<u64>)>,
        ready: Vec<(PathBuf, Instant, Result<Vec<u8>, String>)>,
        working: bool,
    }

    fn shared() -> &'static (Mutex<State>, Condvar) {
        static S: OnceLock<(Mutex<State>, Condvar)> = OnceLock::new();
        S.get_or_init(Default::default)
    }

    pub fn add(paths: Vec<PathBuf>) {
        let (m, cv) = shared();
        let Ok(mut s) = m.lock() else { return };
        for p in paths {
            let known = s.pending.contains(&p) || s.ready.iter().any(|r| r.0 == p) || s.reading.as_ref().is_some_and(|r| r.0 == p);
            if !known {
                s.pending.push_back(p);
            }
        }
        if !s.working && !s.pending.is_empty() {
            s.working = true;
            std::thread::Builder::new().name("read-ahead".into()).spawn(work).ok();
        }
        cv.notify_all();
    }

    #[cfg(test)]
    pub fn ready_count() -> usize {
        shared().0.lock().map(|s| s.ready.len()).unwrap_or(0)
    }

    pub fn forget(path: &Path) {
        let (m, cv) = shared();
        if let Ok(mut s) = m.lock() {
            s.pending.retain(|p| p != path);
            s.ready.retain(|r| r.0 != path);
            cv.notify_all();
        }
    }

    fn work() {
        let (m, cv) = shared();
        loop {
            let path = {
                let Ok(mut s) = m.lock() else { return };
                loop {
                    s.ready.retain(|r| r.1.elapsed() < STALE);
                    if s.pending.is_empty() {
                        s.working = false;
                        return;
                    }
                    let bytes: usize = s.ready.iter().map(|r| r.2.as_ref().map(Vec::len).unwrap_or(0)).sum();
                    if s.ready.len() < MAX_READY && bytes < MAX_READY_BYTES {
                        break;
                    }
                    s = match cv.wait_timeout(s, Duration::from_secs(1)) {
                        Ok((s, _)) => s,
                        Err(_) => return,
                    };
                }
                let p = s.pending.pop_front().unwrap_or_default();
                s.reading = Some((p.clone(), 0, None));
                p
            };
            crate::activity::debug("Reading", format!("Reading ahead: {}", path.display()));
            let r = read_from_disk(&path, &mut |done, size| {
                if let Ok(mut s) = m.lock() {
                    if let Some(r) = &mut s.reading {
                        r.1 = done;
                        r.2 = size;
                    }
                }
                cv.notify_all();
            });
            if let Ok(mut s) = m.lock() {
                s.reading = None;
                s.ready.push((path, Instant::now(), r));
            }
            cv.notify_all();
        }
    }

    /// The file, if it was read ahead (waiting for the read to finish if it
    /// is under way). None: read it now. A file still waiting its turn is
    /// taken off the list and read by the caller.
    pub fn take(path: &Path, progress: &mut dyn FnMut(u64, Option<u64>)) -> Option<Result<Vec<u8>, String>> {
        let (m, cv) = shared();
        let mut s = m.lock().ok()?;
        loop {
            if let Some(i) = s.ready.iter().position(|r| r.0 == path) {
                let (_, _, r) = s.ready.remove(i);
                cv.notify_all();
                drop(s);
                if let Ok(d) = &r {
                    progress(d.len() as u64, Some(d.len() as u64));
                    crate::activity::debug("Reading", format!("{} was already read ahead", path.display()));
                }
                return Some(r);
            }
            match &s.reading {
                Some((p, done, size)) if p == path => {
                    let (done, size) = (*done, *size);
                    drop(s);
                    progress(done, size);
                    s = m.lock().ok()?;
                    s = cv.wait_timeout(s, Duration::from_millis(250)).ok()?.0;
                }
                _ => {
                    s.pending.retain(|p| p != path);
                    return None;
                }
            }
        }
    }
}

/// Decode any supported file into 44.1 kHz, 16-bit, stereo samples (interleaved).
/// The file is read in full first (see `read_whole`).
pub fn decode_to_cd_pcm(path: &Path) -> Result<Vec<i16>, String> {
    decode_to_cd_pcm_with(path, &mut |_| {})
}

/// The same, telling `reading(fraction)` how far reading the file has got
/// (it can take a while from a slow network folder).
pub fn decode_to_cd_pcm_with(path: &Path, reading: &mut dyn FnMut(f32)) -> Result<Vec<i16>, String> {
    let mut rate = 44100;
    let mut stereo: Vec<f32> = Vec::new();
    let bytes = read_whole_with(path, &mut |done, size| {
        if let Some(s) = size.filter(|s| *s > 0) {
            reading((done as f64 / s as f64).min(1.0) as f32);
        }
    })?;
    decode_source(Box::new(std::io::Cursor::new(bytes)), path, &mut |r, s| {
        rate = r;
        stereo.extend_from_slice(s);
        true
    })?;
    if stereo.is_empty() {
        return Err("The file decoded to silence (no audio found)".into());
    }

    let resampled = if rate == 44100 {
        stereo
    } else {
        resample_linear(&stereo, rate, 44100)
    };
    Ok(resampled
        .iter()
        .map(|s| (s.clamp(-1.0, 1.0) * 32767.0).round() as i16)
        .collect())
}

/// Decode a file piece by piece: `sink(sample rate, interleaved stereo)` gets
/// each piece in order and returns false to stop early.
pub fn decode_stream(path: &Path, sink: &mut dyn FnMut(u32, &[f32]) -> bool) -> Result<(), String> {
    let file = File::open(path).map_err(|e| format!("Could not open the file: {e}"))?;
    let len = file.metadata().map(|m| m.len()).ok();
    decode_source(Box::new(EndSafe { file, pos: 0, len }), path, sink)
}

/// A file that reads as ended, rather than failing, when it's asked to read
/// at or past its end (network folders on Linux say "Invalid argument" there).
struct EndSafe {
    file: File,
    pos: u64,
    len: Option<u64>,
}

impl std::io::Read for EndSafe {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match std::io::Read::read(&mut self.file, buf) {
            Ok(n) => {
                self.pos += n as u64;
                Ok(n)
            }
            Err(e) if e.kind() != std::io::ErrorKind::Interrupted && self.len.is_some_and(|l| self.pos >= l) => Ok(0),
            Err(e) => Err(e),
        }
    }
}

impl std::io::Seek for EndSafe {
    fn seek(&mut self, to: std::io::SeekFrom) -> std::io::Result<u64> {
        self.pos = std::io::Seek::seek(&mut self.file, to)?;
        Ok(self.pos)
    }
}

impl symphonia::core::io::MediaSource for EndSafe {
    fn is_seekable(&self) -> bool {
        true
    }
    fn byte_len(&self) -> Option<u64> {
        self.len
    }
}

/// The same, from a file already opened (or read into memory). `path` gives
/// the file type.
fn decode_source(source: Box<dyn symphonia::core::io::MediaSource>, path: &Path, sink: &mut dyn FnMut(u32, &[f32]) -> bool) -> Result<(), String> {
    let mss = MediaSourceStream::new(source, Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension() {
        hint.with_extension(&ext.to_string_lossy());
    }
    // Gapless: leave out the silence MP3 encoders add at the start and end
    // (from the file's encoder info), so albums run on without a gap.
    let opts = FormatOptions { enable_gapless: true, ..Default::default() };
    let probed = symphonia::default::get_probe()
        .format(&hint, mss, &opts, &MetadataOptions::default())
        .map_err(|e| format!("This file type isn't supported: {e}"))?;
    let mut format = probed.format;
    let track = format
        .tracks()
        .iter()
        .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
        .ok_or("The file has no audio in it")?
        .clone();
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| format!("This audio format can't be decoded: {e}"))?;

    let mut stereo: Vec<f32> = Vec::new();
    loop {
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(SymError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(SymError::ResetRequired) => break,
            Err(e) => return Err(format!("Reading the file failed: {e}")),
        };
        if packet.track_id() != track.id {
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(d) => d,
            Err(SymError::DecodeError(_)) => continue,
            Err(e) => return Err(format!("Decoding failed: {e}")),
        };
        let spec = *decoded.spec();
        let channels = spec.channels.count().max(1);
        let mut buf = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
        buf.copy_interleaved_ref(decoded);
        stereo.clear();
        for frame in buf.samples().chunks(channels) {
            let (l, r) = if channels == 1 {
                (frame[0], frame[0])
            } else {
                (frame[0], frame[1])
            };
            stereo.push(l);
            stereo.push(r);
        }
        if !stereo.is_empty() && !sink(spec.rate, &stereo) {
            break;
        }
    }
    Ok(())
}

/// Simple linear-interpolation resampler for interleaved stereo audio.
fn resample_linear(input: &[f32], from: u32, to: u32) -> Vec<f32> {
    let in_frames = input.len() / 2;
    let out_frames = (in_frames as u64 * to as u64 / from as u64) as usize;
    let step = from as f64 / to as f64;
    let mut out = Vec::with_capacity(out_frames * 2);
    for i in 0..out_frames {
        let pos = i as f64 * step;
        let idx = pos.floor() as usize;
        let frac = (pos - idx as f64) as f32;
        let next = (idx + 1).min(in_frames - 1);
        for ch in 0..2 {
            let a = input[idx * 2 + ch];
            let b = input[next * 2 + ch];
            out.push(a + (b - a) * frac);
        }
    }
    out
}

/// Write interleaved stereo 16-bit samples as a standard WAV file.
pub fn write_wav(path: &Path, samples: &[i16]) -> std::io::Result<()> {
    let data_len = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&2u16.to_le_bytes()); // stereo
    out.extend_from_slice(&44100u32.to_le_bytes());
    out.extend_from_slice(&(44100u32 * 4).to_le_bytes());
    out.extend_from_slice(&4u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        out.extend_from_slice(&s.to_le_bytes());
    }
    std::fs::write(path, out)
}

/// If the file is ATRAC3 in a WAV (RIFF) or OMA container, return its kind and raw frames.
pub fn read_atrac_file(path: &Path) -> Option<(AtracKind, Vec<u8>)> {
    let ext = path.extension()?.to_string_lossy().to_lowercase();
    if ext != "wav" && ext != "oma" && ext != "at3" {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    parse_atrac_bytes(&bytes)
}

/// Whether a file holds ATRAC3 (LP2/LP4) and how many bytes of it, from the
/// start of the file only (not the whole file, which over a network share
/// takes long for a big WAV).
pub fn peek_atrac(path: &Path) -> Option<(AtracKind, u64)> {
    use std::io::Read;
    let ext = path.extension()?.to_string_lossy().to_lowercase();
    if ext != "wav" && ext != "oma" && ext != "at3" {
        return None;
    }
    let f = File::open(path).ok()?;
    let size = f.metadata().ok()?.len();
    let mut head = Vec::with_capacity(4096);
    f.take(4096).read_to_end(&mut head).ok()?;
    if head.len() > 12 && &head[0..4] == b"RIFF" && &head[8..12] == b"WAVE" {
        let mut pos = 12usize;
        let mut kind = None;
        while pos + 8 <= head.len() {
            let id = &head[pos..pos + 4];
            let len = u32::from_le_bytes(head[pos + 4..pos + 8].try_into().ok()?) as u64;
            let body = pos + 8;
            if id == b"fmt " && body + 14 <= head.len() {
                if u16::from_le_bytes([head[body], head[body + 1]]) != 0x0270 {
                    return None;
                }
                kind = match u16::from_le_bytes([head[body + 12], head[body + 13]]) {
                    384 => Some(AtracKind::Lp2),
                    192 => Some(AtracKind::Lp4),
                    _ => None,
                };
            } else if id == b"data" {
                return kind.map(|k| (k, len.min(size.saturating_sub(body as u64))));
            }
            pos = body + len as usize + (len as usize & 1);
        }
        return None;
    }
    // Not a WAV: the "EA3" container is small enough to judge from its header.
    parse_atrac_bytes(&head).map(|(k, _)| (k, size.saturating_sub(96)))
}

pub fn parse_atrac_bytes(bytes: &[u8]) -> Option<(AtracKind, Vec<u8>)> {
    if bytes.len() > 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WAVE" {
        let mut pos = 12;
        let mut kind = None;
        while pos + 8 <= bytes.len() {
            let id = &bytes[pos..pos + 4];
            let len = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().ok()?) as usize;
            let body = pos + 8;
            if id == b"fmt " && body + 14 <= bytes.len() {
                let tag = u16::from_le_bytes([bytes[body], bytes[body + 1]]);
                let block_align = u16::from_le_bytes([bytes[body + 12], bytes[body + 13]]);
                if tag != 0x0270 {
                    return None; // ordinary WAV
                }
                kind = match block_align {
                    384 => Some(AtracKind::Lp2),
                    192 => Some(AtracKind::Lp4),
                    _ => None,
                };
            } else if id == b"data" {
                let end = (body + len).min(bytes.len());
                return kind.map(|k| (k, bytes[body..end].to_vec()));
            }
            pos = body + len + (len & 1);
        }
        return None;
    }
    // OMA / "EA3" container: 96-byte header, then ATRAC3 frames.
    if bytes.len() > 96 && &bytes[0..3] == b"EA3" && bytes[32] == 0 {
        let params = u32::from_be_bytes([0, bytes[33], bytes[34], bytes[35]]);
        let frame = (params & 0x3ff) * 8;
        let kind = match frame {
            384 => AtracKind::Lp2,
            192 => AtracKind::Lp4,
            _ => return None,
        };
        return Some((kind, bytes[96..].to_vec()));
    }
    None
}

/// The standard 2048-byte header of an ".aea" (ATRAC1 / SP) file.
pub fn aea_header(title: &str, channels: u8, sound_groups: u32) -> Vec<u8> {
    let mut h = vec![0u8; 2048];
    h[0..4].copy_from_slice(&[0x00, 0x08, 0x00, 0x00]);
    let t = title.as_bytes();
    let n = t.len().min(255);
    h[4..4 + n].copy_from_slice(&t[..n]);
    h[260..264].copy_from_slice(&sound_groups.to_le_bytes());
    h[264] = channels;
    h
}

/// A WAV header for ATRAC3 data (LP2/LP4), so other software can read it.
pub fn atrac3_wav_header(kind: AtracKind, data_len: u32) -> Vec<u8> {
    let (block_align, bytes_per_sec): (u16, u32) = match kind {
        AtracKind::Lp2 => (384, 16537),
        AtracKind::Lp4 => (192, 8268),
    };
    let mut h = Vec::new();
    h.extend_from_slice(b"RIFF");
    h.extend_from_slice(&(data_len + 4 + 8 + 32 + 8).to_le_bytes());
    h.extend_from_slice(b"WAVEfmt ");
    h.extend_from_slice(&32u32.to_le_bytes());
    h.extend_from_slice(&0x0270u16.to_le_bytes());
    h.extend_from_slice(&2u16.to_le_bytes());
    h.extend_from_slice(&44100u32.to_le_bytes());
    h.extend_from_slice(&bytes_per_sec.to_le_bytes());
    h.extend_from_slice(&block_align.to_le_bytes());
    h.extend_from_slice(&0u16.to_le_bytes());
    h.extend_from_slice(&14u16.to_le_bytes());
    // The coding mode (twice): LP4 is joint stereo, LP2 plain stereo.
    let joint = (kind == AtracKind::Lp4) as u8;
    h.extend_from_slice(&[0x01, 0x00, 0x00, 0x10, 0x00, 0x00, joint, 0x00, joint, 0x00, 0x01, 0x00, 0x00, 0x00]);
    h.extend_from_slice(b"data");
    h.extend_from_slice(&data_len.to_le_bytes());
    h
}

/// MiniDisc titles are plain text: fold accents and drop what the recorder can't show.
pub fn md_safe_title(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        let mapped = match c {
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => "a",
            'À' | 'Á' | 'Â' | 'Ã' | 'Ä' | 'Å' => "A",
            'è' | 'é' | 'ê' | 'ë' => "e",
            'È' | 'É' | 'Ê' | 'Ë' => "E",
            'ì' | 'í' | 'î' | 'ï' => "i",
            'Ì' | 'Í' | 'Î' | 'Ï' => "I",
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' => "o",
            'Ò' | 'Ó' | 'Ô' | 'Õ' | 'Ö' | 'Ø' => "O",
            'ù' | 'ú' | 'û' | 'ü' => "u",
            'Ù' | 'Ú' | 'Û' | 'Ü' => "U",
            'ç' => "c",
            'Ç' => "C",
            'ñ' => "n",
            'Ñ' => "N",
            'ß' => "ss",
            'æ' => "ae",
            'Æ' => "AE",
            '’' | '‘' | '′' | '`' | '´' => "'",
            '“' | '”' | '″' | '„' => "\"",
            // All the dash-like characters (MusicBrainz uses '‐' U+2010).
            '‐' | '‑' | '‒' | '–' | '—' | '―' | '−' | '⁃' => "-",
            '\u{a0}' | '\u{2002}'..='\u{200a}' | '\u{202f}' => " ",
            '×' => "x",
            '…' => "...",
            c if c.is_ascii() && !c.is_ascii_control() => {
                out.push(c);
                continue;
            }
            _ => "",
        };
        out.push_str(mapped);
    }
    out.trim().chars().take(120).collect()
}

pub fn fmt_time(secs: f64) -> String {
    let s = secs.max(0.0).round() as u64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Music read ahead comes from memory (here, after the file has gone),
    /// and progress reaches the whole file.
    #[test]
    fn music_read_ahead_comes_from_memory() {
        let dir = std::env::temp_dir().join(format!("dh-ahead-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("song.bin");
        let body: Vec<u8> = (0..3_000_000u32).map(|i| (i % 251) as u8).collect();
        std::fs::write(&p, &body).unwrap();
        read_ahead(vec![p.clone()]);
        let start = std::time::Instant::now();
        // Wait for it to be read (it's taken off the list once it's asked for,
        // so look without asking).
        while start.elapsed() < std::time::Duration::from_secs(10) {
            if ahead::ready_count() > 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        std::fs::remove_file(&p).unwrap();
        let mut last = (0, None);
        let got = read_whole_with(&p, &mut |d, s| last = (d, s)).unwrap();
        assert_eq!(got, body);
        assert_eq!(last, (body.len() as u64, Some(body.len() as u64)));
        // Asked for once: the copy is gone, so now it's read from the disk (and isn't there).
        assert!(read_whole_with(&p, &mut |_, _| {}).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A file that isn't there fails at once, without the waits meant for a
    /// network that has dropped out.
    #[test]
    fn a_missing_file_fails_straight_away() {
        let start = std::time::Instant::now();
        let r = read_whole_with(Path::new("/no/such/folder/song.mp3"), &mut |_, _| {});
        assert!(r.is_err());
        assert!(start.elapsed() < std::time::Duration::from_secs(1));
    }

    #[test]
    fn wav_round_trip_and_resample() {
        let dir = std::env::temp_dir().join("disc-harbor-test");
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("tone.wav");
        // One second of a 440 Hz tone.
        let samples: Vec<i16> = (0..44100)
            .flat_map(|i| {
                let v = ((i as f32 * 440.0 * std::f32::consts::TAU / 44100.0).sin() * 12000.0) as i16;
                [v, v]
            })
            .collect();
        write_wav(&p, &samples).unwrap();
        let meta = read_meta(&p).unwrap();
        assert!((meta.secs - 1.0).abs() < 0.01, "secs {}", meta.secs);
        assert_eq!(meta.title, "tone");
        let pcm = decode_to_cd_pcm(&p).unwrap();
        assert_eq!(pcm.len(), samples.len());
        let max_err = pcm.iter().zip(&samples).map(|(a, b)| (*a as i32 - *b as i32).abs()).max().unwrap();
        assert!(max_err <= 2, "max_err {max_err}");
        let up = resample_linear(&[0.0, 0.0, 1.0, 1.0], 22050, 44100);
        assert_eq!(up.len(), 8);
    }

    #[test]
    fn atrac_wav_detection() {
        let data = vec![7u8; 384 * 10];
        let mut f = atrac3_wav_header(AtracKind::Lp2, data.len() as u32);
        f.extend_from_slice(&data);
        let (k, d) = parse_atrac_bytes(&f).unwrap();
        assert_eq!(k, AtracKind::Lp2);
        assert_eq!(d.len(), data.len());
        let mut f = atrac3_wav_header(AtracKind::Lp4, 192);
        f.extend_from_slice(&[1u8; 192]);
        assert_eq!(parse_atrac_bytes(&f).unwrap().0, AtracKind::Lp4);
    }

    #[test]
    fn titles_are_md_safe() {
        assert_eq!(md_safe_title("Björk – Jóga"), "Bjork - Joga");
        assert_eq!(md_safe_title("  Café ★ "), "Cafe");
        assert_eq!(md_safe_title("19‐2000 (Soulchild remix)"), "19-2000 (Soulchild remix)");
        assert_eq!(md_safe_title("X‐Press 2"), "X-Press 2");
        assert_eq!(md_safe_title("12″ mix"), "12\" mix");
    }

    #[test]
    fn reads_old_style_tags() {
        let mut b = [0u8; 128];
        b[..3].copy_from_slice(b"TAG");
        b[3..13].copy_from_slice(b"Fall Down ");
        b[33..43].copy_from_slice(b"Blindspott");
        b[63..73].copy_from_slice(b"Blindspott");
        b[126] = 4;
        let m = parse_id3v1(&b).unwrap();
        assert_eq!((m.title.as_str(), m.artist.as_str(), m.album.as_str(), m.track_no), ("Fall Down", "Blindspott", "Blindspott", 4));
        b[0] = b'X';
        assert!(parse_id3v1(&b).is_none());
    }

    #[test]
    fn repairs_byte_swapped_text() {
        let garbled: String = "07. Mumford & Sons".chars().map(|c| char::from_u32((c as u32) << 8).unwrap()).collect();
        assert_eq!(clean_text(&garbled), "07. Mumford & Sons");
        let garbled: String = "Little Lion Man".chars().map(|c| char::from_u32((c as u32) << 8).unwrap()).collect();
        assert_eq!(clean_text(&garbled), "Little Lion Man");
        // Real text is left alone, including CJK.
        assert_eq!(clean_text("  Björk\0"), "Björk");
        assert_eq!(clean_text("一二三"), "一二三");
    }

    /// Times decoding real files listed in DISC_HARBOR_META_FILES the way
    /// the player does: how long until the first sound, and in all.
    /// Run: cargo test --release decode_timing -- --ignored --nocapture
    #[test]
    #[ignore]
    fn decode_timing() {
        let list = std::env::var("DISC_HARBOR_META_FILES").unwrap_or_default();
        for p in list.split('|').filter(|p| !p.is_empty()) {
            let t0 = std::time::Instant::now();
            let mut first = None;
            let mut frames = 0usize;
            let mut rate = 0;
            let r = decode_stream(Path::new(p), &mut |r, s| {
                first.get_or_insert(t0.elapsed());
                rate = r;
                frames += s.len() / 2;
                true
            });
            println!("{p}\n  first sound after {:?}, all {:?}, {:.1}s of audio at {rate} Hz, {:?}", first, t0.elapsed(), frames as f64 / rate.max(1) as f64, r);
        }
    }

    /// Prints what is read from real files listed in DISC_HARBOR_META_FILES
    /// (separated by "|"). Run by hand: cargo test -- --ignored --nocapture
    #[test]
    #[ignore]
    fn reads_real_files() {
        let list = std::env::var("DISC_HARBOR_META_FILES").unwrap_or_default();
        for p in list.split('|').filter(|p| !p.is_empty()) {
            let m = read_meta(Path::new(p));
            println!("{p}\n  -> {:?}", m.map(|m| (m.title, m.artist, m.album, m.disc_no, m.track_no)));
            if std::env::var_os("DISC_HARBOR_META_ALL").is_some() {
                let file = File::open(p).unwrap();
                let mss = MediaSourceStream::new(Box::new(file), Default::default());
                let mut probed = symphonia::default::get_probe()
                    .format(&Hint::new(), mss, &FormatOptions::default(), &MetadataOptions::default())
                    .unwrap();
                let mut tags = Vec::new();
                if let Some(m) = probed.metadata.get() {
                    if let Some(r) = m.current() {
                        tags.extend(r.tags().iter().cloned());
                    }
                }
                if let Some(r) = probed.format.metadata().current() {
                    tags.extend(r.tags().iter().cloned());
                }
                for t in tags {
                    println!("     {} {:?} = {}", t.key, t.std_key, t.value);
                }
            }
        }
    }

    #[test]
    fn reads_cd_numbers() {
        assert_eq!(first_number("1/2"), 1);
        assert_eq!(first_number("Set 2"), 2);
        assert_eq!(first_number("none"), 0);
        assert_eq!(disc_from_name("CD2"), 2);
        assert_eq!(disc_from_name("Disc 1"), 1);
        assert_eq!(disc_from_name("Set_2"), 2);
        assert_eq!(disc_from_name("M.O.S The Annual 2004 CD2 09 - Love Story"), 2);
        // Words that merely contain "set" or "cd" don't count.
        assert_eq!(disc_from_name("Sunset 2"), 0);
        assert_eq!(disc_from_name("ABCD 3"), 0);
        assert_eq!(disc_from_name("The Annual 2000"), 0);
    }

    #[test]
    fn guesses_album_from_folders() {
        let p = Path::new("M:/Blindspott/Blindspott/104-fall_down.mp3");
        assert_eq!(guess_from_folders(p), ("Blindspott".to_string(), "Blindspott".to_string()));
        let p = Path::new("M:/Lisa Loeb/Unknown Album/Summer.mp3");
        assert_eq!(guess_from_folders(p), (String::new(), "Lisa Loeb".to_string()));
        let p = Path::new("M:/Some Album/song.mp3");
        assert_eq!(guess_from_folders(p), ("Some Album".to_string(), String::new()));
    }
}
