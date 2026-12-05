//! A mod's update check, as NeoForge's `updateJSONURL`: the mod names a JSON file in its
//! manifest (`update_url = https://...`), the app fetches it when asked and compares versions.
//!
//! ```json
//! { "latest": "1.3.0", "homepage": "https://example.org/my-mod", "notes": "Faster cars",
//!   "games": { "gta5-enhanced": "1.2.4" } }
//! ```
//!
//! `games` is optional: the latest version for one game, when it differs.

use serde::Deserialize;

#[derive(Debug, Clone, Deserialize, Default)]
pub struct Feed {
    pub latest: String,
    #[serde(default)]
    pub homepage: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub games: std::collections::BTreeMap<String, String>,
}

/// What the check found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    UpToDate,
    /// A newer version: which one, where to get it, what changed.
    Outdated { latest: String, homepage: String, notes: String },
    /// The installed one is newer than the feed (a build of the author's own).
    Ahead { latest: String },
    Failed(String),
}

/// Only `https://` addresses are fetched: a mod's manifest cannot send the app anywhere else.
pub fn usable_url(url: &str) -> Result<(), String> {
    let u = url.trim();
    if !u.to_ascii_lowercase().starts_with("https://") || u.len() <= "https://".len() || u.contains(char::is_whitespace) {
        return Err(format!("update_url must be an https:// address: {u:?}"));
    }
    Ok(())
}

/// Compares `installed` with the feed `json`, for `game`.
pub fn status(json: &[u8], installed: &str, game: &str) -> Status {
    let feed: Feed = match serde_json::from_slice(json) {
        Ok(f) => f,
        Err(e) => return Status::Failed(format!("not the expected JSON: {e}")),
    };
    let latest = feed.games.get(game).cloned().unwrap_or(feed.latest.clone());
    if latest.trim().is_empty() {
        return Status::Failed("the feed names no latest version".into());
    }
    match tessera_sdk::version::compare(installed, &latest) {
        std::cmp::Ordering::Less => {
            // Only a homepage on the web is offered as a link.
            let homepage = if feed.homepage.to_ascii_lowercase().starts_with("https://") { feed.homepage } else { String::new() };
            Status::Outdated { latest, homepage, notes: feed.notes }
        }
        std::cmp::Ordering::Equal => Status::UpToDate,
        std::cmp::Ordering::Greater => Status::Ahead { latest },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statuses() {
        let j = br#"{"latest":"1.3.0","homepage":"https://x.org/m","notes":"n","games":{"g2":"1.2"}}"#;
        assert_eq!(status(j, "1.2.9", "g"), Status::Outdated { latest: "1.3.0".into(), homepage: "https://x.org/m".into(), notes: "n".into() });
        assert_eq!(status(j, "1.3", "g"), Status::UpToDate);
        assert_eq!(status(j, "1.4", "g"), Status::Ahead { latest: "1.3.0".into() });
        assert_eq!(status(j, "1.2", "g2"), Status::UpToDate);
        assert!(matches!(status(b"<html>", "1", "g"), Status::Failed(_)));
        let bad_home = br#"{"latest":"2","homepage":"file:///c:/x"}"#;
        assert!(matches!(status(bad_home, "1", "g"), Status::Outdated { homepage, .. } if homepage.is_empty()));
        assert!(usable_url("https://x.org/u.json").is_ok());
        assert!(usable_url("http://x.org/u.json").is_err() && usable_url("file:///c:/x").is_err() && usable_url("https://").is_err());
    }
}
