//! Album covers between clean-ups: what was learned is remembered, so the
//! next clean-up doesn't look in every album's folder or ask MusicBrainz
//! about every album again:
//! - folders that have a cover (looked at again after a couple of months);
//! - covers MusicBrainz found that haven't been saved yet (shown again at once);
//! - albums MusicBrainz doesn't have (asked again after a month).
//!
//! When MusicBrainz is busy, an album goes on a "later" list instead of
//! holding everything up; the list is tried again more slowly at the end,
//! and what's still left keeps being tried, slowly, in the background.

use super::*;
use crate::lookup::CoverMatch;
use std::time::Duration;

/// A folder known to have a cover is looked at again after this long.
const HAS_COVER_DAYS: u64 = 60;
/// An album MusicBrainz didn't have is asked about again after this long.
const NOT_FOUND_DAYS: u64 = 30;

/// What is known about an album's cover.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Seen {
    /// MusicBrainz has it, with a cover (not saved yet).
    Found { group_id: String, title: String, artist: String, year: String },
    /// MusicBrainz has nothing that fits, or no cover for it.
    NotFound,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Entry {
    seen: Seen,
    /// When (seconds since 1970).
    when: u64,
}

/// What earlier clean-ups learned about covers.
#[derive(Default, Serialize, Deserialize)]
pub struct CoverMemory {
    /// Folders that had a cover: folder key -> when seen.
    #[serde(default)]
    with_cover: HashMap<String, u64>,
    /// Albums asked about: album key -> what was found.
    #[serde(default)]
    albums: HashMap<String, Entry>,
    #[serde(skip)]
    path: Option<PathBuf>,
    #[serde(skip)]
    unsaved: usize,
}

fn days(n: u64) -> u64 {
    n * 24 * 3600
}

impl CoverMemory {
    /// The memory kept with the clean-up logs.
    pub fn load() -> Self {
        let path = log_dir().map(|d| d.join("cover-lookups.json"));
        Self::load_from(path)
    }

    fn load_from(path: Option<PathBuf>) -> Self {
        let mut m: CoverMemory = path.as_ref().and_then(|p| std::fs::read_to_string(p).ok()).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        m.path = path;
        m
    }

    pub fn save(&mut self) {
        let Some(p) = &self.path else { return };
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        if let Ok(j) = serde_json::to_string(self) {
            // Written beside, then swapped in, so a crash can't leave half a file.
            let tmp = p.with_extension("json.new");
            if std::fs::write(&tmp, j).is_ok() {
                let _ = std::fs::rename(&tmp, p);
            }
        }
        self.unsaved = 0;
    }

    /// Saved every few changes (and at the end by the caller).
    fn changed(&mut self) {
        self.unsaved += 1;
        if self.unsaved >= 10 {
            self.save();
        }
    }

    fn folder_key(track: &Path) -> String {
        track.parent().map(path_key).unwrap_or_default()
    }

    fn album_key(w: &CoverWant) -> String {
        format!("{}|{}", Self::folder_key(&w.track), album_base(&w.album))
    }

    /// The folder of `track` had a cover not long ago.
    pub fn has_cover(&self, track: &Path, now: u64) -> bool {
        self.with_cover.get(&Self::folder_key(track)).is_some_and(|t| now.saturating_sub(*t) < days(HAS_COVER_DAYS))
    }

    pub fn saw_cover(&mut self, track: &Path, now: u64) {
        self.with_cover.insert(Self::folder_key(track), now);
        self.changed();
    }

    /// What was learned about `w`, if it still holds.
    pub fn seen(&self, w: &CoverWant, now: u64) -> Option<&Seen> {
        let e = self.albums.get(&Self::album_key(w))?;
        match e.seen {
            Seen::NotFound if now.saturating_sub(e.when) >= days(NOT_FOUND_DAYS) => None,
            _ => Some(&e.seen),
        }
    }

    pub fn learn(&mut self, w: &CoverWant, seen: Seen, now: u64) {
        self.albums.insert(Self::album_key(w), Entry { seen, when: now });
        self.changed();
    }
}

impl Seen {
    pub fn found(m: &CoverMatch) -> Self {
        Seen::Found { group_id: m.group_id.clone(), title: m.title.clone(), artist: m.artist.clone(), year: m.year.clone() }
    }

    pub fn as_match(&self) -> Option<CoverMatch> {
        match self {
            Seen::Found { group_id, title, artist, year } => Some(CoverMatch { group_id: group_id.clone(), title: title.clone(), artist: artist.clone(), year: year.clone() }),
            Seen::NotFound => None,
        }
    }
}

/// How a round of cover lookups went.
#[derive(Default, Debug, PartialEq)]
pub struct Round {
    pub found: usize,
    pub not_found: usize,
    /// Albums MusicBrainz was too busy for (or couldn't be reached for).
    pub later: Vec<CoverWant>,
    /// It stopped early: no internet.
    pub offline: bool,
}

/// Ask about each album in `list` (with `lookup`), remembering what is
/// learned and handing each cover found to `found`. Busy answers don't stop
/// it: those albums come back in `later`. Three "can't reach" in a row do
/// (the rest are left for later too).
pub fn find_covers(
    list: &[CoverWant],
    memory: &mut CoverMemory,
    cancel: &AtomicBool,
    lookup: &dyn Fn(&CoverWant) -> Result<Option<CoverMatch>, String>,
    progress: &dyn Fn(usize, &CoverWant, usize),
    found: &mut dyn FnMut(Fix),
) -> Round {
    let mut r = Round::default();
    let mut unreachable = 0;
    for (i, w) in list.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) || r.offline {
            r.later.extend(list[i..].iter().cloned());
            break;
        }
        progress(i, w, r.found);
        match lookup(w) {
            Ok(Some(m)) => {
                unreachable = 0;
                r.found += 1;
                memory.learn(w, Seen::found(&m), library::now_secs());
                found(cover_fix(w, &m));
            }
            Ok(None) => {
                unreachable = 0;
                r.not_found += 1;
                memory.learn(w, Seen::NotFound, library::now_secs());
            }
            Err(e) => {
                r.later.push(w.clone());
                if crate::lookup::is_busy(&e) {
                    unreachable = 0;
                } else {
                    unreachable += 1;
                    r.offline = unreachable >= 3;
                }
            }
        }
    }
    r
}

/// Ask MusicBrainz for `w`'s album and a cover for it.
pub fn lookup_cover(w: &CoverWant, waiting: &dyn Fn(String)) -> Result<Option<CoverMatch>, String> {
    let base = album_base(&w.album);
    let fits = |t: &str| album_base(t) == base;
    let same = |a: &str| if w.various { a.eq_ignore_ascii_case("Various Artists") } else { same_artist_loosely(&w.artist, a) };
    crate::lookup::cover_for_album(&w.album, &w.artist, &fits, &same, &waiting)
}

/// Keep trying the albums MusicBrainz was too busy for, slowly (one every
/// few seconds, a few rounds with a pause between), so the clean-up list
/// fills in while you get on with other things. Each cover found goes to
/// `found`; `status` hears what's happening (None: finished).
pub fn keep_trying(mut later: Vec<CoverWant>, cancel: &AtomicBool, status: &dyn Fn(Option<String>), found: &mut dyn FnMut(Fix)) {
    const ROUNDS: usize = 4;
    crate::lookup::set_patience(Duration::from_secs(5), 2);
    let mut memory = CoverMemory::load();
    let mut total_found = 0;
    for round in 0..ROUNDS {
        if later.is_empty() || cancel.load(Ordering::Relaxed) {
            break;
        }
        if round > 0 {
            // A pause between rounds, so MusicBrainz has time to calm down.
            for s in (1..=60u64).rev() {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                if s % 5 == 0 {
                    status(Some(format!("Album covers: MusicBrainz was busy for {} album{}; trying again in {s} s (round {} of {ROUNDS})", later.len(), plural(later.len()), round + 1)));
                }
                std::thread::sleep(Duration::from_secs(1));
            }
        }
        let n = later.len();
        let progress = |i: usize, w: &CoverWant, f: usize| {
            status(Some(format!("Album covers, slowly in the background so MusicBrainz isn't overloaded: {} of {n} ({} - {}); {} found", i + 1, w.artist, w.album, total_found + f)))
        };
        let lookup = |w: &CoverWant| lookup_cover(w, &|_| {});
        let r = find_covers(&later, &mut memory, cancel, &lookup, &progress, found);
        total_found += r.found;
        later = r.later;
        if r.offline {
            break;
        }
    }
    memory.save();
    crate::lookup::set_patience(Duration::ZERO, 5);
    status(None);
    let _ = total_found;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn want(album: &str) -> CoverWant {
        CoverWant { album: album.into(), artist: "Dido".into(), various: false, track: PathBuf::from(format!("M:/Dido/{album}/01.mp3")) }
    }

    #[test]
    fn covers_learned_are_remembered_and_busy_ones_left_for_later() {
        let file = std::env::temp_dir().join(format!("dh-cover-memory-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&file);
        let mut memory = CoverMemory::load_from(Some(file.clone()));
        let list = vec![want("No Angel"), want("Life for Rent"), want("Safe Trip Home"), want("Unknown Demos")];
        let lookup = |w: &CoverWant| match w.album.as_str() {
            "No Angel" => Ok(Some(CoverMatch { group_id: "g1".into(), title: "No Angel".into(), artist: "Dido".into(), year: "1999".into() })),
            "Life for Rent" => Err("MusicBrainz is still busy after several tries".to_string()),
            _ => Ok(None),
        };
        let mut fixes = Vec::new();
        let r = find_covers(&list, &mut memory, &AtomicBool::new(false), &lookup, &|_, _, _| {}, &mut |f| fixes.push(f));
        assert_eq!((r.found, r.not_found, r.later.len(), r.offline), (1, 2, 1, false));
        assert_eq!(r.later[0].album, "Life for Rent");
        assert_eq!(fixes.len(), 1);
        memory.saw_cover(Path::new("M:/Dido/White Flag/01.mp3"), 100);
        memory.save();

        // Next time: remembered, without asking.
        let memory = CoverMemory::load_from(Some(file.clone()));
        let now = library::now_secs();
        assert!(memory.seen(&want("No Angel"), now).and_then(|s| s.as_match()).is_some_and(|m| m.group_id == "g1"));
        assert_eq!(memory.seen(&want("Safe Trip Home"), now), Some(&Seen::NotFound));
        assert_eq!(memory.seen(&want("Life for Rent"), now), None, "busy: asked again");
        // Not found is asked again after a month; a cover is looked for again after two.
        assert_eq!(memory.seen(&want("Safe Trip Home"), now + days(31)), None);
        assert!(memory.has_cover(Path::new("M:/Dido/White Flag/02.mp3"), 100 + days(59)));
        assert!(!memory.has_cover(Path::new("M:/Dido/White Flag/02.mp3"), 100 + days(61)));
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn no_internet_stops_the_lookups_and_keeps_the_rest_for_later() {
        let mut memory = CoverMemory::load_from(None);
        let list: Vec<CoverWant> = (0..6).map(|n| want(&format!("Album {n}"))).collect();
        let lookup = |_: &CoverWant| Err("Couldn't reach MusicBrainz".to_string());
        let r = find_covers(&list, &mut memory, &AtomicBool::new(false), &lookup, &|_, _, _| {}, &mut |_| {});
        assert!(r.offline);
        assert_eq!(r.later.len(), 6, "nothing is lost");
    }
}
