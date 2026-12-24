//! "Clean up library": finds untidy tags, duplicate tracks, empty folders and
//! (optionally) files that could be sorted into Artist\Album folders, and
//! applies the fixes the person ticks.
//!
//! Safety rules:
//! - nothing changes until the person presses Apply;
//! - a tag is changed on a local copy first, checked, then copied back next to
//!   the original and swapped in, so a dropped network connection can't leave
//!   a half-written file;
//! - nothing is deleted: duplicates are moved into a "set aside" folder inside
//!   the music folder (mapped network drives have no Recycle Bin), and only
//!   folders with nothing at all in them are removed;
//! - every change is written to a log as it happens, so a clean-up can be undone.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::library::{self, LibTrack};

/// Where duplicates go, inside each music folder.
pub const SET_ASIDE: &str = "_Set aside by Disc Harbor";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    Garbled,
    ArtistJunk,
    ArtistSpelling,
    FileNameTitle,
    DiscInAlbum,
    AlbumName,
    SplitAlbum,
    AlbumFound,
    PutBack,
    MixedUp,
    Duplicate,
    EmptyFolder,
    Reorganise,
    Cover,
}

#[path = "cleanup_albums.rs"]
mod albums;
#[path = "cleanup_covers.rs"]
mod cover_memory;
pub use cover_memory::CoverMemory;

impl Kind {
    pub const ALL: [Kind; 14] = [
        Kind::Garbled,
        Kind::ArtistJunk,
        Kind::ArtistSpelling,
        Kind::FileNameTitle,
        Kind::DiscInAlbum,
        Kind::AlbumName,
        Kind::SplitAlbum,
        Kind::AlbumFound,
        Kind::PutBack,
        Kind::MixedUp,
        Kind::Duplicate,
        Kind::EmptyFolder,
        Kind::Reorganise,
        Kind::Cover,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Kind::Garbled => "Garbled text",
            Kind::ArtistJunk => "Junk in artist names",
            Kind::ArtistSpelling => "Same artist, different spellings",
            Kind::FileNameTitle => "Titles that look like file names",
            Kind::DiscInAlbum => "CD numbers in album names",
            Kind::AlbumName => "Untidy album names",
            Kind::SplitAlbum => "One album shown as several",
            Kind::AlbumFound => "Albums found on MusicBrainz",
            Kind::PutBack => "Songs an album is missing",
            Kind::MixedUp => "Different songs with the same tags",
            Kind::Duplicate => "Duplicate tracks",
            Kind::EmptyFolder => "Empty folders",
            Kind::Reorganise => "Sort into Artist \\ Album folders",
            Kind::Cover => "Album covers",
        }
    }

    pub fn help(self) -> &'static str {
        match self {
            Kind::Garbled => "Names saved with the wrong character set (\"Donâ€™t\" instead of \"Don’t\") or with web codes (\"&amp;\"). The tags are repaired.",
            Kind::ArtistJunk => "Artist names that start with symbols or a number from a playlist (\"*NSYNC\", \"07. Mumford & Sons\"). The extra characters are removed from the tags.",
            Kind::ArtistSpelling => "One artist written in different ways (\"Blink 182\" / \"blink-182\", \"and\" / \"&\", with or without \"The\"). All are changed to one spelling: the most used one, or MusicBrainz's if you let it check.",
            Kind::FileNameTitle => "Titles like \"05_Missing_You\" or \"05 - Title\". The number moves to the track number and underscores become spaces.",
            Kind::DiscInAlbum => "Albums with the CD number in their name (\"Come Away With Me (Disc 2)\", \"Clubbers Guide 2005 [Disc 2]\", \"... CD1\"), or in their folder's name (\"Rarities CD2\"). The number moves into the CD number tag and comes off the name, so the CDs of a set show as one album, in order.",
            Kind::AlbumName => "Album names copied from a download's folder (\"Cee-Lo.Green-The.Lady.Killer-(Retail)-2010-[NoFS]\" becomes \"The Lady Killer\"), and small slips like \"Name, (Volume 1)\" or doubled spaces. Download names are ticked only when the artist's name was found at the front and taken off; check the others first.",
            Kind::SplitAlbum => "One album that My Music shows more than once. Spelled different ways (\"Anthems 90s\" / \"Anthems: 90s\"): every track gets the spelling most of them have. Or with some tracks in another folder (a track saved on its own under its artist, or a second CD in a folder of its own), so the album shows under two artists: the tracks are moved into the album's folder. That's suggested only when their track numbers fit together, so two different albums of the same name (say a film's score and its songs) are left apart. And songs with no album name in a folder where all the other songs share one: they get that album's name (and its CD number), unless their track number is already taken there.",
            Kind::AlbumFound => "Songs with no album: MusicBrainz is asked which album each one comes from (about one a second, so this takes a while; only when \"Find missing albums on MusicBrainz\" is on). The artist's own album is preferred over singles and compilations. The album and track number are filled in, and the artist and title too where they were missing or cut short (\"Everclear - father of mine\" becomes \"Father of Mine\" by Everclear). Ticked only when the title, artist and length all match.",
            Kind::PutBack => "Songs that an earlier clean-up moved to the Recycle Bin although their album has no other copy (for example an album track moved there because a soundtrack has the same song). Each is moved back into its album's folder; undo moves it out again.",
            Kind::MixedUp => "Files in one folder named \"Song\", \"Song (2)\", \"Song (3)\"... that all carry the same title, artist and track number although their lengths differ, so they are different recordings: a tagging program matched them to one track and named the files after it. They are never treated as duplicates, and count once when deciding which artist's folder an album goes in. Five or more are different songs whose real names are lost from the tags and file names alike: the fix (ticked) marks them \"Unidentified track 1\", \"2\"... by \"Unknown artist\" so they stop passing as one song; play them to find out what they are. Two to four are most likely other versions of the song (live, demo, remix): the fix (not ticked) adds \"(version 2)\"... to the later ones' titles. Undo puts the old tags back.",
            Kind::Duplicate => "The same song more than once (same artist and title, and the same length to within 3 seconds). The better copy is kept (lossless first, then the bigger file); the others are moved into Disc Harbor's Recycle Bin (the \"_Set aside by Disc Harbor\" folder inside your music folder), not deleted. When one album is split over two folders, the copy kept is the one with the rest of the album, so the album ends up whole in one place. The same song on different albums (say an album and a soundtrack) isn't a duplicate: each album keeps its copy. My Music leaves out what's in the Recycle Bin.",
            Kind::EmptyFolder => "Folders with no music or other files left in them, however deep - including a CD's old folder with only its cover picture left after its music was sorted away. Pictures, and hidden files that Windows and music players leave behind (Windows Media Player's AlbumArt pictures and Folder.jpg, Thumbs.db, desktop.ini), don't count as something to keep there: they're moved into Disc Harbor's Recycle Bin, not deleted. The folders are removed; undo puts them, and anything moved out of them, back.",
            Kind::Reorganise => "Moves each album into Artist \\ Album \\ 01 - Title. An album always stays together in one folder: albums by several artists (compilations) go into \"Compilation Albums\", with each artist in the file name; compilations already in a \"Various Artists\" folder are moved there too. Pictures and other files go along when the old folder held only that album. Uses the names after any name fixes you apply at the same time. WMA music is sorted and tagged too, although My Music can't play it, so albums left at the top of your music folder or inside a second folder of the same name are found.",
            Kind::Cover => "Albums with no cover picture, neither in their folder nor inside their tracks: MusicBrainz is asked for the album (about one a second, only when \"Find missing album covers\" is on) and its front cover comes from the Cover Art Archive. It is saved as cover.jpg in the album's folder (after any moves into Artist \\ Album folders), where the Cover Art view and most music players find it. The music files aren't changed; undo removes the picture. Albums that share a folder with other albums, and \"Unknown album\", are left out. What's learned is remembered for next time: folders that have a cover aren't looked in again for two months, covers found are listed again at once without asking, and albums MusicBrainz doesn't have are asked about again after a month. When MusicBrainz is busy, those albums are asked about again more slowly at the end, and then in the background (one every few seconds), joining this list as they're found.",
        }
    }
}

/// A tag field the clean-up can change.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Field {
    Title,
    Artist,
    Album,
    Track,
    /// The CD number (the tag editor, and CD numbers taken out of album names).
    Disc,
    Year,
    Genre,
    /// The "part of a compilation" flag ("1", or none).
    Compilation,
}

impl Field {
    fn label(self, album_artist: bool) -> &'static str {
        match (self, album_artist) {
            (Field::Title, _) => "title",
            (Field::Artist, false) => "artist",
            (Field::Artist, true) => "album artist",
            (Field::Album, _) => "album",
            (Field::Track, _) => "track number",
            (Field::Disc, _) => "CD number",
            (Field::Year, _) => "year",
            (Field::Genre, _) => "genre",
            (Field::Compilation, _) => "compilation flag",
        }
    }
}

/// Change `field` of the file at `path` from `old` (as shown in My Music) to `new`.
#[derive(Clone, Debug, PartialEq)]
pub struct TagEdit {
    pub path: PathBuf,
    pub field: Field,
    pub old: String,
    pub new: String,
}

/// One track of an album to move (its file name is worked out when
/// applying, after the name fixes, so it matches the tags).
#[derive(Clone, Debug)]
pub struct AlbumTrack {
    pub path: PathBuf,
    pub artist: String,
    pub title: String,
    pub album: String,
    pub disc: u32,
    pub track: u32,
    /// Whether the album has more than one CD.
    pub multi_disc: bool,
    /// The CD number its tags have now (0: none). When `disc` differs (it
    /// came from a "CD2" folder), the tag is written as the file is moved.
    pub disc_was: u32,
}

#[derive(Clone, Debug)]
pub enum Action {
    Tags(Vec<TagEdit>),
    /// Move `path` into `root`\_Set aside by Disc Harbor (keeping its folders).
    SetAside { path: PathBuf, root: PathBuf },
    /// Remove these folders (all empty), deepest first.
    RemoveFolders(Vec<PathBuf>),
    /// Folders with no music, only hidden leftovers: move the leftovers
    /// into `root`\_Set aside by Disc Harbor, then remove the folders.
    ClearFolders { root: PathBuf, leftovers: Vec<PathBuf>, folders: Vec<PathBuf> },
    /// Move an album into `root`\artist\album; `various` = a compilation.
    Reorganise { root: PathBuf, tracks: Vec<AlbumTrack>, various: bool },
    /// Move a set-aside copy back into its album's folder.
    PutBack { from: PathBuf, to: PathBuf },
    /// Move an album's stray tracks into the folders holding the rest of
    /// it, inside the music folder `root`: (file, folder, its CD number).
    Combine { files: Vec<(PathBuf, PathBuf, u32)>, root: PathBuf },
    /// Save the album's cover (MusicBrainz release group `group_id`) as a
    /// picture in the folder `track` is in when applying.
    SaveCover { track: PathBuf, group_id: String },
}

#[derive(Clone, Debug)]
pub struct Fix {
    pub kind: Kind,
    /// One line: what changes.
    pub summary: String,
    /// More about it (shown on hover).
    pub detail: String,
    pub action: Action,
    pub on: bool,
}

// ---------------------------------------------------------------- text fixes

/// Characters of Windows' "Western" code page in 0x80..0x9F, by byte.
const CP1252: [(char, u8); 27] = [
    ('€', 0x80), ('‚', 0x82), ('ƒ', 0x83), ('„', 0x84), ('…', 0x85), ('†', 0x86), ('‡', 0x87), ('ˆ', 0x88), ('‰', 0x89),
    ('Š', 0x8A), ('‹', 0x8B), ('Œ', 0x8C), ('Ž', 0x8E), ('‘', 0x91), ('’', 0x92), ('“', 0x93), ('”', 0x94), ('•', 0x95),
    ('–', 0x96), ('—', 0x97), ('˜', 0x98), ('™', 0x99), ('š', 0x9A), ('›', 0x9B), ('œ', 0x9C), ('ž', 0x9E), ('Ÿ', 0x9F),
];

/// Undo one round of "UTF-8 read as Windows Western": "Donâ€™t" -> "Don’t".
/// None if the text isn't like that.
fn unmangle_once(s: &str) -> Option<String> {
    if !s.chars().any(|c| matches!(c, 'Ã' | 'Â' | 'â' | 'Å' | 'Ä' | 'Î' | 'Ð' | 'Ñ' | 'ã' | 'ä' | 'Ø' | 'Ù')) {
        return None;
    }
    let mut bytes = Vec::with_capacity(s.len());
    for c in s.chars() {
        let code = c as u32;
        if code < 0x100 {
            bytes.push(code as u8);
        } else if let Some((_, b)) = CP1252.iter().find(|(k, _)| *k == c) {
            bytes.push(*b);
        } else {
            return None;
        }
    }
    let fixed = String::from_utf8(bytes).ok()?;
    // Real text only: it must have become shorter and gained no control codes.
    (fixed != s && fixed.chars().count() < s.chars().count() && !fixed.chars().any(|c| c.is_control())).then_some(fixed)
}

/// "&amp;" -> "&", "&#39;" -> "'" and the like.
fn decode_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        let decoded = tail.find(';').filter(|e| *e <= 10).and_then(|e| {
            let name = &tail[1..e];
            let c = match name {
                "amp" => Some('&'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "lt" => Some('<'),
                "gt" => Some('>'),
                _ if name.starts_with("#x") || name.starts_with("#X") => u32::from_str_radix(&name[2..], 16).ok().and_then(char::from_u32),
                _ if name.starts_with('#') => name[1..].parse::<u32>().ok().and_then(char::from_u32),
                _ => None,
            }?;
            Some((c, e))
        });
        match decoded {
            Some((c, e)) => {
                out.push(c);
                rest = &tail[e + 1..];
            }
            None => {
                out.push('&');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// The repaired text, if `s` is garbled.
pub fn repair_text(s: &str) -> Option<String> {
    let mut t = decode_entities(s);
    // Some names were mangled twice or three times.
    for _ in 0..3 {
        match unmangle_once(&t) {
            Some(f) => t = f,
            None => break,
        }
    }
    // A mangled apostrophe that also lost a character on the way ("Donâ’t").
    for (bad, good) in [("â€™", "’"), ("â’", "’"), ("â€˜", "‘"), ("â€œ", "“"), ("â€“", "–"), ("â€”", "—")] {
        t = t.replace(bad, good);
    }
    (t != s).then_some(t)
}

/// Plain punctuation for names from MusicBrainz, which writes typographic
/// hyphens and quotes ("blink‐182", "Destiny’s Child").
pub fn plain_punctuation(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '‐' | '‑' | '‒' | '–' => '-',
            '’' | '‘' | '′' => '\'',
            '“' | '”' | '″' => '"',
            c => c,
        })
        .collect()
}

/// A file or folder name that keeps punctuation readable: ':' becomes " -",
/// '"' becomes "'", '/' becomes '-', '?' and '*' go, then the usual checks.
fn nice_name(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            ':' => out.push_str(" -"),
            '"' => out.push('\''),
            '/' | '\\' | '|' => out.push('-'),
            '?' | '*' | '<' | '>' => {}
            c => out.push(c),
        }
    }
    library::safe_name(&out.split_whitespace().collect::<Vec<_>>().join(" "))
}

/// "*NSYNC" -> "NSYNC", "07. Mumford & Sons" -> "Mumford & Sons".
pub fn strip_artist_junk(s: &str) -> Option<String> {
    let mut t = s.trim();
    // A number from a playlist or file name: "07. ", "10 - ", "3) ".
    let digits = t.chars().take_while(|c| c.is_ascii_digit()).count();
    if (1..=3).contains(&digits) {
        let after = t[digits..].trim_start();
        if let Some(rest) = after.strip_prefix(['.', '-', ')', '_']) {
            let rest = rest.trim_start();
            if rest.chars().next().is_some_and(|c| c.is_alphabetic()) {
                t = rest;
            }
        }
    }
    let t = t.trim_start_matches(['*', '#', '_', '-', '.', '~', '!', ' ']).trim();
    (t != s.trim() && t.chars().any(|c| c.is_alphanumeric())).then(|| t.to_string())
}

/// What makes artist spellings "the same": no case, punctuation, "The ",
/// and "and" / "+" count as "&".
pub fn artist_key(s: &str) -> String {
    let l = s.trim().to_lowercase();
    let l = l.strip_prefix("the ").unwrap_or(&l).to_string();
    let l = format!(" {l} ").replace(" and ", " & ").replace(" + ", " & ");
    l.chars().filter(|c| c.is_alphanumeric() || *c == '&').collect()
}

/// "Various Artists" (or "VA", "Blandade Artister"...), as an album artist
/// tag says of a compilation.
pub(crate) fn is_various_artist(s: &str) -> bool {
    various_name(&s.trim().trim_matches(['[', ']', '(', ')', '<', '>']).to_lowercase())
}

fn placeholder_artist(s: &str) -> bool {
    let l = s.trim().trim_matches(['[', ']', '(', ')', '<', '>']).to_lowercase();
    l.is_empty() || l.starts_with("unknown") || various_name(&l)
}

/// "Various Artists", also as other languages' music programs write it
/// (e.g. Swedish "Blandade Artister").
fn various_name(lower: &str) -> bool {
    const NAMES: [&str; 18] = [
        "various artists",
        "various artist",
        "various",
        "va",
        "v.a.",
        "v/a",
        "blandade artister",
        "diverse artister",
        "diverse artiesten",
        "diverse interpreten",
        "verschiedene interpreten",
        "verschiedene künstler",
        "artistes divers",
        "artistes variés",
        "varios artistas",
        "vários artistas",
        "artisti vari",
        "artistas varios",
    ];
    NAMES.contains(&lower.trim())
}

/// "05_Missing_You" -> ("Missing You", Some(5)); "05 - Title" -> ("Title", Some(5)).
pub fn tidy_title(title: &str) -> Option<(String, Option<u32>)> {
    let t = title.trim();
    let mut number = None;
    let mut rest = t;
    let digits = t.chars().take_while(|c| c.is_ascii_digit()).count();
    if (1..=3).contains(&digits) {
        let after = t[digits..].trim_start_matches(' ');
        if let Some(r) = after.strip_prefix(['-', '.', '_', ')']) {
            // "06 - 18 Wheeler": a number may start the title after a spaced
            // separator (but "19-2000" is a title).
            let spaced = r.starts_with(' ');
            let r = r.trim_start_matches([' ', '_', '-']);
            if r.chars().next().is_some_and(|c| c.is_alphabetic() || (spaced && c.is_ascii_digit())) {
                number = t[..digits].parse().ok();
                rest = r;
            }
        }
    }
    let mut out = rest.to_string();
    if !out.contains(' ') && out.contains('_') {
        out = out.replace('_', " ");
    }
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    (out != t && !out.is_empty()).then_some((out, number))
}

// ---------------------------------------------------------------- the scan

#[derive(Clone, Debug)]
pub struct Options {
    pub musicbrainz: bool,
    /// Ask MusicBrainz for the album of songs that have none.
    pub find_albums: bool,
    pub empty_folders: bool,
    pub reorganise: bool,
    /// Look for covers of albums that have none.
    pub covers: bool,
}

pub enum CleanEv {
    /// What is happening, and how far along (0..1).
    Progress(String, f32),
    Found(Vec<Fix>),
    /// (fix index, Ok or why it couldn't be done)
    Applied(usize, Result<(), String>),
    /// The scan, apply or undo ended (message to show).
    Done(String),
    /// Found after the scan ended (covers looked up slowly in the background).
    More(Vec<Fix>),
    /// What the background lookups are doing (None: finished).
    Background(Option<String>),
}

/// The music folder (of `roots`) that holds `path`.
fn root_of(path: &Path, roots: &[PathBuf]) -> Option<PathBuf> {
    roots.iter().filter(|r| path.starts_with(r)).max_by_key(|r| r.as_os_str().len()).cloned()
}

fn plural(n: usize) -> &'static str {
    if n == 1 {
        ""
    } else {
        "s"
    }
}

/// The fixes worth suggesting for `lib` (tags only: quick, no file access).
/// `choose` picks the spelling for an artist written several ways, from
/// (spelling, number of tracks), most used first.
pub fn tag_fixes(lib: &[LibTrack], roots: &[PathBuf], choose: &mut dyn FnMut(&[(String, usize)]) -> String) -> Vec<Fix> {
    let mut fixes = Vec::new();
    // Copies already set aside are left alone (and never kept instead of an album's own copy).
    let tracks: Vec<&LibTrack> = lib.iter().filter(|t| t.path.as_deref().is_some_and(|p| !library::set_aside(p)) && t.atrac.is_none()).collect();

    // Garbled text: one fix per track.
    for t in &tracks {
        let path = t.path.clone().unwrap();
        let mut edits = Vec::new();
        for (field, val) in [(Field::Title, &t.title), (Field::Artist, &t.artist), (Field::Album, &t.album)] {
            if let Some(new) = repair_text(val) {
                edits.push(TagEdit { path: path.clone(), field, old: val.clone(), new });
            }
        }
        if !edits.is_empty() {
            let summary = edits.iter().map(|e| format!("{}  →  {}", e.old, e.new)).collect::<Vec<_>>().join("   ·   ");
            fixes.push(Fix { kind: Kind::Garbled, summary, detail: path.display().to_string(), action: Action::Tags(edits), on: true });
        }
    }

    // Artist names, after the garbled-text repair.
    let repaired = |t: &LibTrack| repair_text(&t.artist).unwrap_or_else(|| t.artist.clone());
    let mut junk: BTreeMap<(String, String), Vec<&LibTrack>> = BTreeMap::new();
    for t in &tracks {
        let a = repaired(t);
        if let Some(clean) = strip_artist_junk(&a) {
            junk.entry((a, clean)).or_default().push(t);
        }
    }
    for ((from, to), list) in junk {
        let edits = list.iter().map(|t| TagEdit { path: t.path.clone().unwrap(), field: Field::Artist, old: t.artist.clone(), new: to.clone() }).collect();
        fixes.push(Fix {
            kind: Kind::ArtistJunk,
            summary: format!("{from}  →  {to}   ({} track{})", list.len(), plural(list.len())),
            detail: list.iter().map(|t| t.path.as_ref().unwrap().display().to_string()).collect::<Vec<_>>().join("\n"),
            action: Action::Tags(edits),
            on: true,
        });
    }

    // Spellings: group the (cleaned) artist names by their key.
    let cleaned = |t: &LibTrack| {
        let a = repaired(t);
        strip_artist_junk(&a).unwrap_or(a)
    };
    let mut by_key: BTreeMap<String, BTreeMap<String, Vec<&LibTrack>>> = BTreeMap::new();
    for t in &tracks {
        let a = cleaned(t);
        if placeholder_artist(&a) {
            continue;
        }
        let k = artist_key(&a);
        if !k.is_empty() {
            by_key.entry(k).or_default().entry(a).or_default().push(t);
        }
    }
    for (_key, names) in by_key {
        if names.len() < 2 {
            continue;
        }
        let mut counts: Vec<(String, usize)> = names.iter().map(|(n, l)| (n.clone(), l.len())).collect();
        // Most used first (ties: the one with "The", then A-Z).
        counts.sort_by(|a, b| {
            b.1.cmp(&a.1)
                .then(b.0.to_lowercase().starts_with("the ").cmp(&a.0.to_lowercase().starts_with("the ")))
                .then(a.0.cmp(&b.0))
        });
        let target = choose(&counts);
        let found = counts.iter().map(|(n, c)| format!("\"{n}\" ({c})")).collect::<Vec<_>>().join(", ");
        let from_mb = !names.contains_key(&target);
        for (name, list) in &names {
            if *name == target {
                continue;
            }
            let edits = list.iter().map(|t| TagEdit { path: t.path.clone().unwrap(), field: Field::Artist, old: t.artist.clone(), new: target.clone() }).collect();
            fixes.push(Fix {
                kind: Kind::ArtistSpelling,
                summary: format!("{name}  →  {target}   ({} track{})", list.len(), plural(list.len())),
                detail: format!("Spellings found: {found}{}", if from_mb { "\nThe spelling comes from MusicBrainz." } else { "" }),
                action: Action::Tags(edits),
                on: true,
            });
        }
    }

    fixes.extend(title_fixes(lib));
    fixes.extend(albums::album_fixes(&tracks, roots));
    fixes.extend(albums::folder_mate_fixes(lib));
    let mixed = mixed_up_sets(&tracks);
    let in_mixed: HashSet<&Path> = mixed.iter().flatten().filter_map(|t| t.path.as_deref()).collect();
    let others: Vec<&LibTrack> = tracks.iter().copied().filter(|t| !t.path.as_deref().is_some_and(|p| in_mixed.contains(p))).collect();
    fixes.extend(mixed_up_fixes(&mixed));
    fixes.extend(duplicate_fixes(&others, roots));
    fixes
}

/// Sets of files in one folder that all carry one song's tags (same
/// artist, title, CD and track number) although they are different
/// recordings: a tagging program matched a whole album to one track and
/// named the files "Song", "Song (1)", "Song (2)"... Different, because
/// they are files of one type whose lengths spread over more than 3
/// seconds. These are never copies to set aside.
fn mixed_up_sets<'a>(tracks: &[&'a LibTrack]) -> Vec<Vec<&'a LibTrack>> {
    let mut groups: BTreeMap<(String, String, u32, u32, String, String), Vec<&LibTrack>> = BTreeMap::new();
    for t in tracks {
        let title: String = t.title.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect();
        if title.is_empty() || t.secs <= 0.0 {
            continue;
        }
        groups.entry((library::album_folder(t), album_key(&t.album), t.disc_no, t.track_no, artist_key(&t.artist), title)).or_default().push(t);
    }
    groups
        .into_values()
        .filter(|list| {
            let lo = list.iter().map(|t| t.secs).fold(f64::MAX, f64::min);
            let hi = list.iter().map(|t| t.secs).fold(0.0, f64::max);
            // Copies in other formats (a FLAC and an MP3) are copies.
            let exts: HashSet<String> = list.iter().filter_map(|t| t.path.as_ref()?.extension().map(|e| e.to_string_lossy().to_lowercase())).collect();
            // The program's mark: names that differ only by a copy number.
            // (An album with two real versions of a song, say a remaster
            // and a demo, has other names and is left alone.)
            let mut bases: HashMap<String, (usize, bool)> = HashMap::new();
            for t in list.iter() {
                let (base, n) = copy_parts(t.path.as_deref().unwrap());
                let e = bases.entry(base).or_insert((0, false));
                e.0 += 1;
                e.1 |= n.is_some();
            }
            let numbered = bases.values().any(|(count, has_n)| *count >= 2 && *has_n);
            list.len() >= 2 && numbered && hi - lo > 3.0 && exts.len() == 1
        })
        .collect()
}

/// A file name without the copy number a program added to it, and that
/// number: "Song (3).mp3" is ("song", Some(3)), "Song.mp3" ("song", None).
fn copy_parts(p: &Path) -> (String, Option<u32>) {
    let stem = p.file_stem().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
    let n = stem.strip_suffix(')').and_then(|s| s.rsplit_once(" (")).and_then(|(base, n)| Some((base.to_string(), n.trim().parse::<u32>().ok().filter(|n| *n < 100)?)));
    match n {
        Some((base, n)) => (base, Some(n)),
        None => (stem, None),
    }
}

/// The copy number a program put on a file name: "Song (3).mp3" is 3,
/// "Song.mp3" 1 (the first saved).
fn copy_number(p: &Path) -> u32 {
    copy_parts(p).1.unwrap_or(1)
}

/// From this many recordings in one set, they are taken to be different
/// songs; fewer are most likely other versions (live, demo, remix) of
/// the song named.
const MANY_MIXED: usize = 5;

/// One fix per mixed-up set, in the order the program saved the files
/// (which follows the old file order). Many recordings: the real names are
/// gone from both the tags and the file names, so each is marked
/// "Unidentified track N" by "Unknown artist" (ticked). A few: likely
/// other versions of the song, so the second and later get "(version 2)"...
/// on their title (not ticked). Undo puts the old tags back.
fn mixed_up_fixes(sets: &[Vec<&LibTrack>]) -> Vec<Fix> {
    let mut next: HashMap<String, usize> = HashMap::new();
    let mut out = Vec::new();
    for set in sets {
        let mut list = set.clone();
        list.sort_by(|a, b| {
            let (pa, pb) = (a.path.as_deref().unwrap(), b.path.as_deref().unwrap());
            copy_number(pa).cmp(&copy_number(pb)).then_with(|| library::natural_cmp(&pa.to_string_lossy(), &pb.to_string_lossy()))
        });
        let first = list[0];
        let many = list.len() >= MANY_MIXED;
        let counter = next.entry(library::album_folder(first)).or_insert(0);
        let mut edits = Vec::new();
        let mut files = Vec::new();
        for (i, t) in list.iter().enumerate() {
            let path = t.path.clone().unwrap();
            let length = format!("{}:{:02}, {:.1} MB", t.secs as u64 / 60, t.secs as u64 % 60, t.size as f64 / 1e6);
            if !many {
                if i == 0 {
                    files.push(format!("{}   ({length})  keeps its title", path.display()));
                } else {
                    let new = format!("{} (version {})", t.title, i + 1);
                    files.push(format!("{}   ({length})  →  {new}", path.display()));
                    edits.push(TagEdit { path, field: Field::Title, old: t.title.clone(), new });
                }
                continue;
            }
            *counter += 1;
            let new = format!("Unidentified track {counter}");
            files.push(format!("{}   ({length})  →  {new}", path.display()));
            edits.push(TagEdit { path: path.clone(), field: Field::Title, old: t.title.clone(), new });
            if !placeholder_artist(&t.artist) {
                edits.push(TagEdit { path, field: Field::Artist, old: t.artist.clone(), new: "Unknown artist".into() });
            }
        }
        let what = if many {
            "A tagging program most likely matched them all to one track and then named the files after it, so the real names are lost from both \
             the tags and the file names. They are left out of \"Duplicate tracks\" so none is set aside.\n\
             This fix marks them \"Unidentified track 1\", \"2\"... by \"Unknown artist\" so they stop passing as one song; play them to find out \
             what they are, then rename them. Undo puts the old tags back."
        } else {
            "With only a few, they are most likely other versions of this song (live, demo, remix, a bonus disc) that a tagging program gave the \
             album track's tags and file name. They are left out of \"Duplicate tracks\" so none is set aside.\n\
             Not ticked: this fix adds \"(version 2)\"... to the later ones' titles so they can be told apart. Undo puts the old tags back."
        };
        let album = if first.album.trim().is_empty() { "Unknown album".to_string() } else { first.album.clone() };
        let number = if first.track_no > 0 {
            if first.disc_no > 0 { format!("track {}-{:02}, ", first.disc_no, first.track_no) } else { format!("track {}, ", first.track_no) }
        } else {
            String::new()
        };
        out.push(Fix {
            kind: Kind::MixedUp,
            summary: format!("{} different recordings in \"{album}\" are all tagged as {} - {}   ({number}{})", list.len(), first.artist, first.title, library::album_folder(first)),
            detail: format!(
                "These files differ in length by more than 3 seconds, so they are different recordings, but all carry the same title, artist and \
                 track number, and their names differ only by a copy number.\n{what}\n\n{}",
                files.join("\n")
            ),
            action: Action::Tags(edits),
            on: many,
        });
    }
    out
}

/// A song with no album, as it will be asked about on MusicBrainz.
#[derive(Clone, Debug)]
pub struct Song {
    pub path: PathBuf,
    /// As the library shows it now.
    pub old_title: String,
    pub old_artist: String,
    pub track_no: u32,
    pub secs: f64,
    /// Best guesses ("Everclear - father of mine" with no artist gives
    /// "Everclear" and "father of mine").
    pub artist: String,
    pub title: String,
}

/// The songs that have no album and enough of a title and artist to ask about.
pub fn songs_without_album(lib: &[LibTrack]) -> Vec<Song> {
    let mut out = Vec::new();
    for t in lib {
        let Some(path) = t.path.clone() else { continue };
        if t.atrac.is_some() || !t.album.trim().is_empty() || library::set_aside(&path) {
            continue;
        }
        let artist = repair_text(&t.artist).unwrap_or_else(|| t.artist.clone());
        let artist = strip_artist_junk(&artist).unwrap_or(artist);
        let mut artist = if placeholder_artist(&artist) { String::new() } else { artist.trim().to_string() };
        let title = repair_text(&t.title).unwrap_or_else(|| t.title.clone());
        let mut title = tidy_title(&title).map(|(t, _)| t).unwrap_or(title).trim().to_string();
        if artist.is_empty() {
            // "Artist - Title", from a file name.
            if let Some((a, b)) = title.split_once(" - ") {
                if a.chars().any(char::is_alphabetic) && !b.trim().is_empty() {
                    artist = a.trim().to_string();
                    title = b.trim().to_string();
                }
            }
        }
        let l = title.to_lowercase();
        if artist.is_empty() || title.is_empty() || l == "unknown" || l.starts_with("track ") || l.starts_with("untitled") {
            continue;
        }
        out.push(Song { path, old_title: t.title.clone(), old_artist: t.artist.clone(), track_no: t.track_no, secs: t.secs, artist, title });
    }
    out
}

/// How many letters must change to turn `a` into `b`.
fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut prev = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let cur = row[j + 1];
            row[j + 1] = (prev + usize::from(ca != *cb)).min(row[j] + 1).min(cur + 1);
            prev = cur;
        }
    }
    row[b.len()]
}

/// The same artist, allowing a slip of spelling in a longer name
/// ("Detinys Child", "Erythmics").
fn same_artist_loosely(ours: &str, theirs: &str) -> bool {
    let (a, b) = (artist_key(ours), artist_key(theirs));
    a == b || (a.chars().count() >= 6 && edit_distance(&a, &b) <= 2)
}

/// The same title; a title of ours that looks cut short (old tags held 30
/// letters, some file names fewer: long, or a bracket left open) may be
/// the start of theirs. (matches, exactly)
fn same_title_loosely(ours: &str, theirs: &str) -> (bool, bool) {
    let (a, b) = (artist_key(ours), artist_key(theirs));
    let exact = a == b;
    let cut_short = ours.chars().count() >= 24 || ours.matches('(').count() > ours.matches(')').count();
    (exact || (cut_short && a.chars().count() >= 12 && b.starts_with(&a)), exact)
}

/// How well a MusicBrainz title fits ours: 2 exactly, 1 as the full
/// version of a cut-short title, 0 not.
fn title_fit(ours: &str, theirs: &str) -> u8 {
    match same_title_loosely(ours, theirs) {
        (_, true) => 2,
        (true, false) => 1,
        _ => 0,
    }
}

fn mins(secs: f64) -> String {
    let s = secs.round() as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

/// The fix for one song MusicBrainz found an album for.
pub fn album_fix(s: &Song, m: &crate::lookup::AlbumMatch) -> Fix {
    let mut edits = vec![TagEdit { path: s.path.clone(), field: Field::Album, old: String::new(), new: plain_punctuation(&m.album) }];
    let artist = plain_punctuation(&m.artist);
    if s.old_artist.trim().is_empty() || artist_key(&s.old_artist) != artist_key(&artist) {
        edits.push(TagEdit { path: s.path.clone(), field: Field::Artist, old: s.old_artist.clone(), new: artist.clone() });
    }
    let title = plain_punctuation(&m.title);
    if s.old_title != title && (artist_key(&s.old_title) != artist_key(&title) || s.old_title.to_lowercase() == s.old_title) {
        edits.push(TagEdit { path: s.path.clone(), field: Field::Title, old: s.old_title.clone(), new: title.clone() });
    }
    if s.track_no == 0 && m.track > 0 {
        edits.push(TagEdit { path: s.path.clone(), field: Field::Track, old: String::new(), new: m.track.to_string() });
    }
    let (_, exact) = same_title_loosely(&s.title, &m.title);
    let length_ok = m.secs > 0.0 && (m.secs - s.secs).abs() <= 5.0;
    let mut why_not = Vec::new();
    if m.secs <= 0.0 {
        why_not.push("MusicBrainz doesn't know the song's length".to_string());
    } else if !length_ok {
        why_not.push(format!("the length differs ({} here, {} on MusicBrainz: perhaps a live or remixed version)", mins(s.secs), mins(m.secs)));
    }
    if !exact {
        why_not.push("the title here looks cut short".into());
    }
    if artist_key(&s.artist) != artist_key(&m.artist) {
        why_not.push(format!("the artist is spelled \"{}\" here", s.artist));
    }
    // A cut-short title or a slip in the artist's name is fine when the length agrees.
    let on = length_ok;
    let year = if m.year.is_empty() { String::new() } else { format!(" ({})", m.year) };
    let shown = if s.old_artist.trim().is_empty() { s.old_title.clone() } else { format!("{} - {}", s.old_artist, s.old_title) };
    Fix {
        kind: Kind::AlbumFound,
        summary: format!("{shown}  →  {}{year}{}", plain_punctuation(&m.album), if m.track > 0 { format!(", track {}", m.track) } else { String::new() }),
        detail: format!(
            "{}\nMusicBrainz: \"{title}\" by {artist} on \"{}\"{year}{}\nhttps://musicbrainz.org/release/{}{}",
            s.path.display(),
            m.album,
            if m.secs > 0.0 { format!(", {}", mins(m.secs)) } else { String::new() },
            m.release_id,
            if why_not.is_empty() { String::new() } else if on { format!("\nNote: {}.", why_not.join("; ")) } else { format!("\nNot ticked: {}.", why_not.join("; ")) }
        ),
        action: Action::Tags(edits),
        on,
    }
}

/// Each album's tracks in play order, by album (folder and name).
fn play_orders(lib: &[LibTrack]) -> HashMap<String, Vec<usize>> {
    library::group_by_album(lib)
        .into_iter()
        .flat_map(|g| g.albums.into_iter().map(move |a| (g.key.clone(), a.tracks)))
        .filter_map(|(key, tracks)| Some((format!("{}|{key}", library::album_folder(&lib[*tracks.first()?])), tracks)))
        .collect()
}

/// Titles that look like file names ("05_Missing_You", "05 - Title"): the
/// number moves to the track number. Done album by album, checking each
/// album still plays in the same order afterwards: vital for audiobooks.
fn title_fixes(lib: &[LibTrack]) -> Vec<Fix> {
    struct Found {
        i: usize,
        shown: String,
        new: String,
        number: Option<u32>,
    }
    let mut found: Vec<Found> = Vec::new();
    for (i, t) in lib.iter().enumerate() {
        if t.path.as_deref().is_none_or(library::set_aside) || t.atrac.is_some() {
            continue;
        }
        let shown = repair_text(&t.title).unwrap_or_else(|| t.title.clone());
        if let Some((new, number)) = tidy_title(&shown) {
            found.push(Found { i, shown, new, number });
        }
    }
    // A book counting from "00 - Prologue": track numbers can't be 0, so the
    // whole album counts from 1 instead and the prologue stays first.
    let mut by_album: HashMap<String, Vec<usize>> = HashMap::new();
    for (n, f) in found.iter().enumerate() {
        let t = &lib[f.i];
        by_album.entry(format!("{}|{}", library::album_folder(t), t.album.to_lowercase())).or_default().push(n);
    }
    for list in by_album.values() {
        if list.iter().any(|n| found[*n].number == Some(0) && lib[found[*n].i].track_no == 0) {
            for n in list {
                if lib[found[*n].i].track_no == 0 {
                    found[*n].number = found[*n].number.map(|x| x + 1);
                }
            }
        }
    }
    // What the library would look like, to compare the play order.
    let mut after = lib.to_vec();
    for f in &found {
        after[f.i].title = f.new.clone();
        if let (Some(n), 0) = (f.number, lib[f.i].track_no) {
            after[f.i].track_no = n;
        }
    }
    let (before_order, after_order) = (play_orders(lib), play_orders(&after));
    let mut reordered: HashSet<usize> = HashSet::new();
    for (album, tracks) in &before_order {
        if after_order.get(album) != Some(tracks) {
            reordered.extend(tracks.iter().copied());
        }
    }
    found
        .iter()
        .map(|f| {
            let t = &lib[f.i];
            let path = t.path.clone().unwrap();
            let mut edits = vec![TagEdit { path: path.clone(), field: Field::Title, old: t.title.clone(), new: f.new.clone() }];
            let mut summary = format!("{}  →  {}", f.shown, f.new);
            if let (Some(n), 0) = (f.number, t.track_no) {
                if n > 0 {
                    edits.push(TagEdit { path: path.clone(), field: Field::Track, old: String::new(), new: n.to_string() });
                    summary.push_str(&format!("   (track {n})"));
                }
            }
            let moves = reordered.contains(&f.i);
            Fix {
                kind: Kind::FileNameTitle,
                summary,
                detail: if moves {
                    format!("{}\nNot ticked: with the album's other changes this would change the order its tracks play in.", path.display())
                } else {
                    path.display().to_string()
                },
                action: Action::Tags(edits),
                on: !moves,
            }
        })
        .collect()
}

/// How good a copy is: lossless first, then the bigger file, then the
/// plainer name ("Song.mp3" over "Song 1.mp3").
fn copy_rank(t: &LibTrack) -> (u8, u64, i64) {
    let ext = t.path.as_ref().and_then(|p| p.extension()).map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let fmt = match ext.as_str() {
        "flac" | "wav" | "alac" => 3,
        "m4a" | "aac" | "ogg" | "oga" | "mp4" => 2,
        _ => 1,
    };
    let name_len = t.path.as_ref().and_then(|p| p.file_stem()).map(|s| s.len()).unwrap_or(0) as i64;
    (fmt, t.size, -name_len)
}

/// An album's name for comparing ("Back To Basics [Disc 1]" = "back to basics disc 1").
fn album_key(album: &str) -> String {
    album.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect()
}

fn duplicate_fixes(tracks: &[&LibTrack], roots: &[PathBuf]) -> Vec<Fix> {
    let mut groups: BTreeMap<(String, String), Vec<&LibTrack>> = BTreeMap::new();
    for t in tracks {
        let a = artist_key(&strip_artist_junk(&t.artist).unwrap_or_else(|| t.artist.clone()));
        let title: String = t.title.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect();
        if a.is_empty() || title.is_empty() || t.secs <= 0.0 {
            continue;
        }
        groups.entry((a, title)).or_default().push(t);
    }
    // How many of an album's tracks each folder holds: of two copies of the
    // same album's track in different folders ("Back To Basics" complete in
    // one, its intro alone in another), the one with the rest of the album
    // is kept, so the album ends up whole in one place.
    let mut in_folder: HashMap<(String, String), usize> = HashMap::new();
    for t in tracks {
        *in_folder.entry((library::album_folder(t), album_key(&t.album))).or_default() += 1;
    }
    let fullness = |t: &LibTrack| in_folder.get(&(library::album_folder(t), album_key(&t.album))).copied().unwrap_or(0);
    // Only copies within one album count: the same song on an album and on
    // a compilation or soundtrack belongs to both, and setting either aside
    // would leave a gap in an album.
    let album_of = |t: &LibTrack| {
        let k = album_key(&t.album);
        if k.is_empty() {
            format!("folder:{}", library::album_folder(t))
        } else {
            k
        }
    };
    let mut out = Vec::new();
    for (_, list) in groups {
        let mut by_album: BTreeMap<String, Vec<&LibTrack>> = BTreeMap::new();
        for t in list {
            by_album.entry(album_of(t)).or_default().push(t);
        }
        for (_, mut list) in by_album {
            if list.len() < 2 {
                continue;
            }
            // The copy with the rest of the album, then the better copy.
            list.sort_by(|a, b| fullness(b).cmp(&fullness(a)).then(copy_rank(b).cmp(&copy_rank(a))));
            let keep = list[0];
            for other in &list[1..] {
                if (other.secs - keep.secs).abs() > 3.0 {
                    continue;
                }
                let path = other.path.clone().unwrap();
                let Some(root) = root_of(&path, roots) else { continue };
                let same_folder = library::album_folder(other) == library::album_folder(keep);
                out.push(Fix {
                    kind: Kind::Duplicate,
                    summary: format!(
                        "{} - {}   ({}{})",
                        other.artist,
                        other.title,
                        path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
                        if same_folder { "" } else { ", same album in another folder" }
                    ),
                    detail: format!(
                        "To the Recycle Bin:  {}\nKeep:  {}{}",
                        path.display(),
                        keep.path.as_ref().unwrap().display(),
                        if same_folder {
                            String::new()
                        } else {
                            format!("\nThe same album is in two folders; this copy is the one away from the rest of the album ({} of its tracks are with the copy kept).", fullness(keep))
                        }
                    ),
                    action: Action::SetAside { path, root },
                    on: true,
                });
            }
        }
    }
    out
}

/// Audio files in the set-aside folder of each music folder.
fn set_aside_files(roots: &[PathBuf], cancel: &AtomicBool) -> Vec<PathBuf> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>, cancel: &AtomicBool, depth: usize) {
        if depth > 16 || cancel.load(Ordering::Relaxed) {
            return;
        }
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for e in entries.flatten() {
            let p = e.path();
            match e.file_type() {
                Ok(ft) if ft.is_dir() => walk(&p, out, cancel, depth + 1),
                _ if library::is_audio(&p) => out.push(p),
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    for root in roots {
        let dir = root.join(SET_ASIDE);
        if dir.is_dir() {
            walk(&dir, &mut out, cancel, 0);
        }
    }
    out.sort();
    out
}

/// Songs an earlier clean-up set aside although their album (still in My
/// Music) has no other copy: each goes back into the album's folder.
/// `read` gives a set-aside file's tags.
pub fn put_back_fixes(lib: &[LibTrack], files: &[PathBuf], read: &mut dyn FnMut(&Path) -> Option<LibTrack>) -> Vec<Fix> {
    let key = |t: &LibTrack| artist_key(&strip_artist_junk(&t.artist).unwrap_or_else(|| t.artist.clone()));
    let title_key = |t: &LibTrack| t.title.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect::<String>();
    // Albums in My Music: album name -> folder -> tracks.
    let mut albums: HashMap<String, BTreeMap<String, Vec<&LibTrack>>> = HashMap::new();
    for t in lib {
        if t.path.as_deref().is_none_or(library::set_aside) || album_key(&t.album).is_empty() {
            continue;
        }
        albums.entry(album_key(&t.album)).or_default().entry(library::album_folder(t)).or_default().push(t);
    }
    // Several set-aside copies of one song: only the best goes back.
    let mut copies: Vec<(PathBuf, LibTrack)> = files.iter().filter_map(|f| Some((f.clone(), read(f)?))).collect();
    copies.sort_by(|a, b| copy_rank(&b.1).cmp(&copy_rank(&a.1)));
    let mut seen: HashSet<(String, String, String)> = HashSet::new();
    copies.retain(|(_, s)| seen.insert((album_key(&s.album), key(s), title_key(s))));
    copies.sort_by(|a, b| a.0.cmp(&b.0));
    let mut out = Vec::new();
    for (file, s) in &copies {
        let Some(folders) = albums.get(&album_key(&s.album)) else { continue };
        // The album's folders: ones with this artist on them, or compilations.
        let fits = |tracks: &&Vec<&LibTrack>| {
            let artists: HashSet<String> = tracks.iter().map(|t| key(t)).collect();
            artists.contains(&key(s)) || artists.len() >= 3
        };
        let homes: Vec<&Vec<&LibTrack>> = folders.values().filter(fits).collect();
        let Some(home) = homes.iter().max_by_key(|t| t.len()) else { continue };
        let has_it = homes.iter().flat_map(|t| t.iter()).any(|t| key(t) == key(s) && title_key(t) == title_key(s) && (t.secs - s.secs).abs() <= 3.0);
        if has_it {
            continue;
        }
        // Into the folder holding this CD of the album, named like its neighbours.
        let near = home.iter().find(|t| t.disc_no == s.disc_no).unwrap_or(&home[0]);
        let Some(dir) = near.path.as_ref().and_then(|p| p.parent()) else { continue };
        let names: Vec<String> = home.iter().filter_map(|t| t.path.as_ref()?.file_name().map(|n| n.to_string_lossy().to_string())).collect();
        let numbered = !names.is_empty() && names.iter().all(|n| n.chars().take(2).all(|c| c.is_ascii_digit()) && n.contains(" - "));
        let various = home.iter().map(|t| key(t)).collect::<HashSet<_>>().len() >= 3;
        let ext = file.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_else(|| "mp3".into());
        let name = if numbered && s.track_no > 0 {
            let title = if various { format!("{} - {}", s.artist, s.title) } else { s.title.clone() };
            format!("{:02} - {}.{ext}", s.track_no, nice_name(&title))
        } else {
            file.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
        };
        let to = dir.join(name);
        let clash = home.iter().find(|t| s.track_no > 0 && t.disc_no == s.disc_no && t.track_no == s.track_no);
        out.push(Fix {
            kind: Kind::PutBack,
            summary: format!("{} - {}  →  {}   (track {})", s.artist, s.title, s.album, s.track_no),
            detail: format!(
                "From:  {}\nTo:  {}\nThe album has {} other track{} here and no copy of this song.{}",
                file.display(),
                to.display(),
                home.len(),
                plural(home.len()),
                match clash {
                    Some(t) => format!("\nNot ticked: track {} here is \"{}\", so check which belongs.", t.track_no, t.title),
                    None if various => "\nNot ticked: it's a compilation, and its copy may have been moved to the Recycle Bin on purpose. Tick it to make the compilation complete again.".into(),
                    None => String::new(),
                }
            ),
            action: Action::PutBack { from: file.clone(), to },
            on: clash.is_none() && !various,
        });
    }
    out
}

/// Files that Windows and music players leave in folders by themselves
/// (Windows Media Player's hidden album pictures, Thumbs.db, desktop.ini,
/// a Mac's ".DS_Store"): a folder with only these in it has no music left.
/// Never a music file; any other hidden or system file up to 2 MB counts too.
fn leftover(e: &std::fs::DirEntry) -> bool {
    let p = e.path();
    if library::is_music(&p) {
        return false;
    }
    if windows_leftover(&p) {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const HIDDEN: u32 = 0x2;
        const SYSTEM: u32 = 0x4;
        if let Ok(m) = e.metadata() {
            return m.file_attributes() & (HIDDEN | SYSTEM) != 0 && m.len() <= 2 << 20;
        }
    }
    false
}

/// One of the files Windows and music players leave by name.
fn windows_leftover(p: &Path) -> bool {
    let name = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    matches!(name.as_str(), "thumbs.db" | "ehthumbs.db" | "desktop.ini" | ".ds_store" | "albumartsmall.jpg")
        || name.starts_with("._")
        || (name.starts_with("albumart_{") && name.ends_with(".jpg"))
}

/// A picture: an album's cover, its back, a scan of the booklet...
fn picture(p: &Path) -> bool {
    p.extension().is_some_and(|e| matches!(e.to_string_lossy().to_lowercase().as_str(), "jpg" | "jpeg" | "png" | "gif" | "bmp" | "webp"))
}

/// A picture named like an album's cover ("cover.jpg", "Folder.jpg",
/// "front.png", Windows Media Player's "AlbumArt_{...}.jpg").
fn cover_named(p: &Path) -> bool {
    let n = p.file_stem().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
    picture(p) && ["cover", "folder", "front", "back", "albumart", "album", "art", "inlay", "cd"].iter().any(|k| n.starts_with(k))
}

/// Folders under `root` with no music or other files in them at any depth:
/// only folders, or only pictures and leftovers (see `leftover`) - e.g. a
/// CD's folder whose music was sorted away, with its cover left behind.
/// Each fix removes one such tree; the pictures and leftovers are moved
/// into the set-aside folder first, so undo can put them back. Slow on
/// network drives: reports how many folders were checked and stops when
/// `cancel` is set.
#[cfg(test)]
fn empty_folder_fixes(root: &Path, cancel: &AtomicBool, progress: &mut dyn FnMut(usize)) -> Vec<Fix> {
    folder_walk(root, cancel, progress, true).0
}

/// One walk through `root`: the empty-folder fixes (if `empties`), and the
/// WMA files found on the way.
pub fn folder_walk(root: &Path, cancel: &AtomicBool, progress: &mut dyn FnMut(usize), empties: bool) -> (Vec<Fix>, Vec<PathBuf>) {
    struct Walk<'a> {
        root: &'a Path,
        cancel: &'a AtomicBool,
        seen: usize,
        progress: &'a mut dyn FnMut(usize),
        out: Vec<Fix>,
        empties: bool,
        wma: Vec<PathBuf>,
    }
    /// The folders in an empty tree (deepest first, the top one last) and the leftovers in it.
    type Tree = (Vec<PathBuf>, Vec<PathBuf>);
    /// None if `dir` holds something, else its tree.
    fn visit(w: &mut Walk, dir: &Path, depth: usize, top: bool) -> Option<Tree> {
        if w.cancel.load(Ordering::Relaxed) || depth > 24 {
            return None;
        }
        w.seen += 1;
        if w.seen % 20 == 0 {
            (w.progress)(w.seen);
        }
        let entries = std::fs::read_dir(dir).ok()?;
        let mut has_files = false;
        let mut subdirs = Vec::new();
        let mut leftovers = Vec::new();
        for e in entries.flatten() {
            match e.file_type() {
                Ok(ft) if ft.is_dir() => subdirs.push(e.path()),
                _ if leftover(&e) || picture(&e.path()) => leftovers.push(e.path()),
                _ => {
                    if crate::asf::is_wma(&e.path()) {
                        w.wma.push(e.path());
                    }
                    has_files = true
                }
            }
        }
        subdirs.sort();
        leftovers.sort();
        let mut empties: Vec<(PathBuf, Tree)> = Vec::new();
        for d in subdirs {
            if d.file_name().is_some_and(|n| n == SET_ASIDE) {
                has_files = true;
                continue;
            }
            match visit(w, &d, depth + 1, false) {
                Some(tree) => empties.push((d, tree)),
                None => has_files = true,
            }
        }
        if !has_files && !top {
            let mut folders = Vec::new();
            for (_, (f, l)) in empties {
                folders.extend(f);
                leftovers.extend(l);
            }
            folders.push(dir.to_path_buf());
            return Some((folders, leftovers));
        }
        // This folder stays: each empty tree in it is one fix.
        for (d, (folders, leftovers)) in empties {
            if !w.empties {
                break;
            }
            let inside = folders.len() - 1;
            let mut summary = d.display().to_string();
            if inside > 0 {
                summary += &format!("   (and {inside} empty folder{} inside)", plural(inside));
            }
            // Pictures you can see (a hidden Folder.jpg counts as Windows'.)
            let shown: Vec<&PathBuf> = leftovers.iter().filter(|p| picture(p) && !hidden(p) && !windows_leftover(p)).collect();
            let odd = shown.iter().filter(|p| !cover_named(p)).count();
            if !shown.is_empty() {
                let name = shown[0].file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                summary += &if shown.len() == 1 { format!("   (no music: only {name} left in it)") } else { format!("   (no music: only {} pictures left in it)", shown.len()) };
            } else if !leftovers.is_empty() {
                summary += &format!("   (no music: only {} hidden file{} Windows left behind)", leftovers.len(), plural(leftovers.len()));
            }
            let mut detail = folders.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join("\n");
            if !leftovers.is_empty() {
                detail += if shown.is_empty() { "\n\nHidden files in it, moved into the Recycle Bin (not deleted):\n" } else { "\n\nPictures and files in it, moved into the Recycle Bin (not deleted):\n" };
                detail += &leftovers.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join("\n");
            }
            // A few covers left behind: ticked. Other pictures may be kept there on purpose.
            let on = odd == 0 || shown.len() <= 2;
            if !on {
                detail += &format!("\n\nNot ticked: {odd} of its pictures don't look like album covers, so check them first.");
            }
            let action = if leftovers.is_empty() {
                Action::RemoveFolders(folders)
            } else {
                Action::ClearFolders { root: w.root.to_path_buf(), leftovers, folders }
            };
            w.out.push(Fix { kind: Kind::EmptyFolder, summary, detail, action, on });
        }
        None
    }
    let mut w = Walk { root, cancel, seen: 0, progress, out: Vec::new(), empties, wma: Vec::new() };
    visit(&mut w, root, 0, true);
    w.wma.sort();
    (w.out, w.wma)
}

/// A file Explorer doesn't show.
fn hidden(p: &Path) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if let Ok(m) = std::fs::metadata(p) {
            return m.file_attributes() & 0x2 != 0;
        }
    }
    let _ = p;
    false
}

/// `album_artist` counting each song once: (artist, title, disc, track).
/// Files that a tagging program wrongly gave one song's tags (ten files
/// all "1-06 Sophie Ellis-Bextor - Music Gets the Best of Me") count as
/// one vote, so they can't pull a compilation into that artist's folder.
pub(crate) fn songs_artist<'a>(songs: impl IntoIterator<Item = (&'a str, &'a str, u32, u32)>) -> (String, bool) {
    let mut seen = HashSet::new();
    let artists: Vec<&str> = songs.into_iter().filter(|(a, t, d, n)| seen.insert((a.to_lowercase(), t.to_lowercase(), *d, *n))).map(|(a, ..)| a).collect();
    album_artist(&artists)
}

/// The folder compilations (albums by several artists) are sorted into.
pub const COMPILATION_FOLDER: &str = "Compilation Albums";

/// The artist folder for an album: the one artist (ignoring "feat." guests)
/// on at least 3/4 of its tracks, else the compilations' folder (true).
fn album_artist(artists: &[&str]) -> (String, bool) {
    let main = |a: &str| {
        // "Calvin Harris and Nicky Romero;Calvin Harris": several artists in
        // one tag; the first is the credit.
        let a = a.split(';').map(str::trim).find(|s| !s.is_empty()).unwrap_or(a);
        let l = a.to_lowercase();
        let cut = [" feat. ", " feat ", " ft. ", " ft ", " featuring ", " with ", " vs. ", " vs "].iter().filter_map(|p| l.find(p)).min();
        // Not inside brackets: "(Busta Rhymes feat Mariah Carey)" stays whole.
        let cut = cut.and_then(|i| a.get(..i)).filter(|s| s.matches('(').count() <= s.matches(')').count());
        cut.unwrap_or(a).trim().to_string()
    };
    let mut counts: HashMap<String, (String, usize)> = HashMap::new();
    for a in artists {
        let m = main(a);
        let e = counts.entry(artist_key(&m)).or_insert((m, 0));
        e.1 += 1;
    }
    match counts.into_values().max_by_key(|(_, n)| *n) {
        Some((name, n)) if n * 4 >= artists.len() * 3 && !placeholder_artist(&name) => (name, false),
        _ => (COMPILATION_FOLDER.to_string(), true),
    }
}

/// Where a track goes when its album is sorted into `root`.
#[cfg(test)]
pub fn reorganised_path(root: &Path, album_artist: &str, various: bool, t: &AlbumTrack) -> PathBuf {
    let number = match (t.multi_disc, t.disc, t.track) {
        (_, _, 0) => String::new(),
        (true, d, n) if d > 0 => format!("{d}-{n:02} - "),
        (_, _, n) => format!("{n:02} - "),
    };
    path_with_number(root, album_artist, various, t, None, &number)
}

/// Where each of an album's tracks (given in play order) goes. The names
/// must list in play order too, as players that go by file name (and
/// Explorer) would play them: "1-01" style numbers, padded to the album's
/// longest; if that still wouldn't list in order (e.g. a book's parts
/// sharing a chapter number, "Part 10" before "Part 2"), the files are
/// numbered by their place in the album instead: 001, 002...
pub fn album_paths(root: &Path, album_artist: &str, various: bool, tracks: &[AlbumTrack]) -> Vec<PathBuf> {
    album_paths_how(root, album_artist, various, tracks).0
}

/// `album_paths`, and whether the files had to be numbered by place.
fn album_paths_how(root: &Path, album_artist: &str, various: bool, tracks: &[AlbumTrack]) -> (Vec<PathBuf>, bool) {
    let width = tracks.iter().map(|t| t.track).max().unwrap_or(0).to_string().len().max(2);
    let multi = tracks.iter().any(|t| t.multi_disc);
    let dw = tracks.iter().map(|t| t.disc).max().unwrap_or(0).to_string().len();
    // An album of several CDs: a folder for each ("CD 1", "CD 2"...).
    let cds = cd_folders(tracks);
    let cd = |t: &AlbumTrack| cds.then(|| format!("CD {:0dw$}", t.disc.max(1)));
    let paths: Vec<PathBuf> = tracks
        .iter()
        .map(|t| {
            let number = match (multi && !cds, t.disc, t.track) {
                (_, _, 0) => String::new(),
                (true, d, n) => format!("{d:0dw$}-{n:0width$} - "),
                (false, _, n) => format!("{n:0width$} - "),
            };
            path_with_number(root, album_artist, various, t, cd(t).as_deref(), &number)
        })
        .collect();
    // Numbered by place: in a folder per CD, each CD starts at 01.
    let width = tracks.len().to_string().len().max(2);
    let mut count: HashMap<Option<String>, usize> = HashMap::new();
    let by_place: Vec<PathBuf> = tracks
        .iter()
        .map(|t| {
            let n = count.entry(cd(t)).or_default();
            *n += 1;
            path_with_number(root, album_artist, various, t, cd(t).as_deref(), &format!("{:0width$} - ", *n))
        })
        .collect();
    // An album already numbered by place stays as it is.
    let in_place = |list: &[PathBuf]| list.iter().zip(tracks).all(|(to, t)| same_path(&t.path, to));
    let already = in_place(&by_place) && !in_place(&paths);
    if lists_in_order(tracks, &paths) && !already {
        return (paths, false);
    }
    (by_place, true)
}

/// An album of more than one CD whose tracks each have a place on one:
/// its tracks go in a folder per CD ("CD 1", "CD 2"...), and their CD
/// number tags say which. (Tracks with no CD number count as CD 1; a book
/// whose prologue has no number and chapters are on "CD 1" is one CD.)
/// (A book ripped as one file per CD stays in one folder: a folder per
/// file would only make it harder to find.)
fn cd_folders(tracks: &[AlbumTrack]) -> bool {
    let discs: HashSet<u32> = tracks.iter().map(|t| t.disc.max(1)).collect();
    discs.len() > 1 && tracks.len() > discs.len() && fits_one_album(tracks, true)
}

/// The CD number a track's tag should have once its album is sorted: in an
/// album of several CDs, its CD (no number: CD 1); else what it was given.
fn wanted_disc(t: &AlbumTrack, cds: bool) -> u32 {
    if cds {
        t.disc.max(1)
    } else {
        t.disc
    }
}

/// No two different songs share a CD and track number (`as_cd`: no CD
/// number counts as CD 1). Copies of one song ("On Broadway", "On Broadway
/// (version 2)") may: they're copies, not a clash between two albums.
fn fits_one_album(tracks: &[AlbumTrack], as_cd: bool) -> bool {
    let mut seen: HashMap<(u32, u32), String> = HashMap::new();
    tracks.iter().filter(|t| t.track > 0).all(|t| {
        let s = song_key(t);
        seen.entry((if as_cd { t.disc.max(1) } else { t.disc }, t.track)).or_insert_with(|| s.clone()) == &s
    })
}

/// Who sings it and what it's called, the same for every copy of a song
/// ("Cry (Oliver Lieb remix)" and "Cry (Oliver Lieb remix) (version 2)").
fn song_key(t: &AlbumTrack) -> String {
    let title = t.title.to_lowercase();
    let title = match title.rfind(" (version ") {
        Some(i) if title.ends_with(')') => title[..i].to_string(),
        _ => title,
    };
    format!("{}|{}", artist_key(&t.artist), title.chars().filter(|c| c.is_alphanumeric()).collect::<String>())
}

/// Mark the tracks as on several CDs, or not.
fn set_multi_disc(tracks: &mut [AlbumTrack]) {
    let multi = tracks.first().is_some_and(|f| tracks.iter().any(|t| t.disc != f.disc));
    for t in tracks {
        t.multi_disc = multi;
    }
}

/// Tracks whose numbers clash because their CD number is missing: CD
/// numbers from their folders' names ("The Sixties Album (CD2)", "CD 2",
/// "Disc 2"), if that makes them fit together. True if it did.
fn discs_from_folders(tracks: &mut [AlbumTrack]) -> bool {
    let guess: Vec<Option<u32>> = tracks.iter().map(|t| if t.disc == 0 { albums::folder_disc(&t.path) } else { None }).collect();
    if guess.iter().all(Option::is_none) {
        return false;
    }
    let mut trial = tracks.to_vec();
    for (t, g) in trial.iter_mut().zip(&guess) {
        if let Some(d) = g {
            t.disc = *d;
        }
    }
    if !fits_one_album(&trial, false) {
        return false;
    }
    let multi = trial.iter().any(|t| t.disc.max(1) != trial[0].disc.max(1));
    for t in &mut trial {
        t.multi_disc = multi;
    }
    tracks.clone_from_slice(&trial);
    true
}

/// Whether sorting the files by name (as simply as any player would:
/// letter by letter, ignoring case, CD folder first) gives the play order.
/// Copies of the same track may come in either order.
fn lists_in_order(tracks: &[AlbumTrack], paths: &[PathBuf]) -> bool {
    // Copies of one song ("Cry", "Cry (version 2)") may list either way round.
    let same = |a: &AlbumTrack, b: &AlbumTrack| a.disc == b.disc && a.track == b.track && song_key(a) == song_key(b);
    let rank: Vec<usize> = (0..tracks.len()).map(|i| (0..=i).find(|j| same(&tracks[*j], &tracks[i])).unwrap_or(i)).collect();
    let name = |i: usize| paths[i].to_string_lossy().to_lowercase();
    let mut idx: Vec<usize> = (0..tracks.len()).collect();
    idx.sort_by_key(|i| name(*i));
    idx.windows(2).all(|w| rank[w[0]] <= rank[w[1]] && (name(w[0]) != name(w[1]) || rank[w[0]] == rank[w[1]]))
}

fn path_with_number(root: &Path, album_artist: &str, various: bool, t: &AlbumTrack, cd: Option<&str>, number: &str) -> PathBuf {
    let ext = t.path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_else(|| "mp3".into());
    let name = if various { format!("{number}{} - {}", t.artist, t.title) } else { format!("{number}{}", t.title) };
    let or_unknown = |s: String| if s.is_empty() { "Unknown".to_string() } else { s };
    let mut dir = root.join(or_unknown(nice_name(album_artist))).join(or_unknown(nice_name(&t.album)));
    if let Some(cd) = cd {
        dir.push(cd);
    }
    dir.join(format!("{}.{ext}", or_unknown(nice_name(&name))))
}

fn same_path(a: &Path, b: &Path) -> bool {
    a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy())
}

/// One fix per album whose files aren't already in Artist\Album.
pub fn reorganise_fixes(lib: &[LibTrack], roots: &[PathBuf]) -> Vec<Fix> {
    struct Plan {
        root: PathBuf,
        artist: String,
        various: bool,
        list: Vec<AlbumTrack>,
        from: String,
        /// One CD of a set: "(CD2)" in its name or folder, or CD numbers above 1.
        marked: bool,
    }
    // Songs with no album in an album's folder go with it (the "One album
    // shown as several" fix gives them its name).
    let mut filled: Vec<LibTrack>;
    let lib = {
        let found = albums::albums_from_folder_mates(lib);
        if found.is_empty() {
            lib
        } else {
            filled = lib.to_vec();
            for (i, album) in found {
                filled[i].album = album;
            }
            &filled[..]
        }
    };
    let mut plans: Vec<Plan> = Vec::new();
    for group in library::group_by_album(lib) {
        for album in &group.albums {
            let tracks: Vec<&LibTrack> = album.tracks.iter().map(|i| &lib[*i]).filter(|t| t.path.is_some() && t.atrac.is_none()).collect();
            let Some(first) = tracks.first() else { continue };
            if first.album.trim().is_empty() {
                continue; // "Unknown album": nothing sensible to call the folder.
            }
            let Some(root) = root_of(first.path.as_ref().unwrap(), roots) else { continue };
            // An album must be in one music folder, and outside the set-aside folder.
            if !tracks.iter().all(|t| root_of(t.path.as_ref().unwrap(), roots).as_ref() == Some(&root))
                || tracks.iter().any(|t| t.path.as_ref().unwrap().components().any(|c| c.as_os_str() == SET_ASIDE))
            {
                continue;
            }
            let (artist, various) = songs_artist(tracks.iter().map(|t| (t.artist.as_str(), t.title.as_str(), t.disc_no, t.track_no)));
            // Tagged as a compilation (the flag, or "Various Artists" as the
            // album artist on most of it), as My Music shows it.
            let marked = tracks.iter().filter(|t| t.compilation || is_various_artist(&t.album_artist)).count();
            let (artist, various) = if marked > 0 && marked * 2 >= tracks.len() { (COMPILATION_FOLDER.to_string(), true) } else { (artist, various) };
            // "The Sixties Album (CD2)": the album is "The Sixties Album",
            // and its tracks are on CD 2.
            let (name, name_disc) = match library::split_disc(&first.album) {
                Some((a, d)) => (a, Some(d)),
                None => (first.album.trim().to_string(), None),
            };
            let mut list: Vec<AlbumTrack> = tracks
                .iter()
                .map(|t| AlbumTrack {
                    path: t.path.clone().unwrap(),
                    artist: t.artist.clone(),
                    title: t.title.clone(),
                    album: name.clone(),
                    disc: name_disc.unwrap_or(t.disc_no),
                    track: t.track_no,
                    multi_disc: false,
                    disc_was: t.disc_no,
                })
                .collect();
            // One album in "CD1" / "CD2" folders with no CD numbers in its tags.
            if !fits_one_album(&list, false) {
                discs_from_folders(&mut list);
            }
            let marked = name_disc.is_some() || list.iter().any(|t| t.disc > 1 || albums::folder_disc(&t.path).is_some());
            set_multi_disc(&mut list);
            let from = library::album_folder(first);
            plans.push(Plan { root, artist, various, list, from, marked });
        }
    }
    // Albums that would land in the same folder (the CDs of a set in
    // folders of their own, a track saved elsewhere, or two albums of one
    // name): put together as long as their CD and track numbers fit, so
    // no two books or CDs get mixed up.
    let dest = |p: &Plan| path_key(&album_paths(&p.root, &p.artist, p.various, &p.list[..1])[0].parent().map(|d| d.to_path_buf()).unwrap_or_default());
    let mut by_dest: BTreeMap<String, Vec<Plan>> = BTreeMap::new();
    for p in plans {
        by_dest.entry(dest(&p)).or_default().push(p);
    }
    let in_place = |p: &Plan| album_paths(&p.root, &p.artist, p.various, &p.list).iter().zip(&p.list).all(|(to, t)| same_path(&t.path, to));
    let mut out = Vec::new();
    for (_, mut group) in by_dest {
        // The CDs of a set first (so they end up together), then albums
        // already in place (they keep the plain name).
        let placed: Vec<bool> = group.iter().map(&in_place).collect();
        let mut order: Vec<usize> = (0..group.len()).collect();
        order.sort_by_key(|i| (!group[*i].marked, !placed[*i], group[*i].from.clone()));
        let mut slots: Vec<Option<Plan>> = group.drain(..).map(Some).collect();
        // Each album takes in those that fit with it.
        let mut albums_here: Vec<(Plan, bool)> = Vec::new();
        for i in order {
            let p = slots[i].take().unwrap();
            let mut home = None;
            for (k, (a, _)) in albums_here.iter().enumerate() {
                let mut trial: Vec<AlbumTrack> = a.list.iter().chain(&p.list).cloned().collect();
                if fits_one_album(&trial, false) || discs_from_folders(&mut trial) {
                    home = Some((k, trial));
                    break;
                }
            }
            match home {
                Some((k, trial)) => {
                    let (a, a_placed) = &mut albums_here[k];
                    a.list = trial;
                    a.various |= p.various;
                    *a_placed |= placed[i];
                }
                None => albums_here.push((p, placed[i])),
            }
        }
        // A set of several CDs gets the plain name (it's what the folder
        // is for), else the one already in place keeps it.
        albums_here.sort_by_key(|(a, placed)| (!cd_folders(&a.list), !*placed, std::cmp::Reverse(a.list.len())));
        let mut plans: Vec<Plan> = albums_here.into_iter().map(|(p, _)| p).collect();
        for p in plans.iter_mut() {
            p.list.sort_by(|a, b| (a.disc, if a.track == 0 { u32::MAX } else { a.track }).cmp(&(b.disc, if b.track == 0 { u32::MAX } else { b.track })).then_with(|| library::natural_cmp(&a.title, &b.title)));
            set_multi_disc(&mut p.list);
        }
        for (n, p) in plans.iter_mut().enumerate().skip(1) {
            // A different album of the same name by the same artist: its own
            // folder, "Album (2)". (Never the old folder's name: that could
            // grow a bracket every time.)
            let name = format!("{} ({})", p.list[0].album, n + 1);
            for t in &mut p.list {
                t.album = name.clone();
            }
        }
        for p in plans {
            let (targets, by_place) = album_paths_how(&p.root, &p.artist, p.various, &p.list);
            let cds = cd_folders(&p.list);
            if p.list.iter().zip(&targets).all(|(t, to)| same_path(&t.path, to)) && p.list.iter().all(|t| wanted_disc(t, cds) == t.disc_was) {
                continue;
            }
            let mut from_dirs: Vec<String> = p.list.iter().filter_map(|t| t.path.parent().map(|d| d.display().to_string())).collect();
            from_dirs.sort();
            from_dirs.dedup();
            let to_dir = targets[0].parent().map(|d| if cds { d.parent().unwrap_or(d) } else { d }).map(|d| d.to_path_buf()).unwrap_or_default();
            let n_cds = p.list.iter().map(|t| t.disc.max(1)).collect::<HashSet<_>>().len();
            out.push(Fix {
                kind: Kind::Reorganise,
                summary: format!(
                    "{} ({} track{}{})  →  {}",
                    p.list[0].album,
                    p.list.len(),
                    plural(p.list.len()),
                    if cds { format!(", {n_cds} CDs") } else { String::new() },
                    to_dir.strip_prefix(&p.root).unwrap_or(&to_dir).display()
                ),
                detail: format!(
                    "From: {}\nTo: {}{}{}{}",
                    from_dirs.join(", "),
                    to_dir.display(),
                    if cds { "\nSeveral CDs: a folder for each inside the album's folder (\"CD 1\", \"CD 2\"...), and each track's CD number tag says which CD it's on." } else { "" },
                    if p.various { "\nSeveral artists, so it goes in the Compilation Albums folder, with each artist in the file name." } else { "" },
                    if by_place { "\nThe files are numbered by their place in the album (01, 02…) so they list in the order they play." } else { "" }
                ),
                action: Action::Reorganise { root: p.root, tracks: p.list, various: p.various },
                on: false,
            });
        }
    }
    out
}

/// Scan in the background: tags (quick, from the saved library), with
/// MusicBrainz spellings if wanted, then empty folders and the reorganise plan.
// ---------------------------------------------------------------- covers

/// An album title for matching: without extras in brackets at the end
/// ("(Disc 2)", "[Bonus Track]", "(Deluxe Edition)"), letters and digits only.
fn album_base(s: &str) -> String {
    let mut t = s.trim().to_string();
    loop {
        let trimmed = t.trim_end();
        let open = match trimmed.chars().last() {
            Some(')') => '(',
            Some(']') => '[',
            _ => break,
        };
        match trimmed.rfind(open) {
            Some(i) if i > 0 => t = trimmed[..i].to_string(),
            _ => break,
        }
    }
    t.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect()
}

/// An album with no cover, to look up.
#[derive(Clone, Debug, PartialEq)]
pub struct CoverWant {
    pub album: String,
    /// Its artist, or "Various Artists" for a compilation (as MusicBrainz credits it).
    pub artist: String,
    pub various: bool,
    /// One of its tracks (the cover goes in this track's folder).
    pub track: PathBuf,
}

/// Albums that have no cover (`has_cover` looks at a track's folder and
/// tags). Only albums with a name that have their folder to themselves, so
/// a cover.jpg can't end up showing for another album.
pub fn albums_needing_covers(lib: &[LibTrack], has_cover: &mut dyn FnMut(&Path) -> bool) -> Vec<CoverWant> {
    let tracks: Vec<LibTrack> = lib.iter().filter(|t| t.path.as_deref().is_some_and(|p| !set_aside(p))).cloned().collect();
    let mut in_folder: HashMap<String, HashSet<String>> = HashMap::new();
    for t in &tracks {
        in_folder.entry(library::album_folder(t)).or_default().insert(album_key(&t.album));
    }
    let mut out = Vec::new();
    for g in library::group_by_album(&tracks) {
        let Some(a) = g.albums.first() else { continue };
        let Some(first) = a.tracks.first().map(|i| &tracks[*i]) else { continue };
        let Some(path) = first.path.clone() else { continue };
        if album_base(&g.name).is_empty() || g.name.trim().eq_ignore_ascii_case("unknown album") || placeholder_artist(&g.name) {
            continue;
        }
        if in_folder.get(&library::album_folder(first)).is_some_and(|s| s.len() > 1) {
            continue;
        }
        if has_cover(&path) {
            continue;
        }
        // MusicBrainz credits a compilation to "Various Artists".
        let various = a.name == library::COMPILATION;
        let artist = if various { "Various Artists".to_string() } else { a.name.clone() };
        out.push(CoverWant { album: g.name.clone(), artist, various, track: path });
    }
    out
}

/// The suggestion to give `w` the cover of MusicBrainz's album `m`.
pub fn cover_fix(w: &CoverWant, m: &crate::lookup::CoverMatch) -> Fix {
    let folder = w.track.parent().map(|d| d.display().to_string()).unwrap_or_default();
    let year = if m.year.is_empty() { String::new() } else { format!(" ({})", m.year) };
    Fix {
        kind: Kind::Cover,
        summary: format!("Cover for \"{}\" by {}", w.album, w.artist),
        detail: format!(
            "MusicBrainz has \"{}\" by {}{year}. Its front cover from the Cover Art Archive is saved as cover.jpg in {folder}.",
            m.title, m.artist
        ),
        action: Action::SaveCover { track: w.track.clone(), group_id: m.group_id.clone() },
        on: true,
    }
}

/// Save a cover (from `fetch`) in the folder of `track` (for a "Disc 2"
/// folder, the folder above), unless it has one by now.
fn save_cover(track: &Path, fetch: &dyn Fn() -> Result<Vec<u8>, String>, log: &mut Log) -> Result<(), String> {
    if set_aside(track) {
        return Ok(());
    }
    let Some(mut dir) = track.parent().map(Path::to_path_buf) else { return Err("The album has no folder".into()) };
    if !dir.is_dir() {
        return Err("The album's folder isn't there any more (moved outside Disc Harbor; press Scan to refresh the list)".into());
    }
    if crate::covers::cover_source(track).is_some() {
        return Ok(()); // It has one now.
    }
    if crate::covers::disc_folder(&dir) {
        if let Some(up) = dir.parent() {
            dir = up.to_path_buf();
        }
    }
    let bytes = fetch()?;
    let name = if bytes.starts_with(&[0x89, b'P']) { "cover.png" } else { "cover.jpg" };
    let path = unique(&dir.join(name));
    let tmp = path.with_extension("dh-tmp");
    std::fs::write(&tmp, &bytes).and_then(|_| std::fs::rename(&tmp, &path)).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("The cover couldn't be saved in {} ({e})", dir.display())
    })?;
    log.push(Step::AddedFile { path });
    Ok(())
}

pub fn scan(lib: Vec<LibTrack>, roots: Vec<PathBuf>, opts: Options, cancel: Arc<AtomicBool>, tx: Sender<CleanEv>, ctx: eframe::egui::Context) {
    std::thread::spawn(move || {
        let send = |ev: CleanEv| {
            let _ = tx.send(ev);
            ctx.request_repaint();
        };
        // One walk through the music folders: empty folders, and WMA files
        // (My Music can't play them, so the saved library hasn't got them,
        // but they're sorted and tagged like the rest).
        let mut lib = lib;
        let mut empty_fixes = Vec::new();
        if opts.empty_folders || opts.reorganise {
            let mut wma = Vec::new();
            for (i, root) in roots.iter().enumerate() {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                let what = if opts.empty_folders { "empty folders and WMA music" } else { "WMA music" };
                let label = format!("Looking for {what} in {} (slow on a network drive)", root.display());
                let at = 0.02 + 0.08 * (i as f32 / roots.len().max(1) as f32);
                send(CleanEv::Progress(label.clone(), at));
                let mut report = |n: usize| send(CleanEv::Progress(format!("{label}: {n} folders checked"), at));
                let (f, w) = folder_walk(root, &cancel, &mut report, opts.empty_folders);
                empty_fixes.extend(f);
                wma.extend(w);
            }
            let total = wma.len();
            for (i, p) in wma.iter().enumerate() {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                if i % 10 == 0 {
                    send(CleanEv::Progress(format!("Reading the tags of WMA music: {} of {total}", i + 1), 0.1));
                }
                lib.extend(library::load_wma(p));
            }
        }
        send(CleanEv::Progress("Checking tags".into(), 0.12));
        let mut asked = 0usize;
        let mut choose = |counts: &[(String, usize)]| -> String {
            let most = counts[0].0.clone();
            if !opts.musicbrainz || cancel.load(Ordering::Relaxed) {
                return most;
            }
            asked += 1;
            send(CleanEv::Progress(format!("Checking artist spellings on MusicBrainz, about one a second ({asked}: {most})"), 0.2));
            let key = artist_key(&most);
            let same = |n: &str| artist_key(n) == key;
            let waiting = |m: String| send(CleanEv::Progress(m, 0.2));
            match crate::lookup::artist_spelling(&most, &same, &waiting) {
                Ok(Some(official)) => plain_punctuation(&official),
                _ => most,
            }
        };
        let mut fixes = tag_fixes(&lib, &roots, &mut choose);

        // Songs set aside that their album needs back.
        send(CleanEv::Progress("Checking the Recycle Bin".into(), 0.22));
        let files = set_aside_files(&roots, &cancel);
        if !files.is_empty() && !cancel.load(Ordering::Relaxed) {
            // Tags from the saved library where it still has them, else read
            // from the file (slow on a network drive, so with progress).
            let known: HashMap<&Path, &LibTrack> = lib.iter().filter_map(|t| Some((t.path.as_deref()?, t))).collect();
            let saved = library::load_cache_all();
            let saved: HashMap<&Path, &LibTrack> = saved.iter().filter_map(|t| Some((t.path.as_deref()?, t))).collect();
            let total = files.len();
            let mut n = 0;
            let mut read = |p: &Path| {
                n += 1;
                if cancel.load(Ordering::Relaxed) {
                    return None;
                }
                if let Some(t) = known.get(p).or(saved.get(p)) {
                    return Some((*t).clone());
                }
                if n % 10 == 0 {
                    send(CleanEv::Progress(format!("Checking the Recycle Bin: {n} of {total}"), 0.22));
                }
                library::load_file(p)
            };
            fixes.extend(put_back_fixes(&lib, &files, &mut read));
        }

        if opts.find_albums {
            let songs = songs_without_album(&lib);
            let mut found = 0;
            let mut failures = 0;
            for (i, s) in songs.iter().enumerate() {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                let at = 0.25 + 0.25 * (i as f32 / songs.len().max(1) as f32);
                send(CleanEv::Progress(format!("Finding albums on MusicBrainz, about one a second ({} of {}: {} - {}; {found} found)", i + 1, songs.len(), s.artist, s.title), at));
                let waiting = |m: String| send(CleanEv::Progress(m, at));
                let fit = |t: &str| title_fit(&s.title, t);
                let same_artist = |a: &str| same_artist_loosely(&s.artist, a);
                match crate::lookup::album_for_song(&s.title, &s.artist, s.secs, &fit, &same_artist, &waiting) {
                    Ok(Some(m)) => {
                        failures = 0;
                        found += 1;
                        fixes.push(album_fix(s, &m));
                    }
                    Ok(None) => failures = 0,
                    // Offline or refused three times running: the rest would
                    // fail the same way.
                    Err(e) => {
                        failures += 1;
                        if failures >= 3 {
                            send(CleanEv::Progress(format!("Stopped finding albums: {e}"), at));
                            break;
                        }
                    }
                }
            }
        }

        // Album covers MusicBrainz was too busy for: tried again slowly in
        // the background once the scan has reported.
        let mut covers_later: Vec<CoverWant> = Vec::new();
        let mut cover_note = String::new();
        if opts.covers && !cancel.load(Ordering::Relaxed) {
            use cover_memory::{find_covers, lookup_cover, Seen};
            let mut memory = CoverMemory::load();
            let now = library::now_secs();
            // Which albums have no cover (one look per album: slow on a
            // network drive), except folders known to have one.
            let total = library::group_by_album(&lib).len();
            let (mut n, mut known) = (0, 0);
            let mut has_cover = |p: &Path| {
                n += 1;
                if cancel.load(Ordering::Relaxed) {
                    return true;
                }
                if memory.has_cover(p, now) {
                    known += 1;
                    return true;
                }
                if n % 10 == 0 {
                    send(CleanEv::Progress(format!("Checking which albums have a cover: {n} of about {total} ({known} known from before)"), 0.5));
                }
                let yes = crate::covers::cover_source(p).is_some();
                if yes {
                    memory.saw_cover(p, now);
                }
                yes
            };
            let wants = albums_needing_covers(&lib, &mut has_cover);
            // What earlier clean-ups found needs no asking again.
            let (mut remembered, mut not_there) = (0, 0);
            let mut ask = Vec::new();
            for w in wants {
                match memory.seen(&w, now) {
                    Some(Seen::Found { .. }) => {
                        if let Some(m) = memory.seen(&w, now).and_then(|s| s.as_match()) {
                            remembered += 1;
                            fixes.push(cover_fix(&w, &m));
                        }
                    }
                    Some(Seen::NotFound) => not_there += 1,
                    None => ask.push(w),
                }
            }
            // Ask, about one a second; the busy ones wait for a slower try.
            crate::lookup::set_patience(std::time::Duration::ZERO, 2);
            let n_ask = ask.len();
            let progress = |i: usize, w: &CoverWant, f: usize| {
                let at = 0.5 + 0.1 * (i as f32 / n_ask.max(1) as f32);
                send(CleanEv::Progress(format!("Finding album covers, about one a second ({} of {n_ask}: {} - {}; {f} found)", i + 1, w.artist, w.album), at));
            };
            let lookup = |w: &CoverWant| lookup_cover(w, &|m| send(CleanEv::Progress(m, 0.55)));
            let mut found_fixes = Vec::new();
            let first = find_covers(&ask, &mut memory, &cancel, &lookup, &progress, &mut |f| found_fixes.push(f));
            let (mut found, mut missing, mut later, mut offline) = (first.found, first.not_found, first.later, first.offline);
            if !later.is_empty() && !offline && !cancel.load(Ordering::Relaxed) {
                // Once more, slowly, for those MusicBrainz was busy for.
                crate::lookup::set_patience(std::time::Duration::from_secs(3), 2);
                let n_later = later.len();
                let progress = |i: usize, w: &CoverWant, f: usize| {
                    send(CleanEv::Progress(format!("MusicBrainz was busy for {n_later} album{}; asking again more slowly ({} of {n_later}: {} - {}; {f} found)", plural(n_later), i + 1, w.artist, w.album), 0.6))
                };
                let again = find_covers(&later, &mut memory, &cancel, &lookup, &progress, &mut |f| found_fixes.push(f));
                found += again.found;
                missing += again.not_found;
                later = again.later;
                offline = again.offline;
            }
            crate::lookup::set_patience(std::time::Duration::ZERO, 5);
            memory.save();
            fixes.extend(found_fixes);
            let mut parts = vec![format!("{} new", found)];
            if remembered > 0 {
                parts.push(format!("{remembered} found before"));
            }
            if missing + not_there > 0 {
                parts.push(format!("{} not on MusicBrainz", missing + not_there));
            }
            if known > 0 {
                parts.push(format!("{known} albums known to have one weren't looked at again"));
            }
            cover_note = format!(" Covers: {}.", parts.join(", "));
            if !later.is_empty() {
                cover_note += &if offline {
                    format!(" MusicBrainz couldn't be reached for {}; they're asked about next time.", later.len())
                } else {
                    format!(" MusicBrainz was busy for {}: they're being tried again slowly in the background and added to the list as they're found.", later.len())
                };
                if !offline {
                    covers_later = later;
                }
            }
        }

        fixes.extend(empty_fixes);
        if opts.reorganise && !cancel.load(Ordering::Relaxed) {
            send(CleanEv::Progress("Planning the Artist \\ Album folders".into(), 0.95));
            fixes.extend(reorganise_fixes(&lib, &roots));
        }
        let stopped = cancel.load(Ordering::Relaxed);
        let n = fixes.len();
        send(CleanEv::Found(fixes));
        send(CleanEv::Done(if stopped {
            format!("Stopped. {n} suggestion{} found before stopping. Nothing has been changed.", plural(n))
        } else if n == 0 {
            format!("Nothing to tidy up was found.{cover_note}")
        } else {
            format!("Found {n} suggestion{}. Nothing has been changed yet: tick what you want and press Apply.{cover_note}", plural(n))
        }));
        // Then the covers MusicBrainz was too busy for, slowly.
        if !covers_later.is_empty() && !stopped {
            cover_memory::keep_trying(covers_later, &cancel, &|s| send(CleanEv::Background(s)), &mut |f| send(CleanEv::More(vec![f])));
        }
    });
}

// ---------------------------------------------------------------- applying

/// One step of the undo log.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Step {
    /// A tag field's value before (None: it wasn't set) and after.
    Tag { path: PathBuf, field: Field, album_artist: bool, before: Option<String>, after: Option<String> },
    Moved { from: PathBuf, to: PathBuf },
    RemovedFolder { path: PathBuf },
    MadeFolder { path: PathBuf },
    /// A whole copy of a file kept (on this computer) before changing a
    /// damaged tag; undo copies it back.
    WholeFile { path: PathBuf, backup: PathBuf },
    /// A file the clean-up made (an album cover); undo removes it.
    AddedFile { path: PathBuf },
}

pub fn log_dir() -> Option<PathBuf> {
    if cfg!(test) {
        return Some(std::env::temp_dir().join(format!("dh-cleanup-log-{}", std::process::id())));
    }
    dirs::config_dir().map(|d| d.join("DiscHarbor").join("cleanup"))
}

/// The undo log being written while applying.
struct Log {
    path: Option<PathBuf>,
    steps: Vec<Step>,
    /// Where files went in earlier clean-ups (not undone) and this one, so
    /// fixes from an older scan still find their files.
    moved: HashMap<String, PathBuf>,
}

pub fn path_key(p: &Path) -> String {
    p.to_string_lossy().to_lowercase()
}

/// Where earlier clean-ups (not undone) moved files: old path (lower case) to new.
fn earlier_moves() -> HashMap<String, PathBuf> {
    let mut moved = HashMap::new();
    if let Some(dir) = log_dir() {
        let mut logs: Vec<PathBuf> = std::fs::read_dir(&dir).map(|r| r.flatten().map(|e| e.path()).collect()).unwrap_or_default();
        logs.retain(|p| {
            let n = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            n.starts_with("cleanup-") && n.ends_with(".json") && !n.ends_with(".undone.json")
        });
        logs.sort();
        for l in logs {
            let steps: Vec<Step> = std::fs::read_to_string(&l).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
            for s in steps {
                if let Step::Moved { from, to } = s {
                    moved.insert(path_key(&from), to);
                }
            }
        }
    }
    moved
}

/// Where files are now after a clean-up was applied: every clean-up not
/// undone, so moves can be followed one after another. Keys are `path_key`s.
pub fn applied_moves() -> HashMap<String, PathBuf> {
    earlier_moves()
}

/// Where files are now after the clean-up logged at `log` was undone: its
/// moves, backwards. Keys are `path_key`s.
pub fn undone_moves(log: &Path) -> HashMap<String, PathBuf> {
    let mut back = HashMap::new();
    let undone = log.with_extension("undone.json");
    let text = std::fs::read_to_string(&undone).or_else(|_| std::fs::read_to_string(log)).unwrap_or_default();
    let steps: Vec<Step> = serde_json::from_str(&text).unwrap_or_default();
    for s in steps {
        if let Step::Moved { from, to } = s {
            back.insert(path_key(&to), from);
        }
    }
    back
}

/// Where a clean-up moved the file that was at `p`, if it did and the file
/// is still there.
pub fn moved_to(p: &Path) -> Option<PathBuf> {
    let moved = earlier_moves();
    let mut cur = p.to_path_buf();
    for _ in 0..16 {
        cur = moved.get(&path_key(&cur))?.clone();
        if cur.exists() {
            return Some(cur);
        }
    }
    None
}

impl Log {
    fn new() -> Self {
        let moved = earlier_moves();
        let path = log_dir().map(|d| {
            let _ = std::fs::create_dir_all(&d);
            d.join(format!("cleanup-{}.json", chrono::Local::now().format("%Y%m%d-%H%M%S")))
        });
        Log { path, steps: Vec::new(), moved }
    }

    #[cfg(test)]
    fn quiet() -> Self {
        Log { path: None, steps: Vec::new(), moved: HashMap::new() }
    }

    /// Saved after every step, so even a crash leaves an undoable log.
    fn push(&mut self, s: Step) {
        if let Step::Moved { from, to } = &s {
            self.moved.insert(path_key(from), to.clone());
        }
        self.steps.push(s);
        if let Some(p) = &self.path {
            if let Ok(j) = serde_json::to_string_pretty(&self.steps) {
                let _ = std::fs::write(p, j);
            }
        }
    }

    /// Where the file found at `p` by the scan is now: `p`, or where a
    /// clean-up moved it.
    fn now_at(&self, p: &Path) -> PathBuf {
        let mut cur = p.to_path_buf();
        for _ in 0..16 {
            if cur.exists() {
                return cur;
            }
            match self.moved.get(&path_key(&cur)) {
                Some(next) => cur = next.clone(),
                None => break,
            }
        }
        p.to_path_buf()
    }
}

/// In the "set aside" folder (a duplicate that was put out of the way).
fn set_aside(p: &Path) -> bool {
    library::set_aside(p)
}

/// The newest clean-up log that hasn't been undone.
pub fn last_log() -> Option<PathBuf> {
    let dir = log_dir()?;
    let mut logs: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let n = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            n.starts_with("cleanup-") && n.ends_with(".json") && !n.ends_with(".undone.json")
        })
        .collect();
    logs.sort();
    logs.pop()
}

fn read_field(tag: &lofty::tag::Tag, field: Field, album_artist: bool) -> Option<String> {
    use lofty::prelude::*;
    match (field, album_artist) {
        (Field::Title, _) => tag.title().map(|s| s.to_string()),
        (Field::Artist, false) => tag.artist().map(|s| s.to_string()),
        (Field::Artist, true) => tag.get_string(ItemKey::AlbumArtist).map(|s| s.to_string()),
        (Field::Album, _) => tag.album().map(|s| s.to_string()),
        (Field::Track, _) => tag.track().map(|n| n.to_string()),
        (Field::Disc, _) => tag.disk().map(|n| n.to_string()),
        (Field::Year, _) => tag.get_string(ItemKey::RecordingDate).map(|s| s.to_string()),
        (Field::Genre, _) => tag.genre().map(|s| s.to_string()),
        (Field::Compilation, _) => tag.get_string(ItemKey::FlagCompilation).filter(|v| crate::audio::flag_on(v)).map(|_| "1".to_string()),
    }
}

fn write_field(tag: &mut lofty::tag::Tag, field: Field, album_artist: bool, value: Option<&str>) {
    use lofty::prelude::*;
    match (field, album_artist, value) {
        (Field::Title, _, Some(v)) => tag.set_title(v.to_string()),
        (Field::Title, _, None) => tag.remove_title(),
        (Field::Artist, false, Some(v)) => tag.set_artist(v.to_string()),
        (Field::Artist, false, None) => tag.remove_artist(),
        (Field::Artist, true, Some(v)) => {
            tag.insert_text(ItemKey::AlbumArtist, v.to_string());
        }
        (Field::Artist, true, None) => tag.remove_key(ItemKey::AlbumArtist),
        (Field::Album, _, Some(v)) => tag.set_album(v.to_string()),
        (Field::Album, _, None) => tag.remove_album(),
        (Field::Track, _, Some(v)) => match v.parse() {
            Ok(n) => tag.set_track(n),
            Err(_) => tag.remove_track(),
        },
        (Field::Track, _, None) => tag.remove_track(),
        (Field::Disc, _, Some(v)) => match v.parse() {
            Ok(n) => tag.set_disk(n),
            Err(_) => tag.remove_disk(),
        },
        (Field::Disc, _, None) => tag.remove_disk(),
        (Field::Year, _, Some(v)) => {
            tag.insert_text(ItemKey::RecordingDate, v.to_string());
        }
        (Field::Year, _, None) => tag.remove_key(ItemKey::RecordingDate),
        (Field::Genre, _, Some(v)) => tag.set_genre(v.to_string()),
        (Field::Genre, _, None) => tag.remove_genre(),
        (Field::Compilation, _, Some(v)) if crate::audio::flag_on(v) => {
            tag.insert_text(ItemKey::FlagCompilation, "1".to_string());
        }
        (Field::Compilation, _, _) => tag.remove_key(ItemKey::FlagCompilation),
    }
}

/// What the tag editor sets in one file: each `Some` field is written as
/// given (empty: removed); `None` fields are left as they are.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TagSet {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album_artist: Option<String>,
    pub album: Option<String>,
    pub track: Option<String>,
    pub disc: Option<String>,
    pub year: Option<String>,
    pub genre: Option<String>,
    /// Part of a compilation: "1" (an empty value takes the flag off).
    pub compilation: Option<String>,
}

impl TagSet {
    fn fields(&self) -> [(Field, bool, &Option<String>); 9] {
        [
            (Field::Title, false, &self.title),
            (Field::Artist, false, &self.artist),
            (Field::Artist, true, &self.album_artist),
            (Field::Album, false, &self.album),
            (Field::Track, false, &self.track),
            (Field::Disc, false, &self.disc),
            (Field::Year, false, &self.year),
            (Field::Genre, false, &self.genre),
            (Field::Compilation, false, &self.compilation),
        ]
    }

    pub fn is_empty(&self) -> bool {
        self.fields().iter().all(|(_, _, v)| v.is_none())
    }
}

/// The tags of a file as the tag editor shows them (every field it knows).
pub fn read_tags(path: &Path) -> Option<TagSet> {
    use lofty::file::TaggedFileExt;
    // Just the words: not the sound's details or the pictures, which take
    // long over a network.
    let opts = parse_options().read_properties(false).read_cover_art(false);
    let tf = lofty::probe::Probe::open(path).ok()?.options(opts).read().ok()?;
    let tag = tf.primary_tag().or_else(|| tf.first_tag())?;
    let get = |f: Field, aa: bool| read_field(tag, f, aa);
    Some(TagSet {
        title: get(Field::Title, false),
        artist: get(Field::Artist, false),
        album_artist: get(Field::Artist, true),
        album: get(Field::Album, false),
        track: get(Field::Track, false),
        disc: get(Field::Disc, false),
        year: get(Field::Year, false),
        genre: get(Field::Genre, false),
        compilation: get(Field::Compilation, false),
    })
}

/// Write the tag editor's changes, each file safely (on a copy first,
/// checked, then swapped in). They're kept as a clean-up, so "Undo last
/// clean-up" puts them back. `done` hears (job, result) as each finishes.
pub fn write_tags(jobs: &[(PathBuf, TagSet)], done: &dyn Fn(usize, Result<(), String>)) {
    let mut log = Log::new();
    for (k, (path, set)) in jobs.iter().enumerate() {
        let path = log.now_at(path);
        if !path.exists() {
            done(k, Err("The file isn't there any more (moved or deleted outside Disc Harbor; press Rescan)".into()));
            continue;
        }
        let r = edit_file(&path, &|tag| {
            let mut out: Vec<Change> = Vec::new();
            for (field, aa, want) in set.fields() {
                let Some(w) = want else { continue };
                let w = w.trim();
                // Numbers as numbers ("02" is 2), so they read back the same.
                let new = match field {
                    Field::Track | Field::Disc if !w.is_empty() => match w.parse::<u32>() {
                        Ok(0) => None,
                        Ok(n) => Some(n.to_string()),
                        Err(_) => return Err(format!("\"{w}\" isn't a number (for the {})", field.label(false))),
                    },
                    _ if w.is_empty() => None,
                    _ => Some(w.to_string()),
                };
                let cur = read_field(tag, field, aa);
                if cur != new {
                    out.push((field, aa, cur, new));
                }
            }
            Ok(out)
        });
        let r = r.map(|(changes, kept)| {
            if let Some(backup) = kept {
                log.push(Step::WholeFile { path: path.clone(), backup });
            }
            for (field, album_artist, before, after) in changes {
                log.push(Step::Tag { path: path.clone(), field, album_artist, before, after });
            }
        });
        done(k, r);
    }
}

/// "Delete" from My Music: move each file into its music folder's
/// "_Set aside by Disc Harbor" folder (keeping its folders), never deleted,
/// as a clean-up so "Undo last clean-up" puts it back. A folder left with
/// no music (only covers and the like) goes too. `roots` are the music
/// folders; `done` hears (job, result) as each finishes.
pub fn set_aside_tracks(paths: &[PathBuf], roots: &[PathBuf], done: &dyn Fn(usize, Result<(), String>)) {
    set_aside_logged(paths, roots, &mut Log::new(), done);
}

fn set_aside_logged(paths: &[PathBuf], roots: &[PathBuf], log: &mut Log, done: &dyn Fn(usize, Result<(), String>)) {
    let mut left: BTreeMap<PathBuf, PathBuf> = BTreeMap::new();
    for (k, p) in paths.iter().enumerate() {
        let path = log.now_at(p);
        if set_aside(&path) {
            done(k, Ok(()));
            continue;
        }
        if !path.exists() {
            done(k, Err("The file isn't there any more (moved or deleted outside Disc Harbor)".into()));
            continue;
        }
        let root = aside_root(&path, roots);
        let rel = path.strip_prefix(&root).map(|r| r.to_path_buf()).unwrap_or_else(|_| PathBuf::from(path.file_name().unwrap_or_default()));
        let r = move_file(&path, &unique(&root.join(SET_ASIDE).join(rel)), log);
        if r.is_ok() {
            if let Some(d) = path.parent() {
                left.insert(d.to_path_buf(), root);
            }
        }
        done(k, r);
    }
    for (dir, root) in left {
        clear_album_folder(&dir, &root, log);
    }
}

/// The "_Set aside by Disc Harbor" folders there are: in each music folder
/// (`roots`), and where single files added by hand (`files`) set theirs.
pub fn set_aside_dirs(roots: &[PathBuf], files: &[PathBuf]) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    let wanted = roots.iter().map(|r| r.join(SET_ASIDE)).chain(files.iter().map(|f| aside_root(f, roots).join(SET_ASIDE)));
    for d in wanted {
        if d.is_dir() && !out.iter().any(|o| same_path(o, &d)) {
            out.push(d);
        }
    }
    out
}

/// Every file in `dirs` (however deep), with its size.
fn files_under(dirs: &[PathBuf]) -> Vec<(PathBuf, u64)> {
    let mut out = Vec::new();
    let mut todo: Vec<PathBuf> = dirs.to_vec();
    while let Some(d) = todo.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            match e.file_type() {
                Ok(t) if t.is_dir() => todo.push(e.path()),
                Ok(_) => out.push((e.path(), e.metadata().map(|m| m.len()).unwrap_or(0))),
                Err(_) => {}
            }
        }
    }
    out
}

/// How much is set aside in `dirs`: (files, bytes).
pub fn set_aside_size(dirs: &[PathBuf]) -> (usize, u64) {
    let files = files_under(dirs);
    (files.len(), files.iter().map(|(_, n)| n).sum())
}

/// Delete everything in the set-aside folders `dirs`, for good, and the
/// folders themselves. Only folders named "_Set aside by Disc Harbor" are
/// touched. `progress` hears how many files are gone. Gives (files deleted,
/// problems).
pub fn empty_set_aside(dirs: &[PathBuf], progress: &dyn Fn(usize)) -> (usize, Vec<String>) {
    let dirs: Vec<PathBuf> = dirs.iter().filter(|d| d.file_name().is_some_and(|n| n == SET_ASIDE) && d.is_dir()).cloned().collect();
    let mut gone = 0;
    let mut problems = Vec::new();
    for (f, _) in files_under(&dirs) {
        let mut r = std::fs::remove_file(&f);
        if r.is_err() {
            // A read-only file: allowed to go once that's taken off.
            if let Ok(m) = std::fs::metadata(&f) {
                let mut p = m.permissions();
                #[allow(clippy::permissions_set_readonly_false)]
                p.set_readonly(false);
                let _ = std::fs::set_permissions(&f, p);
            }
            r = std::fs::remove_file(&f);
        }
        match r {
            Ok(()) => {
                gone += 1;
                progress(gone);
            }
            Err(e) => problems.push(format!("{} ({e})", f.display())),
        }
    }
    // The folders, deepest first (left if something in them couldn't go).
    for d in &dirs {
        let mut all: Vec<PathBuf> = Vec::new();
        let mut todo = vec![d.clone()];
        while let Some(x) = todo.pop() {
            if let Ok(rd) = std::fs::read_dir(&x) {
                todo.extend(rd.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).map(|e| e.path()));
            }
            all.push(x);
        }
        all.sort_by_key(|p| std::cmp::Reverse(p.components().count()));
        for x in all {
            let _ = std::fs::remove_dir(&x);
        }
    }
    (gone, problems)
}

/// The music folder holding `path`; for a file outside them, the folder
/// above its album's folder.
fn aside_root(path: &Path, roots: &[PathBuf]) -> PathBuf {
    root_of(path, roots).unwrap_or_else(|| {
        let album = path.parent().unwrap_or(path);
        album.parent().filter(|p| p.parent().is_some()).unwrap_or(album).to_path_buf()
    })
}

/// A folder whose music has all been set aside: its other files (covers,
/// playlists, hidden leftovers) follow, and the empty folders are removed.
/// Left alone if it still has music or folders in it.
fn clear_album_folder(dir: &Path, root: &Path, log: &mut Log) {
    if same_path(dir, root) || !dir.starts_with(root) || set_aside(dir) {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let entries: Vec<std::fs::DirEntry> = rd.flatten().collect();
    if entries.iter().any(|e| e.file_type().map_or(true, |t| !t.is_file()) || library::is_music(&e.path())) {
        return;
    }
    for e in entries {
        let f = e.path();
        let rel = f.strip_prefix(root).map(|r| r.to_path_buf()).unwrap_or_else(|_| PathBuf::from(e.file_name()));
        if move_file(&f, &unique(&root.join(SET_ASIDE).join(rel)), log).is_err() {
            return;
        }
    }
    remove_empty_up(dir, root, log);
}

/// A change to one field: (field, is the album-artist tag, before, after).
type Change =(Field, bool, Option<String>, Option<String>);

/// Change the tags of one file safely: on a local copy first, checked, then
/// copied back next to the original and swapped in. `plan` decides the
/// changes from the tag as it is now.
fn edit_file(path: &Path, plan: &dyn Fn(&lofty::tag::Tag) -> Result<Vec<Change>, String>) -> Result<(Vec<Change>, Option<PathBuf>), String> {
    let kept = std::cell::Cell::new(None);
    let r = edit_file_inner(path, plan, &kept);
    let kept = kept.take();
    match r {
        Ok(c) => Ok((c, kept)),
        Err(e) => {
            if let Some(b) = kept {
                let _ = std::fs::remove_file(b);
            }
            Err(e)
        }
    }
}

/// How tags are read and written. Some files have a stretch of padding
/// between the tag and the music; the library gives up after 1 KB of it by
/// default, so look further (it's only the start of the file).
fn parse_options() -> lofty::config::ParseOptions {
    lofty::config::ParseOptions::new().max_junk_bytes(1 << 20)
}

/// An error and what caused it: the tag library's top-level messages are
/// vague ("failed to write Mpeg file"); the cause says what was wrong.
fn why(e: &dyn std::error::Error) -> String {
    let mut parts = vec![e.to_string()];
    let mut s = e.source();
    while let Some(x) = s {
        parts.push(x.to_string());
        s = x.source();
    }
    parts.dedup();
    parts.join(": ")
}

/// Comments and lyrics carry a three-letter language. Some programs wrote
/// it as blanks, which can't be written back; mark those "unknown", which
/// is what the blanks meant.
fn mend_languages(tag: &mut lofty::tag::Tag) {
    let ok = |i: &lofty::tag::TagItem| i.lang().iter().all(u8::is_ascii_alphabetic);
    let bad: Vec<lofty::tag::TagItem> = tag.items().filter(|i| !ok(i)).cloned().collect();
    if bad.is_empty() {
        return;
    }
    tag.retain(|i| ok(i));
    for mut i in bad {
        i.set_lang(*b"XXX");
        tag.push(i);
    }
}

/// The length of the ID3v2 tag at the start of `b` (header, body, footer).
fn id3_len(b: &[u8]) -> Option<usize> {
    if b.len() < 10 || &b[..3] != b"ID3" || !(2..=4).contains(&b[3]) || b[6..10].iter().any(|x| x & 0x80 != 0) {
        return None;
    }
    let size = b[6..10].iter().fold(0usize, |a, x| (a << 7) | *x as usize);
    let footer = if b[3] == 4 && b[5] & 0x10 != 0 { 10 } else { 0 };
    Some(10 + size + footer)
}

/// A file starting with an ID3v2 tag followed (after any blank padding) by
/// more of them: some taggers added a tag instead of replacing the old one.
/// Where the extra ones start and end.
fn stacked_id3(b: &[u8]) -> Option<(usize, usize)> {
    let first = id3_len(b)?;
    let mut end = first;
    loop {
        let mut s = end;
        while s < b.len() && b[s] == 0 {
            s += 1;
        }
        match b.get(s..).and_then(id3_len) {
            Some(n) if s + n <= b.len() => end = s + n,
            _ => break,
        }
    }
    (end > first).then_some((first, end))
}

/// Some programs wrote ID3v2 text as UTF-16 without the two-byte mark that
/// says which way round the bytes go, which tag readers reject. Add the
/// mark (and drop empty text frames). The file with the mended tag, or None
/// if there was nothing to mend or the tag isn't a simple one.
fn add_missing_boms(b: &[u8]) -> Option<Vec<u8>> {
    let len = id3_len(b)?;
    let ver = b[3];
    if b[5] != 0 || !(3..=4).contains(&ver) || len > b.len() {
        return None; // Unsynchronised, extended header or footer: leave alone.
    }
    let body = &b[10..len];
    let size_of = |x: &[u8]| -> usize {
        if ver == 4 {
            x.iter().fold(0usize, |a, v| (a << 7) | (*v as usize & 0x7f))
        } else {
            x.iter().fold(0usize, |a, v| (a << 8) | *v as usize)
        }
    };
    // UTF-16 text with its mark: little-endian unless the zero bytes say otherwise.
    let marked = |t: &[u8]| -> Vec<u8> {
        if t.starts_with(&[0xff, 0xfe]) || t.starts_with(&[0xfe, 0xff]) {
            return t.to_vec();
        }
        let even_zeros = t.iter().step_by(2).filter(|x| **x == 0).count();
        let odd_zeros = t.iter().skip(1).step_by(2).filter(|x| **x == 0).count();
        let mut out = if even_zeros > odd_zeros { vec![0xfe, 0xff] } else { vec![0xff, 0xfe] };
        out.extend_from_slice(t);
        out
    };
    let mut frames = Vec::new();
    let mut changed = false;
    let mut pos = 0;
    while pos + 10 <= body.len() && body[pos] != 0 {
        let id = &body[pos..pos + 4];
        let fsize = size_of(&body[pos + 4..pos + 8]);
        let flags = &body[pos + 8..pos + 10];
        let data = body.get(pos + 10..pos + 10 + fsize)?;
        pos += 10 + fsize;
        let text_frame = id[0] == b'T' && id != b"TXXX";
        let lang_frame = id == b"COMM" || id == b"USLT";
        let mut new = data.to_vec();
        if (text_frame || lang_frame) && data.first() == Some(&1) && flags == [0, 0] {
            if text_frame {
                if data.len() <= 1 || data[1..].iter().all(|x| *x == 0) {
                    changed = true;
                    continue; // An empty title etc.: nothing to keep.
                }
                new = [&[1u8][..], &marked(&data[1..])].concat();
            } else if data.len() >= 4 {
                // Language, then a description ending in two zero bytes, then the text.
                let rest = &data[4..];
                let end = (0..rest.len().saturating_sub(1)).step_by(2).find(|i| rest[*i] == 0 && rest[i + 1] == 0)?;
                let desc = &rest[..end];
                let text = &rest[end + 2..];
                new = data[..4].to_vec();
                new.extend(if desc.is_empty() { Vec::new() } else { marked(desc) });
                new.extend([0, 0]);
                new.extend(if text.is_empty() { Vec::new() } else { marked(text) });
            }
        }
        if new != data {
            changed = true;
        }
        frames.push((id.to_vec(), flags.to_vec(), new));
    }
    if !changed {
        return None;
    }
    let mut out_body = Vec::new();
    for (id, flags, data) in frames {
        let n = data.len();
        out_body.extend(id);
        if ver == 4 {
            out_body.extend([(n >> 21) as u8 & 0x7f, (n >> 14) as u8 & 0x7f, (n >> 7) as u8 & 0x7f, n as u8 & 0x7f]);
        } else {
            out_body.extend((n as u32).to_be_bytes());
        }
        out_body.extend(flags);
        out_body.extend(data);
    }
    // Keep the tag's size where possible (the rest is padding).
    if out_body.len() < body.len() {
        out_body.resize(body.len(), 0);
    }
    let n = out_body.len();
    if n >= 1 << 28 {
        return None;
    }
    let mut out = b[..6].to_vec();
    out.extend([(n >> 21) as u8 & 0x7f, (n >> 14) as u8 & 0x7f, (n >> 7) as u8 & 0x7f, n as u8 & 0x7f]);
    out.extend(out_body);
    out.extend_from_slice(&b[len..]);
    Some(out)
}

/// Where to keep a whole copy of a file before a risky change.
fn backup_path(path: &Path) -> Option<PathBuf> {
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let dir = log_dir()?.join("backups");
    std::fs::create_dir_all(&dir).ok()?;
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let name = path.file_name()?.to_string_lossy().to_string();
    Some(dir.join(format!("{}-{n}-{name}", chrono::Local::now().format("%Y%m%d-%H%M%S"))))
}

fn edit_file_inner(path: &Path, plan: &dyn Fn(&lofty::tag::Tag) -> Result<Vec<Change>, String>, kept: &std::cell::Cell<Option<PathBuf>>) -> Result<Vec<Change>, String> {
    use lofty::prelude::*;
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let ext = path.extension().map(|e| e.to_string_lossy().to_string()).unwrap_or_default();
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let local = std::env::temp_dir().join(format!("dh-clean-{}-{n}.{ext}", std::process::id()));
    std::fs::copy(path, &local).map_err(|e| format!("couldn't read the file ({e})"))?;
    let result = (|| {
        // Before anything risky, keep the whole original (on this computer);
        // undo puts it back.
        let keep_whole = || -> Result<(), String> {
            let backup = backup_path(path).ok_or("there's nowhere to keep a backup")?;
            std::fs::copy(&local, &backup).map_err(|e| format!("couldn't keep a backup ({e})"))?;
            kept.set(Some(backup));
            Ok(())
        };
        // WMA: its own kind of tags, always with the whole file kept.
        if crate::asf::is_wma(path) {
            let changes = edit_wma(&local, plan, &keep_whole)?;
            if !changes.is_empty() {
                swap_in(&local, path, &ext)?;
            }
            return Ok(changes);
        }
        // Two tags one after the other: players show the first, the tag
        // library the second, so a change would seem not to take. Keep the
        // one people see.
        let bytes = std::fs::read(&local).map_err(|e| format!("couldn't read the file ({e})"))?;
        let stacked = stacked_id3(&bytes);
        if let Some((from, to)) = stacked {
            keep_whole()?;
            let mut out = bytes[..from].to_vec();
            out.extend_from_slice(&bytes[to..]);
            std::fs::write(&local, out).map_err(|e| format!("couldn't change the copy ({e})"))?;
        }
        drop(bytes);
        let stacked = stacked.is_some();
        let popts = parse_options();
        let read = |o: lofty::config::ParseOptions| lofty::probe::Probe::open(&local).and_then(|p| p.options(o).read());
        let mut tf = match read(popts) {
            Ok(tf) => tf,
            Err(first) => {
                // A damaged tag. The whole original file is kept first.
                if !stacked {
                    keep_whole()?;
                }
                // Text written without its byte-order mark can be mended;
                // otherwise read what can be read (broken parts are dropped).
                if let Some(mended) = std::fs::read(&local).ok().and_then(|b| add_missing_boms(&b)) {
                    std::fs::write(&local, mended).map_err(|e| format!("couldn't change the copy ({e})"))?;
                }
                read(popts)
                    .or_else(|_| read(parse_options().parsing_mode(lofty::config::ParsingMode::Relaxed)))
                    .map_err(|_| format!("Disc Harbor can't safely change the tags in this file (its layout is unusual: {}). Nothing was changed; a tag editor such as Mp3tag can fix it", why(&first)))?
            }
        };
        let primary = tf.primary_tag_type();
        if tf.tag(primary).is_none() {
            // E.g. an MP3 with only the old-style tag: start a modern tag
            // with what the old one says.
            let mut t = lofty::tag::Tag::new(primary);
            if let Some(old) = tf.first_tag() {
                for f in [Field::Title, Field::Artist, Field::Album, Field::Track] {
                    if let Some(v) = read_field(old, f, false) {
                        write_field(&mut t, f, false, Some(&v));
                    }
                }
            }
            tf.insert_tag(t);
        }
        let tag = tf.tag_mut(primary).ok_or("the file has no place for tags")?;
        let changes = plan(tag)?;
        if changes.is_empty() {
            return Ok(changes);
        }
        for (f, aa, _, after) in &changes {
            write_field(tag, *f, *aa, after.as_deref());
        }
        mend_languages(tag);
        tag.save_to_path(&local, lofty::config::WriteOptions::default().parse_options(popts)).map_err(|e| format!("couldn't write the tags ({})", why(&e)))?;
        // Check the copy reads back as intended.
        let back = read(popts).map_err(|e| format!("the changed file didn't read back ({})", why(&e)))?;
        let bt = back.tag(primary).ok_or("the changed file lost its tags")?;
        for (f, aa, _, after) in &changes {
            let got = read_field(bt, *f, *aa);
            if got != *after {
                return Err(format!(
                    "the changed {} read back as {:?} instead of {:?}; the original is untouched",
                    f.label(*aa),
                    got.unwrap_or_default(),
                    after.clone().unwrap_or_default()
                ));
            }
        }
        swap_in(&local, path, &ext)?;
        Ok(changes)
    })();
    let _ = std::fs::remove_file(&local);
    result
}

/// Copy the changed local copy next to the original, check its size, then
/// swap it in.
fn swap_in(local: &Path, path: &Path, ext: &str) -> Result<(), String> {
    let tmp = path.with_extension(format!("{ext}.dh-tmp"));
    let size = std::fs::metadata(local).map(|m| m.len()).map_err(|e| e.to_string())?;
    std::fs::copy(local, &tmp).map_err(|e| format!("couldn't write to the drive ({e}); the original is untouched"))?;
    if std::fs::metadata(&tmp).map(|m| m.len()).ok() != Some(size) {
        let _ = std::fs::remove_file(&tmp);
        return Err("the copy on the drive came out the wrong size; the original is untouched".into());
    }
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("couldn't replace the file ({e}); the original is untouched")
    })
}

/// Where each field lives in a WMA file.
fn wma_name(field: Field, album_artist: bool) -> &'static str {
    match (field, album_artist) {
        (Field::Title, _) => "Title",
        (Field::Artist, false) => "Author",
        (Field::Artist, true) => "WM/AlbumArtist",
        (Field::Album, _) => "WM/AlbumTitle",
        (Field::Track, _) => "WM/TrackNumber",
        (Field::Disc, _) => "WM/PartOfSet",
        (Field::Year, _) => "WM/Year",
        (Field::Genre, _) => "WM/Genre",
        (Field::Compilation, _) => "WM/IsCompilation",
    }
}

/// `edit_file` for a WMA file (its local copy `local`): the tags are read
/// into a general tag for `plan`, the whole original is kept for undo, and
/// the changes are written into the copy and checked.
fn edit_wma(local: &Path, plan: &dyn Fn(&lofty::tag::Tag) -> Result<Vec<Change>, String>, keep_whole: &dyn Fn() -> Result<(), String>) -> Result<Vec<Change>, String> {
    let tags = crate::asf::read(local).map_err(|e| format!("Disc Harbor can't read this WMA file's tags ({e})"))?;
    let mut tag = lofty::tag::Tag::new(lofty::tag::TagType::Id3v2);
    for f in [Field::Title, Field::Album, Field::Year, Field::Genre] {
        write_field(&mut tag, f, false, tags.get(wma_name(f, false)));
    }
    for aa in [false, true] {
        write_field(&mut tag, Field::Artist, aa, tags.get(wma_name(Field::Artist, aa)));
    }
    let number = |f| Some(crate::asf::number(tags.get(wma_name(f, false)))).filter(|n| *n > 0).map(|n| n.to_string());
    write_field(&mut tag, Field::Track, false, number(Field::Track).as_deref());
    write_field(&mut tag, Field::Disc, false, number(Field::Disc).as_deref());
    write_field(&mut tag, Field::Compilation, false, tags.get(wma_name(Field::Compilation, false)));
    let changes = plan(&tag)?;
    if changes.is_empty() {
        return Ok(changes);
    }
    keep_whole()?;
    let writes: Vec<(&str, Option<String>)> = changes.iter().map(|(f, aa, _, after)| (wma_name(*f, *aa), after.clone())).collect();
    crate::asf::write(local, &writes).map_err(|e| format!("couldn't write the tags ({e})"))?;
    let back = crate::asf::read(local).map_err(|e| format!("the changed file didn't read back ({e})"))?;
    for (f, aa, _, after) in &changes {
        let got = back.get(wma_name(*f, *aa)).map(|s| s.to_string());
        let same = match f {
            Field::Track | Field::Disc => crate::asf::number(got.as_deref()) == crate::asf::number(after.as_deref()),
            _ => got.as_deref().unwrap_or("") == after.as_deref().unwrap_or(""),
        };
        if !same {
            return Err(format!("the changed {} read back as {:?} instead of {:?}; the original is untouched", f.label(*aa), got.unwrap_or_default(), after.clone().unwrap_or_default()));
        }
    }
    Ok(changes)
}

/// Plan the changes for some edits of one file, from its tag as it is now.
/// A value that something else changed since the scan is left alone.
fn plan_edits(tag: &lofty::tag::Tag, edits: &[&TagEdit]) -> Result<Vec<Change>, String> {
    // Would this fix turn `current` into `new`?
    let leads_to = |current: &str, old: &str, new: &str| {
        let c = crate::audio::clean_text(current);
        let r = repair_text(&c).unwrap_or_else(|| c.clone());
        c == old
            || r == new
            || strip_artist_junk(&r).is_some_and(|s| s == new)
            || tidy_title(&r).is_some_and(|(t, _)| t == new)
            || artist_key(&strip_artist_junk(&r).unwrap_or(r.clone())) == artist_key(new)
    };
    let mut out: Vec<Change> = Vec::new();
    for e in edits {
        match e.field {
            Field::Artist => {
                let mut matched = false;
                for aa in [false, true] {
                    let cur = read_field(tag, Field::Artist, aa);
                    match cur.as_deref() {
                        Some(c) if c == e.new => matched = true,
                        Some(c) if leads_to(c, &e.old, &e.new) => {
                            out.push((Field::Artist, aa, cur.clone(), Some(e.new.clone())));
                            matched = true;
                        }
                        _ => {}
                    }
                }
                if !matched {
                    match read_field(tag, Field::Artist, false) {
                        None => out.push((Field::Artist, false, None, Some(e.new.clone()))),
                        Some(c) => return Err(format!("its artist is now \"{c}\" (changed since the scan; scan again)")),
                    }
                }
            }
            Field::Track => {
                let cur = read_field(tag, Field::Track, false);
                if cur.as_deref().unwrap_or("0") == "0" {
                    out.push((Field::Track, false, cur, Some(e.new.clone())));
                }
            }
            f => {
                let cur = read_field(tag, f, false);
                match cur.as_deref() {
                    Some(c) if c == e.new => {}
                    None => out.push((f, false, None, Some(e.new.clone()))),
                    Some(c) if leads_to(c, &e.old, &e.new) => out.push((f, false, cur.clone(), Some(e.new.clone()))),
                    Some(c) => return Err(format!("its tag is now \"{c}\" (changed since the scan; scan again)")),
                }
            }
        }
    }
    Ok(out)
}

/// Apply the ticked fixes in a safe order: tags, then set-aside duplicates,
/// then moving albums, then empty folders. Reports each fix as it's done.
pub fn apply(fixes: Vec<(usize, Fix)>, cancel: Arc<AtomicBool>, tx: Sender<CleanEv>, ctx: eframe::egui::Context) {
    std::thread::spawn(move || {
        let send = |ev: CleanEv| {
            let _ = tx.send(ev);
            ctx.request_repaint();
        };
        let mut log = Log::new();
        let total = fixes.len();
        let mut order = fixes;
        order.sort_by_key(|(_, f)| match f.action {
            Action::Tags(_) => 0,
            Action::PutBack { .. } => 1,
            Action::SetAside { .. } | Action::Combine { .. } => 2,
            Action::Reorganise { .. } => 3,
            Action::RemoveFolders(_) | Action::ClearFolders { .. } => 4,
            // Last, so the cover goes where the album ends up.
            Action::SaveCover { .. } => 5,
        });
        // New names given in this batch, so moved files match their tags.
        let mut renamed: HashMap<(PathBuf, Field), String> = HashMap::new();
        let (mut ok, mut failed) = (0, 0);
        for (n, (id, fix)) in order.into_iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            send(CleanEv::Progress(format!("{}: {} of {total}", fix.kind.label(), n + 1), n as f32 / total.max(1) as f32));
            let r = apply_one(&fix.action, &mut log, &mut renamed);
            if r.is_ok() {
                ok += 1;
            } else {
                failed += 1;
            }
            send(CleanEv::Applied(id, r));
        }
        let stopped = cancel.load(Ordering::Relaxed);
        send(CleanEv::Done(format!(
            "{}{ok} fix{} applied{}.{}",
            if stopped { "Stopped. " } else { "" },
            if ok == 1 { "" } else { "es" },
            if failed > 0 { format!(", {failed} couldn't be done (point at them to see why)") } else { String::new() },
            if ok > 0 { " \"Undo last clean-up\" puts it all back." } else { "" }
        )));
    });
}

fn apply_one(action: &Action, log: &mut Log, renamed: &mut HashMap<(PathBuf, Field), String>) -> Result<(), String> {
    match action {
        Action::Tags(edits) => {
            // One safe rewrite per file, wherever it is now.
            let mut by_file: BTreeMap<PathBuf, Vec<&TagEdit>> = BTreeMap::new();
            for e in edits {
                by_file.entry(log.now_at(&e.path)).or_default().push(e);
            }
            let mut errors = Vec::new();
            for (path, list) in by_file {
                let path = path.as_path();
                let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                if set_aside(path) {
                    continue; // An extra copy put out of the way: no need.
                }
                if !path.exists() {
                    errors.push(format!("{name} isn't there any more (moved or deleted outside Disc Harbor; press Scan to refresh the list)"));
                    continue;
                }
                match edit_file(path, &|tag| plan_edits(tag, &list)) {
                    Ok((changes, kept)) => {
                        if let Some(backup) = kept {
                            log.push(Step::WholeFile { path: path.to_path_buf(), backup });
                        }
                        for (f, aa, before, after) in changes {
                            if !aa {
                                renamed.insert((path.to_path_buf(), f), after.clone().unwrap_or_default());
                            }
                            log.push(Step::Tag { path: path.to_path_buf(), field: f, album_artist: aa, before, after });
                        }
                    }
                    Err(e) => errors.push(format!("{name}: {e}")),
                }
            }
            if errors.is_empty() {
                Ok(())
            } else {
                Err(errors.join("\n"))
            }
        }
        Action::SetAside { path, root } => {
            let path = &log.now_at(path);
            if set_aside(path) {
                return Ok(()); // Already, by an earlier clean-up.
            }
            if !path.exists() {
                return Err("The file isn't there any more (moved or deleted outside Disc Harbor; press Scan to refresh the list)".into());
            }
            let rel = path.strip_prefix(root).map(|p| p.to_path_buf()).unwrap_or_else(|_| PathBuf::from(path.file_name().unwrap_or_default()));
            let to = unique(&root.join(SET_ASIDE).join(rel));
            move_file(path, &to, log)
        }
        Action::Reorganise { root, tracks, various } => reorganise_album(root, tracks, *various, log, renamed),
        Action::Combine { files, root } => {
            let mut left: BTreeMap<PathBuf, ()> = BTreeMap::new();
            let mut errors = Vec::new();
            for (f, into, disc) in files {
                let from = log.now_at(f);
                let name = from.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                if set_aside(&from) {
                    continue; // An extra copy, put out of the way by this clean-up.
                }
                if !from.exists() {
                    errors.push(format!("{name} isn't there any more (press Scan to refresh the list)"));
                    continue;
                }
                if from.parent().is_some_and(|d| same_path(d, into)) {
                    continue; // Already there.
                }
                // Two CDs' "01 Song.mp3": the CD number in front keeps them apart.
                let mut to = into.join(&name);
                if to.exists() && *disc > 0 {
                    to = into.join(format!("{disc}-{name}"));
                }
                match move_file(&from, &unique(&to), log) {
                    Ok(()) => {
                        if let Some(d) = from.parent() {
                            left.insert(d.to_path_buf(), ());
                        }
                    }
                    Err(e) => errors.push(e),
                }
            }
            for dir in left.keys() {
                clear_album_folder(dir, root, log);
            }
            if errors.is_empty() {
                Ok(())
            } else {
                Err(errors.join("\n"))
            }
        }
        Action::PutBack { from, to } => {
            let from = log.now_at(from);
            if !from.exists() {
                return Err("The copy in the Recycle Bin isn't there any more (press Scan to refresh the list)".into());
            }
            // Never over another file.
            move_file(&from, &unique(to), log)
        }
        Action::SaveCover { track, group_id } => {
            let fetch = || crate::lookup::group_cover(group_id, 500).ok_or_else(|| "The Cover Art Archive didn't send the cover (is the internet connected?)".to_string());
            save_cover(&log.now_at(track), &fetch, log)
        }
        Action::ClearFolders { root, leftovers, folders } => {
            // Only while there is still no music in them.
            for d in folders {
                let music = std::fs::read_dir(d).map(|r| r.flatten().any(|e| e.file_type().is_ok_and(|t| t.is_file()) && !leftover(&e) && !picture(&e.path()))).unwrap_or(false);
                if music {
                    return Err(format!("{} has files in it again, so it was left alone (press Scan to look again)", d.display()));
                }
            }
            for f in leftovers {
                if !f.exists() {
                    continue;
                }
                let rel = f.strip_prefix(root).map(|p| p.to_path_buf()).unwrap_or_else(|_| PathBuf::from(f.file_name().unwrap_or_default()));
                move_file(f, &unique(&root.join(SET_ASIDE).join(rel)), log)?;
            }
            apply_one(&Action::RemoveFolders(folders.clone()), log, renamed)
        }
        Action::RemoveFolders(list) => {
            for d in list {
                // remove_dir only removes an empty folder, so nothing can be lost.
                if !d.exists() {
                    continue;
                }
                match std::fs::remove_dir(d) {
                    Ok(()) => log.push(Step::RemovedFolder { path: d.clone() }),
                    // In use again (e.g. this clean-up sorted an album into
                    // it): it stays, which is right.
                    Err(_) if std::fs::read_dir(d).is_ok_and(|mut r| r.next().is_some()) => {}
                    Err(e) => return Err(format!("{} can't be removed ({e})", d.display())),
                }
            }
            Ok(())
        }
    }
}

fn reorganise_album(root: &Path, tracks: &[AlbumTrack], various: bool, log: &mut Log, renamed: &HashMap<(PathBuf, Field), String>) -> Result<(), String> {
    // Where the tracks are now; extra copies that were set aside stay there.
    let mut gone = 0;
    let tracks: Vec<AlbumTrack> = tracks
        .iter()
        .filter_map(|t| {
            let p = log.now_at(&t.path);
            if set_aside(&p) {
                return None;
            }
            if !p.exists() {
                gone += 1;
                return None;
            }
            // A CD number written by this batch's name fixes is in the tag now.
            let disc = renamed.get(&(p.clone(), Field::Disc)).and_then(|v| v.parse().ok());
            let (disc, disc_was) = match disc {
                Some(d) => (d, d),
                None => (t.disc, t.disc_was),
            };
            Some(AlbumTrack { path: p, disc, disc_was, ..t.clone() })
        })
        .collect();
    if tracks.is_empty() {
        return if gone == 0 {
            Ok(()) // Every track was a duplicate and was set aside.
        } else {
            Err("The album's files aren't there any more (moved or deleted outside Disc Harbor; press Scan to refresh the list)".into())
        };
    }
    let moves = plan_moves(root, &tracks, various, renamed)?;
    // The CD number each track is on goes in its tags (an album of several
    // CDs, or one whose CD numbers came from "CD2" folder names).
    let cds = cd_folders(&tracks);
    let mut problems = Vec::new();
    for t in &tracks {
        let want = wanted_disc(t, cds);
        if want == t.disc_was || want == 0 {
            continue;
        }
        let r = edit_file(&t.path, &|tag| {
            let cur = read_field(tag, Field::Disc, false);
            let new = Some(want.to_string());
            Ok(if cur != new { vec![(Field::Disc, false, cur, new)] } else { Vec::new() })
        });
        match r {
            Ok((changes, kept)) => {
                if let Some(backup) = kept {
                    log.push(Step::WholeFile { path: t.path.clone(), backup });
                }
                for (field, album_artist, before, after) in changes {
                    log.push(Step::Tag { path: t.path.clone(), field, album_artist, before, after });
                }
            }
            Err(e) => problems.push(format!("{}: {e}", t.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default())),
        }
    }
    let mut from_dirs: Vec<PathBuf> = moves.iter().filter_map(|(f, _)| f.parent().map(|p| p.to_path_buf())).collect();
    from_dirs.sort();
    from_dirs.dedup();
    // Pictures go in the album's folder (above its "CD 1", "CD 2"...).
    let to_dir = moves[0].1.parent().map(|p| if cds { p.parent().unwrap_or(p) } else { p }).map(|p| p.to_path_buf()).unwrap_or_default();
    for (from, to) in &moves {
        if !same_path(from, to) {
            move_file(from, to, log)?;
        }
    }
    move_extras(root, &from_dirs, &to_dir, log);
    if problems.is_empty() {
        Ok(())
    } else {
        Err(format!("The album was moved, but the CD number couldn't be written into: {}", problems.join("; ")))
    }
}

/// Where each of an album's files would go, or why it can't be moved.
fn plan_moves(root: &Path, tracks: &[AlbumTrack], various: bool, renamed: &HashMap<(PathBuf, Field), String>) -> Result<Vec<(PathBuf, PathBuf)>, String> {
    // Names after this batch's fixes.
    let now: Vec<AlbumTrack> = tracks
        .iter()
        .map(|t| {
            let mut t = t.clone();
            let get = |f| renamed.get(&(t.path.clone(), f)).cloned();
            if let Some(v) = get(Field::Artist) {
                t.artist = v;
            }
            if let Some(v) = get(Field::Title) {
                t.title = v;
            }
            if let Some(v) = get(Field::Album) {
                t.album = v;
            }
            if let Some(v) = get(Field::Track) {
                t.track = v.parse().unwrap_or(t.track);
            }
            if let Some(v) = get(Field::Disc) {
                t.disc = v.parse().unwrap_or(t.disc);
            }
            t
        })
        .filter(|t| t.path.exists())
        .collect();
    if now.is_empty() {
        return Err("The album's files aren't there any more (moved, or in the Recycle Bin)".into());
    }
    let (artist, various_now) = songs_artist(now.iter().map(|t| (t.artist.as_str(), t.title.as_str(), t.disc, t.track)));
    let various = various || various_now;
    let artist = if various { COMPILATION_FOLDER.to_string() } else { artist };
    // In play order (as the library will sort them), named to list in it.
    let mut now = now;
    now.sort_by(|a, b| (a.disc, if a.track == 0 { u32::MAX } else { a.track }).cmp(&(b.disc, if b.track == 0 { u32::MAX } else { b.track })).then_with(|| library::natural_cmp(&a.title, &b.title)));
    let wanted = album_paths(root, &artist, various, &now);
    // Two copies of a track ("09 Switch.mp3" and "09 Switch (1).mp3"), or a
    // file already where one would go: nothing is overwritten; the extra
    // one gets " (2)" (it then shows up under duplicates). The copy with
    // the plainer name keeps the plain name.
    let mut order: Vec<usize> = (0..now.len()).collect();
    order.sort_by_key(|i| now[*i].path.file_name().map(|n| n.len()).unwrap_or(0));
    let mut taken: HashSet<String> = HashSet::new();
    let mut moves = Vec::new();
    for i in order {
        let t = &now[i];
        let want = wanted[i].clone();
        let mut to = want.clone();
        let mut n = 2;
        while taken.contains(&path_key(&to)) || (to.exists() && !same_path(&t.path, &to)) {
            if n > 99 {
                return Err(format!("{} and many copies of it already exist, so the album was left where it is", want.display()));
            }
            let stem = want.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            let ext = want.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
            to = want.with_file_name(format!("{stem} ({n}){ext}"));
            n += 1;
        }
        taken.insert(path_key(&to));
        moves.push((t.path.clone(), to));
    }
    Ok(moves)
}

/// Pictures and other files go along when the old folder held only this
/// album. One the album's folder already has (each CD's "Folder.jpg" when
/// the CDs are put together) is set aside rather than left behind, so the
/// old folder doesn't stay with only a picture in it.
fn move_extras(root: &Path, from_dirs: &[PathBuf], to_dir: &Path, log: &mut Log) {
    for dir in from_dirs {
        if same_path(dir, to_dir) {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(dir) else { continue };
        let rest: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        if rest.iter().all(|p| p.is_file() && !library::is_music(p)) {
            for p in rest {
                let to = to_dir.join(p.file_name().unwrap_or_default());
                let to = if to.exists() { unique(&aside_path(&p, root)) } else { to };
                let _ = move_file(&p, &to, log);
            }
        }
        remove_empty_up(dir, root, log);
    }
}

/// Where `p` goes in its music folder's set-aside folder (keeping its folders).
fn aside_path(p: &Path, root: &Path) -> PathBuf {
    let rel = p.strip_prefix(root).map(|r| r.to_path_buf()).unwrap_or_else(|_| PathBuf::from(p.file_name().unwrap_or_default()));
    root.join(SET_ASIDE).join(rel)
}

/// `p`, or "name (2).ext" etc. if that's taken.
fn unique(p: &Path) -> PathBuf {
    if !p.exists() {
        return p.to_path_buf();
    }
    let stem = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let ext = p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    (2..1000).map(|n| p.with_file_name(format!("{stem} ({n}){ext}"))).find(|c| !c.exists()).unwrap_or_else(|| p.to_path_buf())
}

/// Move a file (a rename on the same drive: quick even on a NAS), making
/// folders as needed, and log it all.
fn move_file(from: &Path, to: &Path, log: &mut Log) -> Result<(), String> {
    if let Some(dir) = to.parent() {
        let mut made = Vec::new();
        let mut d = Some(dir);
        while let Some(x) = d {
            if x.exists() {
                break;
            }
            made.push(x.to_path_buf());
            d = x.parent();
        }
        std::fs::create_dir_all(dir).map_err(|e| format!("Couldn't make the folder {} ({e})", dir.display()))?;
        for m in made.into_iter().rev() {
            log.push(Step::MadeFolder { path: m });
        }
    }
    std::fs::rename(from, to).map_err(|e| format!("Couldn't move {} ({e})", from.display()))?;
    log.push(Step::Moved { from: from.to_path_buf(), to: to.to_path_buf() });
    Ok(())
}

/// Remove `dir` and its parents (below `root`) while they're empty.
fn remove_empty_up(dir: &Path, root: &Path, log: &mut Log) {
    let mut d = Some(dir);
    while let Some(x) = d {
        if same_path(x, root) || !x.starts_with(root) {
            break;
        }
        if std::fs::remove_dir(x).is_err() {
            break;
        }
        log.push(Step::RemovedFolder { path: x.to_path_buf() });
        d = x.parent();
    }
}

/// Put back everything the newest clean-up did, newest change first.
pub fn undo_last(tx: Sender<CleanEv>, ctx: eframe::egui::Context) {
    std::thread::spawn(move || {
        let send = |ev: CleanEv| {
            let _ = tx.send(ev);
            ctx.request_repaint();
        };
        let Some(path) = last_log() else {
            send(CleanEv::Done("There's no clean-up to undo.".into()));
            return;
        };
        let steps: Vec<Step> = std::fs::read_to_string(&path).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        let (done, problems) = undo_steps(&steps, &|i, n| send(CleanEv::Progress(format!("Putting things back: {i} of {n}"), i as f32 / n.max(1) as f32)));
        // Kept (renamed) in case something needs a second look.
        let _ = std::fs::rename(&path, path.with_extension("undone.json"));
        send(CleanEv::Done(if problems.is_empty() {
            format!("Undone: {done} change{} put back.", plural(done))
        } else {
            format!("Undid {done} change{}; {} couldn't be: {}", plural(done), problems.len(), problems.join("; "))
        }));
    });
}

fn undo_steps(steps: &[Step], progress: &dyn Fn(usize, usize)) -> (usize, Vec<String>) {
    let mut done = 0;
    let mut problems = Vec::new();
    let n = steps.len();
    let whole: HashSet<&PathBuf> = steps.iter().filter_map(|s| if let Step::WholeFile { path, .. } = s { Some(path) } else { None }).collect();
    for (i, s) in steps.iter().rev().enumerate() {
        progress(i + 1, n);
        let r: Result<(), String> = match s {
            Step::Moved { from, to } => {
                if let Some(d) = from.parent() {
                    let _ = std::fs::create_dir_all(d);
                }
                if from.exists() {
                    Err(format!("{} is in the way", from.display()))
                } else {
                    std::fs::rename(to, from).map_err(|e| format!("{} ({e})", to.display()))
                }
            }
            Step::MadeFolder { path } => {
                let _ = std::fs::remove_dir(path);
                Ok(())
            }
            Step::RemovedFolder { path } => std::fs::create_dir_all(path).map_err(|e| format!("{} ({e})", path.display())),
            Step::AddedFile { path } => match std::fs::remove_file(path) {
                Err(e) if path.exists() => Err(format!("{} ({e})", path.display())),
                _ => Ok(()),
            },
            // The whole file comes back from its backup (below) instead.
            Step::Tag { path, .. } if whole.contains(path) => Ok(()),
            Step::Tag { path, field, album_artist, before, after } => edit_file(path, &|tag| {
                let cur = read_field(tag, *field, *album_artist);
                // Only if nothing else changed it since.
                Ok(if cur == *after { vec![(*field, *album_artist, cur, before.clone())] } else { Vec::new() })
            })
            .map(|(_, kept)| {
                if let Some(b) = kept {
                    let _ = std::fs::remove_file(b);
                }
            }),
            Step::WholeFile { path, backup } => {
                // Copied next to the file first, then swapped in.
                let tmp = path.with_extension("dh-tmp");
                std::fs::copy(backup, &tmp)
                    .and_then(|_| std::fs::rename(&tmp, path))
                    .map_err(|e| {
                        let _ = std::fs::remove_file(&tmp);
                        format!("{} ({e}); its backup is {}", path.display(), backup.display())
                    })
            }
        };
        match r {
            Ok(()) => done += 1,
            Err(e) => problems.push(e),
        }
    }
    (done, problems)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tag_editor_writes_every_field_and_refuses_bad_numbers() {
        let dir = std::env::temp_dir().join(format!("dh-tagedit-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("song.flac");
        let tags = vec![("TITLE".to_string(), "M.O.S CD1 02 - Ian Van Dahl - Song.".to_string()), ("ARTIST".to_string(), "Various".to_string())];
        std::fs::write(&path, crate::flacfile::encode(&vec![0i16; 4410 * 2], &tags, None).unwrap()).unwrap();
        let set = TagSet {
            title: Some("Song".into()),
            artist: Some("Ian Van Dahl".into()),
            album_artist: Some("Various Artists".into()),
            album: Some("The Annual 2004".into()),
            track: Some("02".into()),
            disc: Some("1".into()),
            year: Some("2004".into()),
            genre: Some("Dance".into()),
            compilation: Some("1".into()),
        };
        let results = std::cell::RefCell::new(Vec::new());
        write_tags(&[(path.clone(), set)], &|k, r| results.borrow_mut().push((k, r)));
        assert_eq!(results.into_inner(), vec![(0, Ok(()))]);
        let back = read_tags(&path).unwrap();
        assert_eq!(back.compilation.as_deref(), Some("1"));
        let lib = crate::library::load_file(&path).unwrap();
        assert!(lib.compilation && lib.album_artist == "Various Artists", "My Music reads both");
        assert_eq!(back.title.as_deref(), Some("Song"));
        assert_eq!(back.artist.as_deref(), Some("Ian Van Dahl"));
        assert_eq!(back.album_artist.as_deref(), Some("Various Artists"));
        assert_eq!(back.track.as_deref(), Some("2"));
        assert_eq!((back.disc.as_deref(), back.year.as_deref(), back.genre.as_deref()), (Some("1"), Some("2004"), Some("Dance")));
        // A track "number" that isn't one is refused, and nothing changes.
        let bad = TagSet { track: Some("two".into()), title: Some("Other".into()), ..Default::default() };
        let results = std::cell::RefCell::new(Vec::new());
        write_tags(&[(path.clone(), bad)], &|k, r| results.borrow_mut().push((k, r)));
        assert!(results.into_inner()[0].1.is_err());
        assert_eq!(read_tags(&path).unwrap().title.as_deref(), Some("Song"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn deleting_an_album_sets_it_aside_and_undo_puts_it_back() {
        let root = std::env::temp_dir().join(format!("dh-delete-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let album = root.join("Dido").join("No Angel");
        let other = root.join("Dido").join("Life for Rent");
        std::fs::create_dir_all(&album).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        let tracks: Vec<PathBuf> = (1..=3).map(|n| album.join(format!("0{n} Song.mp3"))).collect();
        for p in &tracks {
            std::fs::write(p, b"mp3").unwrap();
        }
        std::fs::write(album.join("folder.jpg"), b"jpg").unwrap();
        std::fs::write(other.join("01 Stay.mp3"), b"mp3").unwrap();
        let mut log = Log::quiet();
        let results = std::cell::RefCell::new(Vec::new());
        set_aside_logged(&tracks, &[root.clone()], &mut log, &|k, r| results.borrow_mut().push((k, r)));
        assert!(results.into_inner().iter().all(|(_, r)| r.is_ok()));
        // In the set-aside folder, by artist and album, cover and all; the
        // album's folder is gone but the artist's other album stays.
        let aside = root.join(SET_ASIDE).join("Dido").join("No Angel");
        assert!(aside.join("01 Song.mp3").exists() && aside.join("03 Song.mp3").exists() && aside.join("folder.jpg").exists());
        assert!(!album.exists() && other.join("01 Stay.mp3").exists());
        // The last track of the other album: its folder (and the artist's) go.
        let mut log2 = Log::quiet();
        set_aside_logged(&[other.join("01 Stay.mp3")], &[root.clone()], &mut log2, &|_, _| {});
        assert!(!other.exists() && !root.join("Dido").exists(), "folders with nothing left go too");
        let (_, problems) = undo_steps(&log2.steps, &|_, _| {});
        assert!(problems.is_empty(), "{problems:?}");
        let (_, problems) = undo_steps(&log.steps, &|_, _| {});
        assert!(problems.is_empty(), "{problems:?}");
        assert!(tracks.iter().all(|p| p.exists()) && album.join("folder.jpg").exists() && other.join("01 Stay.mp3").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_split_album_is_put_together_and_undo_splits_it_again() {
        let root = std::env::temp_dir().join(format!("dh-combine-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let album = root.join("Norah Jones").join("Come Away With Me");
        let disc2 = root.join("Norah Jones").join("Come Away With Me (Disc 2)");
        std::fs::create_dir_all(&album).unwrap();
        std::fs::create_dir_all(&disc2).unwrap();
        std::fs::write(album.join("01 Song.mp3"), b"cd1").unwrap();
        std::fs::write(disc2.join("01 Song.mp3"), b"cd2").unwrap();
        std::fs::write(disc2.join("folder.jpg"), b"jpg").unwrap();
        let mut log = Log::quiet();
        let action = Action::Combine { files: vec![(disc2.join("01 Song.mp3"), album.clone(), 2)], root: root.clone() };
        apply_one(&action, &mut log, &mut HashMap::new()).unwrap();
        // Same file name: the CD number goes in front.
        assert_eq!(std::fs::read(album.join("2-01 Song.mp3")).unwrap(), b"cd2");
        assert_eq!(std::fs::read(album.join("01 Song.mp3")).unwrap(), b"cd1");
        assert!(!disc2.exists(), "the emptied folder goes");
        let (_, problems) = undo_steps(&log.steps, &|_, _| {});
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(std::fs::read(disc2.join("01 Song.mp3")).unwrap(), b"cd2");
        assert!(disc2.join("folder.jpg").exists() && !album.join("2-01 Song.mp3").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn emptying_the_recycle_bin_deletes_only_the_set_aside_folder() {
        let root = std::env::temp_dir().join(format!("dh-bin-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let aside = root.join(SET_ASIDE).join("Dido").join("No Angel");
        std::fs::create_dir_all(&aside).unwrap();
        std::fs::write(aside.join("01 Here With Me.mp3"), b"12345").unwrap();
        std::fs::write(aside.join("folder.jpg"), b"123").unwrap();
        let keep = root.join("Dido").join("Life for Rent").join("01 White Flag.mp3");
        std::fs::create_dir_all(keep.parent().unwrap()).unwrap();
        std::fs::write(&keep, b"mp3").unwrap();
        let dirs = set_aside_dirs(&[root.clone()], &[]);
        assert_eq!(dirs, vec![root.join(SET_ASIDE)]);
        assert_eq!(set_aside_size(&dirs), (2, 8));
        // Never anything but a set-aside folder, even if asked.
        let (n, problems) = empty_set_aside(&[root.join("Dido")], &|_| {});
        assert_eq!((n, problems.len()), (0, 0));
        assert!(keep.exists());
        let (n, problems) = empty_set_aside(&dirs, &|_| {});
        assert_eq!(n, 2, "{problems:?}");
        assert!(!root.join(SET_ASIDE).exists() && keep.exists());
        assert!(set_aside_dirs(&[root.clone()], &[]).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    fn t(artist: &str, title: &str, album: &str, path: &str, no: u32, secs: f64) -> LibTrack {
        LibTrack {
            path: Some(PathBuf::from(path)),
            title: title.into(),
            artist: artist.into(),
            album: album.into(),
            disc_no: 0,
            track_no: no,
            secs,
            kind: "MP3".into(),
            atrac: None,
            size: 1000,
            mtime: 0,
            album_artist: String::new(),
            compilation: false,
            tags_v: library::TAGS_VERSION,
        }
    }

    fn most_used(c: &[(String, usize)]) -> String {
        c[0].0.clone()
    }

    #[test]
    fn repairs_garbled_text() {
        assert_eq!(repair_text("Donâ€™t Know What To Tell Ya").as_deref(), Some("Don’t Know What To Tell Ya"));
        assert_eq!(repair_text("BeyoncÃ©").as_deref(), Some("Beyoncé"));
        assert_eq!(repair_text("Laylo &amp; Bushwacka").as_deref(), Some("Laylo & Bushwacka"));
        assert_eq!(repair_text("Rock &#38; Roll").as_deref(), Some("Rock & Roll"));
        // Garbled twice.
        assert_eq!(repair_text("DonÃ¢â‚¬â„¢t").as_deref(), Some("Don’t"));
        // Fine text is left alone.
        assert_eq!(repair_text("Ångström"), None);
        assert_eq!(repair_text("Björk"), None);
        assert_eq!(repair_text("Simon & Garfunkel"), None);
        assert_eq!(repair_text("Ça Plane Pour Moi"), None);
        // Lost a character on the way, but still clear.
        assert_eq!(repair_text("Donâ’t Know").as_deref(), Some("Don’t Know"));
        // "&nbsp;" stood for a lost letter here; don't guess.
        assert_eq!(repair_text("El p&nbsp;jaro"), None);
    }

    #[test]
    fn different_songs_with_one_songs_tags_are_flagged_not_set_aside() {
        // Ten different recordings a tagging program named after one track,
        // plus one track tagged right, as found in a real library.
        let lens = [214.07, 214.94, 218.15, 208.07, 214.57, 205.71, 203.81, 209.42, 209.79, 214.60];
        let mut lib: Vec<LibTrack> = lens
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let name = if i == 0 { "M:/Sophie Ellis-Bextor/The Annual 2004/1-06 - Music Gets the Best of Me.mp3".to_string() } else { format!("M:/Sophie Ellis-Bextor/The Annual 2004/1-06 - Music Gets the Best of Me ({}).mp3", i + 1) };
                LibTrack { disc_no: 1, size: 6_000_000 + i as u64 * 1000, ..t("Sophie Ellis-Bextor", "Music Gets the Best of Me", "The Annual 2004", &name, 6, *s) }
            })
            .collect();
        lib.push(LibTrack { disc_no: 2, ..t("DJ Pierre", "I'm a Freak", "The Annual 2004", "M:/Sophie Ellis-Bextor/The Annual 2004/2-10 - I'm a Freak.mp3", 10, 300.0) });
        let roots = [PathBuf::from("M:/")];
        let fixes = tag_fixes(&lib, &roots, &mut most_used);
        assert!(fixes.iter().all(|f| f.kind != Kind::Duplicate), "none of them is a copy to set aside");
        let mixed: Vec<&Fix> = fixes.iter().filter(|f| f.kind == Kind::MixedUp).collect();
        assert_eq!(mixed.len(), 1);
        assert!(mixed[0].on && mixed[0].summary.starts_with("10 different recordings in \"The Annual 2004\""));
        let Action::Tags(edits) = &mixed[0].action else { panic!() };
        let titles: Vec<(&str, &str)> = edits.iter().filter(|e| e.field == Field::Title).map(|e| (e.path.to_str().unwrap(), e.new.as_str())).collect();
        assert_eq!(titles.len(), 10);
        assert!(titles[0].0.ends_with("Best of Me.mp3") && titles[0].1 == "Unidentified track 1");
        assert!(titles[1].0.ends_with("(2).mp3") && titles[1].1 == "Unidentified track 2");
        assert!(titles[9].0.ends_with("(10).mp3") && titles[9].1 == "Unidentified track 10");
        assert_eq!(edits.iter().filter(|e| e.field == Field::Artist && e.new == "Unknown artist").count(), 10);
        // Sorting the album: it's a compilation, not Sophie Ellis-Bextor's.
        let moves = reorganise_fixes(&lib, &roots);
        let Action::Reorganise { various, .. } = &moves[0].action else { panic!() };
        assert!(*various);
        // Two versions under one name: told apart, not ticked.
        let pair = vec![
            t("Placebo", "Leni", "Placebo", "M:/Placebo/Placebo/05 - Leni.mp3", 5, 300.0),
            t("Placebo", "Leni", "Placebo", "M:/Placebo/Placebo/05 - Leni (2).mp3", 5, 250.0),
            t("Placebo", "Leni", "Placebo", "M:/Placebo/Placebo/05 - Leni live.mp3", 5, 280.0),
        ];
        let fixes = tag_fixes(&pair, &roots, &mut most_used);
        let mixed: Vec<&Fix> = fixes.iter().filter(|f| f.kind == Kind::MixedUp).collect();
        assert_eq!(mixed.len(), 1);
        assert!(!mixed[0].on);
        let Action::Tags(edits) = &mixed[0].action else { panic!() };
        let new: Vec<&str> = edits.iter().map(|e| e.new.as_str()).collect();
        assert_eq!(new, ["Leni (version 2)", "Leni (version 3)"]);
        // Two versions with other names (a remaster and a demo) are left alone.
        let other_names = vec![
            t("Oasis", "Some Might Say", "Sessions", "M:/Oasis/Sessions/06 - Some Might Say.mp3", 6, 300.0),
            t("Oasis", "Some Might Say", "Sessions", "M:/Oasis/Sessions/06 - Some Might Say demo.mp3", 6, 250.0),
        ];
        assert!(tag_fixes(&other_names, &roots, &mut most_used).iter().all(|f| f.kind != Kind::MixedUp));
        // Two real copies of one song (same length) are still duplicates.
        let copies = vec![
            t("Low", "Canada", "Trust", "M:/Low/Trust/05 - Canada.mp3", 5, 200.0),
            LibTrack { size: 900, ..t("Low", "Canada", "Trust", "M:/Low/Trust/05 - Canada (1).mp3", 5, 200.0) },
        ];
        let fixes = tag_fixes(&copies, &roots, &mut most_used);
        assert_eq!(fixes.iter().filter(|f| f.kind == Kind::Duplicate).count(), 1);
        assert!(fixes.iter().all(|f| f.kind != Kind::MixedUp));
    }

    #[test]
    fn names_stay_readable() {
        assert_eq!(nice_name("\"Pardon Me\" [England]"), "'Pardon Me' [England]");
        assert_eq!(nice_name("(What's The Story) Morning Glory?"), "(What's The Story) Morning Glory");
        assert_eq!(nice_name("Chapter One: Present Day"), "Chapter One - Present Day");
        assert_eq!(nice_name("AC/DC"), "AC-DC");
        assert_eq!(plain_punctuation("blink‐182"), "blink-182");
        assert_eq!(plain_punctuation("Destiny’s Child"), "Destiny's Child");
    }

    #[test]
    fn strips_artist_junk() {
        assert_eq!(strip_artist_junk("*NSYNC").as_deref(), Some("NSYNC"));
        assert_eq!(strip_artist_junk("07. Mumford & Sons").as_deref(), Some("Mumford & Sons"));
        assert_eq!(strip_artist_junk("10 - Artist").as_deref(), Some("Artist"));
        assert_eq!(strip_artist_junk("10,000 Maniacs"), None);
        assert_eq!(strip_artist_junk("2Pac"), None);
        assert_eq!(strip_artist_junk("50 Cent"), None);
        assert_eq!(strip_artist_junk("311"), None);
    }

    #[test]
    fn finds_the_same_artist_spelled_differently() {
        assert_eq!(artist_key("Blink 182"), artist_key("blink-182"));
        assert_eq!(artist_key("Bob Marley and The Wailers"), artist_key("bob marley & the wailers"));
        assert_eq!(artist_key("The Eagles"), artist_key("Eagles"));
        assert_eq!(artist_key("Florence + The Machine"), artist_key("Florence and The Machine"));
        assert_eq!(artist_key("R. Kelly"), artist_key("R Kelly"));
        let lib = vec![
            t("Blink 182", "A", "X", "M/a.mp3", 1, 100.0),
            t("Blink 182", "B", "X", "M/b.mp3", 2, 100.0),
            t("blink-182", "C", "Y", "M/c.mp3", 1, 100.0),
            t("Unknown", "D", "", "M/d.mp3", 1, 100.0),
            t("[unknown]", "E", "", "M/e.mp3", 1, 100.0),
        ];
        let roots = [PathBuf::from("M")];
        let f: Vec<Fix> = tag_fixes(&lib, &roots, &mut most_used).into_iter().filter(|f| f.kind == Kind::ArtistSpelling).collect();
        assert_eq!(f.len(), 1, "placeholders like Unknown aren't merged");
        assert!(f[0].summary.starts_with("blink-182  →  Blink 182"), "{}", f[0].summary);
        // With MusicBrainz's spelling, the others change to it.
        let f: Vec<Fix> = tag_fixes(&lib, &roots, &mut |_| "blink-182".into()).into_iter().filter(|f| f.kind == Kind::ArtistSpelling).collect();
        assert_eq!(f.len(), 1);
        assert!(f[0].summary.starts_with("Blink 182  →  blink-182   (2 tracks)"), "{}", f[0].summary);
    }

    #[test]
    fn tidies_file_name_titles() {
        assert_eq!(tidy_title("05_Missing_You"), Some(("Missing You".into(), Some(5))));
        assert_eq!(tidy_title("00 - Prologue"), Some(("Prologue".into(), Some(0))));
        assert_eq!(tidy_title("12. Song Name"), Some(("Song Name".into(), Some(12))));
        assert_eq!(tidy_title("Some_Song"), Some(("Some Song".into(), None)));
        assert_eq!(tidy_title("1999"), None);
        assert_eq!(tidy_title("99 Red Balloons"), None);
        assert_eq!(tidy_title("19-2000"), None);
        assert_eq!(tidy_title("06 - 18 Wheeler"), Some(("18 Wheeler".into(), Some(6))));
        assert_eq!(tidy_title("Normal Title"), None);
    }

    #[test]
    fn keeps_the_best_copy_of_a_duplicate() {
        let mut a = t("Amy Winehouse", "Back To Black", "Back To Black", "M/Amy/Back To Black/05 Back To Black.mp3", 5, 241.0);
        let b = t("Amy Winehouse", "Back To Black", "Back To Black", "M/Amy/Back To Black/05 Back To Black 1.mp3", 5, 241.5);
        let mut c = t("Amy Winehouse", "Back to Black", "Back To Black", "M/Amy/Back To Black/05 Back to Black.flac", 5, 240.0);
        let d = t("Amy Winehouse", "Back to Black", "Hits 2007", "M/VA/Hits 2007/1-03 Back to Black.mp3", 3, 240.5);
        c.size = 30_000_000;
        a.size = 5_000_000;
        let lib = vec![a, b, c, d];
        let f: Vec<Fix> = tag_fixes(&lib, &[PathBuf::from("M")], &mut most_used).into_iter().filter(|f| f.kind == Kind::Duplicate).collect();
        // The FLAC is kept; the same-album MP3s are set aside; the
        // compilation keeps its own copy (not offered at all).
        assert_eq!(f.len(), 2);
        assert!(f.iter().all(|f| !matches!(&f.action, Action::SetAside { path, .. } if path.extension().unwrap() == "flac" || path.to_string_lossy().contains("Hits 2007"))));
        assert!(f.iter().all(|f| f.on));
    }

    #[test]
    fn compilations_stay_together() {
        let lib = vec![
            t("Fatboy Slim", "Sunset", "The Annual 2000", "M/Old/Annual/01.flac", 1, 100.0),
            t("Spiller", "Groovejet", "The Annual 2000", "M/Old/Annual/02.flac", 2, 100.0),
            t("Moloko", "Sing It Back", "The Annual 2000", "M/Old/Annual/03.flac", 3, 100.0),
            t("Green Day", "She", "Dookie", "M/Green Day/Dookie/Green Day -08- She.mp3", 8, 100.0),
            t("Green Day", "Basket Case", "Dookie", "M/Green Day/Dookie/07 Basket Case.mp3", 7, 100.0),
            t("Green Day", "Longview", "Dookie", "M/Green Day/Dookie/04 Longview.mp3", 4, 100.0),
            t("Green Day feat. Someone", "Bonus", "Dookie", "M/Green Day/Dookie/15 Bonus.mp3", 15, 100.0),
        ];
        let roots = vec![PathBuf::from("M")];
        let f = reorganise_fixes(&lib, &roots);
        let annual = f.iter().find(|f| f.summary.starts_with("The Annual 2000")).unwrap();
        let Action::Reorganise { root, tracks, various } = &annual.action else { panic!() };
        assert!(various);
        let groovejet = tracks.iter().find(|t| t.title == "Groovejet").unwrap();
        assert_eq!(
            reorganised_path(root, "Various Artists", true, groovejet),
            Path::new("M").join("Various Artists").join("The Annual 2000").join("02 - Spiller - Groovejet.flac")
        );
        let dookie = f.iter().find(|f| f.summary.starts_with("Dookie")).unwrap();
        let Action::Reorganise { root, tracks, various } = &dookie.action else { panic!() };
        assert!(!various, "a guest on one track doesn't make it a compilation");
        let she = tracks.iter().find(|t| t.title == "She").unwrap();
        assert_eq!(reorganised_path(root, "Green Day", false, she), Path::new("M").join("Green Day").join("Dookie").join("08 - She.mp3"));
    }

    #[test]
    fn finds_empty_folders_only_and_undoes() {
        let root = std::env::temp_dir().join(format!("dh-empty-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("Music/Album/Scans")).unwrap();
        std::fs::write(root.join("Music/Album/song.mp3"), b"x").unwrap();
        std::fs::create_dir_all(root.join("New folder")).unwrap();
        std::fs::create_dir_all(root.join("Old/Deeper/Deepest")).unwrap();
        let cancel = AtomicBool::new(false);
        let fixes = empty_folder_fixes(&root, &cancel, &mut |_| {});
        assert_eq!(fixes.len(), 3, "{:?}", fixes.iter().map(|f| &f.summary).collect::<Vec<_>>());
        let mut log = Log::quiet();
        let mut renamed = HashMap::new();
        for f in &fixes {
            apply_one(&f.action, &mut log, &mut renamed).unwrap();
        }
        assert!(!root.join("Old").exists() && !root.join("New folder").exists() && !root.join("Music/Album/Scans").exists());
        assert!(root.join("Music/Album/song.mp3").exists());
        let (_, problems) = undo_steps(&log.steps, &|_, _| {});
        assert!(problems.is_empty());
        assert!(root.join("Old/Deeper/Deepest").exists() && root.join("New folder").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn changes_tags_safely_and_undoes() {
        let dir = std::env::temp_dir().join(format!("dh-tags-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let samples: Vec<i16> = (0..44100 * 2).map(|i| ((i * 13) % 500) as i16).collect();
        let tags = vec![
            ("TITLE".to_string(), "05_Missing_You".to_string()),
            ("ARTIST".to_string(), "*NSYNC".to_string()),
            ("ALBUM".to_string(), "Hits".to_string()),
        ];
        let path = dir.join("song.flac");
        std::fs::write(&path, crate::flacfile::encode(&samples, &tags, None).unwrap()).unwrap();
        let lib = vec![crate::library::load_file(&path).unwrap()];
        let fixes = tag_fixes(&lib, &[dir.clone()], &mut most_used);
        let mut log = Log::quiet();
        let mut renamed = HashMap::new();
        let mut applied = 0;
        for f in fixes.iter().filter(|f| matches!(f.kind, Kind::ArtistJunk | Kind::FileNameTitle)) {
            apply_one(&f.action, &mut log, &mut renamed).unwrap();
            applied += 1;
        }
        assert_eq!(applied, 2);
        let m = crate::audio::read_meta(&path).unwrap();
        assert_eq!((m.title.as_str(), m.artist.as_str(), m.track_no), ("Missing You", "NSYNC", 5));
        assert!(!dir.join("song.flac.dh-tmp").exists());
        // The sound is untouched.
        assert_eq!(crate::audio::decode_to_cd_pcm(&path).unwrap(), samples);
        let (_, problems) = undo_steps(&log.steps, &|_, _| {});
        assert!(problems.is_empty(), "{problems:?}");
        let m = crate::audio::read_meta(&path).unwrap();
        assert_eq!((m.title.as_str(), m.artist.as_str(), m.track_no), ("05_Missing_You", "*NSYNC", 0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Applies the suggested title fixes to a copy of the saved library (in
    /// memory only) and lists every album whose play order would change,
    /// then checks sorted file names follow the play order.
    /// Run by hand: cargo test order_after_title_fixes -- --ignored --nocapture
    #[test]
    #[ignore]
    fn order_after_title_fixes() {
        let lib = crate::library::load_cache();
        let roots = crate::library::Settings::load().folders;
        let fixes = tag_fixes(&lib, &roots, &mut most_used);
        let mut after = lib.clone();
        let index: HashMap<PathBuf, usize> = lib.iter().enumerate().filter_map(|(i, t)| t.path.clone().map(|p| (p, i))).collect();
        let mut touched: HashSet<String> = HashSet::new();
        for f in fixes.iter().filter(|f| f.kind == Kind::FileNameTitle) {
            let Action::Tags(edits) = &f.action else { continue };
            for e in edits {
                let i = index[&e.path];
                touched.insert(library::album_folder(&lib[i]));
                match e.field {
                    Field::Title => after[i].title = e.new.clone(),
                    Field::Track => after[i].track_no = e.new.parse().unwrap(),
                    _ => {}
                }
            }
        }
        let order = |l: &[LibTrack]| -> HashMap<String, (String, Vec<usize>)> {
            library::group_by_album(l)
                .into_iter()
                .flat_map(|g| g.albums.into_iter().map(move |a| (g.name.clone(), a)))
                .filter_map(|(name, a)| {
                    let folder = library::album_folder(&l[*a.tracks.first()?]);
                    Some((format!("{folder}|{name}"), (name, a.tracks)))
                })
                .collect()
        };
        let (b, a) = (order(&lib), order(&after));
        let show = |l: &[LibTrack], i: usize| format!("[d{} t{}] {}", l[i].disc_no, l[i].track_no, l[i].title);
        let mut changed = 0;
        let mut albums: Vec<&String> = b.keys().filter(|k| touched.iter().any(|f| k.starts_with(&format!("{f}|")))).collect();
        albums.sort();
        println!("albums with title fixes: {}", albums.len());
        for k in albums {
            let (name, before) = &b[k];
            let Some((_, now)) = a.get(k) else {
                println!("!! {name}: album grouping changed");
                continue;
            };
            if before != now {
                changed += 1;
                println!("\n## {name} ({} tracks) {k}", before.len());
                for (x, y) in before.iter().zip(now.iter()).take(60) {
                    println!("   {:<55} | {}", show(&lib, *x), show(&after, *y));
                }
            } else {
                println!("   same order: {name} ({} tracks)", before.len());
            }
        }
        println!("\nalbums whose order changes: {changed}");
        // The books: their tracks now, and the file names sorting would give.
        for want in ["Command Authority", "Rainbow Six", "Red Storm Rising"] {
            for g in library::group_by_album(&after).into_iter().filter(|g| g.name == want) {
                for a in &g.albums {
                    println!("\n## {want} by {} ({} tracks)", a.name, a.tracks.len());
                    for (n, i) in a.tracks.iter().enumerate() {
                        if n < 6 || n % 20 == 0 || n + 3 > a.tracks.len() || lib[*i].disc_no != lib[a.tracks[n.saturating_sub(1)]].disc_no {
                            println!("   {:<45} {}", show(&after, *i), lib[*i].path.as_ref().unwrap().display());
                        }
                    }
                }
            }
        }
        let moves = reorganise_fixes(&after, &roots);
        for f in &moves {
            let Action::Reorganise { root, tracks, various } = &f.action else { continue };
            if !["Command Authority", "Rainbow Six", "Red Storm Rising"].iter().any(|b| tracks[0].album.contains(b)) {
                continue;
            }
            let artist = album_artist(&tracks.iter().map(|t| t.artist.as_str()).collect::<Vec<_>>()).0;
            let (paths, by_place) = album_paths_how(root, &artist, *various, tracks);
            let mut by_name: Vec<usize> = (0..paths.len()).collect();
            by_name.sort_by_key(|i| paths[*i].file_name().unwrap().to_string_lossy().to_lowercase());
            let same = by_name.iter().copied().eq(0..paths.len());
            println!("\nsort {}: file names list in play order: {same} (numbered by place: {by_place})", f.summary);
            for (t, to) in tracks.iter().zip(&paths).take(4).chain(tracks.iter().zip(&paths).skip(paths.len().saturating_sub(2))) {
                println!("   {} -> {}", t.path.display(), to.display());
            }
        }
    }

    /// Asks MusicBrainz about some songs of the saved library that have no
    /// album (DISC_HARBOR_FIND_ALBUMS songs, default 8), changing nothing.
    /// Run by hand: cargo test albums_for_my_songs -- --ignored --nocapture
    #[test]
    #[ignore]
    /// Lists the album-name fixes for the real library (reads the saved
    /// library only; nothing is changed).
    fn album_names_for_my_library() {
        let lib = crate::library::load_cache();
        let roots = crate::library::Settings::load().folders;
        let tracks: Vec<&LibTrack> = lib.iter().filter(|t| t.path.as_deref().is_some_and(|p| !library::set_aside(p)) && t.atrac.is_none()).collect();
        let fixes = albums::album_fixes(&tracks, &roots);
        for k in [Kind::DiscInAlbum, Kind::AlbumName, Kind::SplitAlbum] {
            let list: Vec<&Fix> = fixes.iter().filter(|f| f.kind == k).collect();
            println!("\n== {} ({})", k.label(), list.len());
            for f in list {
                println!("{} {}", if f.on { "[x]" } else { "[ ]" }, f.summary);
            }
        }
    }

    #[test]
    #[ignore]
    fn albums_for_my_songs() {
        let lib = crate::library::load_cache();
        let songs = songs_without_album(&lib);
        let n: usize = std::env::var("DISC_HARBOR_FIND_ALBUMS").ok().and_then(|s| s.parse().ok()).unwrap_or(8);
        println!("{} songs without an album", songs.len());
        let step = (songs.len() / n.max(1)).max(1);
        for s in songs.iter().step_by(step).take(n) {
            let fit = |t: &str| title_fit(&s.title, t);
            let same = |a: &str| same_artist_loosely(&s.artist, a);
            match crate::lookup::album_for_song(&s.title, &s.artist, s.secs, &fit, &same, &|m| println!("   ({m})")) {
                Ok(Some(m)) => {
                    let f = album_fix(s, &m);
                    println!("[{}] {}\n      {}", if f.on { "x" } else { " " }, f.summary, f.detail.replace('\n', "\n      "));
                }
                Ok(None) => println!("[-] {} - {}: no album found", s.artist, s.title),
                Err(e) => println!("[!] {e}"),
            }
        }
    }

    /// Lists the set-aside songs that would go back into their albums, and
    /// the duplicates now suggested (reads only; changes nothing).
    /// Run by hand: cargo test put_back_for_my_library -- --ignored --nocapture
    #[test]
    #[ignore]
    fn put_back_for_my_library() {
        let lib = crate::library::load_cache();
        let roots = crate::library::Settings::load().folders;
        let saved = crate::library::load_cache_all();
        let saved: HashMap<&Path, &LibTrack> = saved.iter().filter_map(|t| Some((t.path.as_deref()?, t))).collect();
        let files = set_aside_files(&roots, &AtomicBool::new(false));
        let mut read_from_files = 0;
        let fixes = put_back_fixes(&lib, &files, &mut |p| {
            saved.get(p).map(|t| (*t).clone()).or_else(|| {
                read_from_files += 1;
                crate::library::load_file(p)
            })
        });
        println!("{} set-aside files ({read_from_files} read from the drive); {} to put back:", files.len(), fixes.len());
        for f in &fixes {
            println!("[{}] {}\n      {}", if f.on { "x" } else { " " }, f.summary, f.detail.replace('\n', "\n      "));
        }
        let d: Vec<Fix> = tag_fixes(&lib, &roots, &mut most_used).into_iter().filter(|f| f.kind == Kind::Duplicate).collect();
        println!("\nduplicates now: {} ({} in another folder of the same album)", d.len(), d.iter().filter(|f| f.summary.contains("another folder")).count());
        for f in d.iter().filter(|f| f.summary.contains("another folder")).take(10) {
            println!("   {}\n      {}", f.summary, f.detail.replace('\n', "\n      "));
        }
    }

    /// Lists what a scan of the saved library would suggest (reads nothing
    /// else, changes nothing). Run by hand: cargo test suggestions_for_my -- --ignored --nocapture
    #[test]
    #[ignore]
    fn suggestions_for_my_library() {
        let mut lib = crate::library::load_cache();
        let roots = crate::library::Settings::load().folders;
        // With DISC_HARBOR_WMA set: the WMA music too, as the scan adds it.
        if std::env::var("DISC_HARBOR_WMA").is_ok() {
            for root in &roots {
                let (_, wma) = folder_walk(root, &AtomicBool::new(false), &mut |_| {}, false);
                lib.extend(wma.iter().filter_map(|p| crate::library::load_wma(p)));
            }
        }
        let fixes = tag_fixes(&lib, &roots, &mut most_used);
        let pick = std::env::var("DISC_HARBOR_SHOW").unwrap_or_default().to_lowercase();
        for k in Kind::ALL {
            let list: Vec<&Fix> = fixes.iter().filter(|f| f.kind == k).collect();
            println!("== {} : {} ({} ticked)", k.label(), list.len(), list.iter().filter(|f| f.on).count());
            for f in list.iter().filter(|f| pick.is_empty() || format!("{} {}", f.summary, f.detail).to_lowercase().contains(&pick)).take(12) {
                println!("   [{}] {}", if f.on { "x" } else { " " }, f.summary);
                if !pick.is_empty() {
                    println!("      {}", f.detail.replace('\n', "\n      "));
                }
            }
        }
        let r = reorganise_fixes(&lib, &roots);
        println!("== reorganise: {} albums", r.len());
        let pick = std::env::var("DISC_HARBOR_SHOW").unwrap_or_default().to_lowercase();
        for f in r.iter().filter(|f| pick.is_empty() || f.summary.to_lowercase().contains(&pick)).take(if pick.is_empty() { 8 } else { 40 }) {
            println!("   {}", f.summary);
            if !pick.is_empty() {
                println!("      {}", f.detail.replace('\n', "\n      "));
                if let Action::Reorganise { root, tracks, various } = &f.action {
                    let artist = f.summary.rsplit("→").next().and_then(|s| s.trim().split('\\').next()).unwrap_or("").to_string();
                    let cds = cd_folders(tracks);
                    for (t, to) in tracks.iter().zip(album_paths(root, &artist, *various, tracks)) {
                        println!("        disc {}→{} {} | {}", t.disc_was, wanted_disc(t, cds), to.strip_prefix(root).unwrap_or(&to).display(), t.path.display());
                    }
                }
            }
        }
    }

    /// How many artists the Artists view lists before and after reading the
    /// album artist and compilation tags (re-reads the tracks of artists with
    /// one or two songs; changes nothing).
    #[test]
    #[ignore]
    fn lone_artists_in_my_library() {
        let mut lib = crate::library::load_cache();
        let o = crate::library::ArtistOptions::default();
        let before = crate::library::group_by_artist(&lib, o);
        let small: Vec<usize> = before.iter().filter(|g| g.key != crate::library::COMPILATIONS_KEY && g.count <= 2).flat_map(|g| g.albums.iter().flat_map(|a| a.tracks.clone())).collect();
        println!("artists: {} ({} with one or two songs, {} songs)", before.len(), before.iter().filter(|g| g.count <= 2).count(), small.len());
        // Their albums' other tracks too, so a compilation is seen whole.
        let albums: HashSet<(String, String)> = small.iter().map(|i| (lib[*i].album.to_lowercase(), library::album_folder(&lib[*i]))).collect();
        for t in lib.iter_mut() {
            if albums.contains(&(t.album.to_lowercase(), library::album_folder(t))) {
                if let Some(n) = t.path.as_deref().and_then(crate::library::load_file) {
                    *t = n;
                }
            }
        }
        let after = crate::library::group_by_artist(&lib, o);
        println!("after: {} artists ({} with one or two songs)", after.len(), after.iter().filter(|g| g.count <= 2).count());
        let gone: Vec<&str> = before.iter().map(|g| g.name.as_str()).filter(|n| !after.iter().any(|g| g.name == *n)).collect();
        println!("no longer listed ({}): {}", gone.len(), gone.iter().take(40).copied().collect::<Vec<_>>().join(", "));
        let still: Vec<String> = after.iter().filter(|g| g.count <= 2 && g.key != crate::library::COMPILATIONS_KEY).take(25).map(|g| format!("{} [{}]", g.name, g.albums.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join("; "))).collect();
        println!("still with one or two songs: {}", still.join(" | "));
    }

    /// Prints the album artist and compilation flag of the saved library's
    /// tracks whose album or folder contains DISC_HARBOR_SHOW (only reads).
    #[test]
    #[ignore]
    fn album_artist_tags_of_my_album() {
        use lofty::file::TaggedFileExt;
        let pick = std::env::var("DISC_HARBOR_SHOW").unwrap_or_default().to_lowercase();
        for t in crate::library::load_cache().iter().filter(|t| t.album.to_lowercase().contains(&pick) || t.path.as_ref().is_some_and(|p| p.to_string_lossy().to_lowercase().contains(&pick))).take(30) {
            let p = t.path.clone().unwrap();
            let flag = lofty::probe::Probe::open(&p).ok().and_then(|x| x.options(parse_options()).read().ok()).and_then(|tf| tf.tags().iter().find_map(|tag| tag.get_string(lofty::prelude::ItemKey::FlagCompilation).map(|s| s.to_string())));
            let mine = crate::library::load_file(&p).map(|t| (t.album_artist, t.compilation));
            if std::env::var_os("DISC_HARBOR_ALL_TAGS").is_some() {
                println!("{:?}", crate::audio::all_tags(&p).into_iter().filter(|(k, _, _)| !k.starts_with("APIC")).collect::<Vec<_>>());
            }
            println!("{} | album artist {:?} | compilation {:?} | My Music reads {:?}", p.display(), read_tags(&p).and_then(|s| s.album_artist), flag, mine);
        }
    }

    /// Lists the saved library's tracks whose album or folder contains
    /// DISC_HARBOR_SHOW (reads nothing else, changes nothing).
    #[test]
    #[ignore]
    fn tracks_of_my_album() {
        let pick = std::env::var("DISC_HARBOR_SHOW").unwrap_or_default().to_lowercase();
        let lib = crate::library::load_cache();
        for t in lib.iter().filter(|t| t.album.to_lowercase().contains(&pick) || t.path.as_ref().is_some_and(|p| p.to_string_lossy().to_lowercase().contains(&pick))) {
            println!("disc {} track {:>2} | {} | {} - {} | {}", t.disc_no, t.track_no, t.album, t.artist, t.title, t.path.as_ref().map(|p| p.display().to_string()).unwrap_or_default());
        }
    }

    /// Tries every tag fix the library still needs on local copies (the
    /// originals are only read) and every album move as a dry run, and
    /// lists why the ones that fail fail.
    /// Run by hand: cargo test why_fixes_fail -- --ignored --nocapture
    #[test]
    #[ignore]
    fn why_fixes_fail() {
        let lib = crate::library::load_cache();
        let roots = crate::library::Settings::load().folders;
        let fixes = tag_fixes(&lib, &roots, &mut most_used);
        for k in Kind::ALL {
            println!("still suggested: {}: {}", k.label(), fixes.iter().filter(|f| f.kind == k).count());
        }
        let dir = std::env::temp_dir().join(format!("dh-why-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut reasons: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut n = 0;
        let mut tried = 0;
        for f in &fixes {
            let Action::Tags(edits) = &f.action else { continue };
            tried += 1;
            let mut map: HashMap<PathBuf, PathBuf> = HashMap::new();
            for e in edits {
                if map.contains_key(&e.path) {
                    continue;
                }
                n += 1;
                let ext = e.path.extension().map(|x| x.to_string_lossy().to_string()).unwrap_or_default();
                let c = dir.join(format!("{n}.{ext}"));
                if let Err(err) = std::fs::copy(&e.path, &c) {
                    reasons.entry(format!("can't read: {err}")).or_default().push(e.path.display().to_string());
                }
                map.insert(e.path.clone(), c);
            }
            let local: Vec<TagEdit> = edits.iter().map(|e| TagEdit { path: map[&e.path].clone(), ..e.clone() }).collect();
            if let Err(err) = apply_one(&Action::Tags(local), &mut Log::quiet(), &mut HashMap::new()) {
                for line in err.lines() {
                    let why = line.split_once(": ").map(|x| x.1).unwrap_or(line);
                    let short: String = why.chars().take(90).collect();
                    reasons.entry(short).or_default().push(format!("{} | {}", f.summary, edits[0].path.display()));
                }
            }
            for c in map.values() {
                let _ = std::fs::remove_file(c);
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
        let moves = reorganise_fixes(&lib, &roots);
        for f in &moves {
            if let Action::Reorganise { root, tracks, various } = &f.action {
                if let Err(e) = plan_moves(root, tracks, *various, &HashMap::new()) {
                    let short: String = e.chars().take(60).collect();
                    let key = if short.contains("already exists") { "album move: a file is already there".to_string() } else if e.contains("would both be called") { "album move: same name".to_string() } else { format!("album move: {short}") };
                    reasons.entry(key).or_default().push(format!("{} | {e}", f.summary));
                }
            }
        }
        println!("tag fixes tried: {tried}; albums checked: {}", moves.len());
        for (why, list) in &reasons {
            println!("\n## {why}  [{}]", list.len());
            for s in list.iter().take(40) {
                println!("   {s}");
            }
        }
    }

    fn book(path: &str, title: &str, disc: u32, no: u32) -> LibTrack {
        LibTrack { disc_no: disc, ..t("Tom Clancy", title, "The Book", path, no, 600.0) }
    }

    fn order_of(lib: &[LibTrack]) -> Vec<String> {
        let g = library::group_by_album(lib);
        g[0].albums[0].tracks.iter().map(|i| lib[*i].path.as_ref().unwrap().display().to_string()).collect()
    }

    #[test]
    fn an_album_split_over_two_folders_is_made_whole() {
        let roots = vec![PathBuf::from("M:/")];
        let mut lib = vec![
            // The stray copy has the plainer, better-ranked name on purpose.
            t("Christina Aguilera", "Intro (Back To Basics)", "Back To Basics [Disc 1]", "M:/Stray/Intro.mp3", 1, 107.0),
            // Already set aside earlier: never kept, never suggested.
            t("Christina Aguilera", "Intro (Back To Basics)", "Back To Basics [Disc 1]", &format!("M:/{SET_ASIDE}/Christina Aguilera/Back To Basics/01 Intro.mp3"), 1, 107.0),
        ];
        for (n, title) in ["Intro (Back To Basics)", "Makes Me Wanna Pray", "Back In The Day"].iter().enumerate() {
            lib.push(t("Christina Aguilera", title, "Back To Basics [Disc 1]", &format!("M:/Christina Aguilera/Back To Basics [Disc 1]/{:02} - {title} (album copy).mp3", n + 1), n as u32 + 1, 107.0 + n as f64 * 100.0));
        }
        let fixes: Vec<Fix> = tag_fixes(&lib, &roots, &mut most_used).into_iter().filter(|f| f.kind == Kind::Duplicate).collect();
        assert_eq!(fixes.len(), 1, "{fixes:?}");
        assert!(fixes[0].on);
        let Action::SetAside { path, .. } = &fixes[0].action else { panic!() };
        assert_eq!(path, Path::new("M:/Stray/Intro.mp3"), "the album's own copy is kept");
        assert!(library::set_aside(Path::new(&format!("M:/{SET_ASIDE}/x.mp3"))));
    }

    #[test]
    fn songs_an_album_lost_are_put_back_and_never_taken_again() {
        let roots = vec![PathBuf::from("M:/")];
        let summer = |album: &str, path: &str, no: u32| t("Deftones", "My Own Summer (Shove It)", album, path, no, 215.0);
        let mut lib: Vec<LibTrack> = (2..=4).map(|n| t("Deftones", &format!("Song {n}"), "Around The Fur", &format!("M:/Deftones/Around The Fur/{n:02} - Song {n}.mp3"), n, 200.0)).collect();
        lib.push(summer("The Matrix", "M:/Various Artists/The Matrix/09 - Deftones - My Own Summer (Shove It).mp3", 9));
        for (n, a) in ["Marilyn Manson", "Ministry", "Rob Zombie"].iter().enumerate() {
            lib.push(t(a, "Other", "The Matrix", &format!("M:/Various Artists/The Matrix/0{n} - x.mp3"), n as u32 + 1, 200.0));
        }
        // An album track and a soundtrack copy aren't duplicates.
        assert!(tag_fixes(&lib, &roots, &mut most_used).iter().all(|f| f.kind != Kind::Duplicate));
        // Set aside earlier: the album's copy (put back) and a soundtrack copy (the soundtrack still has one).
        let lost = PathBuf::from(format!("M:/{SET_ASIDE}/Deftones/Around The Fur/01 My Own Summer (Shove It).mp3"));
        let extra = PathBuf::from(format!("M:/{SET_ASIDE}/Various Artists/The Matrix/09 Deftones - My Own Summer.mp3"));
        let tags: HashMap<PathBuf, LibTrack> = [(lost.clone(), summer("Around The Fur", "x", 1)), (extra.clone(), summer("The Matrix", "x", 9))].into_iter().collect();
        let fixes = put_back_fixes(&lib, &[lost.clone(), extra], &mut |p| tags.get(p).cloned());
        assert_eq!(fixes.len(), 1, "{fixes:?}");
        assert!(fixes[0].on);
        let Action::PutBack { from, to } = &fixes[0].action else { panic!() };
        assert_eq!(from, &lost);
        assert_eq!(to, Path::new("M:/Deftones/Around The Fur/01 - My Own Summer (Shove It).mp3"));
    }

    #[test]
    fn songs_without_an_album_are_read_sensibly() {
        let mut a = t("", "Everclear - father of mine", "", "M:/Unknown Artist/Unknown Album/x.mp3", 0, 233.5);
        a.album.clear();
        let mut b = t("07. Mumford & Sons", "Little Lion Man (Live At Shep", "", "M:/y.mp3", 0, 250.0);
        b.album.clear();
        let mut c = t("", "Track 01", "", "M:/z.mp3", 0, 250.0);
        c.album.clear();
        let songs = songs_without_album(&[a, b, c, t("Band", "Song", "Has Album", "M:/w.mp3", 1, 10.0)]);
        assert_eq!(songs.len(), 2);
        assert_eq!((songs[0].artist.as_str(), songs[0].title.as_str()), ("Everclear", "father of mine"));
        assert_eq!((songs[1].artist.as_str(), songs[1].title.as_str()), ("Mumford & Sons", "Little Lion Man (Live At Shep"));
        assert!(same_title_loosely("Little Lion Man (Live At Shep", "Little Lion Man (Live at Shepherd's Bush)").0);
        assert!(!same_title_loosely("Torn", "Tornado").0, "short titles must match exactly");
        assert!(same_artist_loosely("Detinys Child", "Destiny's Child"));
        assert!(same_artist_loosely("Erythmics", "Eurythmics"));
        assert!(!same_artist_loosely("Blur", "Bush"));
    }

    #[test]
    fn picks_the_artists_own_album_from_musicbrainz() {
        let rel = |id: &str, title: &str, kind: &str, secondary: &[&str], date: &str, by: &str, number: &str| {
            serde_json::json!({
                "id": id, "title": title, "status": "Official", "date": date,
                "artist-credit": [{"name": by}],
                "release-group": {"primary-type": kind, "secondary-types": secondary},
                "media": [{"position": 1, "track": [{"number": number}]}]
            })
        };
        let v = serde_json::json!({"recordings": [
            {"score": 100, "title": "Father of Mine", "length": 233000, "artist-credit": [{"name": "Everclear"}], "releases": [
                rel("a", "Now 41", "Album", &["Compilation"], "1998-11-01", "Various Artists", "5"),
                rel("b", "Father of Mine", "Single", &[], "1998-01-01", "Everclear", "1"),
                rel("c", "So Much for the Afterglow", "Album", &[], "1997-10-07", "Everclear", "8"),
                rel("d", "Ten Years Gone: The Best of Everclear", "Album", &["Compilation"], "2004-03-09", "Everclear", "3"),
            ]},
            {"score": 100, "title": "Father of Mine (live)", "length": 250000, "artist-credit": [{"name": "Everclear"}], "releases": [
                rel("e", "Live", "Album", &[], "1990-01-01", "Everclear", "2"),
            ]}
        ]});
        let m = crate::lookup::parse_album_match(&v, 233.5, &|t| title_fit("father of mine", t), &|a| same_artist_loosely("Everclear", a)).unwrap();
        assert_eq!((m.album.as_str(), m.track, m.year.as_str()), ("So Much for the Afterglow", 8, "1997"));
        let mut song = t("", "Everclear - father of mine", "", "M:/x.mp3", 0, 233.5);
        song.album.clear();
        let s = &songs_without_album(&[song])[0];
        let fix = album_fix(s, &m);
        assert!(fix.on, "{fix:?}");
        let Action::Tags(edits) = &fix.action else { panic!() };
        let get = |f: Field| edits.iter().find(|e| e.field == f).map(|e| e.new.as_str());
        assert_eq!(get(Field::Album), Some("So Much for the Afterglow"));
        assert_eq!(get(Field::Artist), Some("Everclear"));
        assert_eq!(get(Field::Title), Some("Father of Mine"));
        assert_eq!(get(Field::Track), Some("8"));
        // A different length isn't ticked.
        let long = Song { secs: 300.0, ..s.clone() };
        assert!(!album_fix(&long, &m).on);
    }

    #[test]
    fn title_fixes_keep_a_book_in_order() {
        // Numbered only in the titles, counting from 00.
        let lib: Vec<LibTrack> = ["00 - Prologue", "01 - Chapter One", "02 - Chapter Two", "10 - Chapter Ten", "11 - 1984 Revisited"]
            .iter()
            .enumerate()
            .map(|(n, title)| book(&format!("M:/Book/{n}.mp3"), title, 0, 0))
            .collect();
        let before = order_of(&lib);
        let fixes = title_fixes(&lib);
        assert_eq!(fixes.len(), 5);
        assert!(fixes.iter().all(|f| f.on), "{fixes:?}");
        let mut after = lib.clone();
        for f in &fixes {
            let Action::Tags(edits) = &f.action else { panic!() };
            for e in edits {
                let t = after.iter_mut().find(|t| t.path.as_ref() == Some(&e.path)).unwrap();
                match e.field {
                    Field::Title => t.title = e.new.clone(),
                    Field::Track => t.track_no = e.new.parse().unwrap(),
                    _ => {}
                }
            }
        }
        assert_eq!(order_of(&after), before, "the prologue stays first");
        assert_eq!(after[0].track_no, 1);
        assert_eq!(after[4].title, "1984 Revisited");
        // A fix that would move a track (only some titles numbered) isn't ticked.
        let mixed = vec![book("M:/B/a.mp3", "(Intro)", 0, 0), book("M:/B/b.mp3", "01 - Chapter One", 0, 0)];
        assert!(title_fixes(&mixed).iter().all(|f| !f.on));
    }

    #[test]
    fn sorted_books_list_in_play_order() {
        let root = Path::new("M");
        let part = |title: &str, disc: u32, no: u32| AlbumTrack { path: PathBuf::from(format!("M/x/{title}.mp3")), artist: "Tom Clancy".into(), title: title.into(), album: "Red Storm Rising".into(), disc, track: no, multi_disc: true, disc_was: disc };
        // Parts sharing a chapter number, and over 99 tracks.
        let mut tracks: Vec<AlbumTrack> = (1..=12).map(|n| part(&format!("The Slow Fuse {n}"), 0, 1)).collect();
        tracks.extend((1..=120).map(|n| part(&format!("Chapter {n}"), 1, n)));
        let (paths, by_place) = album_paths_how(root, "Tom Clancy", false, &tracks);
        assert!(by_place, "parts 10-12 would list before part 2");
        let mut names: Vec<String> = paths.iter().map(|p| p.file_name().unwrap().to_string_lossy().to_lowercase()).collect();
        let play = names.clone();
        names.sort();
        assert_eq!(names, play);
        assert!(play[0].starts_with("001 - "), "{}", play[0]);
        // An ordinary two-CD album keeps its CD-track numbers.
        let cd: Vec<AlbumTrack> = (1..=2).flat_map(|d| (1..=12).map(move |n| (d, n))).map(|(d, n)| part(&format!("Song {d} {n}"), d, n)).collect();
        let (paths, by_place) = album_paths_how(root, "Tom Clancy", false, &cd);
        assert!(!by_place);
        // An ordinary two-CD album: a folder for each CD.
        assert_eq!(paths[12], Path::new("M").join("Tom Clancy").join("Red Storm Rising").join("CD 2").join("01 - Song 2 1.mp3"));
    }

    #[test]
    fn sorting_a_two_cd_album_writes_its_cd_numbers_and_undo_puts_it_back() {
        let root = std::env::temp_dir().join(format!("dh-cds-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut tracks = Vec::new();
        for (folder, cd) in [("Hits", 1u32), ("Hits (CD2)", 2)] {
            let dir = root.join("Various").join(folder);
            std::fs::create_dir_all(&dir).unwrap();
            for n in 1..=2u32 {
                let path = dir.join(if n == 1 { "01 Song.flac".to_string() } else { format!("0{n} Song.flac") });
                let title = if n == 1 { format!("Song {cd}") } else { format!("Song {cd}-{n}") };
                let tags = vec![("TITLE".to_string(), title.clone()), ("ARTIST".to_string(), format!("Singer {cd}")), ("ALBUM".to_string(), "Hits".to_string())];
                std::fs::write(&path, crate::flacfile::encode(&vec![0i16; 4410 * 2], &tags, None).unwrap()).unwrap();
                tracks.push(AlbumTrack { path, artist: format!("Singer {cd}"), title, album: "Hits".into(), disc: cd, track: n, multi_disc: true, disc_was: 0 });
            }
        }
        std::fs::write(root.join("Various").join("Hits").join("folder.jpg"), b"jpg").unwrap();
        let mut log = Log::quiet();
        reorganise_album(&root, &tracks, true, &mut log, &HashMap::new()).unwrap();
        let album = root.join(COMPILATION_FOLDER).join("Hits");
        let cd2 = album.join("CD 2").join("01 - Singer 2 - Song 2.flac");
        assert!(album.join("CD 1").join("01 - Singer 1 - Song 1.flac").exists() && cd2.exists());
        assert_eq!(read_tags(&cd2).unwrap().disc.as_deref(), Some("2"));
        assert!(album.join("folder.jpg").exists(), "the picture goes in the album's folder, not a CD's");
        let (_, problems) = undo_steps(&log.steps, &|_, _| {});
        assert!(problems.is_empty(), "{problems:?}");
        let back = root.join("Various").join("Hits (CD2)").join("01 Song.flac");
        assert!(back.exists());
        assert_eq!(read_tags(&back).unwrap().disc, None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_album_in_cd_folders_becomes_one_folder_with_a_folder_per_cd() {
        let roots = vec![PathBuf::from("M:/")];
        let mut lib = Vec::new();
        // As earlier clean-ups left it: CD 1 in one folder, CDs 2 and 3 in
        // "(CD2)" / "(CD3)" folders, the tags with no CD numbers.
        for (folder, cd) in [("The Sixties Album (variousartiststhesixtiesalbum (discs))", 1), ("The Sixties Album (CD2)", 2), ("The Sixties Album (CD3)", 3)] {
            for n in 1..=3 {
                let mut t = book(&format!("M:/Various Artists/{folder}/{n:02} - Song {cd}-{n}.mp3"), &format!("Song {cd}-{n}"), 0, n);
                t.album = "The Sixties Album".into();
                t.artist = format!("Singer {cd}{n}");
                lib.push(t);
            }
        }
        let fixes = reorganise_fixes(&lib, &roots);
        assert_eq!(fixes.len(), 1, "{:?}", fixes.iter().map(|f| &f.summary).collect::<Vec<_>>());
        let Action::Reorganise { root, tracks, various } = &fixes[0].action else { panic!() };
        let paths = album_paths(root, "Various Artists", *various, tracks);
        let album = Path::new("M:/").join("Various Artists").join("The Sixties Album");
        assert_eq!(paths[0], album.join("CD 1").join("01 - Singer 11 - Song 1-1.mp3"));
        assert_eq!(paths[3], album.join("CD 2").join("01 - Singer 21 - Song 2-1.mp3"));
        assert_eq!(paths[8], album.join("CD 3").join("03 - Singer 33 - Song 3-3.mp3"));
        // Each track's CD number goes in its tags.
        assert_eq!(tracks.iter().map(|t| wanted_disc(t, true)).collect::<Vec<_>>(), vec![1, 1, 1, 2, 2, 2, 3, 3, 3]);
        assert!(fixes[0].summary.contains("3 CDs"), "{}", fixes[0].summary);
    }

    #[test]
    fn cd_numbers_in_album_names_make_one_album_and_another_of_that_name_is_kept_apart() {
        let roots = vec![PathBuf::from("M:/")];
        let mut lib = Vec::new();
        // The set: "The Sixties Album CD 1", "(CD2)", "(CD3)", each numbered 1-3.
        for (name, cd) in [("The Sixties Album CD 1", 1), ("The Sixties Album (CD2)", 2), ("The Sixties Album (CD3)", 3)] {
            for n in 1..=3 {
                let mut t = book(&format!("M:/Various Artists/{name}/{n:02} - Song {cd}-{n}.mp3"), &format!("Song {cd}-{n}"), 0, n);
                t.album = name.into();
                t.artist = format!("Singer {cd}{n}");
                lib.push(t);
            }
        }
        // A different album of the same name, with a copy of one of its songs,
        // in a folder an earlier clean-up named badly.
        for (n, title) in [(1, "Sugar Sugar"), (2, "Wild Thing"), (2, "Wild Thing (version 2)")] {
            let mut t = book(&format!("M:/Various Artists/The Sixties Album (the sixties album (the sixties album))/{title}.mp3"), title, 1, n);
            t.album = "The Sixties Album".into();
            t.artist = format!("Band {n}");
            lib.push(t);
        }
        let fixes = reorganise_fixes(&lib, &roots);
        let mut folders: Vec<String> = Vec::new();
        for f in &fixes {
            let Action::Reorganise { root, tracks, various } = &f.action else { panic!() };
            for (p, t) in album_paths(root, "Various Artists", *various, tracks).iter().zip(tracks) {
                let rel = p.strip_prefix("M:/Various Artists").unwrap().parent().unwrap().to_string_lossy().replace('\\', "/");
                assert!(!rel.contains("sixties album ("), "{rel}");
                folders.push(format!("{rel}|{}", wanted_disc(t, cd_folders(tracks))));
            }
        }
        folders.sort();
        folders.dedup();
        assert_eq!(
            folders,
            vec!["The Sixties Album (2)|1", "The Sixties Album/CD 1|1", "The Sixties Album/CD 2|2", "The Sixties Album/CD 3|3"],
            "{:?}",
            fixes.iter().map(|f| &f.summary).collect::<Vec<_>>()
        );
    }

    #[test]
    fn copies_keep_their_numbers_and_a_file_per_cd_book_stays_in_one_folder() {
        let root = Path::new("M");
        let t = |title: &str, disc: u32, no: u32, file: &str| AlbumTrack { path: PathBuf::from(format!("M/A/X/{file}.mp3")), artist: "A".into(), title: title.into(), album: "X".into(), disc, track: no, multi_disc: false, disc_was: disc };
        // "Cry" and its copy "Cry (version 2)" share track 2: not a clash.
        let album = vec![t("Go", 1, 1, "a"), t("Cry", 1, 2, "b"), t("Cry (version 2)", 1, 2, "c"), t("Stop", 1, 3, "d")];
        assert!(fits_one_album(&album, false));
        let (paths, by_place) = album_paths_how(root, "A", false, &album);
        assert!(!by_place);
        assert_eq!(paths[2].file_name().unwrap(), "02 - Cry (version 2).mp3");
        // Already numbered by place: left as it is.
        let placed: Vec<AlbumTrack> = album.iter().enumerate().map(|(n, a)| AlbumTrack { path: PathBuf::from("M").join("A").join("X").join(format!("0{} - {}.mp3", n + 1, a.title)), ..a.clone() }).collect();
        let (paths, _) = album_paths_how(root, "A", false, &placed);
        assert!(paths.iter().zip(&placed).all(|(p, a)| same_path(p, &a.path)), "{paths:?}");
        // A book of one file per CD: no folder per file.
        let book: Vec<AlbumTrack> = (1..=5).map(|d| t(&format!("X - CD {d}"), d, 1, &format!("X - CD {d}"))).collect();
        assert!(!cd_folders(&book));
    }

    #[test]
    fn a_books_cd_folders_are_never_mixed_together() {
        let roots = vec![PathBuf::from("M:/")];
        // Two CD folders, both numbered 1-3 with no CD number: kept apart.
        let mut lib = Vec::new();
        for cd in ["Book CD A", "Book CD B"] {
            for n in 1..=3 {
                lib.push(book(&format!("M:/Clancy/{cd}/{n}.mp3"), &format!("{cd} part {n}"), 0, n));
            }
        }
        let fixes = reorganise_fixes(&lib, &roots);
        let folders: HashSet<PathBuf> = fixes
            .iter()
            .flat_map(|f| {
                let Action::Reorganise { root, tracks, various } = &f.action else { panic!() };
                album_paths(root, "Tom Clancy", *various, tracks).into_iter().map(|p| p.parent().unwrap().to_path_buf())
            })
            .collect();
        assert_eq!(folders.len(), 2, "{folders:?}");
        // With CD numbers they fit together: one folder, in CD order.
        for (i, t) in lib.iter_mut().enumerate() {
            t.disc_no = 1 + i as u32 / 3;
        }
        let fixes = reorganise_fixes(&lib, &roots);
        assert_eq!(fixes.len(), 1);
        let Action::Reorganise { root, tracks, various } = &fixes[0].action else { panic!() };
        let names: Vec<String> = album_paths(root, "Tom Clancy", *various, tracks).iter().map(|p| p.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/")).collect();
        assert!(names[0].ends_with("CD 1/01 - Book CD A part 1.mp3"), "{}", names[0]);
        assert!(names[3].ends_with("CD 2/01 - Book CD B part 1.mp3"), "{}", names[3]);
    }

    #[test]
    fn finds_a_second_tag_stacked_after_the_first() {
        let mut b = b"ID3\x03\x00\x00\x00\x00\x00\x14".to_vec();
        b.extend([7u8; 10]);
        b.extend([0u8; 10]); // padding
        b.extend(b"ID3\x04\x00\x00\x00\x00\x00\x05abcde");
        b.extend(b"\xff\xfb\x90\x00music");
        assert_eq!(stacked_id3(&b), Some((30, 45)));
        let mut one = b"ID3\x03\x00\x00\x00\x00\x00\x02xx".to_vec();
        one.extend(b"\xff\xfb\x90\x00music");
        assert_eq!(stacked_id3(&one), None);
        assert_eq!(stacked_id3(b"\xff\xfb\x90\x00"), None);
    }

    #[test]
    fn mends_text_without_a_byte_order_mark() {
        let frame = |id: &[u8], data: &[u8]| [id, &(data.len() as u32).to_be_bytes()[..], &[0, 0], data].concat();
        let body = [
            frame(b"TIT2", b"\x01L\0i\0o\0n\0"),
            frame(b"TALB", b"\x01"),
            frame(b"COMM", b"\x01eng\0\0T\0r\0y\0"),
            frame(b"TPE1", b"\x01\xff\xfeO\0k\0"),
            vec![0; 16],
        ]
        .concat();
        let n = body.len();
        let mut file = b"ID3\x03\x00\x00".to_vec();
        file.extend([0, 0, (n >> 7) as u8, (n & 0x7f) as u8]);
        file.extend(&body);
        file.extend(b"\xff\xfbmusic");
        let out = add_missing_boms(&file).unwrap();
        let s = &out[10..];
        assert_eq!(&s[..21], &frame(b"TIT2", b"\x01\xff\xfeL\0i\0o\0n\0")[..]);
        assert!(!out.windows(4).any(|w| w == b"TALB"), "the empty album is dropped");
        let has = |pat: &[u8]| out.windows(pat.len()).any(|w| w == pat);
        assert!(has(b"\x01eng\0\0\xff\xfeT\0r\0y\0"));
        assert!(has(b"\x01\xff\xfeO\0k\0"), "good text is kept as it is");
        assert!(out.ends_with(b"\xff\xfbmusic"));
        assert_eq!(id3_len(&out).unwrap() + 7, out.len());
        assert_eq!(add_missing_boms(&out), None, "nothing more to mend");
    }

    #[test]
    fn blank_comment_languages_are_mended() {
        use lofty::tag::{ItemKey, ItemValue, Tag, TagItem, TagType};
        let mut tag = Tag::new(TagType::Id3v2);
        let mut c = TagItem::new(ItemKey::Comment, ItemValue::Text("PhatNoise".into()));
        c.set_lang([0, 0, 0]);
        tag.push(c);
        mend_languages(&mut tag);
        assert!(tag.items().all(|i| i.lang() == b"XXX"));
        assert_eq!(tag.items().count(), 1);
    }

    #[test]
    fn other_languages_various_artists_and_multi_artist_tags() {
        assert_eq!(album_artist(&["Blandade Artister"; 5]), (COMPILATION_FOLDER.to_string(), true));
        assert_eq!(album_artist(&["Calvin Harris and Nicky Romero;Calvin Harris"]).0, "Calvin Harris and Nicky Romero");
    }

    #[test]
    fn two_copies_of_a_track_dont_stop_an_album_moving() {
        let root = std::env::temp_dir().join(format!("dh-dup-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("Old")).unwrap();
        let track = |file: &str, no: u32, title: &str| {
            let p = root.join("Old").join(file);
            std::fs::write(&p, file.as_bytes()).unwrap();
            AlbumTrack { path: p, artist: "Sugababes".into(), title: title.into(), album: "Angels".into(), disc: 0, track: no, multi_disc: false, disc_was: 0 }
        };
        let tracks = vec![track("09 Switch (1).mp3", 9, "Switch"), track("09 Switch.mp3", 9, "Switch"), track("10 Shape.mp3", 10, "Shape")];
        // Something already where one track would go.
        std::fs::create_dir_all(root.join("Sugababes/Angels")).unwrap();
        std::fs::write(root.join("Sugababes/Angels/10 - Shape.mp3"), b"other").unwrap();
        let mut log = Log::quiet();
        reorganise_album(&root, &tracks, false, &mut log, &HashMap::new()).unwrap();
        let read = |p: &str| std::fs::read_to_string(root.join(p)).unwrap();
        assert_eq!(read("Sugababes/Angels/09 - Switch.mp3"), "09 Switch.mp3", "the plainer name keeps the plain name");
        assert_eq!(read("Sugababes/Angels/09 - Switch (2).mp3"), "09 Switch (1).mp3");
        assert_eq!(read("Sugababes/Angels/10 - Shape.mp3"), "other", "nothing is overwritten");
        assert_eq!(read("Sugababes/Angels/10 - Shape (2).mp3"), "10 Shape.mp3");
        let (_, problems) = undo_steps(&log.steps, &|_, _| {});
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(std::fs::read_to_string(root.join("Old/09 Switch (1).mp3")).unwrap(), "09 Switch (1).mp3");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn fixes_from_an_older_scan_follow_moved_files() {
        let root = std::env::temp_dir().join(format!("dh-follow-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("A")).unwrap();
        std::fs::create_dir_all(root.join("Empty")).unwrap();
        let old = root.join("A/01.mp3");
        std::fs::write(&old, b"x").unwrap();
        let mut log = Log::quiet();
        // An earlier clean-up set it aside.
        apply_one(&Action::SetAside { path: old.clone(), root: root.clone() }, &mut log, &mut HashMap::new()).unwrap();
        assert!(set_aside(&log.now_at(&old)));
        // The same fix again, from the old list: already done.
        apply_one(&Action::SetAside { path: old.clone(), root: root.clone() }, &mut log, &mut HashMap::new()).unwrap();
        // An album whose only track was set aside: nothing to move.
        let t = AlbumTrack { path: old.clone(), artist: "B".into(), title: "T".into(), album: "C".into(), disc: 0, track: 1, multi_disc: false, disc_was: 0 };
        apply_one(&Action::Reorganise { root: root.clone(), tracks: vec![t], various: false }, &mut log, &mut HashMap::new()).unwrap();
        // A folder that was empty at the scan but is in use again stays.
        std::fs::write(root.join("Empty/new.mp3"), b"y").unwrap();
        apply_one(&Action::RemoveFolders(vec![root.join("Empty")]), &mut log, &mut HashMap::new()).unwrap();
        assert!(root.join("Empty/new.mp3").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Copies real files (DISC_HARBOR_CLEAN_FILES, separated by "|") to a
    /// temporary folder and fixes the copies; the originals are only read.
    /// Run by hand: cargo test real_files_fix -- --ignored --nocapture
    #[test]
    #[ignore]
    fn real_files_fix_on_copies() {
        let list = std::env::var("DISC_HARBOR_CLEAN_FILES").unwrap_or_default();
        let dir = std::env::temp_dir().join(format!("dh-real-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (n, src) in list.split('|').filter(|p| !p.is_empty()).enumerate() {
            let src = Path::new(src);
            let copy = dir.join(format!("{n}.{}", src.extension().unwrap().to_string_lossy()));
            std::fs::copy(src, &copy).unwrap();
            let before = crate::library::load_file(&copy).unwrap();
            let audio_before = crate::audio::decode_to_cd_pcm(&copy).unwrap();
            let edits = vec![
                TagEdit { path: copy.clone(), field: Field::Artist, old: before.artist.clone(), new: format!("{} (fixed)", before.artist) },
                TagEdit { path: copy.clone(), field: Field::Album, old: before.album.clone(), new: "Fixed Album".into() },
            ];
            let mut log = Log::quiet();
            let r = apply_one(&Action::Tags(edits), &mut log, &mut HashMap::new());
            let after = crate::library::load_file(&copy).unwrap();
            let same_audio = crate::audio::decode_to_cd_pcm(&copy).unwrap() == audio_before;
            println!("{}\n  before: {:?} / {:?} / {:?}\n  apply: {r:?}\n  after:  {:?} / {:?} / {:?}  same audio: {same_audio}", src.display(), before.title, before.artist, before.album, after.title, after.artist, after.album);
            assert!(same_audio, "the audio must never change");
            let (_, problems) = undo_steps(&log.steps, &|_, _| {});
            let undone = crate::library::load_file(&copy).unwrap();
            println!("  undone: {:?} / {:?} / {:?}  problems: {problems:?}", undone.title, undone.artist, undone.album);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn moves_albums_and_sets_duplicates_aside_then_undoes() {
        let root = std::env::temp_dir().join(format!("dh-move-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("Messy")).unwrap();
        for f in ["01.mp3", "02.mp3", "cover.jpg"] {
            std::fs::write(root.join("Messy").join(f), f.as_bytes()).unwrap();
        }
        let p1 = root.join("Messy/01.mp3").display().to_string();
        let p2 = root.join("Messy/02.mp3").display().to_string();
        let lib = vec![t("Band", "One", "First", &p1, 1, 100.0), t("Band", "Two", "First", &p2, 2, 100.0)];
        let roots = vec![root.clone()];
        let fixes = reorganise_fixes(&lib, &roots);
        assert_eq!(fixes.len(), 1);
        let mut log = Log::quiet();
        apply_one(&fixes[0].action, &mut log, &mut HashMap::new()).unwrap();
        assert!(root.join("Band/First/01 - One.mp3").exists());
        assert!(root.join("Band/First/cover.jpg").exists(), "the picture goes along");
        assert!(!root.join("Messy").exists(), "the old folder is removed once empty");
        let one = root.join("Band/First/01 - One.mp3");
        apply_one(&Action::SetAside { path: one, root: root.clone() }, &mut log, &mut HashMap::new()).unwrap();
        assert!(root.join(SET_ASIDE).join("Band/First/01 - One.mp3").exists());
        let (_, problems) = undo_steps(&log.steps, &|_, _| {});
        assert!(problems.is_empty(), "{problems:?}");
        assert!(root.join("Messy/01.mp3").exists() && root.join("Messy/cover.jpg").exists());
        assert!(!root.join("Band").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn album_names_match_without_their_extras() {
        assert_eq!(album_base("The Gift Of Game"), "thegiftofgame");
        assert_eq!(album_base("Silver Side Up [Bonus Track]"), album_base("Silver Side Up"));
        assert_eq!(album_base("Now 39 (Disc 2)"), "now39");
        assert_eq!(album_base("Trust (Deluxe Edition) [Remastered]"), "trust");
        // A title that is all brackets keeps its words.
        assert_eq!(album_base("(What's the Story) Morning Glory?"), "whatsthestorymorningglory");
    }

    #[test]
    fn albums_without_covers_are_listed_once_and_shared_folders_left_out() {
        let lib = vec![
            t("Low", "Amazing Grace", "Trust", "M:/Low/Trust/01.mp3", 1, 434.0),
            t("Low", "Candy Girl", "Trust", "M:/Low/Trust/02.mp3", 2, 200.0),
            // Two albums in one folder: a cover.jpg would show for both.
            t("Mix", "One", "Album A", "M:/Loose/a.mp3", 1, 200.0),
            t("Mix", "Two", "Album B", "M:/Loose/b.mp3", 1, 200.0),
            t("Band", "Song", "Unknown Album", "M:/Band/Unknown/x.mp3", 1, 200.0),
            t("Has", "Pic", "Covered", "M:/Has/Covered/01.mp3", 1, 200.0),
            t("Old", "Copy", "Trust", "M:/_Set aside by Disc Harbor/Low/Trust/01.mp3", 1, 434.0),
        ];
        let mut looked = Vec::new();
        let wants = albums_needing_covers(&lib, &mut |p| {
            looked.push(p.to_path_buf());
            p.starts_with("M:/Has")
        });
        assert_eq!(wants.len(), 1, "{wants:?}");
        assert_eq!(wants[0].album, "Trust");
        assert_eq!(wants[0].artist, "Low");
        assert_eq!(wants[0].track, PathBuf::from("M:/Low/Trust/01.mp3"));
        // One look per album, none for the set-aside copy.
        assert!(looked.iter().all(|p| !set_aside(p)));
    }

    #[test]
    fn a_found_cover_is_saved_beside_the_album_and_undo_removes_it() {
        let root = std::env::temp_dir().join(format!("dh-cover-save-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let disc = root.join("Band").join("Set").join("CD1");
        std::fs::create_dir_all(&disc).unwrap();
        let track = disc.join("01.mp3");
        std::fs::write(&track, b"not really music").unwrap();
        let mut log = Log::quiet();
        let jpeg = vec![0xFF, 0xD8, 0xFF, 0xE0, 1, 2, 3];
        save_cover(&track, &|| Ok(jpeg.clone()), &mut log).unwrap();
        // A CD folder's cover goes with the whole set.
        let saved = root.join("Band").join("Set").join("cover.jpg");
        assert_eq!(std::fs::read(&saved).unwrap(), jpeg);
        // Once there, it isn't fetched again.
        save_cover(&track, &|| Err("asked twice".into()), &mut log).unwrap();
        assert_eq!(log.steps.len(), 1);
        let (done, problems) = undo_steps(&log.steps, &|_, _| {});
        assert_eq!((done, problems.len()), (1, 0));
        assert!(!saved.exists() && track.exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Lists (changes nothing) the empty folders found under DISC_HARBOR_EMPTY_ROOT.
    /// Run: cargo test --release empty_folders_in -- --ignored --nocapture
    #[test]
    #[ignore]
    fn empty_folders_in() {
        let root = PathBuf::from(std::env::var("DISC_HARBOR_EMPTY_ROOT").expect("set DISC_HARBOR_EMPTY_ROOT"));
        for f in empty_folder_fixes(&root, &AtomicBool::new(false), &mut |_| {}) {
            println!("{}", f.summary);
        }
    }

    #[test]
    fn folders_with_only_windows_leftovers_count_as_empty() {
        let root = std::env::temp_dir().join(format!("dh-leftovers-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let gone = root.join("Eminem").join("The_Slim_Shady_");
        let deeper = gone.join("Scans");
        std::fs::create_dir_all(&deeper).unwrap();
        for f in ["AlbumArtSmall.jpg", "AlbumArt_{0519563B-EB6F}_Large.jpg", "Thumbs.db"] {
            std::fs::write(gone.join(f), b"picture").unwrap();
        }
        std::fs::write(deeper.join("desktop.ini"), b"[x]").unwrap();
        // A CD's old folder with only its cover left: no music either.
        let pic = root.join("Various Artists").join("Trance Nation (Disc 2)");
        std::fs::create_dir_all(&pic).unwrap();
        std::fs::write(pic.join("cover.jpg"), b"picture").unwrap();
        let hits = root.join("Various Artists").join("Hits");
        std::fs::create_dir_all(&hits).unwrap();
        std::fs::write(hits.join("01.mp3"), b"music").unwrap();
        // Kept: an album with music (WMA too), and a folder of photos is
        // found but not ticked.
        let album = root.join("Eminem").join("Encore");
        std::fs::create_dir_all(&album).unwrap();
        std::fs::write(album.join("01.mp3"), b"music").unwrap();
        std::fs::write(album.join("Thumbs.db"), b"x").unwrap();
        let wma = root.join("Euphoria CD 2");
        std::fs::create_dir_all(&wma).unwrap();
        std::fs::write(wma.join("01 Revolution.wma"), b"music").unwrap();
        std::fs::write(wma.join("Folder.jpg"), b"picture").unwrap();
        let photos = root.join("Photos");
        std::fs::create_dir_all(&photos).unwrap();
        for n in 1..=3 {
            std::fs::write(photos.join(format!("IMG_{n}.jpg")), b"photo").unwrap();
        }

        let (fixes, wma_found) = folder_walk(&root, &AtomicBool::new(false), &mut |_| {}, true);
        let summaries: Vec<&String> = fixes.iter().map(|f| &f.summary).collect();
        assert_eq!(fixes.len(), 3, "{summaries:?}");
        assert_eq!(wma_found, vec![wma.join("01 Revolution.wma")]);
        let slim = fixes.iter().find(|f| f.summary.contains("The_Slim_Shady_")).unwrap();
        assert!(slim.summary.contains("4 hidden files") && slim.on, "{}", slim.summary);
        let cd2 = fixes.iter().find(|f| f.summary.contains("Disc 2")).unwrap();
        assert!(cd2.summary.contains("only cover.jpg left") && cd2.on, "{}", cd2.summary);
        let ph = fixes.iter().find(|f| f.summary.contains("Photos")).unwrap();
        assert!(!ph.on, "{}", ph.summary);

        let mut log = Log::quiet();
        apply_one(&slim.action, &mut log, &mut HashMap::new()).unwrap();
        apply_one(&cd2.action, &mut log, &mut HashMap::new()).unwrap();
        assert!(!gone.exists() && !pic.exists());
        let aside = root.join(SET_ASIDE).join("Eminem").join("The_Slim_Shady_");
        assert!(aside.join("AlbumArtSmall.jpg").exists() && aside.join("Scans").join("desktop.ini").exists());
        assert!(root.join(SET_ASIDE).join("Various Artists").join("Trance Nation (Disc 2)").join("cover.jpg").exists());
        assert!(album.join("01.mp3").exists() && wma.join("Folder.jpg").exists());

        let (_, problems) = undo_steps(&log.steps, &|_, _| {});
        assert!(problems.is_empty(), "{problems:?}");
        assert!(gone.join("AlbumArtSmall.jpg").exists() && deeper.join("desktop.ini").exists() && pic.join("cover.jpg").exists());
        assert!(!aside.exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn songs_with_no_album_join_the_album_in_their_folder() {
        let roots = vec![PathBuf::from("M:/")];
        let dir = "M:/Euphoria CD 1/Euphoria CD1";
        let mut lib = Vec::new();
        for (n, album) in [(1, "Euphoria CD1"), (2, "Euphoria CD1"), (3, ""), (4, ""), (5, "Euphoria CD1")] {
            let mut t = book(&format!("{dir}/0{n} Song {n}.wma"), &format!("Song {n}"), 0, n);
            t.album = album.into();
            t.artist = format!("DJ {n}");
            lib.push(t);
        }
        // A song with no album whose number is taken: not this album's.
        let mut stray = book(&format!("{dir}/Other.wma"), "Other", 0, 2);
        stray.album = String::new();
        lib.push(stray);
        let fixes = albums::folder_mate_fixes(&lib);
        assert_eq!(fixes.len(), 1);
        let Action::Tags(edits) = &fixes[0].action else { panic!() };
        let albums: Vec<(&str, Field, &str)> = edits.iter().map(|e| (e.path.file_name().unwrap().to_str().unwrap(), e.field, e.new.as_str())).collect();
        assert_eq!(albums, vec![("03 Song 3.wma", Field::Album, "Euphoria"), ("03 Song 3.wma", Field::Disc, "1"), ("04 Song 4.wma", Field::Album, "Euphoria"), ("04 Song 4.wma", Field::Disc, "1")]);
        // And they're sorted with it.
        let moves = reorganise_fixes(&lib, &roots);
        let sorted: usize = moves.iter().filter(|f| f.summary.starts_with("Euphoria")).map(|f| if let Action::Reorganise { tracks, .. } = &f.action { tracks.len() } else { 0 }).sum();
        assert_eq!(sorted, 5, "{:?}", moves.iter().map(|f| &f.summary).collect::<Vec<_>>());
    }

    #[test]
    fn joining_cds_leaves_no_folder_behind_with_only_a_cover() {
        let root = std::env::temp_dir().join(format!("dh-cdcovers-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut tracks = Vec::new();
        for cd in 1..=2u32 {
            let dir = root.join("Various Artists").join(format!("Rock Anthems (Disc {cd})"));
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("Folder.jpg"), format!("cover {cd}")).unwrap();
            for n in 1..=2u32 {
                let path = dir.join(format!("0{n} Song.flac"));
                let tags = vec![("TITLE".to_string(), format!("Song {cd}-{n}")), ("ARTIST".to_string(), format!("Band {n}")), ("ALBUM".to_string(), "Rock Anthems".to_string())];
                std::fs::write(&path, crate::flacfile::encode(&vec![0i16; 4410 * 2], &tags, None).unwrap()).unwrap();
                tracks.push(AlbumTrack { path, artist: format!("Band {n}"), title: format!("Song {cd}-{n}"), album: "Rock Anthems".into(), disc: cd, track: n, multi_disc: true, disc_was: cd });
            }
        }
        let mut log = Log::quiet();
        reorganise_album(&root, &tracks, true, &mut log, &HashMap::new()).unwrap();
        let album = root.join(COMPILATION_FOLDER).join("Rock Anthems");
        assert!(album.join("CD 2").join("02 - Band 2 - Song 2-2.flac").exists());
        assert_eq!(std::fs::read_to_string(album.join("Folder.jpg")).unwrap(), "cover 1");
        // CD 2's own copy of the cover went into the set-aside folder, and its folder is gone.
        assert!(!root.join("Various Artists").join("Rock Anthems (Disc 2)").exists());
        assert!(!root.join("Various Artists").join("Rock Anthems (Disc 1)").exists());
        let (_, problems) = undo_steps(&log.steps, &|_, _| {});
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(std::fs::read_to_string(root.join("Various Artists").join("Rock Anthems (Disc 2)").join("Folder.jpg")).unwrap(), "cover 2");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_wma_album_gets_its_cd_number_written_and_undo_puts_it_back() {
        let root = std::env::temp_dir().join(format!("dh-wma-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = root.join("Euphoria CD 1").join("Euphoria CD1");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("01 Loneliness.wma");
        std::fs::write(&path, crate::asf::tests::sample("Loneliness", "Tomcraft", "Euphoria CD1", 1)).unwrap();
        let before = std::fs::read(&path).unwrap();
        let t = crate::library::load_wma(&path).unwrap();
        assert_eq!((t.album.as_str(), t.artist.as_str(), t.track_no), ("Euphoria CD1", "Tomcraft", 1));
        let edit = TagEdit { path: path.clone(), field: Field::Album, old: "Euphoria CD1".into(), new: "Euphoria".into() };
        let mut log = Log::quiet();
        let mut renamed = HashMap::new();
        apply_one(&Action::Tags(vec![edit]), &mut log, &mut renamed).unwrap();
        assert_eq!(crate::library::load_wma(&path).unwrap().album, "Euphoria");
        // Sorted, it goes in the album's folder with its CD number in its tags.
        let track = AlbumTrack { path: path.clone(), artist: "Tomcraft".into(), title: "Loneliness".into(), album: "Euphoria".into(), disc: 1, track: 1, multi_disc: false, disc_was: 0 };
        let mut t2 = track.clone();
        t2.path = dir.join("02 Pistol Whip.wma");
        std::fs::write(&t2.path, crate::asf::tests::sample("Pistol Whip", "Talla", "Euphoria CD1", 2)).unwrap();
        let mut t3 = t2.clone();
        t3.path = root.join("Euphoria CD 2").join("01 Revolution.wma");
        std::fs::create_dir_all(root.join("Euphoria CD 2")).unwrap();
        std::fs::write(&t3.path, crate::asf::tests::sample("Revolution", "BK", "Euphoria CD2", 1)).unwrap();
        (t2.title, t2.artist, t2.track) = ("Pistol Whip".into(), "Talla".into(), 2);
        (t3.title, t3.artist, t3.track, t3.disc) = ("Revolution".into(), "BK".into(), 1, 2);
        reorganise_album(&root, &[track, t2, t3], true, &mut log, &renamed).unwrap();
        let moved = root.join(COMPILATION_FOLDER).join("Euphoria").join("CD 2").join("01 - BK - Revolution.wma");
        assert!(moved.exists());
        assert_eq!(crate::library::load_wma(&moved).unwrap().disc_no, 2);
        assert!(!root.join("Euphoria CD 1").exists(), "the nested folders are gone");
        let (_, problems) = undo_steps(&log.steps, &|_, _| {});
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(std::fs::read(&path).unwrap(), before);
        let _ = std::fs::remove_dir_all(&root);
    }
}
