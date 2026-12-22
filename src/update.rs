//! Is there a newer Disc Harbor? Asks GitHub for the project's latest
//! release (drafts and test releases are left out by GitHub). Only the
//! app's generic User-Agent is sent, nothing about the person.

use serde_json::Value;

/// Where the downloads are.
pub const RELEASES_URL: &str = "https://github.com/rjauk/disc-harbor/releases/latest";
const API_URL: &str = "https://api.github.com/repos/rjauk/disc-harbor/releases/latest";

/// This copy's version.
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");

/// A day, in seconds: GitHub is asked at most this often by itself.
pub const EVERY: u64 = 24 * 60 * 60;

/// The latest release's version ("0.1.2"), or None when there are no
/// releases to see (none yet, or the project isn't public).
pub fn latest() -> Result<Option<String>, String> {
    let agent = crate::lookup::agent()?;
    match agent.get(API_URL).set("Accept", "application/vnd.github+json").call() {
        Ok(resp) => {
            let v: Value = resp.into_json().map_err(|e| format!("GitHub sent something unreadable ({e})"))?;
            Ok(version_of(&v))
        }
        Err(ureq::Error::Status(404, _)) => Ok(None),
        Err(ureq::Error::Status(code, _)) => Err(format!("GitHub answered with an error ({code})")),
        Err(ureq::Error::Transport(e)) => Err(format!("Couldn't reach GitHub ({e})")),
    }
}

/// The version in a release answer: its tag without the "v".
pub fn version_of(release: &Value) -> Option<String> {
    let tag = release["tag_name"].as_str()?.trim();
    let v = tag.trim_start_matches(['v', 'V']);
    (!v.is_empty() && v.starts_with(|c: char| c.is_ascii_digit())).then(|| v.to_string())
}

/// "0.1.10" -> [0, 1, 10]; anything after "-" or "+" is left out.
fn numbers(v: &str) -> Vec<u64> {
    let v = v.trim().trim_start_matches(['v', 'V']);
    let v = v.split(['-', '+']).next().unwrap_or("");
    v.split('.')
        .map(|p| p.chars().take_while(|c| c.is_ascii_digit()).collect::<String>().parse().unwrap_or(0))
        .collect()
}

/// Is `latest` a newer version than `current`?
pub fn is_newer(latest: &str, current: &str) -> bool {
    let (mut a, mut b) = (numbers(latest), numbers(current));
    let n = a.len().max(b.len());
    a.resize(n, 0);
    b.resize(n, 0);
    a > b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_versions() {
        assert!(is_newer("0.1.2", "0.1.1"));
        assert!(is_newer("v0.2.0", "0.1.9"));
        assert!(is_newer("0.1.10", "0.1.9"));
        assert!(is_newer("1.0", "0.9.9"));
        assert!(!is_newer("0.1.1", "0.1.1"));
        assert!(!is_newer("0.1.1", "0.1.1.0"));
        assert!(!is_newer("0.1.0", "0.1.1"));
        assert!(!is_newer("", "0.1.1"));
    }

    /// Asks the real GitHub (run with --ignored).
    #[test]
    #[ignore]
    fn asks_github() {
        let found = latest();
        eprintln!("GitHub's latest release: {found:?}");
        assert!(found.is_ok(), "{found:?}");
    }

    #[test]
    fn reads_the_release_tag() {
        let v: Value = serde_json::json!({"tag_name": "v0.1.2", "html_url": "x"});
        assert_eq!(version_of(&v).as_deref(), Some("0.1.2"));
        assert_eq!(version_of(&serde_json::json!({"tag_name": "nightly"})), None);
        assert_eq!(version_of(&serde_json::json!({})), None);
    }
}
