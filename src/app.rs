use crate::api;
use crate::config::Config;
use crate::models::{Chapter, Episode, Podcast};
use crate::player::{PlayerCmd, PlayerEvent};
use crate::store::{LastPlayed, Store};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use futures_util::StreamExt;
use std::sync::Arc;
use tokio::io::AsyncWriteExt;
use tokio::sync::mpsc::UnboundedSender;

/// Discover topics. (label, search-or-category term, is_trending_category)
pub const TOPICS: &[(&str, &str, bool)] = &[
    ("Trending", "", true),
    ("AI", "artificial intelligence", false),
    ("Design", "design", false),
    ("Psychology", "psychology", false),
    ("Philosophy", "philosophy", false),
    ("Spirituality", "spirituality", false),
    ("Technology", "technology", false),
    ("Science", "science", false),
    ("Health", "health", false),
    ("Business", "business", false),
    ("History", "history", false),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    Discover,
    Library,
    Queue,
}

/// Messages from background tasks (network, player) into the main loop.
pub enum AppEvent {
    Player(PlayerEvent),
    SearchResults(Result<Vec<Podcast>, String>),
    Episodes(i64, Result<Vec<Episode>, String>),
    Downloaded(String, Result<String, String>),
}

pub struct NowPlaying {
    pub episode: Episode,
    pub position: f64,
    pub duration: f64,
    pub paused: bool,
    pub speed: f64,
    pub muted: bool,
    pub chapters: Vec<Chapter>,
}

impl NowPlaying {
    pub fn current_chapter(&self) -> Option<(usize, &Chapter)> {
        self.chapters
            .iter()
            .enumerate()
            .rev()
            .find(|(_, c)| self.position + 0.5 >= c.start)
    }
}

pub struct App {
    pub tx: UnboundedSender<AppEvent>,
    pub api: Option<Arc<api::Client>>,
    pub player_tx: UnboundedSender<PlayerCmd>,
    pub store: Store,

    pub view: View,
    pub status: String,
    pub status_ttl: u8,

    // Discover
    pub topic_idx: usize,
    pub searching: bool,
    pub search_input: String,
    pub results: Vec<Podcast>,
    pub results_idx: usize,
    pub loading: bool,

    // Detail (episode list for a podcast)
    pub detail: Option<Podcast>,
    pub episodes: Vec<Episode>,
    pub episode_idx: usize,

    pub library_idx: usize,
    pub queue_idx: usize,

    pub np: Option<NowPlaying>,
    pub show_help: bool,

    pub should_quit: bool,
    autosave_tick: u8,
}

impl App {
    pub fn new(
        cfg: &Config,
        tx: UnboundedSender<AppEvent>,
        player_tx: UnboundedSender<PlayerCmd>,
    ) -> Self {
        let has_keys = cfg.has_keys();
        let api = if has_keys {
            Some(Arc::new(api::Client::new(
                cfg.pi_key.clone(),
                cfg.pi_secret.clone(),
            )))
        } else {
            None
        };
        let store = Store::load();
        let status = match &store.last {
            Some(l) if has_keys => format!("Resume “{}” — press r", truncate(&l.episode.title, 40)),
            _ if !has_keys => "No API key set — see README, then restart. Library & playback still work.".into(),
            _ => "Press / to search, Tab to browse topics, ? for help".into(),
        };

        let mut app = App {
            tx,
            api,
            player_tx,
            store,
            view: View::Discover,
            status,
            status_ttl: 0,
            topic_idx: 0,
            searching: false,
            search_input: String::new(),
            results: Vec::new(),
            results_idx: 0,
            loading: false,
            detail: None,
            episodes: Vec::new(),
            episode_idx: 0,
            library_idx: 0,
            queue_idx: 0,
            np: None,
            show_help: false,
            should_quit: false,
            autosave_tick: 0,
        };
        if has_keys {
            app.load_topic(0);
        } else {
            app.view = View::Library;
        }
        app
    }

    fn set_status(&mut self, msg: impl Into<String>) {
        self.status = msg.into();
        self.status_ttl = 16; // ~4s at 250ms ticks
    }

    // ---- Background task launchers -------------------------------------

    fn load_topic(&mut self, idx: usize) {
        let Some(api) = self.api.clone() else { return };
        let (label, term, trending) = TOPICS[idx];
        self.topic_idx = idx;
        self.loading = true;
        self.set_status(format!("Loading {label}…"));
        let tx = self.tx.clone();
        let term = term.to_string();
        tokio::spawn(async move {
            let res = if trending {
                api.trending("").await
            } else {
                api.search(&term).await
            };
            let _ = tx.send(AppEvent::SearchResults(res.map_err(|e| e.to_string())));
        });
    }

    fn run_search(&mut self, term: String) {
        let Some(api) = self.api.clone() else {
            self.set_status("Set a Podcast Index API key to search (see README).");
            return;
        };
        if term.trim().is_empty() {
            return;
        }
        self.loading = true;
        self.set_status(format!("Searching “{term}”…"));
        let tx = self.tx.clone();
        tokio::spawn(async move {
            let res = api.search(&term).await;
            let _ = tx.send(AppEvent::SearchResults(res.map_err(|e| e.to_string())));
        });
    }

    fn open_detail(&mut self, pod: Podcast) {
        self.detail = Some(pod.clone());
        self.episodes.clear();
        self.episode_idx = 0;
        if let Some(api) = self.api.clone() {
            self.loading = true;
            self.set_status(format!("Loading episodes for “{}”…", truncate(&pod.title, 40)));
            let tx = self.tx.clone();
            let id = pod.id;
            tokio::spawn(async move {
                let res = api.episodes(id).await;
                let _ = tx.send(AppEvent::Episodes(id, res.map_err(|e| e.to_string())));
            });
        } else {
            self.set_status("Set a Podcast Index API key to load episodes.");
        }
    }

    fn download(&mut self, ep: &Episode) {
        let key = ep.key();
        if self.store.download_path(&key).is_some() {
            self.set_status("Already downloaded.");
            return;
        }
        let dir = self.store.downloads_dir();
        let url = ep.enclosure_url.clone();
        let ext = url
            .rsplit('.')
            .next()
            .filter(|e| e.len() <= 4 && e.chars().all(|c| c.is_ascii_alphanumeric()))
            .unwrap_or("mp3")
            .to_string();
        let file = dir.join(format!("{}.{}", sanitize(&key), ext));
        let tx = self.tx.clone();
        self.set_status(format!("Downloading “{}”…", truncate(&ep.title, 36)));
        tokio::spawn(async move {
            let res = download_file(&url, &file).await;
            let _ = tx.send(AppEvent::Downloaded(
                key,
                res.map(|_| file.to_string_lossy().into_owned())
                    .map_err(|e| e.to_string()),
            ));
        });
    }

    // ---- Playback ------------------------------------------------------

    fn play_episode(&mut self, ep: Episode) {
        let key = ep.key();
        // Resume from saved position when partway through and not finished.
        let mut start = 0.0;
        if let Some(p) = self.store.progress_for(&key) {
            if !p.finished && p.position > 30.0 {
                start = p.position;
            }
        }
        // Prefer a local download if present.
        let source = self
            .store
            .download_path(&key)
            .filter(|p| std::path::Path::new(p).exists())
            .cloned()
            .unwrap_or_else(|| ep.enclosure_url.clone());

        let _ = self.player_tx.send(PlayerCmd::Load {
            url: source,
            start,
            paused: false,
        });

        self.set_status(if start > 1.0 {
            format!("Resuming “{}” at {}", truncate(&ep.title, 32), fmt_time(start))
        } else {
            format!("Playing “{}”", truncate(&ep.title, 40))
        });

        self.store.last = Some(LastPlayed {
            episode: ep.clone(),
            position: start,
        });
        self.store.save_last();

        self.np = Some(NowPlaying {
            episode: ep,
            position: start,
            duration: 0.0,
            paused: false,
            speed: 1.0,
            muted: false,
            chapters: Vec::new(),
        });
    }

    fn play_from_queue(&mut self, delta: i64) {
        if self.store.queue.is_empty() {
            self.set_status("Queue is empty.");
            return;
        }
        let cur_key = self.np.as_ref().map(|n| n.episode.key());
        let cur_idx = cur_key
            .as_ref()
            .and_then(|k| self.store.queue.iter().position(|e| &e.key() == k));
        let target = match cur_idx {
            Some(i) => i as i64 + delta,
            None => {
                if delta > 0 {
                    0
                } else {
                    self.store.queue.len() as i64 - 1
                }
            }
        };
        if target < 0 || target as usize >= self.store.queue.len() {
            self.set_status("End of queue.");
            return;
        }
        let ep = self.store.queue[target as usize].clone();
        self.play_episode(ep);
    }

    fn advance_after_end(&mut self) {
        if let Some(np) = &self.np {
            let key = np.episode.key();
            self.store.mark_finished(&key);
            self.store.dequeue_key(&key);
        }
        if !self.store.queue.is_empty() {
            let ep = self.store.queue[0].clone();
            self.play_episode(ep);
        } else {
            self.np = None;
            self.set_status("Finished. Queue is empty.");
        }
    }

    fn save_current_position(&mut self) {
        if let Some(np) = &self.np {
            if np.duration > 0.0 {
                let key = np.episode.key();
                self.store.set_progress(key, np.position, np.duration);
                if let Some(last) = &mut self.store.last {
                    last.position = np.position;
                }
            }
        }
    }

    // ---- Event handling ------------------------------------------------

    pub fn on_app_event(&mut self, ev: AppEvent) {
        match ev {
            AppEvent::Player(p) => self.on_player_event(p),
            AppEvent::SearchResults(res) => {
                self.loading = false;
                match res {
                    Ok(feeds) => {
                        let n = feeds.len();
                        self.results = feeds;
                        self.results_idx = 0;
                        self.set_status(format!("{n} podcasts"));
                    }
                    Err(e) => self.set_status(format!("Error: {e}")),
                }
            }
            AppEvent::Episodes(id, res) => {
                self.loading = false;
                if self.detail.as_ref().map(|p| p.id) != Some(id) {
                    return; // user navigated away
                }
                match res {
                    Ok(eps) => {
                        let n = eps.len();
                        self.episodes = eps;
                        self.episode_idx = 0;
                        self.set_status(format!("{n} episodes"));
                    }
                    Err(e) => self.set_status(format!("Error: {e}")),
                }
            }
            AppEvent::Downloaded(key, res) => match res {
                Ok(path) => {
                    self.store.downloads.insert(key, path);
                    self.store.save_downloads();
                    self.set_status("Download complete.");
                }
                Err(e) => self.set_status(format!("Download failed: {e}")),
            },
        }
    }

    fn on_player_event(&mut self, ev: PlayerEvent) {
        let Some(np) = self.np.as_mut() else {
            return;
        };
        match ev {
            PlayerEvent::Position(p) => np.position = p,
            PlayerEvent::Duration(d) => np.duration = d,
            PlayerEvent::Paused(b) => np.paused = b,
            PlayerEvent::Speed(s) => np.speed = s,
            PlayerEvent::Chapters(c) => np.chapters = c,
            PlayerEvent::Loaded => {}
            PlayerEvent::Ended => self.advance_after_end(),
            PlayerEvent::Error(e) => self.set_status(format!("Player: {e}")),
        }
    }

    pub fn on_tick(&mut self) {
        if self.status_ttl > 0 {
            self.status_ttl -= 1;
            if self.status_ttl == 0 {
                self.status = self.idle_status();
            }
        }
        // Persist progress roughly every ~2.5s while playing.
        self.autosave_tick = self.autosave_tick.wrapping_add(1);
        if self.autosave_tick % 10 == 0 {
            let playing = self.np.as_ref().map(|n| !n.paused).unwrap_or(false);
            if playing {
                self.save_current_position();
                self.store.save_progress();
                self.store.save_last();
            }
        }
    }

    fn idle_status(&self) -> String {
        match self.view {
            View::Discover => "/ search · Tab topics · Enter open · s save".into(),
            View::Library => "Enter open · s unsubscribe · Space play".into(),
            View::Queue => "Enter play · x remove · n/p next/prev".into(),
        }
    }

    // ---- Key handling --------------------------------------------------

    /// Returns true when the app should quit.
    pub fn on_key(&mut self, key: KeyEvent) -> bool {
        // Global quit.
        if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
            self.before_quit();
            return true;
        }
        if self.show_help {
            self.show_help = false;
            return false;
        }
        if self.searching {
            self.handle_search_key(key);
            return false;
        }

        match key.code {
            KeyCode::Char('q') => {
                self.before_quit();
                return true;
            }
            KeyCode::Char('?') => self.show_help = true,

            // View switching.
            KeyCode::Char('1') => self.view = View::Discover,
            KeyCode::Char('2') => self.view = View::Library,
            KeyCode::Char('3') => self.view = View::Queue,

            // Discover topic cycling.
            KeyCode::Tab => {
                if self.view == View::Discover && self.detail.is_none() && self.api.is_some() {
                    let idx = (self.topic_idx + 1) % TOPICS.len();
                    self.load_topic(idx);
                } else {
                    self.cycle_view(1);
                }
            }
            KeyCode::BackTab => {
                if self.view == View::Discover && self.detail.is_none() && self.api.is_some() {
                    let idx = (self.topic_idx + TOPICS.len() - 1) % TOPICS.len();
                    self.load_topic(idx);
                }
            }
            KeyCode::Char('/') => {
                self.searching = true;
                self.search_input.clear();
                self.view = View::Discover;
                self.detail = None;
            }

            // List navigation.
            KeyCode::Down | KeyCode::Char('j') => self.move_selection(1),
            KeyCode::Up | KeyCode::Char('k') => self.move_selection(-1),

            KeyCode::Enter => self.activate_selection(),
            KeyCode::Esc => {
                if self.detail.is_some() {
                    self.detail = None;
                    self.episodes.clear();
                }
            }

            // Subscribe / queue / download.
            KeyCode::Char('s') => self.toggle_subscribe_selected(),
            KeyCode::Char('a') => self.enqueue_selected(),
            KeyCode::Char('d') => self.download_selected(),
            KeyCode::Char('x') => self.remove_or_toggle_selected(),
            KeyCode::Char('r') => self.resume_last(),

            // Playback controls.
            KeyCode::Char(' ') => {
                if self.np.is_some() {
                    let _ = self.player_tx.send(PlayerCmd::TogglePause);
                } else {
                    self.activate_selection();
                }
            }
            KeyCode::Left | KeyCode::Char('h') => self.seek(-15.0),
            KeyCode::Right | KeyCode::Char('l') => self.seek(30.0),
            KeyCode::Char('[') => self.prev_chapter(),
            KeyCode::Char(']') => self.next_chapter(),
            KeyCode::Char('n') => self.play_from_queue(1),
            KeyCode::Char('p') => self.play_from_queue(-1),
            KeyCode::Char('-') => self.change_speed(-0.1),
            KeyCode::Char('=') | KeyCode::Char('+') => self.change_speed(0.1),
            KeyCode::Char('m') => {
                if let Some(np) = self.np.as_mut() {
                    np.muted = !np.muted;
                    let _ = self.player_tx.send(PlayerCmd::ToggleMute);
                }
            }
            _ => {}
        }
        false
    }

    fn handle_search_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc => self.searching = false,
            KeyCode::Enter => {
                self.searching = false;
                let term = self.search_input.trim().to_string();
                self.run_search(term);
            }
            KeyCode::Backspace => {
                self.search_input.pop();
            }
            KeyCode::Char(c) => self.search_input.push(c),
            _ => {}
        }
    }

    fn cycle_view(&mut self, delta: i64) {
        let order = [View::Discover, View::Library, View::Queue];
        let cur = order.iter().position(|v| *v == self.view).unwrap_or(0) as i64;
        let next = (cur + delta).rem_euclid(order.len() as i64) as usize;
        self.view = order[next];
    }

    fn move_selection(&mut self, delta: i64) {
        let (idx, len) = self.active_list();
        if len == 0 {
            return;
        }
        let new = (idx as i64 + delta).clamp(0, len as i64 - 1) as usize;
        self.set_active_idx(new);
    }

    /// (selected index, list length) of whatever list currently has focus.
    fn active_list(&self) -> (usize, usize) {
        if self.detail.is_some() {
            return (self.episode_idx, self.episodes.len());
        }
        match self.view {
            View::Discover => (self.results_idx, self.results.len()),
            View::Library => (self.library_idx, self.store.subscriptions.len()),
            View::Queue => (self.queue_idx, self.store.queue.len()),
        }
    }

    fn set_active_idx(&mut self, v: usize) {
        if self.detail.is_some() {
            self.episode_idx = v;
        } else {
            match self.view {
                View::Discover => self.results_idx = v,
                View::Library => self.library_idx = v,
                View::Queue => self.queue_idx = v,
            }
        }
    }

    fn activate_selection(&mut self) {
        if self.detail.is_some() {
            if let Some(ep) = self.episodes.get(self.episode_idx).cloned() {
                self.play_episode(ep);
            }
            return;
        }
        match self.view {
            View::Discover => {
                if let Some(p) = self.results.get(self.results_idx).cloned() {
                    self.open_detail(p);
                }
            }
            View::Library => {
                if let Some(p) = self.store.subscriptions.get(self.library_idx).cloned() {
                    self.open_detail(p);
                }
            }
            View::Queue => {
                if let Some(ep) = self.store.queue.get(self.queue_idx).cloned() {
                    self.play_episode(ep);
                }
            }
        }
    }

    fn selected_podcast(&self) -> Option<Podcast> {
        if let Some(p) = &self.detail {
            return Some(p.clone());
        }
        match self.view {
            View::Discover => self.results.get(self.results_idx).cloned(),
            View::Library => self.store.subscriptions.get(self.library_idx).cloned(),
            View::Queue => None,
        }
    }

    fn selected_episode(&self) -> Option<Episode> {
        if self.detail.is_some() {
            return self.episodes.get(self.episode_idx).cloned();
        }
        if self.view == View::Queue {
            return self.store.queue.get(self.queue_idx).cloned();
        }
        None
    }

    fn toggle_subscribe_selected(&mut self) {
        if let Some(p) = self.selected_podcast() {
            let now = self.store.toggle_subscribe(&p);
            self.set_status(if now {
                format!("Saved “{}” to Library", truncate(&p.title, 36))
            } else {
                format!("Removed “{}” from Library", truncate(&p.title, 36))
            });
        }
    }

    fn enqueue_selected(&mut self) {
        if let Some(ep) = self.selected_episode() {
            self.store.enqueue(&ep);
            self.set_status(format!("Queued “{}”", truncate(&ep.title, 36)));
        } else {
            self.set_status("Open a podcast and select an episode to queue.");
        }
    }

    fn download_selected(&mut self) {
        if let Some(ep) = self.selected_episode() {
            self.download(&ep);
        } else {
            self.set_status("Select an episode to download.");
        }
    }

    fn remove_or_toggle_selected(&mut self) {
        if self.view == View::Queue && self.detail.is_none() {
            if let Some(ep) = self.store.queue.get(self.queue_idx).cloned() {
                self.store.dequeue_key(&ep.key());
                self.queue_idx = self.queue_idx.min(self.store.queue.len().saturating_sub(1));
                self.set_status("Removed from queue.");
            }
        } else if let Some(ep) = self.selected_episode() {
            self.store.toggle_finished(&ep.key());
            self.set_status("Toggled played/unplayed.");
        }
    }

    fn resume_last(&mut self) {
        if let Some(last) = self.store.last.clone() {
            self.play_episode(last.episode);
        } else {
            self.set_status("Nothing to resume yet.");
        }
    }

    fn seek(&mut self, secs: f64) {
        if self.np.is_some() {
            let _ = self.player_tx.send(PlayerCmd::SeekRelative(secs));
        }
    }

    fn prev_chapter(&mut self) {
        if let Some(np) = &self.np {
            if !np.chapters.is_empty() {
                let _ = self.player_tx.send(PlayerCmd::PrevChapter);
                self.set_status("◀ Previous chapter");
                return;
            }
        }
        self.seek(-300.0);
        self.set_status("◀ Back 5 min (no chapters)");
    }

    fn next_chapter(&mut self) {
        if let Some(np) = &self.np {
            if !np.chapters.is_empty() {
                let _ = self.player_tx.send(PlayerCmd::NextChapter);
                self.set_status("Next chapter ▶");
                return;
            }
        }
        self.seek(300.0);
        self.set_status("Forward 5 min (no chapters) ▶");
    }

    fn change_speed(&mut self, delta: f64) {
        if let Some(np) = self.np.as_mut() {
            let new = (np.speed + delta).clamp(0.5, 3.0);
            np.speed = new;
            let _ = self.player_tx.send(PlayerCmd::SetSpeed(new));
            self.set_status(format!("Speed {new:.1}×"));
        }
    }

    fn before_quit(&mut self) {
        self.save_current_position();
        self.store.save_progress();
        self.store.save_last();
        let _ = self.player_tx.send(PlayerCmd::Quit);
        self.should_quit = true;
    }
}

async fn download_file(url: &str, path: &std::path::Path) -> anyhow::Result<()> {
    let resp = reqwest::get(url).await?.error_for_status()?;
    let mut file = tokio::fs::File::create(path).await?;
    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk?;
        file.write_all(&chunk).await?;
    }
    file.flush().await?;
    Ok(())
}

pub fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

pub fn fmt_time(secs: f64) -> String {
    if secs.is_nan() || secs < 0.0 {
        return "0:00".into();
    }
    let total = secs as i64;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

fn sanitize(s: &str) -> String {
    let cleaned: String = s
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    cleaned.chars().take(80).collect()
}
