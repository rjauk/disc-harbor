//! Recording a record or tape on My Music's "Add" tab: choose the input,
//! say which album is playing (or let the sound name it afterwards),
//! record, check where the tracks were cut, and save them into My Music.
//! This part keeps the state and does the work; `recpanel` draws it.

use super::*;
use crate::identify::{self, Verdict};
use crate::library::{rip_path, RipFields};
use crate::lookup::{self, FoundRelease, ReleaseInfo};
use crate::record::{self, Recorder};
use crate::split::{self, CutKind, Expected, Span, PER_SEC};
use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::Instant;

#[path = "recpanel.rs"]
mod panel;
pub(super) use panel::{info, info_icon, INTRO};

pub(super) enum RecEv {
    Found(Result<Vec<FoundRelease>, String>),
    /// An album edition's tracks; true when found by the tracks' sound.
    Details(Result<ReleaseInfo, String>, bool),
    Cover(String, Option<Vec<u8>>),
    Waiting(String),
    IdProgress(usize, usize),
    Identified(Result<Verdict, String>),
    SaveProgress(usize, f32),
    Saved(PathBuf),
    SaveDone(Result<(), String>),
    Opened(Result<Take, String>),
}

/// A finished recording, waiting to be cut into tracks and saved.
pub(super) struct Take {
    path: PathBuf,
    rate: u32,
    frames: u64,
    env: Vec<f32>,
    breaks: Vec<usize>,
}

struct Row {
    on: bool,
    title: String,
    artist: String,
    disc: u32,
    track: u32,
    /// MusicBrainz recording, when known.
    recording: String,
}

struct Saving {
    cancel: Arc<AtomicBool>,
    n: usize,
    done: usize,
    frac: f32,
    saved: Vec<PathBuf>,
}

pub(super) struct RecWin {
    inputs: Vec<record::Source>,
    listed: bool,
    rec: Option<Recorder>,
    hold: [f32; 2],
    clipped: bool,
    /// The open input's own volume in the sound server (Linux), percent.
    in_volume: Option<u32>,
    last_shown: Instant,
    open_error: Option<String>,
    find_album: String,
    find_artist: String,
    searching: bool,
    found: Vec<FoundRelease>,
    picked: Option<usize>,
    loading: bool,
    release: Option<ReleaseInfo>,
    /// Which of the album's tracks are being played.
    playing: Vec<bool>,
    album: String,
    album_artist: String,
    year: String,
    cover: Option<Vec<u8>>,
    cover_for: String,
    cover_tex: Option<egui::TextureHandle>,
    take: Option<Take>,
    spans: Vec<Span>,
    rows: Vec<Row>,
    /// Tracks found so far while recording (for the strip), and for how much.
    live_spans: (usize, Vec<Span>),
    note: Option<(Color32, String)>,
    identifying: Option<(usize, usize)>,
    saving: Option<Saving>,
    snippet: Option<cpal::Stream>,
    snippet_ring: Arc<Mutex<VecDeque<[i16; 2]>>>,
    leftovers: Vec<PathBuf>,
    opening: bool,
    tx: Sender<RecEv>,
    rx: Receiver<RecEv>,
    preview: bool,
    /// For previews: a pretend recording in progress (its loudness).
    preview_live: Option<Vec<f32>>,
    /// For previews: Line Sync waiting for the sound.
    preview_sync: bool,
}

impl RecWin {
    pub(super) fn new() -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        RecWin {
            inputs: Vec::new(),
            listed: false,
            rec: None,
            hold: [0.0; 2],
            clipped: false,
            in_volume: None,
            last_shown: Instant::now(),
            open_error: None,
            find_album: String::new(),
            find_artist: String::new(),
            searching: false,
            found: Vec::new(),
            picked: None,
            loading: false,
            release: None,
            playing: Vec::new(),
            album: String::new(),
            album_artist: String::new(),
            year: String::new(),
            cover: None,
            cover_for: String::new(),
            cover_tex: None,
            take: None,
            spans: Vec::new(),
            rows: Vec::new(),
            live_spans: (0, Vec::new()),
            note: None,
            identifying: None,
            saving: None,
            snippet: None,
            snippet_ring: Arc::new(Mutex::new(VecDeque::new())),
            leftovers: Vec::new(),
            opening: false,
            tx,
            rx,
            preview: false,
            preview_live: None,
            preview_sync: false,
        }
    }

    /// Recording (or paused part-way).
    pub(super) fn recording(&self) -> bool {
        self.rec.as_ref().is_some_and(|r| r.recording() || r.armed() || r.live.lock().map(|l| l.frames > 0).unwrap_or(false))
    }

    /// A side label for an album track: "A", "B"; "1A", "2C" on a set.
    fn side_of(rel: &ReleaseInfo, t: &lookup::RelTrack) -> String {
        format!("{}{}", if rel.discs > 1 { t.disc.to_string() } else { String::new() }, t.side())
    }

    /// The album's tracks being played, as the splitter wants them (none
    /// when the album isn't known or a length is missing).
    fn expected(&self) -> Vec<Expected> {
        let Some(rel) = &self.release else { return Vec::new() };
        let list: Vec<Expected> = rel.tracks.iter().zip(&self.playing).filter(|(_, on)| **on).map(|(t, _)| Expected { secs: t.secs, side: Self::side_of(rel, t) }).collect();
        if list.iter().any(|e| e.secs <= 0.0) {
            return Vec::new();
        }
        list
    }

    /// Names for the tracks found: each of the album's tracks by the one it
    /// was found to be; without an album, whatever they were called before,
    /// else "Track N". Tracks recorded after the album had ended (or not
    /// matched to one of its tracks) are "Track N", never another track's
    /// name.
    fn name_rows(&mut self) {
        let old: Vec<Row> = std::mem::take(&mut self.rows);
        let from_album: Vec<&lookup::RelTrack> = match &self.release {
            Some(rel) => rel.tracks.iter().zip(&self.playing).filter(|(_, on)| **on).map(|(t, _)| t).collect(),
            None => Vec::new(),
        };
        // Cut at the gaps (a track's length isn't known): the album's
        // tracks in order.
        let by_order = self.spans.iter().all(|s| s.track.is_none() && !s.extra);
        // Tracks that aren't the album's are numbered after it, so no two
        // share a number.
        let mut next = if by_order { 0 } else { from_album.iter().map(|t| t.position).max().unwrap_or(0) };
        for i in 0..self.spans.len() {
            let album_track = if by_order { from_album.get(i) } else { self.spans[i].track.and_then(|k| from_album.get(k)) };
            let row = if let Some(t) = album_track {
                Row { on: true, title: t.title.clone(), artist: t.artist.clone(), disc: t.disc, track: t.position, recording: t.recording.clone() }
            } else if let (true, Some(o)) = (from_album.is_empty(), old.get(i)) {
                Row { on: o.on, title: o.title.clone(), artist: o.artist.clone(), disc: o.disc, track: (i + 1) as u32, recording: o.recording.clone() }
            } else {
                let n = if by_order || from_album.is_empty() { i as u32 + 1 } else { next + 1 };
                next = next.max(n);
                Row { on: true, title: format!("Track {n}"), artist: self.album_artist.clone(), disc: 0, track: n, recording: String::new() }
            };
            self.rows.push(row);
        }
    }
}

/// `path`, or, when an earlier track of the same save already has that name
/// (two tracks with the same number and title), "name (2)" and so on, so
/// no track replaces another. `used` keeps the names given (in lower case,
/// as Windows doesn't tell the cases apart).
fn unique_path(path: PathBuf, used: &mut std::collections::HashSet<String>) -> PathBuf {
    let mut p = path.clone();
    let mut n = 2;
    while !used.insert(p.to_string_lossy().to_lowercase()) {
        let stem = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        let ext = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
        p = path.with_file_name(format!("{stem} ({n}){ext}"));
        n += 1;
    }
    p
}

impl App {
    /// While recording: "recording 12:34" for the tab names.
    pub(super) fn rec_status(&self) -> Option<String> {
        let r = self.rec.rec.as_ref()?;
        if r.armed() {
            return Some("waiting for sound".into());
        }
        let l = r.live.lock().ok()?;
        if l.frames == 0 {
            return None;
        }
        let secs = l.frames as f64 / r.rate as f64;
        Some(if r.recording() { format!("recording {}", fmt_time(secs)) } else { format!("paused {}", fmt_time(secs)) })
    }

    pub(super) fn poll_rec(&mut self) {
        while let Ok(ev) = self.rec.rx.try_recv() {
            match ev {
                RecEv::Waiting(msg) => self.rec.note = Some((AMBER, msg)),
                RecEv::Found(r) => {
                    self.rec.searching = false;
                    match r {
                        Ok(list) if list.is_empty() => {
                            self.rec.note = Some((AMBER, "MusicBrainz doesn't know an album by that name. Check the spelling, or leave it empty and name the tracks by their sound after recording.".into()))
                        }
                        Ok(list) => {
                            self.rec.note = None;
                            self.rec.found = list;
                            self.rec.picked = None;
                            self.pick_edition(0);
                        }
                        Err(e) => self.rec.note = Some((RED, e)),
                    }
                }
                RecEv::Details(r, by_sound) => {
                    self.rec.loading = false;
                    match r {
                        Ok(info) => self.use_release(info, by_sound),
                        Err(e) => self.rec.note = Some((RED, e)),
                    }
                }
                RecEv::Cover(id, img) => {
                    if self.rec.release.as_ref().is_some_and(|r| r.id == id) {
                        self.set_rec_cover(img, id);
                    }
                }
                RecEv::IdProgress(d, n) => self.rec.identifying = Some((d, n)),
                RecEv::Identified(r) => {
                    self.rec.identifying = None;
                    match r {
                        Ok(v) => self.use_verdict(v),
                        Err(e) => self.rec.note = Some((RED, e)),
                    }
                }
                RecEv::SaveProgress(i, f) => {
                    if let Some(s) = &mut self.rec.saving {
                        s.done = i;
                        s.frac = f;
                    }
                }
                RecEv::Saved(p) => {
                    if let Some(s) = &mut self.rec.saving {
                        s.saved.push(p);
                    }
                }
                RecEv::SaveDone(r) => {
                    let Some(s) = self.rec.saving.take() else { continue };
                    if !s.saved.is_empty() {
                        self.add_ripped(&s.saved);
                    }
                    match r {
                        Ok(()) => {
                            // Saved as tracks: the recording itself isn't needed any more.
                            if let Some(t) = self.rec.take.take() {
                                let _ = std::fs::remove_file(&t.path);
                            }
                            self.rec.spans.clear();
                            self.rec.rows.clear();
                            let n = s.saved.len();
                            self.rec.note = Some((GREEN, format!("Saved {n} track{} to My Music.", if n == 1 { "" } else { "s" })));
                            self.info(format!("Recording saved as {n} track(s)"));
                        }
                        Err(e) => self.rec.note = Some((RED, format!("{} saved; then: {e}", s.saved.len()))),
                    }
                }
                RecEv::Opened(r) => {
                    self.rec.opening = false;
                    match r {
                        Ok(t) => {
                            self.rec.take = Some(t);
                            self.split_take();
                        }
                        Err(e) => self.rec.note = Some((RED, e)),
                    }
                }
            }
        }
        // The input is let go when the tab isn't showing (unless recording).
        if self.rec.rec.is_some() && !self.rec.recording() && self.rec.last_shown.elapsed().as_secs() >= 2 {
            self.rec.rec = None;
        }
        let err = self.rec.rec.as_ref().and_then(|r| r.live.lock().ok().and_then(|mut l| l.error.take()));
        if let Some(e) = err {
            self.rec.note = Some((RED, e.clone()));
            self.error(e);
        }
        if self.rec.snippet.is_some() && self.rec.snippet_ring.lock().map(|r| r.is_empty()).unwrap_or(true) {
            self.rec.snippet = None;
        }
        // Stop by itself after a minute of quiet.
        if self.settings.rec_autostop {
            let quiet = self.rec.rec.as_ref().filter(|r| r.recording()).and_then(|r| r.live.lock().ok().and_then(|l| split::quiet_at_end(&l.env)));
            if quiet.is_some_and(|q| q >= 60.0) {
                self.stop_recording();
                self.rec.note = Some((DIM, "Stopped by itself after a minute of quiet. Check the tracks below, then save them.".into()));
            }
        }
    }

    fn set_rec_cover(&mut self, img: Option<Vec<u8>>, id: String) {
        self.rec.cover_for = id;
        self.rec.cover_tex = None;
        self.rec.cover = img;
        let Some(bytes) = &self.rec.cover else { return };
        if let Ok(im) = image::load_from_memory(bytes) {
            let im = im.thumbnail(256, 256).to_rgba8();
            let ci = egui::ColorImage::from_rgba_unmultiplied([im.width() as usize, im.height() as usize], im.as_raw());
            self.rec.cover_tex = Some(self.ctx.load_texture("rec-cover", ci, Default::default()));
        } else {
            self.rec.cover = None;
        }
    }

    fn pick_edition(&mut self, i: usize) {
        let Some(f) = self.rec.found.get(i) else { return };
        if self.rec.picked == Some(i) || self.rec.preview {
            self.rec.picked = Some(i);
            return;
        }
        self.rec.picked = Some(i);
        self.rec.loading = true;
        let (id, tx, ctx) = (f.id.clone(), self.rec.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let waiting = |m: String| {
                let _ = tx.send(RecEv::Waiting(m));
                ctx.request_repaint();
            };
            let _ = tx.send(RecEv::Details(lookup::release_details(&id, &waiting), false));
            ctx.request_repaint();
        });
    }

    fn search_album(&mut self) {
        if self.rec.preview || self.rec.find_album.trim().is_empty() {
            return;
        }
        self.rec.searching = true;
        let (album, artist, tx, ctx) = (self.rec.find_album.clone(), self.rec.find_artist.clone(), self.rec.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let waiting = |m: String| {
                let _ = tx.send(RecEv::Waiting(m));
                ctx.request_repaint();
            };
            let _ = tx.send(RecEv::Found(lookup::search_releases(&album, &artist, &waiting)));
            ctx.request_repaint();
        });
    }

    fn forget_album(&mut self) {
        self.rec.release = None;
        self.rec.found.clear();
        self.rec.picked = None;
        self.rec.playing.clear();
        self.set_rec_cover(None, String::new());
        if self.rec.take.is_some() {
            self.split_take();
        }
    }

    fn use_release(&mut self, info: ReleaseInfo, by_sound: bool) {
        self.rec.album = info.title.clone();
        self.rec.album_artist = info.artist.clone();
        self.rec.year = info.date.chars().take(4).collect();
        if info.has_cover && self.rec.cover_for != info.id {
            let (id, tx, ctx) = (info.id.clone(), self.rec.tx.clone(), self.ctx.clone());
            std::thread::spawn(move || {
                let _ = tx.send(RecEv::Cover(id.clone(), lookup::fetch_cover(&id)));
                ctx.request_repaint();
            });
        } else if !info.has_cover {
            self.set_rec_cover(None, info.id.clone());
        }
        if by_sound {
            // Numbers and names from the album, matched by recording.
            for row in &mut self.rec.rows {
                if let Some(t) = info.tracks.iter().find(|t| !row.recording.is_empty() && t.recording == row.recording) {
                    row.title = t.title.clone();
                    row.artist = t.artist.clone();
                    row.disc = t.disc;
                    row.track = t.position;
                }
            }
            self.rec.playing = info.tracks.iter().map(|t| self.rec.rows.iter().any(|r| !r.recording.is_empty() && r.recording == t.recording)).collect();
            self.rec.release = Some(info);
            return;
        }
        self.rec.playing = vec![true; info.tracks.len()];
        self.rec.release = Some(info);
        if self.rec.take.is_some() {
            self.split_take();
        }
    }

    fn use_verdict(&mut self, v: Verdict) {
        let mut named = 0;
        for (row, hit) in self.rec.rows.iter_mut().zip(&v.tracks) {
            if let Some(h) = hit {
                row.title = h.title.clone();
                row.artist = h.artist.clone();
                row.recording = h.recording.clone();
                named += 1;
            }
        }
        let n = self.rec.rows.len();
        match v.release {
            Some((id, votes)) if votes * 2 >= named.max(1) => {
                self.rec.note = Some((GREEN, format!("Recognised {named} of {n} tracks; {votes} are on the same album, which is filled in above.")));
                self.rec.loading = true;
                let (tx, ctx) = (self.rec.tx.clone(), self.ctx.clone());
                std::thread::spawn(move || {
                    let waiting = |m: String| {
                        let _ = tx.send(RecEv::Waiting(m));
                        ctx.request_repaint();
                    };
                    let _ = tx.send(RecEv::Details(lookup::release_details(&id, &waiting), true));
                    ctx.request_repaint();
                });
            }
            _ if named > 0 => self.rec.note = Some((AMBER, format!("Recognised {named} of {n} tracks, but not one album they share: fill in the album yourself."))),
            _ => self.rec.note = Some((AMBER, "None of the tracks was recognised. Name them yourself, or find the album by its name above.".into())),
        }
    }

    /// Cut the finished recording into tracks.
    fn split_take(&mut self) {
        let Some(t) = &self.rec.take else { return };
        let opt = split::Options { min_gap: self.settings.rec_gap.clamp(0.3, 5.0), ..Default::default() };
        self.rec.spans = split::find_tracks(&t.env, &t.breaks, &self.rec.expected(), &opt);
        self.rec.name_rows();
        let want = self.rec.expected().len();
        let extra = self.rec.spans.iter().filter(|s| s.extra).count();
        let got = self.rec.spans.len() - extra;
        self.rec.note = Some(if got + extra == 0 {
            (AMBER, "No music was found in the recording (it's all quiet). Check the input and its level.".to_string())
        } else if extra > 0 {
            (
                AMBER,
                format!(
                    "The recording went on after the album ended: {extra} more track{} (marked \"after the album\") were found, perhaps another album on the tape. They're kept as Track N: untick them, name them by their sound, or record that album on its own.",
                    if extra == 1 { "" } else { "s" }
                ),
            )
        } else if want > 0 && want != got {
            (AMBER, format!("Found {got} tracks but {want} of the album's are ticked: check the cuts, or untick the tracks that weren't played."))
        } else {
            (DIM, format!("Found {got} track{}. Listen to the cuts if you like, then save.", if got == 1 { "" } else { "s" }))
        });
    }

    fn open_input(&mut self) {
        if self.rec.preview || self.rec.rec.is_some() {
            return;
        }
        let name = self.rec.inputs.iter().find(|s| s.key == self.settings.rec_input).or(self.rec.inputs.first()).map(|s| s.key.clone()).unwrap_or_default();
        match Recorder::open(&name, self.ctx.clone()) {
            Ok(mut r) => {
                if self.settings.rec_hear {
                    if let Err(e) = r.hear(true) {
                        self.rec.note = Some((AMBER, e));
                    }
                }
                self.rec.open_error = None;
                self.rec.in_volume = r.input_volume();
                self.rec.rec = Some(r);
            }
            Err(e) if cfg!(windows) => self.rec.open_error = Some(format!("{e}. If Windows blocks it: Settings › Privacy & security › Microphone › let desktop apps use it.")),
            Err(e) => self.rec.open_error = Some(format!("{e}.")),
        }
    }

    fn stop_recording(&mut self) {
        let Some(r) = self.rec.rec.take() else { return };
        let (env, breaks, frames) = match r.live.lock() {
            Ok(l) => (l.env.clone(), l.breaks.clone(), l.frames),
            Err(_) => (Vec::new(), Vec::new(), 0),
        };
        let rate = r.rate;
        let path = r.close();
        if frames < rate as u64 * 2 {
            let _ = std::fs::remove_file(&path);
            self.rec.note = Some((DIM, "Nothing was recorded.".into()));
            return;
        }
        self.rec.take = Some(Take { path, rate, frames, env, breaks });
        self.rec.live_spans = (0, Vec::new());
        self.split_take();
    }

    fn play_snippet(&mut self, from: usize, to: usize) {
        let Some(t) = &self.rec.take else { return };
        if self.rec.preview {
            return;
        }
        let per = t.rate as u64 / PER_SEC as u64;
        match record::read_frames(&t.path, from as u64 * per, to as u64 * per) {
            Ok(s) => {
                {
                    let mut ring = self.rec.snippet_ring.lock().unwrap_or_else(|e| e.into_inner());
                    ring.clear();
                    ring.extend(s.chunks_exact(2).map(|f| [f[0], f[1]]));
                }
                if self.rec.snippet.is_none() {
                    match record::open_output(self.rec.snippet_ring.clone(), t.rate) {
                        Ok(st) => self.rec.snippet = Some(st),
                        Err(e) => self.rec.note = Some((RED, e)),
                    }
                }
            }
            Err(e) => self.rec.note = Some((RED, e)),
        }
    }

    fn stop_snippet(&mut self) {
        self.rec.snippet = None;
        if let Ok(mut r) = self.rec.snippet_ring.lock() {
            r.clear();
        }
    }

    fn identify_tracks(&mut self) {
        let Some(t) = &self.rec.take else { return };
        let key = self.settings.acoustid_key.trim().to_string();
        if key.is_empty() || self.rec.preview {
            return;
        }
        let per = t.rate as u64 / PER_SEC as u64;
        let parts: Vec<(u64, u64)> = self.rec.spans.iter().map(|s| (s.start as u64 * per, s.end as u64 * per)).collect();
        let (wav, rate, tx, ctx) = (t.path.clone(), t.rate, self.rec.tx.clone(), self.ctx.clone());
        self.rec.identifying = Some((0, parts.len()));
        self.rec.note = None;
        std::thread::spawn(move || {
            let r = (|| -> Result<Verdict, String> {
                let mut per_track = Vec::new();
                for (i, (from, to)) in parts.iter().enumerate() {
                    let _ = tx.send(RecEv::IdProgress(i, parts.len()));
                    ctx.request_repaint();
                    let s = record::read_frames(&wav, *from, (*to).min(from + rate as u64 * 125))?;
                    let secs = (to - from) as f64 / rate as f64;
                    let hits = match identify::fingerprint(&s, rate) {
                        Ok(fp) => match identify::lookup(&key, &fp, secs) {
                            Ok(h) => h,
                            // A key problem stops it; anything else skips the track.
                            Err(e) if e.contains("key") => return Err(e),
                            Err(_) => Vec::new(),
                        },
                        Err(_) => Vec::new(),
                    };
                    per_track.push(hits);
                }
                Ok(identify::decide(&per_track))
            })();
            let _ = tx.send(RecEv::Identified(r));
            ctx.request_repaint();
        });
    }

    fn save_take(&mut self) {
        let Some(t) = &self.rec.take else { return };
        if self.rec.preview {
            return;
        }
        let flac = self.settings.rip_format == 0;
        let ext = if flac { "flac" } else { "wav" };
        let root = self.settings.rip_root();
        let per = t.rate as u64 / PER_SEC as u64;
        let total = self.rec.rows.iter().filter(|r| r.on).count() as u32;
        // A set of discs, and file names without the disc's number: disc 2's
        // "02 - Omaha" would replace disc 1's, so the disc goes in front.
        let multi = self.rec.release.as_ref().is_some_and(|r| r.discs > 1) && !self.settings.rip_pattern.contains("{discnumber}");
        let mut used: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut tracks = Vec::new();
        for (row, span) in self.rec.rows.iter().zip(&self.rec.spans) {
            if !row.on {
                continue;
            }
            let fields = self.rec_fields(row);
            let mut path = rip_path(&root, &self.settings.rip_pattern, &fields, ext);
            if multi && row.disc >= 1 {
                if let Some(name) = path.file_name().map(|n| n.to_string_lossy().to_string()) {
                    path.set_file_name(format!("{}-{name}", row.disc));
                }
            }
            tracks.push(record::SaveTrack {
                from: span.start as u64 * per,
                to: span.end as u64 * per,
                tags: crate::rip::tags(&fields, total),
                path: unique_path(path, &mut used),
            });
        }
        if tracks.is_empty() {
            self.rec.note = Some((AMBER, "Tick at least one track to save.".into()));
            return;
        }
        let job = record::SaveJob {
            wav: t.path.clone(),
            rate: t.rate,
            tracks,
            flac,
            clicks: self.settings.rec_clicks,
            hum: self.settings.rec_hum,
            cover: self.rec.cover.clone(),
            cover_file: self.settings.rip_cover_file,
        };
        let cancel = Arc::new(AtomicBool::new(false));
        self.rec.saving = Some(Saving { cancel: cancel.clone(), n: job.tracks.len(), done: 0, frac: 0.0, saved: Vec::new() });
        self.rec.note = None;
        let (tx, ctx) = (self.rec.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let progress = |i: usize, f: f32| {
                let _ = tx.send(RecEv::SaveProgress(i, f));
                ctx.request_repaint();
            };
            let saved = |i: usize, p: PathBuf| {
                let _ = (i, tx.send(RecEv::Saved(p)));
            };
            let r = record::save(&job, &cancel, &progress, &saved);
            let _ = tx.send(RecEv::SaveDone(r));
            ctx.request_repaint();
        });
    }

    fn rec_fields(&self, row: &Row) -> RipFields {
        let album_artist = if self.rec.album_artist.trim().is_empty() { row.artist.clone() } else { self.rec.album_artist.clone() };
        RipFields {
            album_artist,
            artist: if row.artist.trim().is_empty() { self.rec.album_artist.clone() } else { row.artist.clone() },
            album: self.rec.album.clone(),
            title: row.title.clone(),
            year: self.rec.year.clone(),
            track: row.track,
            disc: if self.rec.release.as_ref().is_some_and(|r| r.discs > 1) { row.disc } else { 0 },
        }
    }

    fn discard_take(&mut self) {
        if let Some(t) = self.rec.take.take() {
            if !self.rec.preview {
                let _ = std::fs::remove_file(&t.path);
            }
        }
        self.rec.spans.clear();
        self.rec.rows.clear();
        self.rec.note = None;
    }

    fn open_leftover(&mut self, p: PathBuf) {
        self.rec.rec = None;
        self.rec.opening = true;
        let (tx, ctx) = (self.rec.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let r = record::scan(&p, &|_| {}).map(|(rate, frames, env)| Take { path: p.clone(), rate, frames, env, breaks: Vec::new() });
            let _ = tx.send(RecEv::Opened(r));
            ctx.request_repaint();
        });
    }

    /// Move the start of track `k` (and the end of the one before) to
    /// block `at`, keeping both at least a second long.
    fn move_cut(&mut self, k: usize, at: usize) {
        if k == 0 || k >= self.rec.spans.len() {
            return;
        }
        let lo = self.rec.spans[k - 1].start + PER_SEC;
        let hi = self.rec.spans[k].end.saturating_sub(PER_SEC);
        if lo >= hi {
            return;
        }
        let at = at.clamp(lo, hi);
        self.rec.spans[k - 1].end = at;
        self.rec.spans[k].start = at;
        self.rec.spans[k].kind = CutKind::Manual;
    }

    /// A preview of a recorded album (for checking the layout).
    pub(super) fn preview_recording(&mut self) {
        self.rec.preview = true;
        self.rec.listed = true;
        let src = |key: &str, label: &str, kind: record::SourceKind, active: bool| record::Source { key: key.into(), label: label.into(), kind, active };
        self.rec.inputs = vec![
            src("Line In (USB Audio CODEC)", "Line In (USB Audio CODEC)", record::SourceKind::Input, false),
            src("Microphone (Realtek Audio)", "Microphone (Realtek Audio)", record::SourceKind::Input, false),
            src(record::EVERYTHING, "Everything this computer plays", record::SourceKind::Everything, false),
            src("app:spotify.exe", "Spotify", record::SourceKind::App, true),
            src("app:firefox.exe", "Firefox", record::SourceKind::App, false),
        ];
        let songs = [222.0, 198.0, 251.0, 176.0, 233.0];
        let mut env = vec![-58.0f32; 3 * PER_SEC];
        for (i, s) in songs.iter().enumerate() {
            let n = (*s * PER_SEC as f64) as usize;
            env.extend((0..n).map(|k| -16.0 - ((k as f32 * 0.003).sin().abs() * 9.0) - if k < 300 { (300 - k) as f32 * 0.1 } else { 0.0 }));
            if i == 2 {
                env.extend(vec![-58.0; 15 * PER_SEC]);
            } else if i + 1 < songs.len() {
                env.extend(vec![-56.0; 2 * PER_SEC]);
            }
        }
        env.extend(vec![-58.0; 3 * PER_SEC]);
        let frames = env.len() as u64 * 441;
        self.rec.find_artist = "The Harbour Lights".into();
        self.rec.find_album = "Northern Tides".into();
        let names = ["Low Water", "Lantern Street", "Salt and Wire", "Grey Morning", "The Long Way Home"];
        let tracks: Vec<lookup::RelTrack> = names
            .iter()
            .zip(songs)
            .enumerate()
            .map(|(i, (t, s))| lookup::RelTrack {
                number: if i < 3 { format!("A{}", i + 1) } else { format!("B{}", i - 2) },
                title: t.to_string(),
                artist: "The Harbour Lights".into(),
                secs: s,
                disc: 1,
                position: i as u32 + 1,
                recording: String::new(),
            })
            .collect();
        self.rec.found = vec![FoundRelease { id: "p".into(), title: "Northern Tides".into(), artist: "The Harbour Lights".into(), date: "1984".into(), country: "GB".into(), format: "12\" Vinyl".into(), tracks: 5 }];
        self.rec.picked = Some(0);
        self.rec.playing = vec![true; tracks.len()];
        self.rec.release = Some(ReleaseInfo { id: "p".into(), title: "Northern Tides".into(), artist: "The Harbour Lights".into(), date: "1984".into(), format: "12\" Vinyl".into(), discs: 1, tracks, has_cover: false });
        self.rec.album = "Northern Tides".into();
        self.rec.album_artist = "The Harbour Lights".into();
        self.rec.year = "1984".into();
        if std::env::var_os("DISC_HARBOR_PREVIEW_SYNC").is_some() {
            // Line Sync waiting for the record to start.
            self.rec.preview_sync = true;
            self.rec.note = Some((DIM, "Line Sync is on: start the record or tape (or press play in the app). Recording starts by itself as soon as the sound begins, keeping the second before it, so nothing is cut off. At the end of a side, turn it over: the recording carries on.".into()));
            return;
        }
        if let Some(v) = std::env::var_os("DISC_HARBOR_PREVIEW_LIVE") {
            // Still recording, this many seconds in; past the album's end
            // the tape carries on with more songs.
            let secs: usize = v.to_string_lossy().parse().unwrap_or(400);
            let mut live = env;
            live.truncate(live.len() - 3 * PER_SEC);
            while live.len() < secs * PER_SEC {
                live.extend(vec![-56.0; 2 * PER_SEC]);
                live.extend((0..190 * PER_SEC).map(|k| -15.0 - ((k as f32 * 0.004).sin().abs() * 8.0)));
            }
            live.truncate(secs * PER_SEC);
            self.rec.preview_live = Some(live);
            self.rec.note = Some((DIM, "Recording: start the record or tape now. At the end of a side, turn it over: the recording carries on.".into()));
            return;
        }
        self.rec.take = Some(Take { path: PathBuf::from("preview.wav"), rate: 44100, frames, env, breaks: Vec::new() });
        self.split_take();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_tracks_of_one_save_never_share_a_file() {
        let mut used = std::collections::HashSet::new();
        let p = |s: &str| PathBuf::from(format!("M:/Band/Album/{s}"));
        assert_eq!(unique_path(p("02 - Omaha.flac"), &mut used), p("02 - Omaha.flac"));
        assert_eq!(unique_path(p("02 - omaha.flac"), &mut used), p("02 - omaha (2).flac"));
        assert_eq!(unique_path(p("02 - Omaha.flac"), &mut used), p("02 - Omaha (3).flac"));
        assert_eq!(unique_path(p("03 - Mr. Jones.flac"), &mut used), p("03 - Mr. Jones.flac"));
    }
}
