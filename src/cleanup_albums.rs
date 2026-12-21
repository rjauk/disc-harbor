//! Album names, for "Clean up library":
//! - CD numbers in album names ("Come Away With Me (Disc 2)") or in folder
//!   names ("Rarities CD2") go into the CD number tag;
//! - names copied from a download's folder
//!   ("Cee-Lo.Green-The.Lady.Killer-(Retail)-2010-[NoFS]") are made readable;
//! - one album spelled several ways ("Anthems 90s", "Anthems: 90s") gets one name;
//! - one album split over several folders (a track saved on its own
//!   elsewhere) is put back together, when the track numbers show they
//!   belong together.

use super::*;

/// What a download's folder name adds that isn't part of the album's name.
const RELEASE_JUNK: [&str; 20] = [
    "retail", "web", "webflac", "cdm", "cdr", "cds", "proper", "advance", "promo", "flac", "mp3", "320", "256", "192", "v0", "v2", "vbr", "cbr", "repack", "internal",
];

/// A download-style album name made readable, if it is one: no spaces,
/// words joined by dots or underscores, parts by "-", ending in the release's
/// year and group. "Cee-Lo.Green-The.Lady.Killer-(Retail)-2010-[NoFS]" with
/// an artist "Cee-Lo Green" is ("The Lady Killer", true); `true`: the
/// artist's name was found in front and taken off (else the parts are kept,
/// joined by " - ").
pub fn tidy_release_name(name: &str, artists: &[String]) -> Option<(String, bool)> {
    let s = name.trim();
    if s.contains(' ') || (s.matches('.').count() < 2 && s.matches('_').count() < 2) {
        return None;
    }
    let spaced = s.replace(['.', '_'], " ");
    // Initials ("J.O.S.E.", "S.C.I.E.N.C.E.") are a name, not a download's.
    if spaced.split([' ', '-']).filter(|w| w.chars().filter(|c| c.is_alphabetic()).count() >= 2).count() < 2 {
        return None;
    }
    let junk = |p: &str| {
        let inner = p.trim_matches(['(', ')', '[', ']', '{', '}']).trim().to_lowercase();
        let bracketed = p.starts_with(['(', '[', '{']);
        (bracketed && !inner.contains(' ')) || RELEASE_JUNK.contains(&inner.as_str()) || (inner.len() == 4 && inner.parse::<u32>().is_ok_and(|y| (1950..2040).contains(&y)))
    };
    let parts: Vec<String> = spaced
        .split('-')
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty())
        .enumerate()
        .filter(|(i, p)| *i == 0 || !junk(p))
        .map(|(_, p)| p)
        .collect();
    if parts.is_empty() {
        return None;
    }
    // The artist in front ("Cee-Lo Green"), the longest that fits.
    let keys: Vec<String> = artists.iter().map(|a| artist_key(a)).filter(|k| k.len() >= 3).collect();
    let mut out = None;
    for k in (1..parts.len()).rev() {
        let pk = artist_key(&parts[..k].join("-"));
        if pk.len() >= 3 && keys.iter().any(|a| *a == pk || (pk.len() >= 5 && a.starts_with(&pk))) {
            out = Some((parts[k..].join(" - "), true));
            break;
        }
    }
    let (name, sure) = out.unwrap_or_else(|| (parts.join(" - "), false));
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    (!name.is_empty() && name != s).then_some((name, sure))
}

/// Small slips in an album's name: doubled spaces, "Name, (Volume 1)",
/// a stray comma or dash at the end.
pub fn tidy_album_text(name: &str) -> Option<String> {
    let t = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let t = t.replace(", (", " (").replace(",(", " (").replace(", [", " [");
    let t = t.trim_end_matches([',', '-', ' ', ':', ';']).trim().to_string();
    (t != name && !t.is_empty()).then_some(t)
}

/// The CD number a track's folder gives: "CD2", "Disc 2", "Rarities CD2".
pub(super) fn folder_disc(path: &Path) -> Option<u32> {
    let name = path.parent()?.file_name()?.to_string_lossy().to_string();
    if let Some((_, n)) = library::split_disc(&name) {
        return Some(n);
    }
    let l = name.to_lowercase();
    let rest = ["disc", "disk", "cd"].iter().find_map(|p| l.strip_prefix(p))?.trim_start_matches([' ', '_', '-']);
    rest.parse::<u32>().ok().filter(|n| (1..=20).contains(n))
}

/// Songs with no album name in a folder where the other songs all share
/// one: (index into `lib`, that album). Only when at least two songs (and
/// most of the folder) have it, and the song's track number isn't one of
/// theirs - so a stray single in an album's folder keeps no album.
pub(super) fn albums_from_folder_mates(lib: &[LibTrack]) -> Vec<(usize, String)> {
    let mut by_dir: BTreeMap<PathBuf, Vec<usize>> = BTreeMap::new();
    for (i, t) in lib.iter().enumerate() {
        if let Some(d) = t.path.as_deref().filter(|p| !library::set_aside(p)).and_then(|p| p.parent()) {
            by_dir.entry(d.to_path_buf()).or_default().push(i);
        }
    }
    let mut out = Vec::new();
    for list in by_dir.into_values() {
        let (named, bare): (Vec<usize>, Vec<usize>) = list.into_iter().partition(|i| !lib[*i].album.trim().is_empty());
        if bare.is_empty() || named.len() < 2 || named.len() < bare.len() {
            continue;
        }
        let album = lib[named[0]].album.trim();
        if named.iter().any(|i| !lib[*i].album.trim().eq_ignore_ascii_case(album)) || general_name(&album_key(album)) {
            continue;
        }
        let taken: HashSet<(u32, u32)> = named.iter().map(|i| (lib[*i].disc_no.max(1), lib[*i].track_no)).filter(|(_, n)| *n > 0).collect();
        for i in bare {
            let t = &lib[i];
            if t.track_no == 0 || !taken.contains(&(t.disc_no.max(1), t.track_no)) {
                out.push((i, album.to_string()));
            }
        }
    }
    out
}

/// The fixes for `albums_from_folder_mates`: one per folder.
pub(super) fn folder_mate_fixes(lib: &[LibTrack]) -> Vec<Fix> {
    let mut by_album: BTreeMap<(PathBuf, String), Vec<&LibTrack>> = BTreeMap::new();
    for (i, album) in albums_from_folder_mates(lib) {
        let dir = lib[i].path.as_deref().and_then(|p| p.parent()).map(|d| d.to_path_buf()).unwrap_or_default();
        by_album.entry((dir, album)).or_default().push(&lib[i]);
    }
    let mut out = Vec::new();
    for ((dir, album), list) in by_album {
        // "... CD1": the name without it, and the CD number in its own tag.
        let (name, disc) = match library::split_disc(&album) {
            Some((n, d)) => (n, Some(d)),
            None => (album.clone(), None),
        };
        let mut edits = Vec::new();
        for t in &list {
            let path = t.path.clone().unwrap_or_default();
            edits.push(TagEdit { path: path.clone(), field: Field::Album, old: String::new(), new: name.clone() });
            if let Some(d) = disc.filter(|_| t.disc_no == 0) {
                edits.push(TagEdit { path, field: Field::Disc, old: String::new(), new: d.to_string() });
            }
        }
        let n = list.len();
        let titles = list.iter().map(|t| format!("{} - {}", t.artist, t.title)).collect::<Vec<_>>().join("\n");
        out.push(Fix {
            kind: Kind::SplitAlbum,
            summary: format!("{n} song{} with no album, in the folder of \"{album}\"  →  {name}{}", plural(n), disc.map(|d| format!(", CD {d}")).unwrap_or_default()),
            detail: format!(
                "In {}, every other song is on \"{album}\" and these have no album name, so they showed apart from it:\n{titles}\n\nThey get the album's name{}, so they show and are sorted with it.",
                dir.display(),
                if disc.is_some() { " and CD number" } else { "" }
            ),
            action: Action::Tags(edits),
            on: true,
        });
    }
    out
}

/// One track, and what its album should become.
struct Want<'a> {
    t: &'a LibTrack,
    /// The name with the CD number taken off and tidied.
    name: String,
    /// The CD number to write (None: leave it).
    disc: Option<u32>,
    /// The CD number it will have.
    disc_now: u32,
    /// The name was tidied: (the kind, sure).
    tidied: Option<(Kind, bool)>,
}

/// At most this many tracks of an album in another folder are "strays"
/// put back into it; more (a whole CD in a folder of its own) stay put.
const STRAYS: usize = 3;

/// Album names too general to say two folders hold one album.
fn general_name(key: &str) -> bool {
    matches!(key, "various" | "variousartists" | "unknown" | "unknownalbum" | "misc" | "miscellaneous" | "singles" | "single" | "music" | "album" | "untitled" | "other")
}

/// The (CD, track) numbers of these tracks.
fn numbers(list: &[&Want]) -> Vec<(u32, u32)> {
    list.iter().filter(|w| w.t.track_no > 0).map(|w| (w.disc_now.max(1), w.t.track_no)).collect()
}

/// Do these few tracks (in another folder) belong to `main`, an album of
/// the same name? Only when each has a track number the album doesn't
/// (no two tracks share a CD and track number), and they share an artist
/// with it or it is a compilation (so one band's "Greatest Hits" never
/// gets another band's track).
fn strays_of(main: &[&Want], stray: &[&Want], taken: &HashSet<(u32, u32)>) -> bool {
    let nums = numbers(stray);
    if stray.len() > STRAYS || nums.len() != stray.len() || nums.iter().any(|n| taken.contains(n)) {
        return false;
    }
    let artists: HashSet<String> = main.iter().map(|w| artist_key(&w.t.artist)).filter(|k| !k.is_empty()).collect();
    let compilation = artists.len() >= 3;
    compilation || stray.iter().any(|w| artists.contains(&artist_key(&w.t.artist)))
}

/// How well a spelling reads: not all capitals or all small letters, no
/// "`" or "_" in place of an apostrophe.
fn spelling_quality(name: &str) -> u8 {
    let letters: Vec<char> = name.chars().filter(|c| c.is_alphabetic()).collect();
    let shouting = letters.len() > 3 && letters.iter().all(|c| c.is_uppercase());
    let whispering = letters.iter().all(|c| c.is_lowercase());
    u8::from(!shouting && !whispering) + u8::from(!name.contains(['`', '_']))
}

/// Fixes for album names, CD numbers and albums split over folders.
pub(super) fn album_fixes(tracks: &[&LibTrack], roots: &[PathBuf]) -> Vec<Fix> {
    // Each album as it is now: (folder, album name) -> tracks.
    let mut albums: BTreeMap<(String, String), Vec<&LibTrack>> = BTreeMap::new();
    for t in tracks {
        let a = t.album.trim();
        // Garbled names are mended by their own fix first.
        if a.is_empty() || repair_text(a).is_some() || t.path.is_none() {
            continue;
        }
        albums.entry((library::album_folder(t), t.album.clone())).or_default().push(t);
    }
    let mut wants: Vec<Want> = Vec::new();
    for ((_, album), list) in &albums {
        let artists: Vec<String> = list.iter().map(|t| t.artist.clone()).collect();
        let (base, name_disc) = match library::split_disc(album) {
            Some((b, n)) => (b, Some(n)),
            None => (album.trim().to_string(), None),
        };
        let (name, tidied) = match tidy_release_name(&base, &artists) {
            Some((n, sure)) => (n, Some((Kind::AlbumName, sure))),
            None => match tidy_album_text(&base) {
                Some(n) => (n, Some((Kind::AlbumName, true))),
                None => (base, None),
            },
        };
        for t in list {
            let from_folder = folder_disc(t.path.as_deref().unwrap());
            let disc = match (name_disc, from_folder) {
                (Some(n), _) if t.disc_no != n => Some(n),
                (None, Some(n)) if t.disc_no == 0 => Some(n),
                _ => None,
            };
            wants.push(Want { t, name: name.clone(), disc, disc_now: disc.unwrap_or(t.disc_no), tidied });
        }
    }

    // Albums of the same name: (name key) -> real folder -> tracks.
    let mut by_name: BTreeMap<String, BTreeMap<String, Vec<&Want>>> = BTreeMap::new();
    for w in &wants {
        let k = album_key(&w.name);
        if !k.is_empty() {
            by_name.entry(k).or_default().entry(library::album_folder(w.t)).or_default().push(w);
        }
    }
    // The name each track ends with, and albums to put back together.
    let mut final_name: HashMap<&Path, String> = HashMap::new();
    let mut fixes = Vec::new();
    for (key, folders) in by_name {
        let groups: Vec<(PathBuf, Vec<&Want>)> = folders
            .into_values()
            .map(|list| {
                // The folder most of its tracks are in.
                let mut dirs: HashMap<PathBuf, usize> = HashMap::new();
                for w in &list {
                    *dirs.entry(w.t.path.as_ref().unwrap().parent().unwrap_or(Path::new("")).to_path_buf()).or_default() += 1;
                }
                let dir = dirs.into_iter().max_by_key(|(d, n)| (*n, std::cmp::Reverse(d.clone()))).map(|(d, _)| d).unwrap_or_default();
                (dir, list)
            })
            .collect();
        // The album: the folder with most of its tracks; strays from other
        // folders join it, the rest stay albums of their own.
        let main_at = (0..groups.len()).max_by_key(|i| (groups[*i].1.len(), std::cmp::Reverse(*i))).unwrap_or(0);
        let main_root = root_of(&groups[main_at].0, roots);
        let mut taken: HashSet<(u32, u32)> = numbers(&groups[main_at].1).into_iter().collect();
        let mut unit: Vec<&(PathBuf, Vec<&Want>)> = vec![&groups[main_at]];
        let mut units: Vec<Vec<&(PathBuf, Vec<&Want>)>> = Vec::new();
        for (i, g) in groups.iter().enumerate() {
            if i == main_at {
                continue;
            }
            let joins = !general_name(&key) && main_root.is_some() && root_of(&g.0, roots) == main_root && strays_of(&groups[main_at].1, &g.1, &taken);
            if joins {
                taken.extend(numbers(&g.1));
                unit.push(g);
            } else {
                units.push(vec![g]);
            }
        }
        units.push(unit);
        for unit in units {
            // The spelling most of its tracks have, if it reads well (ties:
            // the longer one, which keeps punctuation like "Anthems: 90s").
            let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
            for (_, list) in &unit {
                for w in list {
                    *counts.entry(w.name.as_str()).or_default() += 1;
                }
            }
            let name = counts.iter().max_by_key(|(n, c)| (spelling_quality(n), **c, n.len())).map(|(n, _)| n.to_string()).unwrap_or_default();
            for (_, list) in &unit {
                for w in list {
                    final_name.insert(w.t.path.as_deref().unwrap(), name.clone());
                }
            }
            if unit.len() > 1 {
                fixes.push(combine_fix(&unit, &name, roots));
            }
        }
    }

    // One fix per album (as it is now) whose name or CD number changes.
    for ((folder, album), list) in &albums {
        let mine: Vec<&Want> = wants.iter().filter(|w| list.iter().any(|t| std::ptr::eq(*t, w.t))).collect();
        let Some(first) = mine.first() else { continue };
        let new_name = final_name.get(first.t.path.as_deref().unwrap()).cloned().unwrap_or_else(|| first.name.clone());
        let mut edits = Vec::new();
        let mut discs: Vec<u32> = Vec::new();
        for w in &mine {
            let path = w.t.path.clone().unwrap();
            if new_name != *album {
                edits.push(TagEdit { path: path.clone(), field: Field::Album, old: album.clone(), new: new_name.clone() });
            }
            if let Some(d) = w.disc {
                edits.push(TagEdit { path, field: Field::Disc, old: if w.t.disc_no > 0 { w.t.disc_no.to_string() } else { String::new() }, new: d.to_string() });
                if !discs.contains(&d) {
                    discs.push(d);
                }
            }
        }
        if edits.is_empty() {
            continue;
        }
        let n = mine.len();
        let base_changed = library::split_disc(album).is_some();
        let (kind, on) = if base_changed || !discs.is_empty() {
            (Kind::DiscInAlbum, true)
        } else if let Some((k, sure)) = first.tidied {
            (k, sure)
        } else {
            (Kind::SplitAlbum, true)
        };
        let cd = match discs.as_slice() {
            [] => String::new(),
            [d] => format!(", CD {d}"),
            more => format!(", CDs {}", more.iter().map(|d| d.to_string()).collect::<Vec<_>>().join(", ")),
        };
        let summary = if new_name == *album {
            format!("{album}{cd}   (CD number from the folder name; {n} track{})", plural(n))
        } else {
            format!("{album}  →  {new_name}{cd}   ({n} track{})", plural(n))
        };
        let why = match kind {
            Kind::DiscInAlbum => "The CD number moves out of the album's name into the CD number tag, so the CDs of a set show as one album.",
            Kind::AlbumName if !on => "Not ticked: the artist's name couldn't be found at the front of the name, so check the new name first.",
            Kind::AlbumName => "The name is tidied.",
            _ => "One album spelled more than one way: all its tracks get the spelling most of them have.",
        };
        fixes.push(Fix { kind, summary, detail: format!("{why}\n\nFolder: {folder}"), action: Action::Tags(edits), on });
    }
    fixes
}

/// Put an album's stray tracks (`unit[1..]`) into its folder (`unit[0]`):
/// each into the folder of its own CD when the album has one per CD.
fn combine_fix(unit: &[&(PathBuf, Vec<&Want>)], name: &str, roots: &[PathBuf]) -> Fix {
    let main = unit[0];
    // The album's folder for each CD (the one most of that CD is in).
    let mut per_disc: HashMap<u32, HashMap<PathBuf, usize>> = HashMap::new();
    for w in &main.1 {
        let dir = w.t.path.as_ref().unwrap().parent().unwrap_or(Path::new("")).to_path_buf();
        *per_disc.entry(w.disc_now.max(1)).or_default().entry(dir).or_default() += 1;
    }
    let dir_for = |disc: u32| {
        per_disc.get(&disc.max(1)).and_then(|m| m.iter().max_by_key(|(d, n)| (**n, std::cmp::Reverse((*d).clone()))).map(|(d, _)| d.clone())).unwrap_or_else(|| main.0.clone())
    };
    let mut files = Vec::new();
    let mut lines = Vec::new();
    for g in &unit[1..] {
        for w in &g.1 {
            let p = w.t.path.clone().unwrap();
            let into = dir_for(w.disc_now);
            lines.push(format!("{}  ({} - {})\n    →  {}", p.display(), w.t.artist, w.t.title, into.display()));
            files.push((p, into, w.disc_now));
        }
    }
    let n = files.len();
    let root = root_of(&main.0, roots).unwrap_or_default();
    Fix {
        kind: Kind::SplitAlbum,
        summary: format!("{name}: {n} track{} in another folder  →  {}", plural(n), main.0.display()),
        detail: format!(
            "These tracks carry the album name \"{name}\" but sit in another folder, so My Music shows the album more than once (under different artists). Their track numbers fill gaps in the album, so they're moved into its folder; a folder left with no music goes to the set-aside folder.\n\n{}",
            lines.join("\n")
        ),
        action: Action::Combine { files, root },
        on: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(artist: &str, title: &str, album: &str, path: &str, no: u32) -> LibTrack {
        LibTrack {
            path: Some(PathBuf::from(path)),
            title: title.into(),
            artist: artist.into(),
            album: album.into(),
            disc_no: 0,
            track_no: no,
            secs: 200.0,
            kind: "MP3".into(),
            atrac: None,
            size: 1000,
            mtime: 0,
            album_artist: String::new(),
            compilation: false,
            tags_v: library::TAGS_VERSION,
        }
    }

    #[test]
    fn cd_numbers_are_found_in_album_names() {
        let s = |n: &str| library::split_disc(n).map(|(a, d)| (a, d));
        assert_eq!(s("Come Away With Me (Disc 2)"), Some(("Come Away With Me".into(), 2)));
        assert_eq!(s("Clubbers Guide 2005 [Disc 2]"), Some(("Clubbers Guide 2005".into(), 2)));
        assert_eq!(s("Classical Guitar Masters - 6 String Serenade (Disc 1)"), Some(("Classical Guitar Masters - 6 String Serenade".into(), 1)));
        assert_eq!(s("M.O.S The Annual 2004 CD1"), Some(("M.O.S The Annual 2004".into(), 1)));
        assert_eq!(s("Gold - CD 2 of 2"), Some(("Gold".into(), 2)));
        assert_eq!(s("Hits Disc Two"), Some(("Hits".into(), 2)));
        assert_eq!(s("Disc 1"), None);
        assert_eq!(s("Discovery"), None);
        assert_eq!(s("Abcd 2"), None);
        assert_eq!(s("Disco 2000"), None);
        assert_eq!(s("Classical Music For People Who Hate Classical Music, (Volume 1)"), None);
    }

    #[test]
    fn download_names_are_made_readable() {
        let artists = vec!["Cee-Lo Green feat. Rick Ross".to_string(), "Cee-Lo Green".to_string()];
        assert_eq!(tidy_release_name("Cee-Lo.Green-The.Lady.Killer-(Retail)-2010-[NoFS]", &artists), Some(("The Lady Killer".into(), true)));
        // Without the artist known, nothing is thrown away.
        assert_eq!(tidy_release_name("Cee-Lo.Green-The.Lady.Killer-(Retail)-2010-[NoFS]", &[]), Some(("Cee - Lo Green - The Lady Killer".into(), false)));
        assert_eq!(tidy_release_name("Back To Basics", &[]), None);
        assert_eq!(tidy_release_name("M.O.S The Annual", &[]), None);
        assert_eq!(tidy_album_text("Classical Music For People Who Hate Classical Music, (Volume 1)"), Some("Classical Music For People Who Hate Classical Music (Volume 1)".into()));
        assert_eq!(tidy_album_text("Rumours"), None);
    }

    #[test]
    fn albums_split_by_name_or_folder_are_put_together() {
        let lib = vec![
            // A compilation, and one of its tracks saved under the artist.
            t("Ministry of Sound", "Continuous Mix 1", "Anthems 90s", "M:/Various/Anthems 90s/61.mp3", 61),
            t("Ministry of Sound", "Continuous Mix 2", "Anthems 90s", "M:/Various/Anthems 90s/62.mp3", 62),
            t("Gat Decor", "Passion", "Anthems: 90s", "M:/Various/Anthems 90s/01.mp3", 1),
            t("Robin S", "Show Me Love", "Anthems 90s", "M:/Various/Anthems 90s/02.mp3", 2),
            // One band's track never joins another band's album of the same name.
            t("ABBA", "Waterloo", "Greatest Hits", "M:/ABBA/Greatest Hits/01.mp3", 1),
            t("ABBA", "SOS", "Greatest Hits", "M:/ABBA/Greatest Hits/02.mp3", 2),
            t("Queen", "Bohemian Rhapsody", "Greatest Hits", "M:/Queen/Bohemian Rhapsody.mp3", 7),
            // A whole CD in a folder of its own stays there.
            t("Various", "A", "Now 29", "M:/Various/Now 29/01.mp3", 1),
            t("Various", "B", "Now 29", "M:/Various/Now 29/02.mp3", 2),
            t("Other", "C", "Now 29", "M:/Various/Now 29/03.mp3", 3),
            t("Other", "D", "Now 29", "M:/Various/Now 29/04.mp3", 4),
            t("Various", "E", "Now 29 CD2", "M:/Various/Now Twenty Nine Second/01.mp3", 1),
            t("Various", "F", "Now 29 CD2", "M:/Various/Now Twenty Nine Second/02.mp3", 2),
            t("Various", "G", "Now 29 CD2", "M:/Various/Now Twenty Nine Second/03.mp3", 3),
            t("Various", "H", "Now 29 CD2", "M:/Various/Now Twenty Nine Second/04.mp3", 4),
            t("Jinny", "Keep Warm", "Anthems 90s", "M:/Jinny/Keep Warm.mp3", 28),
            // CD numbers in the name.
            t("Norah Jones", "Don't Know Why", "Come Away With Me", "M:/Norah Jones/Come Away With Me/01.mp3", 1),
            t("Norah Jones", "Seven Years", "Come Away With Me", "M:/Norah Jones/Come Away With Me/02.mp3", 2),
            t("Norah Jones", "Demo", "Come Away With Me (Disc 2)", "M:/Norah Jones/Come Away With Me 2/01.mp3", 1),
            // Two different albums of the same name stay apart.
            t("Michael Andrews", "Carpathian Ridge", "Donnie Darko", "M:/Donnie Darko/Score/01.mp3", 1),
            t("Michael Andrews", "Liquid Spear", "Donnie Darko", "M:/Donnie Darko/Score/02.mp3", 2),
            t("Echo & the Bunnymen", "The Killing Moon", "Donnie Darko", "M:/Various/Donnie Darko/01.mp3", 1),
            t("Tears for Fears", "Head over Heels", "Donnie Darko", "M:/Various/Donnie Darko/02.mp3", 2),
            // "CD1" / "CD2" folders.
            t("Counting Crows", "A", "Rarities", "M:/Counting Crows/Rarities CD1/01.mp3", 1),
            t("Counting Crows", "B", "Rarities", "M:/Counting Crows/Rarities CD2/01.mp3", 1),
        ];
        let refs: Vec<&LibTrack> = lib.iter().collect();
        let fixes = album_fixes(&refs, &[PathBuf::from("M:/")]);
        let combine: Vec<&Fix> = fixes.iter().filter(|f| matches!(f.action, Action::Combine { .. })).collect();
        assert_eq!(combine.len(), 2, "{:#?}", fixes.iter().map(|f| &f.summary).collect::<Vec<_>>());
        let moved: Vec<String> = combine
            .iter()
            .flat_map(|f| match &f.action {
                Action::Combine { files, .. } => files.iter().map(|(p, _, _)| p.display().to_string()).collect::<Vec<_>>(),
                _ => vec![],
            })
            .collect();
        assert!(moved.contains(&"M:/Jinny/Keep Warm.mp3".to_string()));
        assert!(moved.contains(&"M:/Norah Jones/Come Away With Me 2/01.mp3".to_string()));
        assert!(!moved.iter().any(|m| m.contains("Donnie") || m.contains("Queen") || m.contains("Second")));
        // Names and CD numbers.
        let edits: Vec<&TagEdit> = fixes
            .iter()
            .flat_map(|f| match &f.action {
                Action::Tags(e) => e.iter().collect::<Vec<_>>(),
                _ => vec![],
            })
            .collect();
        let edit = |path: &str, field: Field| edits.iter().find(|e| e.path == Path::new(path) && e.field == field).map(|e| e.new.clone());
        assert_eq!(edit("M:/Various/Anthems 90s/01.mp3", Field::Album), Some("Anthems 90s".into()));
        assert_eq!(edit("M:/Norah Jones/Come Away With Me 2/01.mp3", Field::Album), Some("Come Away With Me".into()));
        assert_eq!(edit("M:/Norah Jones/Come Away With Me 2/01.mp3", Field::Disc), Some("2".into()));
        assert_eq!(edit("M:/Counting Crows/Rarities CD2/01.mp3", Field::Disc), Some("2".into()));
        assert_eq!(edit("M:/Counting Crows/Rarities CD1/01.mp3", Field::Disc), Some("1".into()));
        assert_eq!(edit("M:/Donnie Darko/Score/01.mp3", Field::Album), None);
        assert_eq!(edit("M:/Norah Jones/Come Away With Me/01.mp3", Field::Album), None);
        assert_eq!(edit("M:/Various/Now Twenty Nine Second/01.mp3", Field::Album), Some("Now 29".into()));
        assert_eq!(edit("M:/Various/Now Twenty Nine Second/01.mp3", Field::Disc), Some("2".into()));
    }

    #[test]
    fn spellings_that_read_well_are_kept() {
        assert!(spelling_quality("Life for Rent") > spelling_quality("LIFE FOR RENT"));
        assert!(spelling_quality("The Young and the Hopeless") > spelling_quality("the young and the hopeless"));
        assert!(spelling_quality("You've Come a Long Way, Baby") > spelling_quality("You`ve Come A Long Way, Baby"));
        assert_eq!(library::split_disc("Amour (Love Songs (Disc 2))"), Some(("Amour (Love Songs)".into(), 2)));
        assert_eq!(tidy_release_name("J.O.S.E.", &[]), None);
        assert_eq!(tidy_release_name("S.C.I.E.N.C.E.", &[]), None);
    }
}
