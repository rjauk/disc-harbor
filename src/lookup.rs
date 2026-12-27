//! Looking up a CD's album and track titles on MusicBrainz (by the disc id
//! worked out from its track list) and its cover on the Cover Art Archive.

use serde_json::Value;
use std::time::Duration;

/// Sent with every request; MusicBrainz asks apps to say who they are.
/// Nothing about the person is included.
const USER_AGENT: &str = concat!("DiscHarbor/", env!("CARGO_PKG_VERSION"), " (MiniDisc music manager)");

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Release {
    /// MusicBrainz release id.
    pub id: String,
    pub title: String,
    pub artist: String,
    pub date: String,
    pub country: String,
    /// Which disc of a set (1-based) and how many discs.
    pub disc: u32,
    pub discs: u32,
    /// (title, artist) per track, in order.
    pub tracks: Vec<(String, String)>,
    pub has_cover: bool,
}

/// The year of a release date ("2001-05-02", "2001"), the way SonicStage's
/// MusicID link reads one (SsMidAccess.dll, 0x1001164b): the number at the
/// start of the text, or nothing when there's no number.
pub fn year_of(date: &str) -> String {
    let digits: String = date.trim().chars().take_while(|c| c.is_ascii_digit()).collect();
    match digits.parse::<u32>() {
        Ok(y) if y > 0 => y.to_string(),
        _ => String::new(),
    }
}

impl Release {
    pub fn year(&self) -> String {
        year_of(&self.date)
    }

    /// One line for a picker: "Album — Artist (2007, GB)".
    pub fn label(&self) -> String {
        let mut extra: Vec<String> = Vec::new();
        if !self.date.is_empty() {
            extra.push(self.year());
        }
        if !self.country.is_empty() {
            extra.push(self.country.clone());
        }
        if self.discs > 1 {
            extra.push(format!("disc {} of {}", self.disc, self.discs));
        }
        let extra = if extra.is_empty() { String::new() } else { format!(" ({})", extra.join(", ")) };
        format!("{} — {}{}", self.title, self.artist, extra)
    }
}

pub fn agent() -> Result<ureq::Agent, String> {
    let b = ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(10)).timeout(Duration::from_secs(30)).user_agent(USER_AGENT);
    #[cfg(target_os = "windows")]
    let b = {
        let tls = native_tls::TlsConnector::new().map_err(|e| format!("Couldn't set up a secure connection ({e})"))?;
        b.tls_connector(std::sync::Arc::new(tls))
    };
    Ok(b.build())
}

/// The same, for big downloads (an update): no limit on the whole download,
/// only on each wait for more of it.
pub fn download_agent() -> Result<ureq::Agent, String> {
    let b = ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(15)).timeout_read(Duration::from_secs(60)).user_agent(USER_AGENT);
    #[cfg(target_os = "windows")]
    let b = {
        let tls = native_tls::TlsConnector::new().map_err(|e| format!("Couldn't set up a secure connection ({e})"))?;
        b.tls_connector(std::sync::Arc::new(tls))
    };
    Ok(b.build())
}

fn credit(v: &Value) -> String {
    v.as_array()
        .map(|a| a.iter().map(|c| format!("{}{}", c["name"].as_str().unwrap_or(""), c["joinphrase"].as_str().unwrap_or(""))).collect::<String>())
        .unwrap_or_default()
}

/// Read a MusicBrainz disc-id answer: every release that has this disc, with
/// the tracks of the matching disc in the set.
pub fn parse_releases(json: &Value, disc_id: &str, track_count: usize) -> Vec<Release> {
    let Some(releases) = json["releases"].as_array() else { return Vec::new() };
    let mut out = Vec::new();
    for r in releases {
        let media = r["media"].as_array().cloned().unwrap_or_default();
        let has_id = |m: &Value| m["discs"].as_array().is_some_and(|d| d.iter().any(|d| d["id"].as_str() == Some(disc_id)));
        let count = |m: &Value| m["tracks"].as_array().map(|t| t.len()).or(m["track-count"].as_u64().map(|n| n as usize)).unwrap_or(0);
        let pick = media.iter().position(has_id).or_else(|| media.iter().position(|m| count(m) == track_count)).or((!media.is_empty()).then_some(0));
        let Some(i) = pick else { continue };
        let m = &media[i];
        let artist = credit(&r["artist-credit"]);
        let tracks = m["tracks"]
            .as_array()
            .map(|ts| {
                ts.iter()
                    .map(|t| {
                        let title = t["title"].as_str().or(t["recording"]["title"].as_str()).unwrap_or("").to_string();
                        let a = credit(&t["artist-credit"]);
                        let a = if a.is_empty() { credit(&t["recording"]["artist-credit"]) } else { a };
                        (title, if a.is_empty() { artist.clone() } else { a })
                    })
                    .collect()
            })
            .unwrap_or_default();
        out.push(Release {
            id: r["id"].as_str().unwrap_or("").to_string(),
            title: r["title"].as_str().unwrap_or("").to_string(),
            artist,
            date: r["date"].as_str().unwrap_or("").to_string(),
            country: r["country"].as_str().unwrap_or("").to_string(),
            disc: m["position"].as_u64().unwrap_or(i as u64 + 1) as u32,
            discs: media.len() as u32,
            tracks,
            has_cover: r["cover-art-archive"]["front"].as_bool().unwrap_or(false),
        });
    }
    out
}

/// MusicBrainz allows about one request a second from each internet address
/// and answers "busy" (503) to anything faster, or when it is overloaded.
const MB_GAP: Duration = Duration::from_millis(1100);
static MB_LAST: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
/// After a "busy", every request waits longer than a second until then.
static MB_SLOW_UNTIL: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
/// The gap kept while MusicBrainz has lately been busy.
const MB_SLOW_GAP: Duration = Duration::from_millis(2500);

thread_local! {
    /// This thread's own (gap between requests, tries when busy): long
    /// lookups in the background ask more slowly and give up sooner.
    static PATIENCE: std::cell::Cell<(Duration, usize)> = const { std::cell::Cell::new((Duration::ZERO, 5)) };
}

/// From now on, this thread's MusicBrainz requests leave at least `gap`
/// between them and try at most `tries` times when it's busy (before
/// leaving that one for later).
pub fn set_patience(gap: Duration, tries: usize) {
    PATIENCE.with(|p| p.set((gap, tries.max(1))));
}

/// Was this error MusicBrainz being busy (rather than no internet)?
pub fn is_busy(error: &str) -> bool {
    error.starts_with("MusicBrainz is still busy")
}

/// Wait until enough time has passed since the last MusicBrainz request:
/// a second, more while it has lately been busy, or this thread's own gap.
fn pace() {
    let slow = MB_SLOW_UNTIL.lock().map(|s| s.is_some_and(|t| std::time::Instant::now() < t)).unwrap_or(false);
    let gap = PATIENCE.with(|p| p.get().0).max(if slow { MB_SLOW_GAP } else { MB_GAP });
    let mut last = MB_LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(t) = *last {
        let since = t.elapsed();
        if since < gap {
            std::thread::sleep(gap - since);
        }
    }
    *last = Some(std::time::Instant::now());
}

/// MusicBrainz said "busy": go slower for the next two minutes.
fn slow_down() {
    if let Ok(mut s) = MB_SLOW_UNTIL.lock() {
        *s = Some(std::time::Instant::now() + Duration::from_secs(120));
    }
}

/// How long to wait before asking again after "busy": what the server asks
/// for (Retry-After, in seconds), else 2, 4, 8, 15 seconds.
fn busy_wait(retry_after: Option<&str>, attempt: usize) -> Duration {
    const STEPS: [u64; 4] = [2, 4, 8, 15];
    let asked = retry_after.and_then(|s| s.trim().parse::<u64>().ok());
    Duration::from_secs(asked.unwrap_or(STEPS[attempt.min(STEPS.len() - 1)]).clamp(1, 20))
}

/// Ask MusicBrainz about a disc. An exact disc-id match comes back first; if
/// there is none, releases with a matching track list are tried. When it is
/// busy, it asks again a few times on its own; `waiting` hears about each wait.
pub fn lookup(disc_id: &str, toc: &str, track_count: usize, waiting: &dyn Fn(String)) -> Result<Vec<Release>, String> {
    let url = format!("https://musicbrainz.org/ws/2/discid/{disc_id}?toc={toc}&inc=artist-credits+recordings&fmt=json");
    Ok(match mb_get(&url, waiting)? {
        Some(v) => parse_releases(&v, disc_id, track_count),
        None => Vec::new(),
    })
}

/// MusicBrainz's own spelling of an artist ("blink-182" for "Blink 182"),
/// if it knows an artist whose name matches `same` (a comparison that
/// ignores case, punctuation, "The" and and/&).
pub fn artist_spelling(name: &str, same: &dyn Fn(&str) -> bool, waiting: &dyn Fn(String)) -> Result<Option<String>, String> {
    let q: String = name
        .chars()
        .filter(|c| !"\"\\+-&|!(){}[]^~*?:/".contains(*c))
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if q.is_empty() {
        return Ok(None);
    }
    let url = format!("https://musicbrainz.org/ws/2/artist?query={}&limit=5&fmt=json", url_encode(&format!("artist:\"{q}\"")));
    let Some(v) = mb_get(&url, waiting)? else { return Ok(None) };
    Ok(parse_artist_spelling(&v, same))
}

/// The album a song comes from, as MusicBrainz knows it.
#[derive(Clone, Debug, PartialEq)]
pub struct AlbumMatch {
    pub album: String,
    /// The song's artist and title as MusicBrainz spells them.
    pub artist: String,
    pub title: String,
    /// Track number on the album (0 if not a plain number, or not on its first CD).
    pub track: u32,
    pub year: String,
    /// The song's length on MusicBrainz, in seconds (0 if unknown).
    pub secs: f64,
    /// The release's own page, to look at.
    pub release_id: String,
}

/// Ask MusicBrainz which album a song (title, artist) comes from. Only
/// songs whose title and artist match (`title_fit` > 0, `same_artist`)
/// count. Recordings as long as ours (`secs`, to 5 s) and exact titles come
/// first; of the albums they're on, the artist's own studio album is
/// preferred (an official album, then singles and EPs, then compilations),
/// the earliest first.
pub fn album_for_song(
    title: &str,
    artist: &str,
    secs: f64,
    title_fit: &dyn Fn(&str) -> u8,
    same_artist: &dyn Fn(&str) -> bool,
    waiting: &dyn Fn(String),
) -> Result<Option<AlbumMatch>, String> {
    let clean = |s: &str| s.chars().filter(|c| !"\"\\+-&|!(){}[]^~*?:/".contains(*c)).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ");
    let (t, a) = (clean(title), clean(artist));
    if t.is_empty() || a.is_empty() {
        return Ok(None);
    }
    let q = format!("recording:({t}) AND artist:({a})");
    let url = format!("https://musicbrainz.org/ws/2/recording?query={}&limit=25&fmt=json", url_encode(&q));
    let Some(v) = mb_get(&url, waiting)? else { return Ok(None) };
    Ok(parse_album_match(&v, secs, title_fit, same_artist))
}

pub fn parse_album_match(v: &Value, secs_here: f64, title_fit: &dyn Fn(&str) -> u8, same_artist: &dyn Fn(&str) -> bool) -> Option<AlbumMatch> {
    // (length: 0 same, 1 unknown, 2 different; title cut short; rank; no date; date): lower is better
    let mut best: Option<((u8, u8, u8, bool, String), AlbumMatch)> = None;
    for rec in v["recordings"].as_array()? {
        if rec["score"].as_u64().unwrap_or(0) < 80 {
            continue;
        }
        let title = rec["title"].as_str().unwrap_or("");
        let artist = credit(&rec["artist-credit"]);
        let fit = title_fit(title);
        if fit == 0 || !same_artist(&artist) {
            continue;
        }
        let secs = rec["length"].as_f64().unwrap_or(0.0) / 1000.0;
        let length = match (secs_here > 0.0 && secs > 0.0, (secs - secs_here).abs() <= 5.0) {
            (true, true) => 0,
            (false, _) => 1,
            (true, false) => 2,
        };
        for r in rec["releases"].as_array().into_iter().flatten() {
            let group = &r["release-group"];
            let primary = group["primary-type"].as_str().unwrap_or("");
            let secondary: Vec<&str> = group["secondary-types"].as_array().map(|a| a.iter().filter_map(|s| s.as_str()).collect()).unwrap_or_default();
            // Bootlegs and promos aren't albums anyone owns.
            if !r["status"].as_str().is_none_or(|s| s == "Official") {
                continue;
            }
            let release_artist = credit(&r["artist-credit"]);
            let various = release_artist.eq_ignore_ascii_case("Various Artists");
            let rank = match () {
                _ if various => 6,
                _ if primary == "Album" && secondary.is_empty() => 0,
                _ if primary == "Album" && !secondary.contains(&"Compilation") && !secondary.contains(&"Live") => 1,
                _ if primary == "EP" || primary == "Single" => 3,
                _ if primary == "Album" && secondary.contains(&"Compilation") => 4,
                _ => 5,
            };
            let media = r["media"].as_array().and_then(|m| m.first());
            let on_first_cd = media.and_then(|m| m["position"].as_u64()).unwrap_or(1) == 1;
            let number = media
                .and_then(|m| m["track"].as_array())
                .and_then(|t| t.first())
                .and_then(|t| t["number"].as_str())
                .and_then(|n| n.parse::<u32>().ok())
                .filter(|_| on_first_cd)
                .unwrap_or(0);
            let date = r["date"].as_str().unwrap_or("").to_string();
            let key = (length, 2 - fit, rank, date.is_empty(), date.clone());
            let found = AlbumMatch {
                album: r["title"].as_str().unwrap_or("").to_string(),
                artist: artist.clone(),
                title: title.to_string(),
                track: number,
                year: year_of(&date),
                secs,
                release_id: r["id"].as_str().unwrap_or("").to_string(),
            };
            if !found.album.is_empty() && best.as_ref().is_none_or(|(k, _)| key < *k) {
                best = Some((key, found));
            }
        }
    }
    best.map(|(_, m)| m)
}

fn parse_artist_spelling(v: &Value, same: &dyn Fn(&str) -> bool) -> Option<String> {
    v["artists"]
        .as_array()?
        .iter()
        .filter(|a| a["score"].as_u64().unwrap_or(0) >= 90)
        .filter_map(|a| a["name"].as_str())
        .find(|n| same(n))
        .map(|n| n.to_string())
}

fn url_encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// One MusicBrainz request, paced and retried while it's busy. None = not found.
fn mb_get(url: &str, waiting: &dyn Fn(String)) -> Result<Option<Value>, String> {
    let tries = PATIENCE.with(|p| p.get().1);
    let agent = agent()?;
    for attempt in 0..tries {
        pace();
        match agent.get(url).call() {
            Ok(resp) => {
                let v: Value = resp.into_json().map_err(|e| format!("MusicBrainz sent something unreadable ({e})"))?;
                return Ok(Some(v));
            }
            Err(ureq::Error::Status(404, _)) => return Ok(None),
            Err(ureq::Error::Status(503 | 429, resp)) if attempt + 1 < tries => {
                slow_down();
                let wait = busy_wait(resp.header("Retry-After"), attempt);
                waiting(format!(
                    "MusicBrainz is busy (it allows about one lookup a second and turns some away when it's overloaded). Trying again in {} s ({} of {})...",
                    wait.as_secs(),
                    attempt + 2,
                    tries
                ));
                std::thread::sleep(wait);
            }
            Err(ureq::Error::Status(503 | 429, _)) => {
                slow_down();
                return Err("MusicBrainz is still busy after several tries (it turns lookups away when it's overloaded). Try again in a minute".into());
            }
            Err(ureq::Error::Status(code, _)) => return Err(format!("MusicBrainz answered with an error ({code})")),
            // A dropped connection: try again shortly.
            Err(ureq::Error::Transport(e)) if attempt + 1 < tries => {
                waiting(format!("Couldn't reach MusicBrainz ({e}). Trying again in 3 s ({} of {})...", attempt + 2, tries));
                std::thread::sleep(Duration::from_secs(3));
            }
            Err(e) => return Err(format!("Couldn't reach MusicBrainz — is the internet connected? ({e})")),
        }
    }
    Err("MusicBrainz didn't answer".into())
}

/// An album found on MusicBrainz that has a front cover on the Cover Art
/// Archive. A "release group" is the album as a whole, whatever the edition.
#[derive(Clone, Debug, PartialEq)]
pub struct CoverMatch {
    pub group_id: String,
    pub title: String,
    pub artist: String,
    pub year: String,
}

/// Ask MusicBrainz for an album (`album` by `artist`; "Various Artists" for
/// a compilation) and find one whose cover the Cover Art Archive has. Only
/// albums whose title (`title_fits`) and artist (`same_artist`) match count;
/// plain albums come before singles and compilations of the same name.
pub fn cover_for_album(
    album: &str,
    artist: &str,
    title_fits: &dyn Fn(&str) -> bool,
    same_artist: &dyn Fn(&str) -> bool,
    waiting: &dyn Fn(String),
) -> Result<Option<CoverMatch>, String> {
    let clean = |s: &str| s.chars().filter(|c| !"\"\\+-&|!(){}[]^~*?:/".contains(*c)).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ");
    let (t, a) = (clean(album), clean(artist));
    if t.is_empty() || a.is_empty() {
        return Ok(None);
    }
    let q = format!("releasegroup:({t}) AND artist:({a})");
    let url = format!("https://musicbrainz.org/ws/2/release-group?query={}&limit=15&fmt=json", url_encode(&q));
    let Some(v) = mb_get(&url, waiting)? else { return Ok(None) };
    for c in parse_cover_candidates(&v, title_fits, same_artist).into_iter().take(3) {
        if group_cover(&c.group_id, 250).is_some() {
            return Ok(Some(c));
        }
    }
    Ok(None)
}

/// Albums from a release-group search that fit, best first.
pub fn parse_cover_candidates(v: &Value, title_fits: &dyn Fn(&str) -> bool, same_artist: &dyn Fn(&str) -> bool) -> Vec<CoverMatch> {
    let mut found: Vec<((u8, bool, String), CoverMatch)> = Vec::new();
    for g in v["release-groups"].as_array().into_iter().flatten() {
        if g["score"].as_u64().unwrap_or(0) < 80 {
            continue;
        }
        let title = g["title"].as_str().unwrap_or("");
        let artist = credit(&g["artist-credit"]);
        if title.is_empty() || !title_fits(title) || !same_artist(&artist) {
            continue;
        }
        let primary = g["primary-type"].as_str().unwrap_or("");
        let secondary: Vec<&str> = g["secondary-types"].as_array().map(|a| a.iter().filter_map(|s| s.as_str()).collect()).unwrap_or_default();
        let rank = match () {
            _ if primary == "Album" && secondary.is_empty() => 0,
            _ if primary == "Album" => 1,
            _ if primary == "EP" => 2,
            _ => 3,
        };
        let date = g["first-release-date"].as_str().unwrap_or("").to_string();
        let m = CoverMatch { group_id: g["id"].as_str().unwrap_or("").to_string(), title: title.to_string(), artist, year: year_of(&date) };
        if !m.group_id.is_empty() {
            found.push(((rank, date.is_empty(), date), m));
        }
    }
    found.sort_by(|a, b| a.0.cmp(&b.0));
    found.into_iter().map(|(_, m)| m).collect()
}

/// An album's front cover (`size` 250 or 500 px), if the Cover Art Archive has one.
pub fn group_cover(group_id: &str, size: u32) -> Option<Vec<u8>> {
    let url = format!("https://coverartarchive.org/release-group/{group_id}/front-{size}");
    let resp = agent().ok()?.get(&url).call().ok()?;
    let mut bytes = Vec::new();
    use std::io::Read;
    resp.into_reader().take(8 << 20).read_to_end(&mut bytes).ok()?;
    let image = bytes.starts_with(&[0xFF, 0xD8]) || bytes.starts_with(&[0x89, b'P', b'N', b'G']);
    image.then_some(bytes)
}

/// The release's front cover (500 px JPEG or PNG), if it has one.
pub fn fetch_cover(release_id: &str) -> Option<Vec<u8>> {
    let url = format!("https://coverartarchive.org/release/{release_id}/front-500");
    let resp = agent().ok()?.get(&url).call().ok()?;
    let mut bytes = Vec::new();
    use std::io::Read;
    resp.into_reader().take(8 << 20).read_to_end(&mut bytes).ok()?;
    let image = bytes.starts_with(&[0xFF, 0xD8]) || bytes.starts_with(&[0x89, b'P', b'N', b'G']);
    image.then_some(bytes)
}

/// An album edition found by name (for recording a record or tape).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FoundRelease {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub date: String,
    pub country: String,
    /// "12\" Vinyl", "Cassette", "CD"... (several joined with " + ").
    pub format: String,
    pub tracks: usize,
}

impl FoundRelease {
    /// One line for a picker: "Album — Artist (Cassette, 1987, GB, 10 tracks)".
    pub fn label(&self) -> String {
        let mut extra: Vec<String> = Vec::new();
        for s in [&self.format, &year_of(&self.date), &self.country] {
            if !s.is_empty() {
                extra.push(s.clone());
            }
        }
        extra.push(format!("{} tracks", self.tracks));
        format!("{} — {} ({})", self.title, self.artist, extra.join(", "))
    }
}

/// Find an album's editions on MusicBrainz by its name and artist.
/// Records and tapes come first (that's what is being played), then the
/// best matches.
pub fn search_releases(album: &str, artist: &str, waiting: &dyn Fn(String)) -> Result<Vec<FoundRelease>, String> {
    let clean = |s: &str| s.chars().filter(|c| !"\"\\+-&|!(){}[]^~*?:/".contains(*c)).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ");
    let (t, a) = (clean(album), clean(artist));
    if t.is_empty() {
        return Err("Type the album's name first".into());
    }
    let q = if a.is_empty() { format!("release:({t})") } else { format!("release:({t}) AND artist:({a})") };
    let url = format!("https://musicbrainz.org/ws/2/release?query={}&limit=40&fmt=json", url_encode(&q));
    let Some(v) = mb_get(&url, waiting)? else { return Ok(Vec::new()) };
    Ok(parse_found_releases(&v))
}

pub fn parse_found_releases(v: &Value) -> Vec<FoundRelease> {
    let mut out: Vec<(u64, FoundRelease)> = Vec::new();
    for r in v["releases"].as_array().into_iter().flatten() {
        let score = r["score"].as_u64().unwrap_or(0);
        if score < 60 {
            continue;
        }
        let media = r["media"].as_array().cloned().unwrap_or_default();
        let mut formats: Vec<String> = Vec::new();
        for m in &media {
            let f = m["format"].as_str().unwrap_or("").to_string();
            if !f.is_empty() && !formats.contains(&f) {
                formats.push(f);
            }
        }
        let tracks = r["track-count"].as_u64().map(|n| n as usize).unwrap_or_else(|| media.iter().map(|m| m["track-count"].as_u64().unwrap_or(0) as usize).sum());
        out.push((
            score,
            FoundRelease {
                id: r["id"].as_str().unwrap_or("").to_string(),
                title: r["title"].as_str().unwrap_or("").to_string(),
                artist: credit(&r["artist-credit"]),
                date: r["date"].as_str().unwrap_or("").to_string(),
                country: r["country"].as_str().unwrap_or("").to_string(),
                format: formats.join(" + "),
                tracks,
            },
        ));
    }
    let analogue = |f: &FoundRelease| {
        let l = f.format.to_lowercase();
        !(l.contains("vinyl") || l.contains("cassette") || l.contains("tape"))
    };
    out.sort_by(|a, b| analogue(&a.1).cmp(&analogue(&b.1)).then(b.0.cmp(&a.0)).then(a.1.date.cmp(&b.1.date)));
    out.into_iter().map(|(_, r)| r).collect()
}

/// One track of an album edition.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RelTrack {
    /// As printed: "A1", "B3", or "7".
    pub number: String,
    pub title: String,
    pub artist: String,
    /// Length in seconds (0 = unknown).
    pub secs: f64,
    /// Which disc (record, tape) of the set, from 1.
    pub disc: u32,
    /// Its place on that disc, from 1.
    pub position: u32,
    /// MusicBrainz recording id.
    pub recording: String,
}

impl RelTrack {
    /// The side it's on ("A", "B"...), or "" when the number is plain.
    pub fn side(&self) -> String {
        self.number.chars().take_while(|c| c.is_ascii_alphabetic()).collect::<String>().to_uppercase()
    }
}

/// An album edition with its tracks.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ReleaseInfo {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub date: String,
    pub format: String,
    pub discs: u32,
    pub tracks: Vec<RelTrack>,
    pub has_cover: bool,
}

/// An album edition's tracks, with their lengths and side numbers.
pub fn release_details(id: &str, waiting: &dyn Fn(String)) -> Result<ReleaseInfo, String> {
    let url = format!("https://musicbrainz.org/ws/2/release/{id}?inc=recordings+artist-credits&fmt=json");
    let v = mb_get(&url, waiting)?.ok_or("MusicBrainz doesn't know that album edition any more")?;
    Ok(parse_release_details(&v))
}

pub fn parse_release_details(v: &Value) -> ReleaseInfo {
    let artist = credit(&v["artist-credit"]);
    let media = v["media"].as_array().cloned().unwrap_or_default();
    let mut tracks = Vec::new();
    let mut formats: Vec<String> = Vec::new();
    for (mi, m) in media.iter().enumerate() {
        let f = m["format"].as_str().unwrap_or("").to_string();
        if !f.is_empty() && !formats.contains(&f) {
            formats.push(f);
        }
        let disc = m["position"].as_u64().unwrap_or(mi as u64 + 1) as u32;
        for (ti, t) in m["tracks"].as_array().into_iter().flatten().enumerate() {
            let a = credit(&t["artist-credit"]);
            let a = if a.is_empty() { credit(&t["recording"]["artist-credit"]) } else { a };
            let ms = t["length"].as_f64().or(t["recording"]["length"].as_f64()).unwrap_or(0.0);
            tracks.push(RelTrack {
                number: t["number"].as_str().map(|s| s.to_string()).unwrap_or_else(|| (ti + 1).to_string()),
                title: t["title"].as_str().or(t["recording"]["title"].as_str()).unwrap_or("").to_string(),
                artist: if a.is_empty() { artist.clone() } else { a },
                secs: ms / 1000.0,
                disc,
                position: t["position"].as_u64().unwrap_or(ti as u64 + 1) as u32,
                recording: t["recording"]["id"].as_str().unwrap_or("").to_string(),
            });
        }
    }
    ReleaseInfo {
        id: v["id"].as_str().unwrap_or("").to_string(),
        title: v["title"].as_str().unwrap_or("").to_string(),
        artist,
        date: v["date"].as_str().unwrap_or("").to_string(),
        format: formats.join(" + "),
        discs: media.len() as u32,
        tracks,
        has_cover: v["cover-art-archive"]["front"].as_bool().unwrap_or(false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_year_is_the_number_a_date_starts_with() {
        assert_eq!(year_of("2001-05-02"), "2001");
        assert_eq!(year_of("1979"), "1979");
        assert_eq!(year_of(""), "");
        assert_eq!(year_of("unknown"), "");
        assert_eq!(year_of(" 1985?"), "1985");
    }

    #[test]
    fn reads_album_editions_and_their_sides() {
        let v: Value = serde_json::from_str(
            r#"{"releases":[
                {"id":"cd","score":100,"title":"Trust","date":"2002","country":"US","track-count":11,
                 "artist-credit":[{"name":"Low","joinphrase":""}],"media":[{"format":"CD","track-count":11}]},
                {"id":"tape","score":95,"title":"Trust","date":"2002","country":"GB","track-count":11,
                 "artist-credit":[{"name":"Low","joinphrase":""}],"media":[{"format":"Cassette","track-count":11}]},
                {"id":"junk","score":20,"title":"Trusty","media":[]}
            ]}"#,
        )
        .unwrap();
        let found = parse_found_releases(&v);
        assert_eq!(found.iter().map(|f| f.id.as_str()).collect::<Vec<_>>(), ["tape", "cd"]);
        assert_eq!(found[0].label(), "Trust — Low (Cassette, 2002, GB, 11 tracks)");
        let d: Value = serde_json::from_str(
            r#"{"id":"lp","title":"Album","date":"1979","artist-credit":[{"name":"Band","joinphrase":""}],
                "cover-art-archive":{"front":true},
                "media":[{"position":1,"format":"12\" Vinyl","tracks":[
                  {"number":"A1","position":1,"title":"One","length":200000,"recording":{"id":"r1"}},
                  {"number":"B1","position":2,"title":"Two","length":null,"recording":{"id":"r2","length":180500},
                   "artist-credit":[{"name":"Guest","joinphrase":""}]}]}]}"#,
        )
        .unwrap();
        let info = parse_release_details(&d);
        assert_eq!(info.format, "12\" Vinyl");
        assert!(info.has_cover);
        assert_eq!(info.tracks.iter().map(|t| (t.side(), t.secs, t.artist.as_str())).collect::<Vec<_>>(), [("A".to_string(), 200.0, "Band"), ("B".to_string(), 180.5, "Guest")]);
    }

    #[test]
    fn reads_a_musicbrainz_answer() {
        let json: Value = serde_json::from_str(
            r#"{"id":"abc","releases":[{
                "id":"rel-1","title":"Big Set","date":"2001-05-02","country":"GB",
                "artist-credit":[{"name":"Band","joinphrase":" & "},{"name":"Friend","joinphrase":""}],
                "cover-art-archive":{"front":true},
                "media":[
                  {"position":1,"discs":[{"id":"other"}],"tracks":[{"title":"A1"}]},
                  {"position":2,"discs":[{"id":"abc"}],"tracks":[
                     {"title":"B1","artist-credit":[{"name":"Guest","joinphrase":""}]},
                     {"title":"B2"}]}
                ]}]}"#,
        )
        .unwrap();
        let r = &parse_releases(&json, "abc", 2)[0];
        assert_eq!(r.artist, "Band & Friend");
        assert_eq!((r.disc, r.discs, r.year().as_str()), (2, 2, "2001"));
        assert_eq!(r.tracks, vec![("B1".into(), "Guest".into()), ("B2".into(), "Band & Friend".into())]);
        assert!(r.has_cover);
        assert_eq!(r.label(), "Big Set — Band & Friend (2001, GB, disc 2 of 2)");
    }

    #[test]
    fn waits_longer_each_time_it_is_busy() {
        let s = |a: Option<&str>, n| busy_wait(a, n).as_secs();
        assert_eq!((s(None, 0), s(None, 1), s(None, 2), s(None, 3), s(None, 9)), (2, 4, 8, 15, 15));
        // The server's own request wins, within reason.
        assert_eq!((s(Some("3"), 0), s(Some("600"), 0), s(Some("0"), 2), s(Some("soon"), 1)), (3, 20, 1, 4));
    }

    #[test]
    fn reads_an_artist_search_answer() {
        let v: Value = serde_json::from_str(
            r#"{"artists":[{"name":"Blink-182 Tribute","score":95},{"name":"blink-182","score":100},{"name":"Blink","score":60}]}"#,
        )
        .unwrap();
        let same = |n: &str| n.to_lowercase().replace(['-', ' '], "") == "blink182";
        assert_eq!(parse_artist_spelling(&v, &same), Some("blink-182".to_string()));
        assert_eq!(url_encode("artist:\"Bob & Co\""), "artist%3A%22Bob%20%26%20Co%22");
    }

    #[test]
    fn requests_are_a_second_apart() {
        let t = std::time::Instant::now();
        pace();
        pace();
        assert!(t.elapsed() >= MB_GAP);
    }

    /// Asks the real MusicBrainz about the documentation's example disc.
    #[test]
    #[ignore]
    fn looks_up_a_real_disc() {
        let r = lookup("49HHV7Eb8UKF3aQiNmu1GR8vKTY-", "1+6+95462+150+15363+32314+46592+63414+80489", 6, &|m| println!("{m}")).unwrap();
        println!("{r:#?}");
        assert!(!r.is_empty());
    }

    #[test]
    fn picks_the_plain_album_for_a_cover() {
        let v: Value = serde_json::from_str(
            r#"{"release-groups":[
                {"id":"single","score":100,"title":"Trust","primary-type":"Single","first-release-date":"2002",
                 "artist-credit":[{"name":"Low","joinphrase":""}]},
                {"id":"other-band","score":100,"title":"Trust","primary-type":"Album","first-release-date":"1990",
                 "artist-credit":[{"name":"Elvis Costello","joinphrase":""}]},
                {"id":"album","score":98,"title":"Trust","primary-type":"Album","first-release-date":"2002-09-23",
                 "artist-credit":[{"name":"Low","joinphrase":""}]},
                {"id":"live","score":95,"title":"Trust","primary-type":"Album","secondary-types":["Live"],
                 "artist-credit":[{"name":"Low","joinphrase":""}]},
                {"id":"weak","score":40,"title":"Trust","primary-type":"Album","artist-credit":[{"name":"Low","joinphrase":""}]}
            ]}"#,
        )
        .unwrap();
        let found = parse_cover_candidates(&v, &|t| t == "Trust", &|a| a == "Low");
        let ids: Vec<&str> = found.iter().map(|m| m.group_id.as_str()).collect();
        assert_eq!(ids, vec!["album", "live", "single"]);
        assert_eq!(found[0].year, "2002");
    }

    /// Asks MusicBrainz and the Cover Art Archive for a real album's cover.
    #[test]
    #[ignore]
    fn finds_a_real_cover() {
        let m = cover_for_album("Trust", "Low", &|t| t.eq_ignore_ascii_case("trust"), &|a| a.eq_ignore_ascii_case("low"), &|m| println!("{m}")).unwrap();
        println!("{m:?}");
        let m = m.expect("a cover");
        assert!(group_cover(&m.group_id, 500).is_some_and(|b| b.len() > 10_000));
    }
}
