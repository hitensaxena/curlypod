use serde::{Deserialize, Serialize};

/// A podcast (feed). We keep a clean, owned shape that we control for storage,
/// and convert from the Podcast Index JSON in `api.rs`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Podcast {
    pub id: i64,
    pub title: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub image: String,
    #[serde(default)]
    pub feed_url: String,
    #[serde(default)]
    pub episode_count: i64,
    #[serde(default)]
    pub categories: String,
}

/// A single episode within a feed.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Episode {
    pub id: i64,
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub date_published: i64,
    pub enclosure_url: String,
    #[serde(default)]
    pub duration: i64,
    #[serde(default)]
    pub image: String,
    #[serde(default)]
    pub feed_id: i64,
    #[serde(default)]
    pub feed_title: String,
    #[serde(default)]
    pub guid: String,
    #[serde(default)]
    pub chapters_url: String,
}

impl Episode {
    /// Stable key used for progress / downloads. Prefer guid, fall back to the
    /// enclosure URL (guids are occasionally missing or non-unique in the wild).
    pub fn key(&self) -> String {
        if !self.guid.trim().is_empty() {
            self.guid.clone()
        } else {
            self.enclosure_url.clone()
        }
    }
}

/// A chapter marker (Podcasting 2.0 or embedded ID3, surfaced by mpv).
#[derive(Debug, Clone)]
pub struct Chapter {
    pub start: f64,
    pub title: String,
}

/// A user-created, named collection of episodes.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Playlist {
    pub name: String,
    #[serde(default)]
    pub episodes: Vec<Episode>,
}
