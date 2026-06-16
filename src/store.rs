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

/// All persisted state. Each field maps to one JSON file in the data dir.
pub struct Store {
    pub subscriptions: Vec<Podcast>,
    pub queue: Vec<Episode>,
    pub playlists: Vec<Playlist>,
    pub progress: HashMap<String, Progress>,
    pub downloads: HashMap<String, DownloadEntry>,
    pub last: Option<LastPlayed>,
    data_dir: PathBuf,
}

impl Store {
    pub fn load() -> Self {
        let data_dir = config::dirs().data_dir().to_path_buf();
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
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}
