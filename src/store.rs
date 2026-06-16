use crate::config;
use crate::models::{Episode, Playlist, Podcast};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Progress {
    pub position: f64,
    pub duration: f64,
    #[serde(default)]
    pub finished: bool,
    #[serde(default)]
    pub updated: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LastPlayed {
    pub episode: Episode,
    pub position: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadEntry {
    pub path: String,
    pub episode: Episode,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Bookmark {
    pub episode: Episode,
    pub position: f64,
    pub created: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ShowStat {
    pub seconds: f64,
    pub count: u64,
}

/// All-time listening statistics (for the Year-in-Review overlay).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Stats {
    /// Total seconds of content listened.
    pub seconds: f64,
    /// Episodes finished.
    pub finished: u64,
    /// Per-show totals, keyed by feed title.
    pub per_show: HashMap<String, ShowStat>,
    /// Seconds listened per calendar day ("YYYY-MM-DD"), for streaks.
    pub by_day: HashMap<String, f64>,
}

impl Stats {
    /// Top shows by listening time, descending.
    pub fn top_shows(&self, n: usize) -> Vec<(String, ShowStat)> {
        let mut v: Vec<(String, ShowStat)> = self
            .per_show
            .iter()
            .map(|(k, s)| (k.clone(), s.clone()))
            .collect();
        v.sort_by(|a, b| b.1.seconds.partial_cmp(&a.1.seconds).unwrap_or(std::cmp::Ordering::Equal));
        v.truncate(n);
        v
    }
}

/// All persisted state. Each field maps to one JSON file in the data dir.
pub struct Store {
    pub subscriptions: Vec<Podcast>,
    pub queue: Vec<Episode>,
    pub playlists: Vec<Playlist>,
    pub progress: HashMap<String, Progress>,
    pub downloads: HashMap<String, DownloadEntry>,
    pub last: Option<LastPlayed>,
    /// Aggregated latest episodes across subscribed shows (cached for instant open).
    pub inbox: Vec<Episode>,
    /// feed_id -> last fetch unix time, so refresh can skip fresh feeds.
    pub feed_fetched: HashMap<i64, i64>,
    /// Unix time the inbox was last viewed; episodes newer than this are "new".
    pub inbox_seen: i64,
    /// Remembered playback speed per show (feed_id -> speed).
    pub speeds: HashMap<i64, f64>,
    pub bookmarks: Vec<Bookmark>,
    /// Recently played episodes, most-recent first.
    pub history: Vec<Episode>,
    /// Feeds whose new episodes auto-download.
    pub auto_download: std::collections::HashSet<i64>,
    pub stats: Stats,
    data_dir: PathBuf,
}

impl Store {
    pub fn load() -> Self {
        // CURLYPOD_DATA_DIR overrides the default location (used by self-tests so
        // they never touch real user data).
        let data_dir = std::env::var("CURLYPOD_DATA_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|_| config::dirs().data_dir().to_path_buf());
        let _ = std::fs::create_dir_all(&data_dir);
        let downloads_dir = data_dir.join("downloads");
        let _ = std::fs::create_dir_all(&downloads_dir);

        fn parse<T: for<'de> Deserialize<'de>>(dir: &std::path::Path, name: &str) -> Option<T> {
            std::fs::read_to_string(dir.join(name))
                .ok()
                .and_then(|s| serde_json::from_str(&s).ok())
        }

        Store {
            subscriptions: parse(&data_dir, "subscriptions.json").unwrap_or_default(),
            queue: parse(&data_dir, "queue.json").unwrap_or_default(),
            playlists: parse(&data_dir, "playlists.json").unwrap_or_default(),
            progress: parse(&data_dir, "progress.json").unwrap_or_default(),
            downloads: parse(&data_dir, "downloads.json").unwrap_or_default(),
            last: parse(&data_dir, "last.json"),
            inbox: parse(&data_dir, "inbox.json").unwrap_or_default(),
            feed_fetched: parse(&data_dir, "feed_fetched.json").unwrap_or_default(),
            inbox_seen: parse(&data_dir, "inbox_seen.json").unwrap_or(0),
            speeds: parse(&data_dir, "speeds.json").unwrap_or_default(),
            bookmarks: parse(&data_dir, "bookmarks.json").unwrap_or_default(),
            history: parse(&data_dir, "history.json").unwrap_or_default(),
            auto_download: parse(&data_dir, "auto_download.json").unwrap_or_default(),
            stats: parse(&data_dir, "stats.json").unwrap_or_default(),
            data_dir,
        }
    }

    pub fn downloads_dir(&self) -> PathBuf {
        self.data_dir.join("downloads")
    }

    fn write(&self, name: &str, value: &impl Serialize) {
        if let Ok(s) = serde_json::to_string_pretty(value) {
            let _ = std::fs::write(self.data_dir.join(name), s);
        }
    }

    pub fn save_subscriptions(&self) {
        self.write("subscriptions.json", &self.subscriptions);
    }
    pub fn save_queue(&self) {
        self.write("queue.json", &self.queue);
    }
    pub fn save_progress(&self) {
        self.write("progress.json", &self.progress);
    }
    pub fn save_downloads(&self) {
        self.write("downloads.json", &self.downloads);
    }
    pub fn save_last(&self) {
        self.write("last.json", &self.last);
    }

    pub fn is_subscribed(&self, id: i64) -> bool {
        self.subscriptions.iter().any(|p| p.id == id)
    }

    /// Toggle subscription. Returns true if now subscribed.
    pub fn toggle_subscribe(&mut self, pod: &Podcast) -> bool {
        if let Some(idx) = self.subscriptions.iter().position(|p| p.id == pod.id) {
            self.subscriptions.remove(idx);
            self.save_subscriptions();
            false
        } else {
            self.subscriptions.push(pod.clone());
            self.save_subscriptions();
            true
        }
    }

    pub fn enqueue(&mut self, ep: &Episode) {
        if !self.queue.iter().any(|e| e.key() == ep.key()) {
            self.queue.push(ep.clone());
            self.save_queue();
        }
    }

    pub fn dequeue_key(&mut self, key: &str) {
        self.queue.retain(|e| e.key() != key);
        self.save_queue();
    }

    /// Move queue item at `idx` by `delta` (-1 up, +1 down). Returns the new index.
    pub fn move_queue(&mut self, idx: usize, delta: i64) -> usize {
        let new = move_in_vec(&mut self.queue, idx, delta);
        self.save_queue();
        new
    }

    pub fn move_playlist_item(&mut self, pl: usize, idx: usize, delta: i64) -> usize {
        if let Some(p) = self.playlists.get_mut(pl) {
            let new = move_in_vec(&mut p.episodes, idx, delta);
            self.save_playlists();
            new
        } else {
            idx
        }
    }

    // ---- Auto-download favorites ---------------------------------------

    pub fn is_auto_download(&self, feed_id: i64) -> bool {
        self.auto_download.contains(&feed_id)
    }

    /// Inbox episodes from auto-download feeds that are new and not yet downloaded.
    pub fn auto_download_candidates(&self) -> Vec<Episode> {
        self.inbox
            .iter()
            .filter(|e| {
                self.auto_download.contains(&e.feed_id)
                    && self.is_new(e)
                    && self.download_path(&e.key()).is_none()
            })
            .cloned()
            .collect()
    }

    /// Toggle auto-download for a feed. Returns true if now enabled.
    pub fn toggle_auto_download(&mut self, feed_id: i64) -> bool {
        let now_on = if self.auto_download.contains(&feed_id) {
            self.auto_download.remove(&feed_id);
            false
        } else {
            self.auto_download.insert(feed_id);
            true
        };
        self.write("auto_download.json", &self.auto_download);
        now_on
    }

    // ---- Stats ---------------------------------------------------------

    pub fn save_stats(&self) {
        self.write("stats.json", &self.stats);
    }

    /// Accumulate listened seconds for a show and day (in memory; caller saves).
    pub fn add_listen(&mut self, feed_title: &str, secs: f64, day: &str) {
        let name = if feed_title.trim().is_empty() {
            "Unknown".to_string()
        } else {
            feed_title.to_string()
        };
        self.stats.seconds += secs;
        let s = self.stats.per_show.entry(name).or_default();
        s.seconds += secs;
        *self.stats.by_day.entry(day.to_string()).or_default() += secs;
    }

    pub fn record_finished(&mut self, feed_title: &str) {
        let name = if feed_title.trim().is_empty() {
            "Unknown".to_string()
        } else {
            feed_title.to_string()
        };
        self.stats.finished += 1;
        self.stats.per_show.entry(name).or_default().count += 1;
        self.save_stats();
    }

    pub fn day_seconds(&self, day: &str) -> f64 {
        self.stats.by_day.get(day).copied().unwrap_or(0.0)
    }

    // ---- History -------------------------------------------------------

    /// Record an episode as just-played: move it to the front, dedupe, cap at 50.
    pub fn push_history(&mut self, ep: &Episode) {
        let key = ep.key();
        self.history.retain(|e| e.key() != key);
        self.history.insert(0, ep.clone());
        self.history.truncate(50);
        self.write("history.json", &self.history);
    }

    // ---- Playlists -----------------------------------------------------

    pub fn save_playlists(&self) {
        self.write("playlists.json", &self.playlists);
    }

    pub fn create_playlist(&mut self, name: &str) -> usize {
        self.playlists.push(Playlist {
            name: name.to_string(),
            episodes: Vec::new(),
        });
        self.save_playlists();
        self.playlists.len() - 1
    }

    pub fn delete_playlist(&mut self, idx: usize) {
        if idx < self.playlists.len() {
            self.playlists.remove(idx);
            self.save_playlists();
        }
    }

    /// Add an episode to a playlist (no duplicates). Returns true if added.
    pub fn add_to_playlist(&mut self, idx: usize, ep: &Episode) -> bool {
        let Some(pl) = self.playlists.get_mut(idx) else {
            return false;
        };
        if pl.episodes.iter().any(|e| e.key() == ep.key()) {
            return false;
        }
        pl.episodes.push(ep.clone());
        self.save_playlists();
        true
    }

    pub fn remove_from_playlist(&mut self, idx: usize, key: &str) {
        if let Some(pl) = self.playlists.get_mut(idx) {
            pl.episodes.retain(|e| e.key() != key);
            self.save_playlists();
        }
    }

    // ---- Inbox (new episodes across subscriptions) ---------------------

    pub fn save_inbox(&self) {
        self.write("inbox.json", &self.inbox);
    }
    pub fn save_feed_fetched(&self) {
        self.write("feed_fetched.json", &self.feed_fetched);
    }

    /// Merge freshly fetched episodes into the inbox: dedupe by key, keep only
    /// episodes from still-subscribed feeds, sort newest-first, cap the size.
    pub fn merge_inbox(&mut self, eps: Vec<Episode>) {
        for mut e in eps {
            // Backfill the show name from the subscription when the feed omits it.
            if e.feed_title.trim().is_empty() {
                if let Some(p) = self.subscriptions.iter().find(|p| p.id == e.feed_id) {
                    e.feed_title = p.title.clone();
                }
            }
            if !self.inbox.iter().any(|x| x.key() == e.key()) {
                self.inbox.push(e);
            }
        }
        let subscribed: std::collections::HashSet<i64> =
            self.subscriptions.iter().map(|p| p.id).collect();
        self.inbox.retain(|e| subscribed.contains(&e.feed_id));
        // Backfill show names on any existing entries that lack one.
        for e in &mut self.inbox {
            if e.feed_title.trim().is_empty() {
                if let Some(p) = self.subscriptions.iter().find(|p| p.id == e.feed_id) {
                    e.feed_title = p.title.clone();
                }
            }
        }
        self.inbox
            .sort_by(|a, b| b.date_published.cmp(&a.date_published));
        self.inbox.truncate(200);
        self.save_inbox();
    }

    pub fn record_fetched(&mut self, fetched: &[(i64, i64)]) {
        for (id, ts) in fetched {
            self.feed_fetched.insert(*id, *ts);
        }
        self.save_feed_fetched();
    }

    /// Count of inbox episodes published since last viewed and not finished.
    pub fn inbox_new_count(&self) -> usize {
        self.inbox
            .iter()
            .filter(|e| e.date_published > self.inbox_seen)
            .filter(|e| !self.progress.get(&e.key()).map(|p| p.finished).unwrap_or(false))
            .count()
    }

    pub fn is_new(&self, e: &Episode) -> bool {
        e.date_published > self.inbox_seen
            && !self.progress.get(&e.key()).map(|p| p.finished).unwrap_or(false)
    }

    pub fn mark_inbox_seen(&mut self) {
        self.inbox_seen = now();
        self.write("inbox_seen.json", &self.inbox_seen);
    }

    // ---- Per-show speed + bookmarks ------------------------------------

    pub fn speed_for(&self, feed_id: i64) -> f64 {
        self.speeds.get(&feed_id).copied().unwrap_or(1.0)
    }

    pub fn set_speed(&mut self, feed_id: i64, speed: f64) {
        if (speed - 1.0).abs() < 0.01 {
            self.speeds.remove(&feed_id);
        } else {
            self.speeds.insert(feed_id, speed);
        }
        self.write("speeds.json", &self.speeds);
    }

    pub fn add_bookmark(&mut self, ep: &Episode, position: f64) {
        self.bookmarks.push(Bookmark {
            episode: ep.clone(),
            position,
            created: now(),
        });
        self.bookmarks.sort_by(|a, b| b.created.cmp(&a.created));
        self.write("bookmarks.json", &self.bookmarks);
    }

    pub fn remove_bookmark(&mut self, idx: usize) {
        if idx < self.bookmarks.len() {
            self.bookmarks.remove(idx);
            self.write("bookmarks.json", &self.bookmarks);
        }
    }

    // ---- OPML ----------------------------------------------------------

    /// Write subscriptions to an OPML file. Returns the count exported.
    pub fn export_opml(&self, path: &std::path::Path) -> std::io::Result<usize> {
        let mut s = String::from(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<opml version=\"2.0\">\n  <head><title>curlypod subscriptions</title></head>\n  <body>\n",
        );
        for p in &self.subscriptions {
            s.push_str(&format!(
                "    <outline type=\"rss\" text=\"{0}\" title=\"{0}\" xmlUrl=\"{1}\"/>\n",
                xml_escape(&p.title),
                xml_escape(&p.feed_url),
            ));
        }
        s.push_str("  </body>\n</opml>\n");
        std::fs::write(path, s)?;
        Ok(self.subscriptions.len())
    }

    // ---- Downloads -----------------------------------------------------

    pub fn add_download(&mut self, ep: &Episode, path: String) {
        self.downloads.insert(
            ep.key(),
            DownloadEntry {
                path,
                episode: ep.clone(),
            },
        );
        self.save_downloads();
    }

    /// Delete a downloaded file and forget it. Returns true if one existed.
    pub fn delete_download(&mut self, key: &str) -> bool {
        if let Some(entry) = self.downloads.remove(key) {
            let _ = std::fs::remove_file(&entry.path);
            self.save_downloads();
            true
        } else {
            false
        }
    }

    /// Downloaded episodes paired with their on-disk byte size, newest first.
    pub fn downloaded_episodes(&self) -> Vec<(Episode, u64)> {
        let mut out: Vec<(Episode, u64)> = self
            .downloads
            .values()
            .map(|e| {
                let size = std::fs::metadata(&e.path).map(|m| m.len()).unwrap_or(0);
                (e.episode.clone(), size)
            })
            .collect();
        out.sort_by(|a, b| b.0.date_published.cmp(&a.0.date_published));
        out
    }

    pub fn progress_for(&self, key: &str) -> Option<&Progress> {
        self.progress.get(key)
    }

    pub fn set_progress(&mut self, key: String, position: f64, duration: f64) {
        let finished = duration > 0.0 && position >= duration - 30.0;
        let entry = self.progress.entry(key).or_default();
        entry.position = position;
        if duration > 0.0 {
            entry.duration = duration;
        }
        entry.finished = finished || entry.finished;
        entry.updated = now();
    }

    pub fn mark_finished(&mut self, key: &str) {
        let entry = self.progress.entry(key.to_string()).or_default();
        entry.finished = true;
        entry.position = 0.0;
        entry.updated = now();
        self.save_progress();
    }

    pub fn toggle_finished(&mut self, key: &str) {
        let entry = self.progress.entry(key.to_string()).or_default();
        entry.finished = !entry.finished;
        if entry.finished {
            entry.position = 0.0;
        }
        entry.updated = now();
        self.save_progress();
    }

    pub fn download_path(&self, key: &str) -> Option<&String> {
        self.downloads.get(key).map(|e| &e.path)
    }

    pub fn download_size(&self, key: &str) -> u64 {
        self.downloads
            .get(key)
            .and_then(|e| std::fs::metadata(&e.path).ok())
            .map(|m| m.len())
            .unwrap_or(0)
    }
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Move element at `idx` by `delta` within a vec, clamped. Returns new index.
fn move_in_vec<T>(v: &mut [T], idx: usize, delta: i64) -> usize {
    if v.is_empty() || idx >= v.len() {
        return idx;
    }
    let target = (idx as i64 + delta).clamp(0, v.len() as i64 - 1) as usize;
    if target != idx {
        v.swap(idx, target);
    }
    target
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Extract feed URLs (xmlUrl attributes) from an OPML document.
pub fn parse_opml_urls(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for (idx, _) in text.match_indices("xmlUrl=") {
        let rest = &text[idx + "xmlUrl=".len()..];
        let mut chars = rest.chars();
        let quote = match chars.next() {
            Some(q @ ('"' | '\'')) => q,
            _ => continue,
        };
        if let Some(end) = rest[1..].find(quote) {
            let url = &rest[1..1 + end];
            let url = url
                .replace("&amp;", "&")
                .replace("&lt;", "<")
                .replace("&gt;", ">")
                .replace("&quot;", "\"");
            if !url.trim().is_empty() {
                out.push(url);
            }
        }
    }
    out
}
