//! The music library on this computer, and the app's saved settings.

use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;

use serde::{Deserialize, Serialize};

use crate::audio::{self, AtracKind};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LibTrack {
    /// None for the built-in sample tracks shown with the demo disc.
    pub path: Option<PathBuf>,
    pub title: String,
    pub artist: String,
    pub album: String,
    /// Which CD of a multi-CD album (0: not known).
    #[serde(default)]
    pub disc_no: u32,
    pub track_no: u32,
    pub secs: f64,
    pub kind: String,
    pub atrac: Option<AtracKind>,
    /// File size and last-modified time when the tags were read, so an
    /// unchanged file can be taken from the cache without opening it.
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub mtime: u64,
    /// Which version of the tag reader read this (older ones are read again).
    #[serde(default)]
    pub tags_v: u32,
    /// The album's artist as tagged ("Various Artists" on most compilations).
    #[serde(default)]
    pub album_artist: String,
    /// Tagged as part of a compilation (iTunes' and others' "compilation" flag).
    #[serde(default)]
    pub compilation: bool,
}

/// Compare text ignoring case, with runs of digits compared by value.
pub fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let (a, b) = (a.to_lowercase(), b.to_lowercase());
    let (mut x, mut y) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (x.peek().copied(), y.peek().copied()) {
            (None, None) => return a.cmp(&b),
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(c), Some(d)) if c.is_ascii_digit() && d.is_ascii_digit() => {
                let take = |it: &mut std::iter::Peekable<std::str::Chars>| {
                    let mut s = String::new();
                    while let Some(c) = it.peek().copied().filter(char::is_ascii_digit) {
                        s.push(c);
                        it.next();
                    }
                    s
                };
                let (m, n) = (take(&mut x), take(&mut y));
                let (m0, n0) = (m.trim_start_matches('0'), n.trim_start_matches('0'));
                let o = m0.len().cmp(&n0.len()).then_with(|| m0.cmp(n0));
                if o != Ordering::Equal {
                    return o;
                }
            }
            (Some(c), Some(d)) => {
                if c != d {
                    return c.cmp(&d);
                }
                x.next();
                y.next();
            }
        }
    }
}

/// Bump when the tag reader learns something new, so cached tracks are
/// read again: 1 = disc numbers, 2 = track artist before album artist,
/// 3 = the album artist and compilation flag (to tell compilations).
pub const TAGS_VERSION: u32 = 3;

impl LibTrack {
    /// Where the track sits in its album: CD first, then track number.
    /// Tracks without a number go after the numbered ones.
    pub fn album_pos(&self) -> (u32, u32) {
        (self.disc_no, if self.track_no == 0 { u32::MAX } else { self.track_no })
    }

    /// Play order within an album: CD, track number, then the title with
    /// numbers compared as numbers ("Part 2" before "Part 10"), which
    /// matters for audiobooks whose parts share a chapter number.
    pub fn play_cmp(&self, other: &LibTrack) -> std::cmp::Ordering {
        self.album_pos().cmp(&other.album_pos()).then_with(|| natural_cmp(&self.title, &other.title))
    }

    /// The number a file's name starts with: "07 - Thank You.mp3" is
    /// (0, 7); "2-05 Song.flac" or "2.05 Song" is (2, 5). A year
    /// ("1999 ...") isn't one.
    pub fn file_number(&self) -> Option<(u32, u32)> {
        let stem = self.path.as_ref()?.file_stem()?.to_string_lossy().to_string();
        let digits = |s: &str| s.chars().take_while(|c| c.is_ascii_digit()).collect::<String>();
        let first = digits(&stem);
        if first.is_empty() || first.len() > 3 {
            return None;
        }
        let rest = &stem[first.len()..];
        // "2-05": a disc number, then the track's.
        if first.len() == 1 {
            if let Some(after) = rest.strip_prefix(['-', '.']) {
                let second = digits(after);
                if second.len() == 2 {
                    return Some((first.parse().ok()?, second.parse().ok()?));
                }
            }
        }
        // A number on its own, then a space, dash, dot or underscore.
        if rest.is_empty() || rest.starts_with([' ', '-', '.', '_']) {
            return Some((0, first.parse().ok()?));
        }
        None
    }

    pub fn display_title(&self) -> String {
        if self.artist.is_empty() {
            self.title.clone()
        } else {
            format!("{} - {}", self.artist, self.title)
        }
    }
}

/// Put an album's tracks (indexes into `lib`) in the album's order: by CD
/// (a track without a CD number counts as CD 1), then track number. When
/// the tags' numbers clash (two tracks both "6", as when tags were copied
/// between files) but the file names are numbered without clashing ("06 -
/// Thank You", "07 - Thank You (version 2)"), the file names say the order.
pub fn sort_album(lib: &[LibTrack], tracks: &mut [usize]) {
    let disc = |t: &LibTrack| t.disc_no.max(1);
    let files = file_order(lib, tracks);
    let key = |pos: usize, i: usize| -> (u32, u32) {
        match &files {
            Some(f) => f[pos],
            None => (disc(&lib[i]), if lib[i].track_no == 0 { u32::MAX } else { lib[i].track_no }),
        }
    };
    let mut keyed: Vec<((u32, u32), usize)> = tracks.iter().enumerate().map(|(pos, i)| (key(pos, *i), *i)).collect();
    keyed.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| natural_cmp(&lib[a.1].title, &lib[b.1].title)));
    for (slot, (_, i)) in tracks.iter_mut().zip(keyed) {
        *slot = i;
    }
}

/// When an album's order comes from its file names (its tags' track
/// numbers clash, its file names' don't): each track's (CD, number) from
/// its file name, in the order of `tracks`.
pub fn file_order(lib: &[LibTrack], tracks: &[usize]) -> Option<Vec<(u32, u32)>> {
    let disc = |t: &LibTrack| t.disc_no.max(1);
    let unique = |keys: &[(u32, u32)]| {
        let mut k = keys.to_vec();
        k.sort_unstable();
        k.windows(2).all(|w| w[0] != w[1])
    };
    if tracks.len() < 2 {
        return None;
    }
    let tags: Vec<(u32, u32)> = tracks.iter().map(|i| (disc(&lib[*i]), lib[*i].track_no)).collect();
    if tags.iter().all(|k| k.1 > 0) && unique(&tags) {
        return None;
    }
    let files: Vec<(u32, u32)> = tracks
        .iter()
        .map(|i| lib[*i].file_number().map(|(d, n)| (if d > 0 { d } else { disc(&lib[*i]) }, n)))
        .collect::<Option<_>>()?;
    unique(&files).then_some(files)
}

/// A disc title for these tracks: "Artist - Album" for one album,
/// "Artist - Various Albums" for one artist, "Various Artists - Album" for a
/// compilation and "Various Artists - Mixed Albums" otherwise.
pub fn suggest_disc_title(tracks: &[&LibTrack]) -> Option<String> {
    fn distinct(v: impl Iterator<Item = String>) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for s in v {
            let s = s.trim().to_string();
            if !s.is_empty() && !out.iter().any(|o| o.to_lowercase() == s.to_lowercase()) {
                out.push(s);
            }
        }
        out
    }
    if tracks.is_empty() {
        return None;
    }
    let artists = distinct(tracks.iter().map(|t| t.artist.clone()));
    let albums = distinct(tracks.iter().map(|t| t.album.clone()));
    let some_untagged_artist = tracks.iter().any(|t| t.artist.trim().is_empty());
    let artist = match (artists.as_slice(), some_untagged_artist) {
        ([], _) => None,
        ([a], false) => Some(a.clone()),
        _ => Some("Various Artists".to_string()),
    };
    let some_untagged_album = tracks.iter().any(|t| t.album.trim().is_empty());
    let album = match (albums.as_slice(), some_untagged_album) {
        ([], _) => None,
        ([a], false) => Some(a.clone()),
        _ if artists.len() == 1 && !some_untagged_artist => Some("Various Albums".to_string()),
        _ => Some("Mixed Albums".to_string()),
    };
    match (artist, album) {
        (Some(a), Some(b)) => Some(format!("{a} - {b}")),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Settings {
    pub folders: Vec<PathBuf>,
    /// Music folders added by their network address (\\nas\music,
    /// smb://nas/music): the address, and the folder it opened as. On Linux
    /// the share is connected again from the address when it isn't there.
    pub network: Vec<NetFolder>,
    /// Single files added with "Add files" or by dropping them on the window.
    pub files: Vec<PathBuf>,
    /// Optional path to an ATRAC3 encoder (e.g. atracdenc) for LP2/LP4.
    pub encoder_path: String,
    /// How tracks are titled on a disc: TITLES_NAME, TITLES_COMPILATIONS
    /// (the default) or TITLES_ARTIST.
    pub disc_titles: u8,
    pub save_folder: Option<PathBuf>,
    /// My Music view: 0 = by artist (folders), 1 = all tracks in one list.
    pub library_view: u8,
    /// Check the music folders for changes every time the app starts.
    pub scan_on_start: bool,
    /// Suggest checking for new music when the last check is older than this.
    pub scan_reminder_days: u32,
    /// When the music folders were last checked (seconds since 1970; 0 = not known).
    pub last_scan: u64,
    /// Where ripped CDs are saved (None = the Music folder).
    pub rip_folder: Option<PathBuf>,
    /// 0 = FLAC (lossless and smaller), 1 = WAV.
    pub rip_format: u8,
    /// File names for ripped tracks, e.g. "{albumartist}/{album}/{tracknumber} - {title}".
    pub rip_pattern: String,
    /// Read every part of the CD twice and compare (slower, catches read errors).
    pub rip_verify: bool,
    /// Also save the cover as cover.jpg next to the tracks.
    pub rip_cover_file: bool,
    /// Eject the CD when ripping is done.
    pub rip_eject: bool,
    /// The input records and tapes are recorded from (its name).
    pub rec_input: String,
    /// Hear the input through the speakers while recording.
    pub rec_hear: bool,
    /// The shortest quiet gap between two songs (seconds).
    pub rec_gap: f32,
    /// Stop recording by itself after a minute of quiet.
    pub rec_autostop: bool,
    /// Remove a record's clicks and pops when saving.
    pub rec_clicks: bool,
    /// Remove mains hum when saving: 0 = no, 50 or 60 (Hz).
    pub rec_hum: u8,
    /// The app key for naming tracks by their sound on AcoustID.
    pub acoustid_key: String,
    /// Artists view: leave out the "Compilations" entry.
    pub hide_compilations: bool,
    /// Artists view: also list each artist's songs on compilations.
    pub compilation_songs: bool,
    /// The log at the bottom shown in full (else one summary line). None:
    /// not chosen yet, so it's open on a tall window and folded on a short one.
    pub log_open: Option<bool>,
    /// What the activity log file records: 0 errors, 1 and warnings,
    /// 2 and what happens (usual), 3 everything (see `activity::Level`).
    pub log_level: u8,
    /// "Install on this computer" was answered with "Don't ask again".
    pub install_dismissed: bool,
    /// Send tracks that follow on in an album so the music runs on without a gap.
    pub gapless: bool,
    /// Look on GitHub (at most once a day) for a newer version of the app.
    pub update_check: bool,
    /// When GitHub was last asked (seconds since 1970; 0 = never).
    pub update_checked: u64,
    /// The newest version GitHub reported then, e.g. "0.1.2" (empty = none newer known).
    pub update_latest: String,
    /// The version whose notice was hidden with "Not now".
    pub update_skipped: String,
    /// Experiment (Mac only): try writing PCM and the ATRAC formats to Hi-MD
    /// discs by taking the recorder over directly over USB. Off by default:
    /// macOS 26 doesn't allow it, so a Mac writes "MP3 as is" only.
    pub mac_direct_usb: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            folders: Vec::new(),
            network: Vec::new(),
            files: Vec::new(),
            encoder_path: String::new(),
            disc_titles: TITLES_COMPILATIONS,
            save_folder: None,
            library_view: 0,
            scan_on_start: false,
            scan_reminder_days: 7,
            last_scan: 0,
            rip_folder: None,
            rip_format: 0,
            rip_pattern: DEFAULT_RIP_PATTERN.to_string(),
            rip_verify: true,
            rip_cover_file: true,
            rip_eject: true,
            rec_input: String::new(),
            rec_hear: false,
            rec_gap: 1.0,
            rec_autostop: true,
            rec_clicks: false,
            rec_hum: 0,
            acoustid_key: String::new(),
            hide_compilations: false,
            compilation_songs: false,
            log_open: None,
            log_level: 2,
            install_dismissed: false,
            gapless: false,
            update_check: true,
            update_checked: 0,
            update_latest: String::new(),
            update_skipped: String::new(),
            mac_direct_usb: false,
        }
    }
}

/// A music folder on another computer or a NAS, added by its address.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct NetFolder {
    /// As typed, tidied: "smb://nas/music/Albums" or "\\nas\music\Albums".
    pub address: String,
    /// Where it opened on this computer (one of `Settings::folders`).
    pub path: PathBuf,
}

pub const DEFAULT_RIP_PATTERN: &str = "{albumartist}/{album}/{tracknumber} - {title}";

impl Settings {
    /// The folder ripped CDs go into.
    pub fn rip_root(&self) -> PathBuf {
        // Unless chosen, the first music folder (so rips land in the
        // library), else the computer's Music folder.
        self.rip_folder
            .clone()
            .or_else(|| self.folders.first().cloned())
            .or_else(dirs::audio_dir)
            .or_else(|| dirs::home_dir().map(|h| h.join("Music")))
            .unwrap_or_else(|| PathBuf::from("Music"))
    }
}

/// What a naming pattern can use for one ripped track.
#[derive(Clone, Debug, Default)]
pub struct RipFields {
    pub album_artist: String,
    pub artist: String,
    pub album: String,
    pub title: String,
    pub year: String,
    pub track: u32,
    pub disc: u32,
}

/// Fill in a naming pattern for one ripped track. Each part is made safe for
/// a file name; "/" in the pattern makes folders.
pub fn rip_path(root: &Path, pattern: &str, f: &RipFields, ext: &str) -> PathBuf {
    let pattern = if pattern.trim().is_empty() { DEFAULT_RIP_PATTERN } else { pattern };
    let parts: Vec<&str> = pattern.split(['/', '\\']).filter(|p| !p.trim().is_empty()).collect();
    let mut path = root.to_path_buf();
    for (i, part) in parts.iter().enumerate() {
        let mut s = part.to_string();
        let number = format!("{:02}", f.track);
        let disc = f.disc.max(1).to_string();
        for (key, val) in [
            ("{albumartist}", f.album_artist.as_str()),
            ("{artist}", f.artist.as_str()),
            ("{album}", f.album.as_str()),
            ("{title}", f.title.as_str()),
            ("{year}", f.year.as_str()),
            ("{tracknumber}", number.as_str()),
            ("{discnumber}", disc.as_str()),
        ] {
            s = s.replace(key, &safe_name(val));
        }
        let mut s = safe_name(&s);
        if s.is_empty() {
            s = "Unknown".into();
        }
        if i + 1 == parts.len() {
            s = format!("{s}.{ext}");
        }
        path.push(s);
    }
    path
}

/// Remove characters Windows (and others) don't allow in file names.
pub fn safe_name(s: &str) -> String {
    let cleaned: String = s.chars().map(|c| if "<>:\"/\\|?*".contains(c) || c.is_control() { '_' } else { c }).collect();
    let t: String = cleaned.trim().chars().take(120).collect();
    let t = t.trim_end_matches(['.', ' ']).to_string();
    let reserved = ["CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "LPT1", "LPT2", "LPT3"];
    if reserved.contains(&t.to_uppercase().as_str()) {
        format!("_{t}")
    } else {
        t
    }
}

/// Seconds since 1970.
pub fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// When the saved library was last written (a stand-in for the last check
/// from before the time of each check was remembered).
pub fn cache_saved_at() -> Option<u64> {
    let m = std::fs::metadata(cache_file()?).ok()?.modified().ok()?;
    m.duration_since(std::time::UNIX_EPOCH).ok().map(|d| d.as_secs())
}

/// "3 days ago", "2 hours ago", "just now".
pub fn ago(secs: u64) -> String {
    let (n, unit) = match secs {
        s if s < 120 => return "just now".into(),
        s if s < 7200 => (s / 60, "minute"),
        s if s < 2 * 86400 => (s / 3600, "hour"),
        s => (s / 86400, "day"),
    };
    format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" })
}

fn settings_file() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("DiscHarbor").join("settings.json"))
}

impl Settings {
    pub fn load() -> Self {
        settings_file()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        if let Some(p) = settings_file() {
            if let Some(dir) = p.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if let Ok(s) = serde_json::to_string_pretty(self) {
                let _ = std::fs::write(p, s);
            }
        }
    }
}

pub enum ScanMsg {
    Found(LibTrack),
    /// How far it has got: music files found so far, of which read, and
    /// the folder being looked through (None once all have been looked at).
    Progress { found: usize, read: usize, folder: Option<String> },
    /// A music folder that couldn't be opened (its tracks are kept as they were).
    Unreachable(PathBuf),
    /// Finished: (tracks found, of which taken unchanged from the cache).
    Done(usize, usize),
}

// ---------------------------------------------------------------------------
// Library cache: what was found last time, so the app opens with the music
// already listed and only re-reads files that are new or changed.

const CACHE_VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
struct CacheFile {
    version: u32,
    tracks: Vec<LibTrack>,
}

pub fn cache_file() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("DiscHarbor").join("library-cache.json"))
}

/// The tracks saved last time (empty if there is no cache or it is unreadable).
pub fn load_cache() -> Vec<LibTrack> {
    load_cache_all().into_iter().filter(|t| t.path.as_deref().is_some_and(|p| !set_aside(p))).collect()
}

/// The saved library as saved, set-aside copies included (older saves have them).
pub fn load_cache_all() -> Vec<LibTrack> {
    cache_file()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str::<CacheFile>(&s).ok())
        .filter(|c| c.version == CACHE_VERSION)
        .map(|c| c.tracks.into_iter().filter(|t| t.path.is_some()).collect())
        .unwrap_or_default()
}

/// Save the library (sample tracks are never saved).
pub fn save_cache(tracks: &[LibTrack]) {
    let Some(p) = cache_file() else { return };
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let file = CacheFile {
        version: CACHE_VERSION,
        tracks: tracks.iter().filter(|t| t.path.is_some()).cloned().collect(),
    };
    if let Ok(s) = serde_json::to_string(&file) {
        // Write to a side file first so a crash never leaves half a cache.
        let tmp = p.with_extension("json.tmp");
        if std::fs::write(&tmp, s).is_ok() {
            let _ = std::fs::rename(&tmp, &p);
        }
    }
}

pub fn clear_cache() {
    if let Some(p) = cache_file() {
        let _ = std::fs::remove_file(p);
    }
}

/// File size and modified time (seconds), used to spot changed files.
fn stamp(path: &Path) -> Option<(u64, u64)> {
    let m = std::fs::metadata(path).ok()?;
    let mtime = m
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    Some((m.len(), mtime))
}

pub fn is_audio(path: &Path) -> bool {
    path.extension()
        .map(|e| {
            let e = e.to_string_lossy().to_lowercase();
            audio::AUDIO_EXTENSIONS.contains(&e.as_str())
        })
        .unwrap_or(false)
}

/// Music Disc Harbor can't play (yet), which still counts as music when
/// deciding whether a folder is empty or what goes along with an album.
const OTHER_MUSIC: &[&str] = &["wma", "ape", "wv", "aif", "aiff", "mpc", "opus", "ra", "mka", "dsf", "dff", "m4b", "m4p"];

/// Any music file, playable here or not.
pub fn is_music(path: &Path) -> bool {
    is_audio(path) || path.extension().is_some_and(|e| OTHER_MUSIC.contains(&e.to_string_lossy().to_lowercase().as_str()))
}

/// A WMA file's tags as a library track (for the clean-up: My Music can't
/// play WMA, so it doesn't list them).
pub fn load_wma(path: &Path) -> Option<LibTrack> {
    let tags = crate::asf::read(path).ok()?;
    let (size, mtime) = stamp(path).unwrap_or((0, 0));
    let text = |n: &str| tags.get(n).map(|s| s.trim().to_string()).unwrap_or_default();
    let stem = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let title = Some(text("Title")).filter(|t| !t.is_empty()).unwrap_or_else(|| stem.trim_start_matches(|c: char| c.is_ascii_digit() || " -._".contains(c)).to_string());
    let mut artist = text("Author");
    if artist.is_empty() {
        artist = Some(text("WM/AlbumArtist")).filter(|a| !a.eq_ignore_ascii_case("unknown artist")).unwrap_or_default();
    }
    // "WM/TrackNumber" counts from 1; the older "WM/Track" from 0.
    let track_no = match crate::asf::number(tags.get("WM/TrackNumber")) {
        0 => tags.get("WM/Track").and_then(|t| t.trim().parse::<u32>().ok()).map_or(0, |n| n + 1),
        n => n,
    };
    Some(LibTrack {
        path: Some(path.to_path_buf()),
        title,
        artist,
        album: text("WM/AlbumTitle"),
        disc_no: crate::asf::number(tags.get("WM/PartOfSet")),
        track_no,
        secs: tags.secs,
        kind: "WMA".into(),
        atrac: None,
        size,
        mtime,
        tags_v: TAGS_VERSION,
        album_artist: text("WM/AlbumArtist"),
        compilation: tags.get("WM/IsCompilation").is_some_and(crate::audio::flag_on),
    })
}

/// Inside the folder the library clean-up moves extra copies into: they're
/// out of the way, so My Music leaves them out.
pub fn set_aside(p: &Path) -> bool {
    p.components().any(|c| c.as_os_str() == crate::cleanup::SET_ASIDE)
}

/// A file name boiled down for matching: no track number in front, no
/// extension, letters and digits only, lower case ("06 - Butterfly.mp3"
/// and "Butterfly.flac" both give "butterfly").
fn name_key(s: &str) -> String {
    let s = s.trim().to_lowercase();
    let s = s.trim_start_matches(|c: char| c.is_ascii_digit() || matches!(c, ' ' | '-' | '.' | '_' | '(' | ')' | '[' | ']'));
    s.chars().filter(|c| c.is_alphanumeric()).collect()
}

/// Look for a library file that isn't where the library says it is: first
/// in the clean-up's record of what it moved, then in its old folder and
/// the folders above it, up to the music folder it belongs to. Files that
/// are already other tracks in the library (`known`) are never taken. Each
/// candidate is checked by its title tag or its exact size, so a same-named
/// song on another album isn't mistaken for it. Gives up at `deadline`.
pub fn find_moved(t: &LibTrack, roots: &[PathBuf], known: &std::collections::HashSet<PathBuf>, deadline: std::time::Instant) -> Option<PathBuf> {
    let old = t.path.as_deref()?;
    if let Some(p) = crate::cleanup::moved_to(old) {
        return Some(p);
    }
    let ext = old.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let stem = old.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let keys: Vec<String> = [name_key(&stem), name_key(&t.title)].into_iter().filter(|k| !k.is_empty()).collect();
    let root = roots.iter().filter(|r| old.starts_with(r)).max_by_key(|r| r.components().count());
    let title = name_key(&t.title);
    let fits = |p: &Path, by_name: bool| -> bool {
        if known.contains(p) {
            return false;
        }
        let size = std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
        let same_size = t.size > 0 && size == t.size;
        if !by_name && !same_size {
            return false;
        }
        if same_size && by_name {
            return true;
        }
        // Read its tags to be sure.
        load_file(p).is_some_and(|f| !title.is_empty() && name_key(&f.title) == title && (by_name || f.artist.trim().eq_ignore_ascii_case(t.artist.trim())))
    };
    let mut looked: Vec<PathBuf> = Vec::new();
    let mut dir = old.parent();
    // The name of the folder (or file) just below `dir` on the old path.
    let mut below = old.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let mut levels = 0;
    while let Some(d) = dir {
        if d.is_dir() {
            let mut files = Vec::new();
            if root.is_some_and(|r| d == r.as_path()) {
                // The music folder itself: searching all of it would take as
                // long as a rescan, so only folders named like the missing
                // one ("Bob Marley" for "Bob Marley and The Wailers").
                let mut subs: Vec<PathBuf> = std::fs::read_dir(d).map(|r| r.flatten().map(|e| e.path()).collect()).unwrap_or_default();
                subs.sort();
                for s in subs {
                    let similar = s.file_name().is_some_and(|n| folder_like(&n.to_string_lossy(), &below));
                    if similar && s.is_dir() {
                        walk_skipping(&s, &mut files, 1, &looked, deadline);
                    }
                }
            } else {
                walk_skipping(d, &mut files, 0, &looked, deadline);
            }
            // The same name, then the same name in other formats, then
            // anything with the same size.
            let same_ext = |p: &Path| p.extension().is_some_and(|e| e.to_string_lossy().to_lowercase() == ext);
            let mut named: Vec<&PathBuf> = files
                .iter()
                .filter(|p| p.file_stem().is_some_and(|s| keys.contains(&name_key(&s.to_string_lossy()))))
                .collect();
            named.sort_by_key(|p| !same_ext(p));
            for p in &named {
                if fits(p, true) {
                    return Some(p.to_path_buf());
                }
            }
            for p in files.iter().filter(|p| same_ext(p) && !named.contains(p)) {
                if fits(p, false) {
                    return Some(p.clone());
                }
            }
            looked.push(d.to_path_buf());
        }
        levels += 1;
        let at_root = match root {
            Some(r) => d == r.as_path() || !d.starts_with(r),
            None => levels >= 2,
        };
        if at_root || std::time::Instant::now() > deadline {
            break;
        }
        below = d.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        dir = d.parent();
    }
    None
}

/// Two folder names that are probably the same artist or album renamed:
/// one starts with the other, or they share their first two words
/// ("Bob Marley & The Wailers" / "Bob Marley and The Wailers"), ignoring
/// case, punctuation and a leading "The".
fn folder_like(a: &str, b: &str) -> bool {
    let words = |s: &str| -> Vec<String> {
        let w: Vec<String> = s
            .to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .map(|w| w.to_string())
            .collect();
        if w.first().is_some_and(|f| f == "the") && w.len() > 1 { w[1..].to_vec() } else { w }
    };
    let (wa, wb) = (words(a), words(b));
    let (ka, kb) = (wa.concat(), wb.concat());
    if ka.is_empty() || kb.is_empty() {
        return false;
    }
    let (short, long) = if ka.len() <= kb.len() { (&ka, &kb) } else { (&kb, &ka) };
    (short.chars().count() >= 3 && long.starts_with(short.as_str())) || (wa.len() >= 2 && wb.len() >= 2 && wa[..2] == wb[..2])
}

/// Like `walk`, but leaves out folders already searched and stops at `deadline`.
fn walk_skipping(dir: &Path, out: &mut Vec<PathBuf>, depth: usize, skip: &[PathBuf], deadline: std::time::Instant) {
    if depth > 12 || set_aside(dir) || skip.iter().any(|s| s == dir) || std::time::Instant::now() > deadline {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            walk_skipping(&p, out, depth + 1, skip, deadline);
        } else if is_audio(&p) {
            out.push(p);
        }
    }
}

pub fn load_file(path: &Path) -> Option<LibTrack> {
    let meta = audio::read_meta(path)?;
    // Only the start of the file is read to tell ATRAC from plain WAV (a
    // whole WAV read twice made scanning a network share crawl).
    let atrac = audio::peek_atrac(path).map(|(k, _)| k);
    let (size, mtime) = stamp(path).unwrap_or((0, 0));
    Some(LibTrack {
        size,
        mtime,
        path: Some(path.to_path_buf()),
        title: meta.title,
        artist: meta.artist,
        album: meta.album,
        disc_no: meta.disc_no,
        tags_v: TAGS_VERSION,
        album_artist: meta.album_artist,
        compilation: meta.compilation,
        track_no: meta.track_no,
        secs: meta.secs,
        kind: match atrac {
            Some(AtracKind::Lp2) => "ATRAC LP2".into(),
            Some(AtracKind::Lp4) => "ATRAC LP4".into(),
            None => path
                .extension()
                .map(|e| e.to_string_lossy().to_uppercase())
                .unwrap_or_default(),
        },
        atrac,
    })
}

/// Tracks found by a check, put into the list on screen while it runs: new
/// files are added at the end, changed ones replace their old entry in
/// place (so positions and the selection hold), unchanged ones are left
/// alone. True when the list changed.
pub fn merge_found(library: &mut Vec<LibTrack>, found: Vec<LibTrack>) -> bool {
    let at: std::collections::HashMap<PathBuf, usize> = library.iter().enumerate().filter_map(|(i, t)| Some((t.path.clone()?, i))).collect();
    let mut changed = false;
    for t in found {
        match t.path.as_ref().and_then(|p| at.get(p)) {
            Some(&i) => {
                let old = &library[i];
                let differs = old.size != t.size
                    || old.mtime != t.mtime
                    || old.tags_v != t.tags_v
                    || old.title != t.title
                    || old.artist != t.artist
                    || old.album != t.album;
                if differs {
                    library[i] = t;
                    changed = true;
                }
            }
            None => {
                library.push(t);
                changed = true;
            }
        }
    }
    changed
}

/// Files read at once while scanning: a network share answers each file
/// slowly, but answers several at a time.
const SCAN_READERS: usize = 6;

/// Scan folders (and single files) in the background, sending each track.
/// Files whose size and modified time match `cached` are not opened again.
///
/// Files are read while the folders are still being looked through (by
/// several readers at once), so tracks and progress show from the start
/// even on a big, slow network share. A folder that can't be opened at all
/// (a network share that isn't connected) keeps its tracks from `cached`
/// instead of losing them, and is reported as `Unreachable`.
pub fn scan(folders: Vec<PathBuf>, cached: Vec<LibTrack>, tx: Sender<ScanMsg>, ctx: eframe::egui::Context) {
    std::thread::spawn(move || {
        use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
        let known: std::collections::HashMap<PathBuf, LibTrack> = cached.into_iter().filter_map(|t| Some((t.path.clone()?, t))).collect();
        let found = AtomicUsize::new(0);
        let read = AtomicUsize::new(0);
        let count = AtomicUsize::new(0);
        let reused = AtomicUsize::new(0);
        let last_note = std::sync::Mutex::new(std::time::Instant::now());
        let note = |folder: Option<&Path>, force: bool| {
            let mut last = last_note.lock().unwrap_or_else(|e| e.into_inner());
            if force || last.elapsed().as_millis() >= 150 {
                *last = std::time::Instant::now();
                let folder = folder.map(|f| f.display().to_string());
                let _ = tx.send(ScanMsg::Progress { found: found.load(Relaxed), read: read.load(Relaxed), folder });
                ctx.request_repaint();
            }
        };
        let (work_tx, work_rx) = std::sync::mpsc::channel::<PathBuf>();
        let work_rx = std::sync::Mutex::new(work_rx);
        std::thread::scope(|s| {
            for _ in 0..SCAN_READERS {
                s.spawn(|| loop {
                    let next = work_rx.lock().unwrap_or_else(|e| e.into_inner()).recv();
                    let Ok(p) = next else { break };
                    // Tracks missing their album or artist are read again, in
                    // case a newer version of the tag reader finds them.
                    let hit = known.get(&p).filter(|t| {
                        t.size > 0 && t.tags_v >= TAGS_VERSION && !t.album.is_empty() && !t.artist.is_empty() && stamp(&p) == Some((t.size, t.mtime))
                    });
                    let track = match hit {
                        Some(t) => {
                            reused.fetch_add(1, Relaxed);
                            Some(t.clone())
                        }
                        None => load_file(&p),
                    };
                    read.fetch_add(1, Relaxed);
                    if let Some(t) = track {
                        count.fetch_add(1, Relaxed);
                        let _ = tx.send(ScanMsg::Found(t));
                    }
                    note(None, false);
                });
            }
            let mut queued = std::collections::HashSet::new();
            let add = |queued: &mut std::collections::HashSet<PathBuf>, p: PathBuf| {
                if queued.insert(p.clone()) {
                    found.fetch_add(1, Relaxed);
                    let _ = work_tx.send(p);
                }
            };
            for f in &folders {
                // A single file (added with "Add files"): read it if it's still there.
                if is_audio(f) {
                    if f.is_file() {
                        add(&mut queued, f.clone());
                    }
                    continue;
                }
                // A folder that can't be read at all (a network share that
                // isn't connected): keep what it had.
                if std::fs::read_dir(f).is_err() {
                    let _ = tx.send(ScanMsg::Unreachable(f.clone()));
                    for t in known.values().filter(|t| t.path.as_deref().is_some_and(|p| p.starts_with(f))) {
                        if queued.insert(t.path.clone().unwrap_or_default()) {
                            reused.fetch_add(1, Relaxed);
                            count.fetch_add(1, Relaxed);
                            let _ = tx.send(ScanMsg::Found(t.clone()));
                        }
                    }
                    continue;
                }
                walk_each(f, 0, &mut |p| add(&mut queued, p), &mut |d| note(Some(d), false));
            }
            drop(work_tx);
        });
        note(None, true);
        let _ = tx.send(ScanMsg::Done(count.load(Relaxed), reused.load(Relaxed)));
        ctx.request_repaint();
    });
}

/// Look through a folder and the folders inside it, handing over each
/// music file as it is found and saying which folder is being looked in.
/// Uses what the folder listing already says (file or folder) where it
/// can, so a slow network share isn't asked about every file again.
fn walk_each(dir: &Path, depth: usize, file: &mut dyn FnMut(PathBuf), folder: &mut dyn FnMut(&Path)) {
    if depth > 12 || set_aside(dir) {
        return;
    }
    folder(dir);
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<(PathBuf, Option<bool>)> = entries
        .flatten()
        .map(|e| {
            let is_dir = e.file_type().ok().and_then(|t| if t.is_symlink() { None } else { Some(t.is_dir()) });
            (e.path(), is_dir)
        })
        .collect();
    entries.sort();
    for (p, is_dir) in entries {
        // NAS housekeeping folders (thumbnails, recycle bins, snapshots).
        let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        if name.starts_with('@') || name.starts_with("#recycle") || name == "#snapshot" || name == ".AppleDouble" || name.starts_with("._") {
            continue;
        }
        // Not known (a link): ask, following the link.
        let is_dir = is_dir.unwrap_or_else(|| p.is_dir());
        if is_dir {
            walk_each(&p, depth + 1, file, folder);
        } else if is_audio(&p) {
            file(p);
        }
    }
}

// ---------------------------------------------------------------------------
// Grouping for the Artists view: artist (A-Z) > album > tracks.

pub struct AlbumGroup {
    pub name: String,
    /// Indexes into the library, in album order.
    pub tracks: Vec<usize>,
    pub secs: f64,
    /// What each track shows after its title.
    pub note: TrackNote,
}

/// What a track shows after its title: nothing, its artist (on a
/// compilation), or its album (an artist's songs on compilations).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TrackNote {
    #[default]
    None,
    Artist,
    Album,
}

/// What an album of songs by several artists is called, after its name.
pub const COMPILATION: &str = "Compilation";
/// The Artists view's entry holding the compilations: its name and key.
pub const COMPILATIONS: &str = "Compilations";
pub const COMPILATIONS_KEY: &str = "\u{1}compilations";
/// An artist's songs on compilations, when the Artists view lists them.
pub const ON_COMPILATIONS: &str = "On compilations";

/// How the Artists view shows compilations.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ArtistOptions {
    /// Leave out the "Compilations" entry.
    pub hide_compilations: bool,
    /// Also list each artist's songs on compilations, under the artist.
    pub compilation_songs: bool,
}

/// One album of the library.
pub struct LibAlbum {
    /// Its name ("" for songs with no album).
    pub name: String,
    /// Indexes into the library, in album order.
    pub tracks: Vec<usize>,
    /// Its artist (the one on at least 3/4 of its songs, guests left out),
    /// or empty for a compilation.
    pub artist: String,
    /// Songs by several artists: a compilation.
    pub compilation: bool,
}

/// A name that says nobody knows the artist.
fn unknown_artist(a: &str) -> bool {
    let l = a.trim().trim_matches(['[', ']', '(', ')', '<', '>']).to_lowercase();
    l.is_empty() || l.starts_with("unknown")
}

/// The library's albums, A-Z; albums of one name in different folders are
/// kept apart. Whether one is a compilation is decided as the library
/// clean-up decides which go into the "Compilation Albums" folder.
pub fn albums_of(lib: &[LibTrack]) -> Vec<LibAlbum> {
    use std::collections::BTreeMap;
    let mut map: BTreeMap<(String, String), (String, Vec<usize>)> = BTreeMap::new();
    for (i, t) in lib.iter().enumerate() {
        let album = t.album.trim().to_string();
        let key = if album.is_empty() { "\u{10FFFF}".to_string() } else { artist_sort_key(&album) };
        map.entry((key, album_folder(t))).or_insert_with(|| (album, Vec::new())).1.push(i);
    }
    map.into_values()
        .map(|(name, mut tracks)| {
            sort_album(lib, &mut tracks);
            let (artist, compilation) = if name.is_empty() { (String::new(), false) } else { album_credit(lib, &tracks).unwrap_or_default() };
            LibAlbum { name, tracks, artist, compilation }
        })
        .collect()
}

/// Who an album is by: (its artist, false), or ("", true) for a
/// compilation; None if nobody knows. The tags say first: the compilation
/// flag, or "Various Artists" as the album artist, makes it a compilation
/// (so a lone song from one, filed under its singer, still counts as one);
/// an album artist on most of its tracks names its artist. Otherwise it
/// goes by the songs: one artist on at least 3/4 of them (guests aside),
/// else a compilation.
pub fn album_credit(lib: &[LibTrack], tracks: &[usize]) -> Option<(String, bool)> {
    let n = tracks.len();
    let marked = tracks.iter().filter(|i| lib[**i].compilation || crate::cleanup::is_various_artist(&lib[**i].album_artist)).count();
    if marked > 0 && marked * 2 >= n {
        return Some((String::new(), true));
    }
    let mut counts: std::collections::HashMap<String, (String, usize)> = std::collections::HashMap::new();
    for i in tracks {
        let aa = lib[*i].album_artist.trim();
        if !unknown_artist(aa) && !crate::cleanup::is_various_artist(aa) {
            counts.entry(aa.to_lowercase()).or_insert_with(|| (aa.to_string(), 0)).1 += 1;
        }
    }
    if let Some((name, c)) = counts.into_values().max_by_key(|(_, c)| *c) {
        if c * 2 > n {
            return Some((name, false));
        }
    }
    if marked > 0 {
        return Some((String::new(), true));
    }
    if tracks.iter().all(|i| unknown_artist(&lib[*i].artist)) {
        return None;
    }
    let (a, various) = crate::cleanup::songs_artist(tracks.iter().map(|i| (lib[*i].artist.as_str(), lib[*i].title.as_str(), lib[*i].disc_no, lib[*i].track_no)));
    Some(if various { (String::new(), true) } else { (a, false) })
}

/// Disc track titles: the song's name only.
pub const TITLES_NAME: u8 = 0;
/// The song's name, but "Artist - Title" for songs from a compilation.
pub const TITLES_COMPILATIONS: u8 = 1;
/// "Artist - Title" on every track.
pub const TITLES_ARTIST: u8 = 2;

/// A track's title on a disc, by the chosen rule (`compilation`: whether
/// the song is from a compilation; see compilation_picks).
pub fn disc_title(t: &LibTrack, rule: u8, compilation: bool) -> String {
    let with_artist = match rule {
        TITLES_ARTIST => true,
        TITLES_COMPILATIONS => compilation,
        _ => false,
    };
    if with_artist && !unknown_artist(&t.artist) {
        t.display_title()
    } else {
        t.title.clone()
    }
}

/// For each of `picked` (indexes into the library): whether the song is
/// from a compilation. Its whole album in the library is looked at, as in
/// albums_of, so a song picked on its own still counts; a song with no
/// album counts only when its tags say so.
pub fn compilation_picks(lib: &[LibTrack], picked: &[usize]) -> Vec<bool> {
    use std::collections::{HashMap, HashSet};
    let key = |t: &LibTrack| (artist_sort_key(t.album.trim()), album_folder(t));
    let tagged = |t: &LibTrack| t.compilation || crate::cleanup::is_various_artist(&t.album_artist);
    let wanted: HashSet<(String, String)> =
        picked.iter().filter_map(|i| lib.get(*i)).filter(|t| !t.album.trim().is_empty()).map(key).collect();
    if wanted.is_empty() {
        return picked.iter().map(|i| lib.get(*i).is_some_and(tagged)).collect();
    }
    let mut albums: HashMap<(String, String), Vec<usize>> = HashMap::new();
    for (i, t) in lib.iter().enumerate() {
        if t.album.trim().is_empty() {
            continue;
        }
        let k = key(t);
        if wanted.contains(&k) {
            albums.entry(k).or_default().push(i);
        }
    }
    let comp: HashMap<(String, String), bool> =
        albums.into_iter().map(|(k, tracks)| (k, album_credit(lib, &tracks).is_some_and(|(_, c)| c))).collect();
    picked
        .iter()
        .map(|i| {
            let Some(t) = lib.get(*i) else { return false };
            if t.album.trim().is_empty() {
                tagged(t)
            } else {
                comp.get(&key(t)).copied().unwrap_or(false)
            }
        })
        .collect()
}

/// An artist's main name for grouping: guests ("feat. ...") left out.
fn main_artist(a: &str) -> String {
    if unknown_artist(a) {
        return String::new();
    }
    let (name, various) = crate::cleanup::songs_artist([(a, "", 0, 0)]);
    if various { a.trim().to_string() } else { name }
}

pub struct ArtistGroup {
    pub name: String,
    /// Lower-case name used for expand/collapse state.
    pub key: String,
    /// The index letter ("A".."Z" or "#").
    pub letter: char,
    pub albums: Vec<AlbumGroup>,
    pub count: usize,
    pub secs: f64,
}

/// Where a name files in the A-Z list: "The Night Ferries" under N, like
/// most music players, and "\"Weird Al\" Yankovic" or "(Busta Rhymes...)"
/// under their first letter, ignoring quotes and brackets in front. Names
/// starting with a number, or not in Latin letters, come after Z.
pub fn artist_sort_key(name: &str) -> String {
    let l = name.trim().to_lowercase();
    let start = l.find(|c: char| c.is_alphanumeric()).unwrap_or(l.len());
    let l = &l[start..];
    let l = l.strip_prefix("the ").unwrap_or(l);
    let first = l.chars().next().and_then(latin_letter);
    // "0" files A-Z, "1" after it.
    let bucket = if first.is_some() { '0' } else { '1' };
    match first {
        Some(c) => format!("{bucket}{c}{}", &l[l.chars().next().map(|c| c.len_utf8()).unwrap_or(0)..]),
        None => format!("{bucket}{l}"),
    }
}

/// The plain letter a Latin letter files under ("É" under E), if it is one.
fn latin_letter(c: char) -> Option<char> {
    let c = c.to_lowercase().next().unwrap_or(c);
    if c.is_ascii_lowercase() {
        return Some(c);
    }
    let plain = match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'æ' | 'ā' | 'ą' => 'a',
        'ç' | 'ć' | 'č' => 'c',
        'ď' | 'đ' | 'ð' => 'd',
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ę' | 'ě' => 'e',
        'ì' | 'í' | 'î' | 'ï' | 'ī' | 'ı' => 'i',
        'ł' | 'ľ' => 'l',
        'ñ' | 'ń' | 'ň' => 'n',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'œ' | 'ő' => 'o',
        'ř' => 'r',
        'ß' | 'ś' | 'š' | 'ş' => 's',
        'ť' | 'þ' => 't',
        'ù' | 'ú' | 'û' | 'ü' | 'ū' | 'ů' | 'ű' => 'u',
        'ý' | 'ÿ' => 'y',
        'ź' | 'ż' | 'ž' => 'z',
        _ => return None,
    };
    Some(plain)
}

/// The quick-filter letter for a sort key: A-Z, or "#" for the rest.
fn index_letter(key: &str) -> char {
    let mut c = key.chars();
    match (c.next(), c.next()) {
        (Some('0'), Some(l)) => l.to_ascii_uppercase(),
        _ => '#',
    }
}

/// The Artists view: each artist (A-Z) with their albums - an album by
/// one artist (guests aside) files under that artist, so an artist with
/// only a song or two on compilations isn't listed. Compilations go
/// together in one "Compilations" entry at the top (unless hidden), and,
/// if asked, an artist's songs on them also show under the artist.
pub fn group_by_artist(lib: &[LibTrack], opts: ArtistOptions) -> Vec<ArtistGroup> {
    use std::collections::BTreeMap;
    // sort key -> (display name, album key -> (album name, tracks, note))
    type Albums = BTreeMap<String, (String, Vec<usize>, TrackNote)>;
    let mut map: BTreeMap<String, (String, Albums)> = BTreeMap::new();
    let mut add = |artist: &str, album: &str, tracks: &[usize], note: TrackNote| {
        let artist = if artist.trim().is_empty() { "Unknown artist" } else { artist.trim() };
        let key = if artist == "Unknown artist" { "\u{10FFFF}".to_string() } else { artist_sort_key(artist) };
        let entry = map.entry(key).or_insert_with(|| (artist.to_string(), BTreeMap::new()));
        // "On compilations" after the artist's own albums.
        let album_key = if note == TrackNote::Album { "\u{10FFFF}".to_string() } else { album.to_lowercase() };
        entry.1.entry(album_key).or_insert_with(|| (album.to_string(), Vec::new(), note)).1.extend_from_slice(tracks);
    };
    let mut comps: Vec<AlbumGroup> = Vec::new();
    for a in albums_of(lib) {
        if a.name.is_empty() {
            for i in &a.tracks {
                add(&lib[*i].artist, "Unknown album", &[*i], TrackNote::None);
            }
        } else if a.compilation {
            if opts.compilation_songs {
                for i in &a.tracks {
                    add(&main_artist(&lib[*i].artist), ON_COMPILATIONS, &[*i], TrackNote::Album);
                }
            }
            let secs = a.tracks.iter().map(|i| lib[*i].secs).sum();
            comps.push(AlbumGroup { name: a.name, tracks: a.tracks, secs, note: TrackNote::Artist });
        } else {
            add(&a.artist, &a.name, &a.tracks, TrackNote::None);
        }
    }
    let mut out: Vec<ArtistGroup> = Vec::new();
    if !opts.hide_compilations && !comps.is_empty() {
        out.push(ArtistGroup {
            name: COMPILATIONS.to_string(),
            key: COMPILATIONS_KEY.to_string(),
            letter: '*',
            count: comps.iter().map(|a| a.tracks.len()).sum(),
            secs: comps.iter().map(|a| a.secs).sum(),
            albums: comps,
        });
    }
    out.extend(map.into_iter().map(|(key, (name, albums))| {
        let albums: Vec<AlbumGroup> = albums
            .into_values()
            .map(|(name, mut tracks, note)| {
                if note == TrackNote::Album {
                    // Songs from several albums: by album, then in album order.
                    tracks.sort_by(|a, b| {
                        let (x, y) = (&lib[*a], &lib[*b]);
                        natural_cmp(&x.album, &y.album).then((x.disc_no, x.track_no).cmp(&(y.disc_no, y.track_no))).then_with(|| natural_cmp(&x.title, &y.title))
                    });
                } else {
                    sort_album(lib, &mut tracks);
                }
                let secs = tracks.iter().map(|i| lib[*i].secs).sum();
                AlbumGroup { name, tracks, secs, note }
            })
            .collect();
        let letter = index_letter(&key);
        ArtistGroup {
            key: name.to_lowercase(),
            letter,
            count: albums.iter().map(|a| a.tracks.len()).sum(),
            secs: albums.iter().map(|a| a.secs).sum(),
            name,
            albums,
        }
    }));
    out
}

/// The folder an album lives in, for telling apart albums with the same
/// name ("Greatest Hits") by different artists. "Disc 1"/"CD2" sub-folders
/// count as their parent, so a two-disc set stays one album.
pub fn album_folder(t: &LibTrack) -> String {
    let Some(dir) = t.path.as_ref().and_then(|p| p.parent()) else { return String::new() };
    let name = dir.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    let rest = ["disc", "disk", "cd"].iter().find_map(|p| name.strip_prefix(p)).map(|r| r.trim_start_matches([' ', '_', '-']));
    let disc_folder = rest.is_some_and(|r| !r.is_empty() && r.chars().all(|c| c.is_ascii_digit()));
    if disc_folder {
        return dir.parent().unwrap_or(dir).to_string_lossy().to_lowercase();
    }
    // "Rarities CD1" and "Rarities CD2" side by side: one album (also when
    // the names differ only in punctuation, "80s (Disc 7)" / "80_s (Disc 1)").
    if let (Some((album, _)), Some(parent)) = (split_disc(&name), dir.parent()) {
        let key: String = album.chars().filter(|c| c.is_alphanumeric()).collect();
        return parent.join(format!("{key} (discs)")).to_string_lossy().to_lowercase();
    }
    dir.to_string_lossy().to_lowercase()
}

/// The CD number at the end of an album (or folder) name, and the name
/// without it: "Come Away With Me (Disc 2)" is ("Come Away With Me", 2);
/// also "[CD 1]", " - CD2", "Disc One", "(Disc 2 of 3)", "CD1". Not
/// "Abcd 2" or a name that is only "Disc 1".
pub fn split_disc(name: &str) -> Option<(String, u32)> {
    let s = name.trim();
    let l = s.to_ascii_lowercase();
    const WORDS: [&str; 10] = ["one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten"];
    for kw in ["disc", "disk", "cd"] {
        let mut end = l.len();
        while let Some(i) = l[..end].rfind(kw) {
            end = i;
            if l[..i].chars().next_back().is_some_and(|c| c.is_alphanumeric()) {
                continue;
            }
            let rest = l[i + kw.len()..].trim_start_matches([' ', '-', '_', '.', '#']);
            let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            let (n, after) = if !digits.is_empty() && digits.len() <= 2 {
                (digits.parse::<u32>().ok(), &rest[digits.len()..])
            } else if let Some((k, w)) = WORDS.iter().enumerate().find(|(_, w)| rest.starts_with(**w)) {
                let after = &rest[w.len()..];
                if after.chars().next().is_some_and(|c| c.is_alphanumeric()) {
                    continue;
                }
                (Some(k as u32 + 1), after)
            } else {
                continue;
            };
            let Some(n) = n.filter(|n| (1..=20).contains(n)) else { continue };
            // Nothing after it but "of 3" / "/3" and closing brackets.
            let mut tail = after.trim_start();
            if let Some(t) = tail.strip_prefix("of").or_else(|| tail.strip_prefix('/')) {
                tail = t.trim_start().trim_start_matches(|c: char| c.is_ascii_digit());
            }
            if !tail.chars().all(|c| matches!(c, ')' | ']' | '}' | ' ' | '.')) {
                continue;
            }
            let mut album = s[..i].trim_end_matches([' ', '-', '_', ',', ':', '(', '[', '{', '.']).trim().to_string();
            // "Amour (Love Songs (Disc 2))": the outer bracket stays closed.
            for (open, close) in [('(', ')'), ('[', ']')] {
                let missing = album.matches(open).count().saturating_sub(album.matches(close).count());
                album.extend(std::iter::repeat_n(close, missing));
            }
            if album.chars().any(|c| c.is_alphanumeric()) {
                return Some((album, n));
            }
        }
    }
    None
}

/// Grouping for the Albums view: albums A-Z, each with its tracks. Uses the
/// same shapes as the Artists view: each group is one album (`name`), with a
/// single entry in `albums` whose `name` is the album's artist, or "Various
/// Artists" when the tracks are by different artists.
pub fn group_by_album(lib: &[LibTrack]) -> Vec<ArtistGroup> {
    use std::collections::BTreeMap;
    // (sort key, folder) -> (display name, tracks)
    let mut map: BTreeMap<(String, String), (String, Vec<usize>)> = BTreeMap::new();
    for (i, t) in lib.iter().enumerate() {
        let album = if t.album.trim().is_empty() { "Unknown album".to_string() } else { t.album.trim().to_string() };
        let mut key = artist_sort_key(&album);
        if album == "Unknown album" {
            key = "\u{10FFFF}".into(); // always last
        }
        map.entry((key, album_folder(t))).or_insert_with(|| (album, Vec::new())).1.push(i);
    }
    map.into_iter()
        .map(|((key, folder), (name, mut tracks))| {
            sort_album(lib, &mut tracks);
            // A compilation as the Artists view and the clean-up see it.
            let (artist, note) = match album_credit(lib, &tracks) {
                None => ("Unknown artist".to_string(), TrackNote::None),
                Some((_, true)) => (COMPILATION.to_string(), TrackNote::Artist),
                Some((a, false)) => (a, TrackNote::None),
            };
            let secs = tracks.iter().map(|i| lib[*i].secs).sum();
            let letter = index_letter(&key);
            ArtistGroup {
                key: format!("album:{}|{folder}", name.to_lowercase()),
                letter,
                count: tracks.len(),
                secs,
                name,
                albums: vec![AlbumGroup { name: artist, tracks, secs, note }],
            }
        })
        .collect()
}

/// Sample tracks shown with the demo disc, so the app can be explored without files.
pub fn sample_tracks() -> Vec<LibTrack> {
    let rows: &[(&str, &str, &str, f64)] = &[
        ("Harbour Lights", "The Night Ferries", "Low Tide", 214.0),
        ("Paper Satellites", "The Night Ferries", "Low Tide", 187.0),
        ("Slow Rotation", "The Night Ferries", "Low Tide", 242.0),
        ("Glass Weather", "Mira Okafor", "Static Bloom", 198.0),
        ("Northern Line", "Mira Okafor", "Static Bloom", 263.0),
        ("Small Hours", "Mira Okafor", "Static Bloom", 176.0),
        ("Copper Coast", "Lantern Club", "Postcards", 221.0),
        ("Late Train Home", "Lantern Club", "Postcards", 305.0),
        ("Signal Fires", "Lantern Club", "Postcards", 233.0),
        ("Tidal", "Ana Ruiz Trio", "Blue Room Sessions", 412.0),
        ("Second Pressing", "Ana Ruiz Trio", "Blue Room Sessions", 356.0),
    ];
    rows.iter()
        .enumerate()
        .map(|(i, (t, a, al, s))| LibTrack {
            path: None,
            title: t.to_string(),
            artist: a.to_string(),
            album: al.to_string(),
            disc_no: 0,
            tags_v: TAGS_VERSION,
            track_no: (i % 3 + 1) as u32,
            secs: *s,
            kind: if i % 4 == 0 { "FLAC".into() } else { "MP3".into() },
            atrac: None,
            size: 0,
            mtime: 0,
            album_artist: String::new(),
            compilation: false,
        })
        .collect()
}

/// Gapless albums: does `b` follow straight on from `a` in the same album
/// (the next track number on the same CD)? Only real files, not ATRAC ones,
/// which are sent as they are.
pub fn follows_on(a: &LibTrack, b: &LibTrack) -> bool {
    let album = a.album.trim();
    a.path.is_some()
        && b.path.is_some()
        && a.atrac.is_none()
        && b.atrac.is_none()
        && !album.is_empty()
        && album.eq_ignore_ascii_case(b.album.trim())
        && a.album_artist.trim().eq_ignore_ascii_case(b.album_artist.trim())
        && a.disc_no == b.disc_no
        && a.track_no > 0
        && b.track_no == a.track_no + 1
}

/// Gapless albums: for each track about to be sent (in order), the run of
/// tracks that follow on from each other that it's part of, as the position
/// of the run's first track. A track on its own gets None.
pub fn gapless_runs(tracks: &[&LibTrack]) -> Vec<Option<usize>> {
    let mut runs: Vec<Option<usize>> = vec![None; tracks.len()];
    for k in 1..tracks.len() {
        if follows_on(tracks[k - 1], tracks[k]) {
            let first = runs[k - 1].unwrap_or(k - 1);
            runs[k - 1] = Some(first);
            runs[k] = Some(first);
        }
    }
    runs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disc_titles_have_the_artist_only_where_chosen() {
        let t = |dir: &str, n: u32, title: &str, artist: &str, album: &str| LibTrack {
            path: Some(PathBuf::from(format!("/music/{dir}/{n:02} {title}.flac"))),
            title: title.into(),
            artist: artist.into(),
            album: album.into(),
            disc_no: 1,
            track_no: n,
            secs: 200.0,
            kind: "FLAC".into(),
            atrac: None,
            size: 1,
            mtime: 1,
            tags_v: TAGS_VERSION,
            album_artist: String::new(),
            compilation: false,
        };
        let mut tagged = t("Loose", 1, "Tagged", "Dee", "");
        tagged.compilation = true;
        let lib = vec![
            // An album by one artist (a guest on one song).
            t("Ferries", 1, "Harbour Lights", "The Night Ferries", "Tides"),
            t("Ferries", 2, "Low Water", "The Night Ferries feat. Ana", "Tides"),
            t("Ferries", 3, "Moorings", "The Night Ferries", "Tides"),
            // An album of songs by different artists, with no compilation tag.
            t("Mix", 1, "First", "Ana", "Summer Mix"),
            t("Mix", 2, "Second", "Bo", "Summer Mix"),
            t("Mix", 3, "Third", "Cy", "Summer Mix"),
            // Songs with no album: one tagged as from a compilation.
            t("Loose", 2, "Single", "Eve", ""),
            tagged,
        ];
        // Picked on its own, a compilation song still counts as one.
        let picked = [1, 4, 6, 7];
        assert_eq!(compilation_picks(&lib, &picked), [false, true, false, true]);
        let comp = compilation_picks(&lib, &picked);
        let titles = |rule| picked.iter().zip(&comp).map(|(i, c)| disc_title(&lib[*i], rule, *c)).collect::<Vec<_>>();
        assert_eq!(titles(TITLES_NAME), ["Low Water", "Second", "Single", "Tagged"]);
        assert_eq!(titles(TITLES_COMPILATIONS), ["Low Water", "Bo - Second", "Single", "Dee - Tagged"]);
        assert_eq!(titles(TITLES_ARTIST), ["The Night Ferries feat. Ana - Low Water", "Bo - Second", "Eve - Single", "Dee - Tagged"]);
        // No artist known: just the name, whatever the rule.
        assert_eq!(disc_title(&t("X", 1, "Song", "Unknown Artist", ""), TITLES_ARTIST, true), "Song");
        // Settings saved before this choice existed get the new default.
        let old: Settings = serde_json::from_str(r#"{"title_with_artist": true}"#).unwrap();
        assert_eq!(old.disc_titles, TITLES_COMPILATIONS);
    }

    #[test]
    fn a_check_shows_new_and_changed_tracks_as_they_come() {
        let t = |name: &str, size: u64| LibTrack {
            path: Some(PathBuf::from(format!("/music/{name}.flac"))),
            title: name.into(),
            artist: "A".into(),
            album: "B".into(),
            disc_no: 0,
            track_no: 1,
            secs: 200.0,
            kind: "FLAC".into(),
            atrac: None,
            size,
            mtime: 1,
            tags_v: TAGS_VERSION,
            album_artist: String::new(),
            compilation: false,
        };
        let mut lib = vec![t("one", 10), t("two", 20)];
        // Unchanged files found again: nothing to do.
        assert!(!merge_found(&mut lib, vec![t("two", 20), t("one", 10)]));
        assert_eq!(lib.len(), 2);
        // A new file joins the list straight away; a changed one is updated
        // where it is, so positions (and the selection) hold.
        assert!(merge_found(&mut lib, vec![t("three", 30), t("one", 11)]));
        let names: Vec<(&str, u64)> = lib.iter().map(|t| (t.title.as_str(), t.size)).collect();
        assert_eq!(names, [("one", 11), ("two", 20), ("three", 30)]);
        // In batches: a later batch knows about the earlier one.
        assert!(!merge_found(&mut lib, vec![t("three", 30)]));
        assert_eq!(lib.len(), 3);
    }

    #[test]
    fn finds_tracks_that_follow_on() {
        let t = |album: &str, no: u32| LibTrack {
            path: Some(PathBuf::from(format!("{album}-{no}.flac"))),
            title: format!("Song {no}"),
            artist: "A".into(),
            album: album.into(),
            disc_no: 0,
            track_no: no,
            secs: 200.0,
            kind: "FLAC".into(),
            atrac: None,
            size: 0,
            mtime: 0,
            tags_v: 0,
            album_artist: String::new(),
            compilation: false,
        };
        let list = [t("Live", 3), t("Live", 4), t("live", 5), t("Live", 7), t("Other", 1), t("Other", 2), t("", 1), t("", 2)];
        let refs: Vec<&LibTrack> = list.iter().collect();
        assert_eq!(gapless_runs(&refs), vec![Some(0), Some(0), Some(0), None, Some(4), Some(4), None, None]);
        // ATRAC files are sent as they are, so never joined.
        let mut at = t("Live", 4);
        at.atrac = Some(AtracKind::Lp2);
        assert!(!follows_on(&list[0], &at));
    }

    /// Looks (read only) for tracks in the saved library whose files have
    /// gone, and where the nearby search finds them.
    /// Run: cargo test --release missing_in_my_library -- --ignored --nocapture
    #[test]
    #[ignore]
    fn missing_in_my_library() {
        let lib = load_cache();
        let roots = Settings::load().folders;
        let known: std::collections::HashSet<PathBuf> = lib.iter().filter_map(|t| t.path.clone()).collect();
        let gone: Vec<&LibTrack> = lib.iter().filter(|t| t.path.as_deref().is_some_and(|p| !p.exists())).collect();
        println!("{} tracks, {} missing", lib.len(), gone.len());
        for t in gone.iter().take(15) {
            let t0 = std::time::Instant::now();
            let found = find_moved(t, &roots, &known, t0 + std::time::Duration::from_secs(45));
            println!("{:?}\n  -> {:?} ({:.1}s)", t.path.as_deref().unwrap(), found, t0.elapsed().as_secs_f32());
        }
    }

    #[test]
    fn a_moved_file_is_found_nearby() {
        let root = std::env::temp_dir().join(format!("dh-find-moved-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let put = |rel: &str, bytes: usize| {
            let p = root.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, vec![7u8; bytes]).unwrap();
            p
        };
        // A same-named song on another album (a different size), one that is
        // already a library track, and the real one in a renamed album folder.
        put("Crazy Town/Other Album/Butterfly.mp3", 500);
        let taken = put("Crazy Town/Live/06 Butterfly.mp3", 900);
        let real = put("Crazy Town/The Gift Of Game/06 - Butterfly.mp3", 900);
        let t = LibTrack {
            path: Some(root.join("Crazy Town/Gift Of Game/06 Butterfly.mp3")),
            title: "Butterfly".into(),
            artist: "Crazy Town".into(),
            album: "The Gift Of Game".into(),
            disc_no: 0,
            tags_v: TAGS_VERSION,
            track_no: 6,
            secs: 144.0,
            kind: "MP3".into(),
            atrac: None,
            size: 900,
            mtime: 0,
            album_artist: String::new(),
            compilation: false,
        };
        let known: std::collections::HashSet<PathBuf> = [taken].into_iter().collect();
        let later = std::time::Instant::now() + std::time::Duration::from_secs(20);
        assert_eq!(find_moved(&t, &[root.clone()], &known, later), Some(real.clone()));
        // The artist's folder renamed: found in the like-named one only.
        let marley = put("Bob Marley/Songs Of Freedom (Disc 1)/02 - One Cup Of Coffee.mp3", 700);
        put("Bobby Brown/Hits/02 - One Cup Of Coffee.mp3", 700);
        let cup = LibTrack {
            path: Some(root.join("Bob Marley and The Wailers/Songs Of Freedom (Disc 1)/02 - One Cup Of Coffee.mp3")),
            title: "One Cup Of Coffee".into(),
            size: 700,
            ..t.clone()
        };
        assert_eq!(find_moved(&cup, &[root.clone()], &known, later), Some(marley));
        assert!(folder_like("Bob Marley & The Wailers", "Bob Marley and The Wailers"));
        assert!(folder_like("The Cranberries", "Cranberries"));
        assert!(!folder_like("Bobby Brown", "Bob Marley and The Wailers"));
        // Never looks above the music folder.
        let elsewhere = LibTrack { path: Some(root.join("Gone/06 Butterfly.mp3")), ..t.clone() };
        assert_eq!(find_moved(&elsewhere, &[root.join("Gone")], &known, later), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn groups_by_album_across_artists() {
        let t = |title: &str, artist: &str, album: &str, path: &str, no: u32| LibTrack {
            path: Some(PathBuf::from(path)),
            title: title.into(),
            artist: artist.into(),
            album: album.into(),
            disc_no: 0,
            tags_v: TAGS_VERSION,
            track_no: no,
            secs: 100.0,
            kind: "FLAC".into(),
            atrac: None,
            size: 0,
            mtime: 0,
            album_artist: String::new(),
            compilation: false,
        };
        let lib = vec![
            t("B", "Two", "Mix", "M/Mix/CD2/02.flac", 2),
            t("A", "One", "Mix", "M/Mix/CD1/01.flac", 1),
            t("Hit", "Band", "Greatest Hits", "M/Band/Greatest Hits/01.flac", 1),
            t("Other", "Singer", "Greatest Hits", "M/Singer/Greatest Hits/01.flac", 1),
        ];
        let g = group_by_album(&lib);
        let names: Vec<(&str, &str)> = g.iter().map(|g| (g.name.as_str(), g.albums[0].name.as_str())).collect();
        // Same-named albums in different folders stay apart; a two-disc set stays together.
        assert_eq!(names, vec![("Greatest Hits", "Band"), ("Greatest Hits", "Singer"), ("Mix", COMPILATION)]);
        assert_eq!(g[2].albums[0].tracks, vec![1, 0]);
    }

    #[test]
    fn multi_cd_albums_play_cd_by_cd() {
        // Like "The Annual 2000": both CDs in one folder, numbers restart at 1.
        let t = |title: &str, disc: u32, no: u32| LibTrack {
            path: Some(PathBuf::from(format!("M/Annual/{no:02} - {title}.flac"))),
            title: title.into(),
            artist: format!("Artist {title}"),
            album: "The Annual 2000".into(),
            disc_no: disc,
            tags_v: TAGS_VERSION,
            track_no: no,
            secs: 100.0,
            kind: "FLAC".into(),
            atrac: None,
            size: 0,
            mtime: 0,
            album_artist: String::new(),
            compilation: false,
        };
        let lib = vec![t("2b", 2, 2), t("1a", 1, 1), t("2a", 2, 1), t("1b", 1, 2), t("1c", 1, 21), t("2c", 2, 22)];
        let g = group_by_album(&lib);
        let order: Vec<&str> = g[0].albums[0].tracks.iter().map(|i| lib[*i].title.as_str()).collect();
        assert_eq!(order, vec!["1a", "1b", "1c", "2a", "2b", "2c"]);
    }

    #[test]
    fn an_album_plays_in_its_own_order_when_tags_clash() {
        let t = |file: &str, title: &str, disc: u32, no: u32| LibTrack {
            path: Some(PathBuf::from(format!("M/Dido/No Angel/{file}"))),
            title: title.into(),
            artist: "Dido".into(),
            album: "No Angel".into(),
            disc_no: disc,
            tags_v: TAGS_VERSION,
            track_no: no,
            secs: 100.0,
            kind: "MP3".into(),
            atrac: None,
            size: 0,
            mtime: 0,
            album_artist: String::new(),
            compilation: false,
        };
        let order = |lib: &[LibTrack]| -> Vec<String> {
            group_by_album(lib)[0].albums[0].tracks.iter().map(|i| lib[*i].title.clone()).collect()
        };
        // Two tracks tagged 6, and the later ones' tags one behind: the file
        // names have the album's order.
        let lib = vec![
            t("08 - Honestly OK.mp3", "Honestly OK", 1, 7),
            t("07 - Thank You (version 2).mp3", "Thank You (version 2)", 1, 6),
            t("06 - Thank You.mp3", "Thank You", 1, 6),
            t("05 - All You Want.mp3", "All You Want", 1, 5),
        ];
        assert_eq!(order(&lib), ["All You Want", "Thank You", "Thank You (version 2)", "Honestly OK"]);
        // Some tracks without a CD number, others "CD 1": still one run.
        let lib = vec![t("02 - B.mp3", "B", 1, 2), t("01 - A.mp3", "A", 0, 1), t("03 - C.mp3", "C", 0, 3)];
        assert_eq!(order(&lib), ["A", "B", "C"]);
        // Numbers in names like "2-05" (CD 2, track 5); a year isn't a number.
        assert_eq!(t("2-05 Song.flac", "Song", 0, 0).file_number(), Some((2, 5)));
        assert_eq!(t("1999 Remaster.flac", "x", 0, 0).file_number(), None);
        assert_eq!(t("Intro.flac", "x", 0, 0).file_number(), None);
    }

    #[test]
    fn names_ripped_files_safely() {
        let f = RipFields { album_artist: "AC/DC".into(), artist: "AC/DC".into(), album: "Who: Made? Who.".into(), title: "Track <1>".into(), year: "1986".into(), track: 3, disc: 1 };
        let p = rip_path(Path::new("M"), DEFAULT_RIP_PATTERN, &f, "flac");
        assert_eq!(p, Path::new("M").join("AC_DC").join("Who_ Made_ Who").join("03 - Track _1_.flac"));
        assert_eq!(safe_name("con"), "_con");
        let p = rip_path(Path::new("M"), "{year} {album}", &RipFields::default(), "wav");
        assert_eq!(p, Path::new("M").join("Unknown.wav"));
    }

    fn run_scan(dir: &Path, cached: Vec<LibTrack>) -> (Vec<LibTrack>, usize) {
        let (tx, rx) = std::sync::mpsc::channel();
        scan(vec![dir.to_path_buf()], cached, tx, eframe::egui::Context::default());
        let mut found = Vec::new();
        loop {
            match rx.recv().unwrap() {
                ScanMsg::Found(t) => found.push(t),
                ScanMsg::Done(_, reused) => return (found, reused),
                _ => {}
            }
        }
    }

    /// A music folder that can't be opened (a network share that isn't
    /// connected) keeps its tracks; music in folders inside folders is
    /// found; NAS housekeeping folders are left out.
    #[test]
    fn an_unreachable_folder_keeps_its_tracks() {
        let base = std::env::temp_dir().join(format!("dh-scan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let gone = base.join("nas-not-connected");
        let cached = vec![LibTrack { path: Some(gone.join("a.mp3")), title: "A".into(), artist: "X".into(), album: "Y".into(), ..sample_tracks()[0].clone() }];
        let (found, reused) = run_scan(&gone, cached);
        assert_eq!(found.len(), 1);
        assert_eq!(reused, 1);
        // Housekeeping folders aren't looked into.
        let here = base.join("music");
        std::fs::create_dir_all(here.join("@eaDir").join("x")).unwrap();
        std::fs::create_dir_all(here.join("Artist").join("Album")).unwrap();
        let mut files = Vec::new();
        std::fs::write(here.join("@eaDir").join("x").join("t.mp3"), b"").unwrap();
        std::fs::write(here.join("Artist").join("Album").join("01.mp3"), b"").unwrap();
        walk_each(&here, 0, &mut |p| files.push(p), &mut |_| {});
        assert_eq!(files, vec![here.join("Artist").join("Album").join("01.mp3")]);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn says_how_long_ago() {
        assert_eq!(ago(30), "just now");
        assert_eq!(ago(60 * 5), "5 minutes ago");
        assert_eq!(ago(3600 * 3), "3 hours ago");
        assert_eq!(ago(86400 * 12), "12 days ago");
        assert_eq!(ago(86400 * 2), "2 days ago");
    }

    #[test]
    fn suggests_a_disc_title() {
        let t = |artist: &str, album: &str| LibTrack {
            path: None,
            title: "T".into(),
            artist: artist.into(),
            album: album.into(),
            disc_no: 0,
            tags_v: TAGS_VERSION,
            track_no: 1,
            secs: 60.0,
            kind: "M4A".into(),
            atrac: None,
            size: 0,
            mtime: 0,
            album_artist: String::new(),
            compilation: false,
        };
        let s = |v: &[LibTrack]| suggest_disc_title(&v.iter().collect::<Vec<_>>());
        let a = t("Manu Chao", "La Radiolina");
        assert_eq!(s(&[a.clone(), t("manu chao", "La Radiolina")]).as_deref(), Some("Manu Chao - La Radiolina"));
        assert_eq!(s(&[a.clone(), t("Manu Chao", "Clandestino")]).as_deref(), Some("Manu Chao - Various Albums"));
        assert_eq!(s(&[a.clone(), t("Mira", "Static Bloom")]).as_deref(), Some("Various Artists - Mixed Albums"));
        assert_eq!(s(&[t("A", "Now 1"), t("B", "Now 1")]).as_deref(), Some("Various Artists - Now 1"));
        assert_eq!(s(&[t("", ""), t("", "")]), None);
        assert_eq!(s(&[]), None);
    }

    #[test]
    fn groups_artists_alphabetically() {
        let t = |title: &str, artist: &str, album: &str, n: u32| LibTrack {
            path: None,
            title: title.into(),
            artist: artist.into(),
            album: album.into(),
            disc_no: 0,
            tags_v: TAGS_VERSION,
            track_no: n,
            secs: 60.0,
            kind: "MP3".into(),
            atrac: None,
            size: 0,
            mtime: 0,
            album_artist: String::new(),
            compilation: false,
        };
        let lib = vec![
            t("Z", "the night ferries", "Low Tide", 2),
            t("Y", "The Night Ferries", "Low Tide", 1),
            t("X", "abba", "Gold", 0),
            t("W", "", "", 0),
            t("V", "Mira", "B Side", 1),
            t("U", "Mira", "A Side", 1),
        ];
        let g = group_by_artist(&lib, ArtistOptions::default());
        let names: Vec<&str> = g.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, ["abba", "Mira", "The Night Ferries", "Unknown artist"]);
        assert_eq!(g[2].letter, 'N');
        assert_eq!(g[2].albums[0].tracks, vec![1, 0]); // by track number
        assert_eq!(g[1].albums[0].name, "A Side");
        assert_eq!(g[3].albums[0].name, "Unknown album");
    }

    #[test]
    fn compilations_go_together_and_their_artists_only_show_if_asked() {
        let t = |artist: &str, album: &str, folder: &str, n: u32| LibTrack {
            path: Some(PathBuf::from(format!("M:/{folder}/{n:02}.mp3"))),
            title: format!("Song {n}"),
            artist: artist.into(),
            album: album.into(),
            disc_no: 0,
            track_no: n,
            secs: 60.0,
            kind: "MP3".into(),
            atrac: None,
            size: 0,
            mtime: 0,
            album_artist: String::new(),
            compilation: false,
            tags_v: TAGS_VERSION,
        };
        let lib = vec![
            // Darude's own album, with a guest on one song.
            t("Darude", "Before the Storm", "Darude/Before the Storm", 1),
            t("Darude", "Before the Storm", "Darude/Before the Storm", 2),
            t("Darude", "Before the Storm", "Darude/Before the Storm", 3),
            t("Darude feat. JS16", "Before the Storm", "Darude/Before the Storm", 4),
            // A compilation.
            t("Darude", "Trance Nation", "Compilation Albums/Trance Nation", 1),
            t("Tomcraft", "Trance Nation", "Compilation Albums/Trance Nation", 2),
            t("Signum", "Trance Nation", "Compilation Albums/Trance Nation", 3),
            // One song from a compilation, filed under its singer, whose
            // album artist says "Various Artists".
            LibTrack { album_artist: "Various Artists".into(), ..t("Aqualung", "The Very Best Of The Chillout Session", "Aqualung/The Very Best Of The Chillout Session", 3) },
            // Marked by hand with the compilation flag.
            LibTrack { compilation: true, ..t("Morcheeba", "Chill Out Classics", "Morcheeba/Chill Out Classics", 5) },
        ];
        let names = |o: ArtistOptions| group_by_artist(&lib, o).iter().map(|g| g.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(ArtistOptions::default()), [COMPILATIONS, "Darude"]);
        let g = group_by_artist(&lib, ArtistOptions::default());
        // Aqualung and Morcheeba aren't listed: their songs are on compilations.
        assert_eq!(g[0].albums.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["Chill Out Classics", "Trance Nation", "The Very Best Of The Chillout Session"]);
        assert!(g[0].albums.iter().all(|a| a.note == TrackNote::Artist));
        assert_eq!(g[1].albums.len(), 1, "the guest's song stays on Darude's album");
        assert_eq!(g[1].count, 4);
        assert_eq!(names(ArtistOptions { hide_compilations: true, compilation_songs: false }), ["Darude"]);
        let with_songs = group_by_artist(&lib, ArtistOptions { hide_compilations: true, compilation_songs: true });
        assert_eq!(with_songs.iter().map(|g| g.name.as_str()).collect::<Vec<_>>(), ["Aqualung", "Darude", "Morcheeba", "Signum", "Tomcraft"]);
        assert_eq!(with_songs[1].albums.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["Before the Storm", ON_COMPILATIONS]);
        assert_eq!(with_songs[1].albums[1].note, TrackNote::Album);
        // The Albums view calls them compilations too.
        let by_album = group_by_album(&lib);
        let labels: Vec<(&str, &str)> = by_album.iter().map(|g| (g.name.as_str(), g.albums[0].name.as_str())).collect();
        assert_eq!(labels, [("Before the Storm", "Darude"), ("Chill Out Classics", COMPILATION), ("Trance Nation", COMPILATION), ("The Very Best Of The Chillout Session", COMPILATION)]);
        // And the clean-up sorts the tagged ones into Compilation Albums.
        let sorts = crate::cleanup::reorganise_fixes(&lib, &[PathBuf::from("M:/")]);
        let aqualung = sorts.iter().find(|f| f.summary.contains("Chillout Session")).expect("moved");
        assert!(aqualung.summary.contains(crate::cleanup::COMPILATION_FOLDER), "{}", aqualung.summary);
    }

    #[test]
    fn artists_list_a_to_z_then_the_rest() {
        let names = ["\"Weird Al\" Yankovic", "(Busta Rhymes feat Mariah Carey)", "*NSYNC", "10cc", "A+", "The 3 Jays", "Ásgeir", "坂本龍一", "abba", "Zero 7", ""];
        let lib: Vec<LibTrack> = names
            .iter()
            .map(|a| LibTrack { path: None, title: "t".into(), artist: a.to_string(), album: a.to_string(), disc_no: 0, track_no: 1, secs: 1.0, kind: "MP3".into(), atrac: None, size: 0, mtime: 0, tags_v: TAGS_VERSION, album_artist: String::new(), compilation: false })
            .collect();
        let g = group_by_artist(&lib, ArtistOptions::default());
        let order: Vec<(&str, char)> = g.iter().map(|a| (a.name.as_str(), a.letter)).collect();
        assert_eq!(
            order,
            [
                ("A+", 'A'),
                ("abba", 'A'),
                ("Ásgeir", 'A'),
                ("(Busta Rhymes feat Mariah Carey)", 'B'),
                ("*NSYNC", 'N'),
                ("\"Weird Al\" Yankovic", 'W'),
                ("Zero 7", 'Z'),
                ("10cc", '#'),
                ("The 3 Jays", '#'),
                ("坂本龍一", '#'),
                ("Unknown artist", '#'),
            ]
        );
    }

    #[test]
    fn parts_play_in_number_order() {
        use std::cmp::Ordering::*;
        assert_eq!(natural_cmp("Chapter 01 - The Slow Fuse 2", "Chapter 01 - The Slow Fuse 10"), Less);
        assert_eq!(natural_cmp("Part 9", "part 10"), Less);
        assert_eq!(natural_cmp("B", "a"), Greater);
    }

    #[test]
    fn unchanged_files_come_from_the_cache() {
        let dir = std::env::temp_dir().join("disc-harbor-cache-test");
        let _ = std::fs::create_dir_all(&dir);
        let f = dir.join("a.wav");
        audio::write_wav(&f, &vec![0i16; 44100 * 2]).unwrap();

        let (first, reused) = run_scan(&dir, Vec::new());
        assert_eq!((first.len(), reused), (1, 0));
        assert!(first[0].size > 0);

        // Same file again: taken from the cache (even with a changed title in it).
        let mut cached = first.clone();
        cached[0].title = "From cache".into();
        let (second, reused) = run_scan(&dir, cached.clone());
        assert_eq!((second.len(), reused), (1, 1));
        assert_eq!(second[0].title, "From cache");

        // A changed file is read again.
        audio::write_wav(&f, &vec![0i16; 44100 * 4]).unwrap();
        let (third, reused) = run_scan(&dir, cached);
        assert_eq!(reused, 0);
        assert_eq!(third[0].title, "a");

        // The cache file round-trips.
        let json = serde_json::to_string(&CacheFile { version: CACHE_VERSION, tracks: third.clone() }).unwrap();
        let back: CacheFile = serde_json::from_str(&json).unwrap();
        assert_eq!(back.tracks[0].size, third[0].size);
    }
}
