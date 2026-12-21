//! Naming recorded tracks when the album isn't known: each track's sound
//! is turned into an audio fingerprint (a short summary of how it sounds)
//! and looked up on AcoustID, which links it to MusicBrainz. The album
//! most of the tracks agree on is taken. Only the fingerprint and the
//! track's length are sent, with the app's AcoustID key; nothing about the
//! person or their files.

use serde_json::Value;

/// A fingerprint of up to the first two minutes of a track, in the form
/// AcoustID reads (compressed, then base64 for web addresses).
pub fn fingerprint(samples: &[i16], rate: u32) -> Result<String, String> {
    use rusty_chromaprint::{Configuration, FingerprintCompressor, Fingerprinter};
    let config = Configuration::preset_test2();
    let mut p = Fingerprinter::new(&config);
    p.start(rate, 2).map_err(|e| format!("Couldn't fingerprint the track ({e:?})"))?;
    let max = (rate as usize * 120 * 2).min(samples.len());
    p.consume(&samples[..max]);
    p.finish();
    let fp = p.fingerprint();
    if fp.is_empty() {
        return Err("The track is too short to recognise".into());
    }
    Ok(base64_url(&FingerprintCompressor::from(&config).compress(fp)))
}

/// Base64 with "-" and "_" and no padding, as Chromaprint writes it.
fn base64_url(data: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(data.len() * 4 / 3 + 3);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for k in 0..=c.len() {
            out.push(ABC[(n >> (18 - 6 * k) & 63) as usize] as char);
        }
    }
    out
}

/// A recording AcoustID matched, with the album editions it is on.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Hit {
    /// How sure AcoustID is (0..1).
    pub score: f64,
    /// MusicBrainz recording id.
    pub recording: String,
    pub title: String,
    pub artist: String,
    /// (release id, its format, e.g. "12\" Vinyl").
    pub releases: Vec<(String, String)>,
}

/// AcoustID allows three lookups a second.
fn pace() {
    static LAST: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(t) = *last {
        let gap = std::time::Duration::from_millis(400);
        if t.elapsed() < gap {
            std::thread::sleep(gap - t.elapsed());
        }
    }
    *last = Some(std::time::Instant::now());
}

/// Ask AcoustID who made a track (`secs` long, with fingerprint `fp`).
pub fn lookup(key: &str, fp: &str, secs: f64) -> Result<Vec<Hit>, String> {
    let agent = crate::lookup::agent()?;
    let duration = (secs.round() as u64).to_string();
    let mut last_err = String::new();
    for attempt in 0..3 {
        pace();
        let r = agent.post("https://api.acoustid.org/v2/lookup").send_form(&[
            ("format", "json"),
            ("client", key.trim()),
            ("meta", "recordings releases tracks"),
            ("duration", duration.as_str()),
            ("fingerprint", fp),
        ]);
        match r {
            Ok(resp) => {
                let v: Value = resp.into_json().map_err(|e| format!("AcoustID sent something unreadable ({e})"))?;
                return parse_lookup(&v);
            }
            Err(ureq::Error::Status(code, resp)) => {
                let v: Value = resp.into_json().unwrap_or(Value::Null);
                if v["status"] == "error" {
                    return parse_lookup(&v);
                }
                last_err = format!("AcoustID answered with an error ({code})");
                if code != 503 && code != 429 {
                    break;
                }
            }
            Err(e) => last_err = format!("Couldn't reach AcoustID — is the internet connected? ({e})"),
        }
        std::thread::sleep(std::time::Duration::from_secs(2 << attempt));
    }
    Err(last_err)
}

pub fn parse_lookup(v: &Value) -> Result<Vec<Hit>, String> {
    if v["status"] == "error" {
        let msg = v["error"]["message"].as_str().unwrap_or("unknown problem");
        return Err(if msg.contains("key") || v["error"]["code"].as_u64() == Some(4) {
            "AcoustID didn't accept the key (check it in the box above)".to_string()
        } else {
            format!("AcoustID couldn't look it up ({msg})")
        });
    }
    let mut out = Vec::new();
    for r in v["results"].as_array().into_iter().flatten() {
        let score = r["score"].as_f64().unwrap_or(0.0);
        for rec in r["recordings"].as_array().into_iter().flatten() {
            let title = rec["title"].as_str().unwrap_or("").to_string();
            if title.is_empty() {
                continue; // Known sound with no names attached.
            }
            let artist = rec["artists"]
                .as_array()
                .map(|a| a.iter().map(|x| format!("{}{}", x["name"].as_str().unwrap_or(""), x["joinphrase"].as_str().unwrap_or(""))).collect::<String>())
                .unwrap_or_default();
            let releases = rec["releases"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|rel| {
                    let id = rel["id"].as_str()?.to_string();
                    let format = rel["mediums"].as_array().and_then(|m| m.first()).and_then(|m| m["format"].as_str()).unwrap_or("").to_string();
                    Some((id, format))
                })
                .collect();
            out.push(Hit { score, recording: rec["id"].as_str().unwrap_or("").to_string(), title, artist, releases });
        }
    }
    Ok(out)
}

/// What the lookups agree on.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Verdict {
    /// The album edition most tracks are on, and on how many.
    pub release: Option<(String, usize)>,
    /// For each track: the recording it best matched.
    pub tracks: Vec<Option<Hit>>,
}

/// Choose the album edition the most tracks are on (a record or tape
/// first when it's a tie, since that's what was played) and, for each
/// track, its best match, preferring a recording on that album.
pub fn decide(per_track: &[Vec<Hit>]) -> Verdict {
    use std::collections::HashMap;
    let mut votes: HashMap<&str, (usize, bool)> = HashMap::new();
    for hits in per_track {
        let mut seen = std::collections::HashSet::new();
        for h in hits.iter().filter(|h| h.score >= 0.5) {
            for (id, format) in &h.releases {
                if seen.insert(id.as_str()) {
                    let f = format.to_lowercase();
                    let e = votes.entry(id.as_str()).or_insert((0, false));
                    e.0 += 1;
                    e.1 |= f.contains("vinyl") || f.contains("cassette");
                }
            }
        }
    }
    let release = votes.iter().max_by(|a, b| a.1 .0.cmp(&b.1 .0).then(a.1 .1.cmp(&b.1 .1)).then(b.0.cmp(a.0))).map(|(id, (n, _))| (id.to_string(), *n));
    let tracks = per_track
        .iter()
        .map(|hits| {
            let on_album = |h: &&Hit| release.as_ref().is_some_and(|(id, _)| h.releases.iter().any(|(r, _)| r == id));
            let best = |list: Vec<&Hit>| list.into_iter().max_by(|a, b| a.score.partial_cmp(&b.score).unwrap_or(std::cmp::Ordering::Equal)).cloned();
            best(hits.iter().filter(|h| h.score >= 0.5).filter(on_album).collect()).or_else(|| best(hits.iter().filter(|h| h.score >= 0.5).collect()))
        })
        .collect();
    Verdict { release, tracks }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_chromaprint() {
        assert_eq!(base64_url(b"Man"), "TWFu");
        assert_eq!(base64_url(b"Ma"), "TWE");
        assert_eq!(base64_url(&[0xFB, 0xFF]), "-_8");
    }

    #[test]
    fn a_tone_has_a_fingerprint() {
        let rate = 44100;
        let s: Vec<i16> = (0..rate * 20).flat_map(|i| {
            let t = i as f32 / rate as f32;
            let v = ((t * 440.0 * 6.283).sin() * 6000.0 + (t * 660.0 * 6.283 * (1.0 + (t * 0.5).sin() * 0.1)).sin() * 4000.0) as i16;
            [v, v]
        }).collect();
        let fp = fingerprint(&s, rate as u32).unwrap();
        // Algorithm 1, then the compressed fingerprint.
        assert!(fp.starts_with("AQ") && fp.len() > 50, "{fp}");
    }

    #[test]
    fn the_album_most_tracks_are_on_wins() {
        let v: Value = serde_json::from_str(
            r#"{"status":"ok","results":[{"score":0.93,"recordings":[
                {"id":"r1","title":"One","artists":[{"name":"Band"}],
                 "releases":[{"id":"single","mediums":[{"format":"7\" Vinyl"}]},{"id":"lp","mediums":[{"format":"12\" Vinyl"}]}]},
                {"id":"r0"}]}]}"#,
        )
        .unwrap();
        let one = parse_lookup(&v).unwrap();
        assert_eq!(one.len(), 1);
        assert_eq!((one[0].title.as_str(), one[0].artist.as_str()), ("One", "Band"));
        let hit = |rec: &str, rels: &[&str], score: f64| Hit { score, recording: rec.into(), title: rec.into(), artist: "Band".into(), releases: rels.iter().map(|r| (r.to_string(), String::new())).collect() };
        let per = vec![one, vec![hit("r2", &["lp", "best-of"], 0.9)], vec![hit("live", &["live-album"], 0.95), hit("r3", &["lp"], 0.8)], vec![hit("x", &["other"], 0.2)]];
        let v = decide(&per);
        assert_eq!(v.release, Some(("lp".to_string(), 3)));
        let names: Vec<Option<&str>> = v.tracks.iter().map(|t| t.as_ref().map(|h| h.recording.as_str())).collect();
        assert_eq!(names, [Some("r1"), Some("r2"), Some("r3"), None]);
        let err: Value = serde_json::from_str(r#"{"status":"error","error":{"code":4,"message":"invalid API key"}}"#).unwrap();
        assert!(parse_lookup(&err).unwrap_err().contains("key"));
    }
}
