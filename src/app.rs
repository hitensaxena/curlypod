use crate::api;
use crate::config::Config;
use crate::models::{Chapter, Episode, Podcast};
use crate::player::{PlayerCmd, PlayerEvent};
use crate::store::{LastPlayed, Store};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use futures_util::StreamExt;
use ratatui_image::picker::Picker;
use ratatui_image::protocol::StatefulProtocol;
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
    New,
    Discover,
    Library,
    Playlists,
    Queue,
    Downloads,
}

pub const VIEW_ORDER: [View; 6] = [
    View::New,
    View::Discover,
    View::Library,
    View::Playlists,
    View::Queue,
    View::Downloads,
];

/// What the episode pane is currently drilled into.
#[derive(Debug, Clone)]
pub enum Drill {
    None,
    Podcast(Podcast),
    Playlist(usize),
}

/// Episode-list filter, cycled with `f`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Filter {
    All,
    Unplayed,
    Downloaded,
}

impl Filter {
    pub fn label(self) -> &'static str {
        match self {
            Filter::All => "All",
            Filter::Unplayed => "Unplayed",
            Filter::Downloaded => "Downloaded",
        }
    }
    fn next(self) -> Self {
        match self {
            Filter::All => Filter::Unplayed,
            Filter::Unplayed => Filter::Downloaded,
            Filter::Downloaded => Filter::All,
        }
    }
}

/// Where the currently-playing episode came from — drives n/p and auto-advance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlayContext {
    None,
    Queue,
    Playlist(usize),
}

/// Centered overlay state.
pub enum Modal {
    None,
    Help,
    /// Pick a playlist to add this episode to (or create a new one).
    PlaylistPicker(Episode),
    /// Text-entry for a new playlist name; the optional episode is added on create.
    NewPlaylist(Option<Episode>),
    /// Path entry to import subscriptions from an OPML file.
    OpmlImport,
    /// Path entry to export subscriptions to an OPML file.
    OpmlExport,
    /// Pick a sleep-timer duration.
    SleepTimer,
    /// Jump to a chapter of the current episode.
    Chapters,
    /// Browse / jump to / delete saved bookmarks.
    Bookmarks,
    /// Browse / resume recently played episodes.
    History,
    /// Year-in-review listening statistics.
    Stats,
    /// Settings screen.
    Config,
    /// Two-step API-key entry (true once the key is captured and we want the secret).
    ApiKey { secret_step: bool, key: String },
}

/// Sleep-timer choices. seconds: 0 = off, -1 = end of episode.
pub const SLEEP_OPTIONS: &[(&str, i64)] = &[
    ("Off", 0),
    ("15 minutes", 900),
    ("30 minutes", 1800),
    ("45 minutes", 2700),
    ("60 minutes", 3600),
    ("End of episode", -1),
];

pub const VOLUME_LEVELS: &[f64] = &[100.0, 125.0, 150.0, 200.0];

/// Settings-screen rows.
pub const CONFIG_ROWS: &[&str] = &[
    "Theme",
    "Default volume",
    "Skip-silence at start",
    "CurlyOS memory",
    "Podcast Index API key",
];

/// mpv audio filter that removes near-silent passages.
const SKIP_SILENCE_AF: &str =
    "lavfi=[silenceremove=stop_periods=-1:stop_duration=0.5:stop_threshold=-40dB:detection=peak]";

/// Messages from background tasks (network, player) into the main loop.
pub enum AppEvent {
    Player(PlayerEvent),
    SearchResults(Result<Vec<Podcast>, String>),
    Episodes(i64, Result<Vec<Episode>, String>),
    Downloaded(Episode, Result<String, String>),
    Artwork(String, image::DynamicImage),
    InboxProgress(usize, usize),
    InboxRefreshed(Vec<Episode>, Vec<(i64, i64)>),
    ImportProgress(usize, usize),
    Imported(Vec<Podcast>),
}

pub struct NowPlaying {
    pub episode: Episode,
    pub position: f64,
    pub duration: f64,
    pub paused: bool,
    pub speed: f64,
    pub muted: bool,
    pub chapters: Vec<Chapter>,
    pub context: PlayContext,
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

struct Art {
    url: String,
    proto: StatefulProtocol,
}

pub struct App {
    pub tx: UnboundedSender<AppEvent>,
    pub api: Option<Arc<api::Client>>,
    pub player_tx: UnboundedSender<PlayerCmd>,
    pub store: Store,
    pub cfg: Config,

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

    // Drill-down (podcast or playlist episode list)
    pub drill: Drill,
    pub episodes: Vec<Episode>, // populated for Drill::Podcast
    pub episode_idx: usize,

    pub new_idx: usize,
    pub library_idx: usize,
    pub queue_idx: usize,
    pub playlists_idx: usize,
    pub downloads_idx: usize,

    pub np: Option<NowPlaying>,

    pub modal: Modal,
    pub modal_idx: usize,
    pub text_input: String,

    // Playback power-features
    pub sleep_remaining: Option<f64>,
    pub sleep_eoe: bool,
    pub volume: f64,
    pub skip_silence: bool,
    pub filter: Filter,
    pub theme_idx: usize,

    pub should_quit: bool,
    autosave_tick: u8,

    // Artwork
    picker: Option<Picker>,
    art: Option<Art>,
    art_loading: Option<String>,
    last_art_url: String,
    art_settle: u8,
}

impl App {
    pub fn new(
        cfg: &Config,
        tx: UnboundedSender<AppEvent>,
        player_tx: UnboundedSender<PlayerCmd>,
        picker: Option<Picker>,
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
            _ if !has_keys => {
                "No API key set — see README, then restart. Library & playback still work.".into()
            }
            _ => "Press / to search, Tab to browse topics, ? for help".into(),
        };

        let mut app = App {
            tx,
            api,
            player_tx,
            store,
            cfg: cfg.clone(),
            view: View::Discover,
            status,
            status_ttl: 0,
            topic_idx: 0,
            searching: false,
            search_input: String::new(),
            results: Vec::new(),
            results_idx: 0,
            loading: false,
            drill: Drill::None,
            episodes: Vec::new(),
            episode_idx: 0,
            new_idx: 0,
            library_idx: 0,
            queue_idx: 0,
            playlists_idx: 0,
            downloads_idx: 0,
            np: None,
            modal: Modal::None,
            modal_idx: 0,
            text_input: String::new(),
            sleep_remaining: None,
            sleep_eoe: false,
            volume: if cfg.default_volume > 0.0 { cfg.default_volume } else { 100.0 },
            skip_silence: cfg.skip_silence_default,
            filter: Filter::All,
            theme_idx: crate::theme::index_of(&cfg.theme),
            should_quit: false,
            autosave_tick: 0,
            picker,
            art: None,
            art_loading: None,
            last_art_url: String::new(),
            art_settle: 0,
        };
        let has_subs = !app.store.subscriptions.is_empty();
        if has_keys {
            app.load_topic(0);
            if has_subs {
                app.view = View::New;
                app.refresh_inbox(false);
            }
        } else {
            app.view = View::Library;
        }
        app
    }

    fn set_status(&mut self, msg: impl Into<String>) {
        self.status = msg.into();
        self.status_ttl = 16; // ~4s at 250ms ticks
    }

    pub fn drilled(&self) -> bool {
        !matches!(self.drill, Drill::None)
    }

    pub fn theme(&self) -> crate::theme::Theme {
        crate::theme::THEMES[self.theme_idx]
    }

    fn cycle_theme(&mut self) {
        self.theme_idx = (self.theme_idx + 1) % crate::theme::THEMES.len();
        self.cfg.theme = self.theme().name.to_string();
        let _ = crate::config::save(&self.cfg);
        self.set_status(format!("Theme: {}", self.theme().name));
    }

    /// Display value for a config-screen row.
    pub fn config_value(&self, idx: usize) -> String {
        match idx {
            0 => self.theme().name.to_string(),
            1 => format!("{}%", self.volume as i64),
            2 => if self.skip_silence { "on" } else { "off" }.to_string(),
            3 => match crate::curlyos::base_url(&self.cfg.curlyos_url) {
                Some(u) => u,
                None => "off".to_string(),
            },
            4 => if self.api.is_some() { "set ✓" } else { "not set" }.to_string(),
            _ => String::new(),
        }
    }

    /// Act on the selected config row (Enter / →).
    fn config_action(&mut self) {
        match self.modal_idx {
            0 => self.cycle_theme(),
            1 => {
                let cur = self.volume;
                let idx = VOLUME_LEVELS
                    .iter()
                    .position(|v| (v - cur).abs() < 0.1)
                    .map(|i| (i + 1) % VOLUME_LEVELS.len())
                    .unwrap_or(0);
                self.volume = VOLUME_LEVELS[idx];
                self.cfg.default_volume = self.volume;
                let _ = self.player_tx.send(PlayerCmd::SetVolume(self.volume));
                let _ = crate::config::save(&self.cfg);
            }
            2 => {
                self.skip_silence = !self.skip_silence;
                self.cfg.skip_silence_default = self.skip_silence;
                let _ = self.player_tx.send(PlayerCmd::SetAf(
                    if self.skip_silence { SKIP_SILENCE_AF.into() } else { String::new() },
                ));
                let _ = crate::config::save(&self.cfg);
            }
            3 => {
                // Cycle on (default localhost) <-> off.
                self.cfg.curlyos_url = if crate::curlyos::base_url(&self.cfg.curlyos_url).is_some() {
                    "off".to_string()
                } else {
                    String::new()
                };
                let _ = crate::config::save(&self.cfg);
            }
            4 => {
                self.modal = Modal::ApiKey { secret_step: false, key: String::new() };
                self.text_input.clear();
            }
            _ => {}
        }
    }

    /// Episodes currently shown in the list pane while drilled in (unfiltered).
    pub fn shown_episodes(&self) -> &[Episode] {
        match &self.drill {
            Drill::Podcast(_) => &self.episodes,
            Drill::Playlist(i) => self
                .store
                .playlists
                .get(*i)
                .map(|p| p.episodes.as_slice())
                .unwrap_or(&[]),
            Drill::None => &[],
        }
    }

    /// True when the current pane shows a list of episodes (filterable).
    pub fn is_episode_view(&self) -> bool {
        self.drilled() || matches!(self.view, View::New | View::Queue | View::Downloads)
    }

    fn raw_episodes(&self) -> Vec<Episode> {
        if self.drilled() {
            return self.shown_episodes().to_vec();
        }
        match self.view {
            View::New => self.store.inbox.clone(),
            View::Queue => self.store.queue.clone(),
            View::Downloads => self
                .store
                .downloaded_episodes()
                .into_iter()
                .map(|(e, _)| e)
                .collect(),
            _ => Vec::new(),
        }
    }

    /// The episodes to display/act on for the current view, after applying the filter.
    pub fn visible_episodes(&self) -> Vec<Episode> {
        let eps = self.raw_episodes();
        match self.filter {
            Filter::All => eps,
            Filter::Unplayed => eps
                .into_iter()
                .filter(|e| {
                    !self
                        .store
                        .progress_for(&e.key())
                        .map(|p| p.finished)
                        .unwrap_or(false)
                })
                .collect(),
            Filter::Downloaded => eps
                .into_iter()
                .filter(|e| self.store.download_path(&e.key()).is_some())
                .collect(),
        }
    }

    /// Selected index within the current episode view.
    pub fn ep_idx(&self) -> usize {
        if self.drilled() {
            self.episode_idx
        } else {
            match self.view {
                View::New => self.new_idx,
                View::Queue => self.queue_idx,
                View::Downloads => self.downloads_idx,
                _ => 0,
            }
        }
    }

    fn set_ep_idx(&mut self, v: usize) {
        if self.drilled() {
            self.episode_idx = v;
        } else {
            match self.view {
                View::New => self.new_idx = v,
                View::Queue => self.queue_idx = v,
                View::Downloads => self.downloads_idx = v,
                _ => {}
            }
        }
    }

    /// The currently selected episode in an episode view (filter-aware).
    pub fn selected_visible(&self) -> Option<Episode> {
        self.visible_episodes().get(self.ep_idx()).cloned()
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
        self.drill = Drill::Podcast(pod.clone());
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

    fn open_playlist(&mut self, idx: usize) {
        if idx < self.store.playlists.len() {
            self.drill = Drill::Playlist(idx);
            self.episode_idx = 0;
        }
    }

    /// Refresh the New-episodes inbox by fetching subscribed feeds. Throttle-aware:
    /// one feed at a time with a small delay, and (unless forced) only feeds that
    /// haven't been fetched in the last ~30 minutes.
    fn refresh_inbox(&mut self, force: bool) {
        let Some(api) = self.api.clone() else { return };
        let now = unix_now();
        let feeds: Vec<i64> = self
            .store
            .subscriptions
            .iter()
            .filter(|p| {
                force
                    || self
                        .store
                        .feed_fetched
                        .get(&p.id)
                        .map_or(true, |t| now - t > 1800)
            })
            .map(|p| p.id)
            .collect();
        if feeds.is_empty() {
            self.set_status("Inbox is up to date.");
            return;
        }
        self.loading = true;
        let total = feeds.len();
        self.set_status(format!("Refreshing {total} shows…"));
        let tx = self.tx.clone();
        tokio::spawn(async move {
            let mut all = Vec::new();
            let mut fetched = Vec::new();
            for (i, fid) in feeds.iter().enumerate() {
                tokio::time::sleep(std::time::Duration::from_millis(350)).await;
                if let Ok(eps) = api.episodes(*fid).await {
                    all.extend(eps.into_iter().take(15));
                    fetched.push((*fid, now));
                }
                let _ = tx.send(AppEvent::InboxProgress(i + 1, total));
            }
            let _ = tx.send(AppEvent::InboxRefreshed(all, fetched));
        });
    }

    fn export_opml(&mut self, path: String) {
        let path = expand_tilde(&path);
        match self.store.export_opml(std::path::Path::new(&path)) {
            Ok(n) => self.set_status(format!("Exported {n} subscriptions → {path}")),
            Err(e) => self.set_status(format!("Export failed: {e}")),
        }
    }

    fn import_opml(&mut self, path: String) {
        let Some(api) = self.api.clone() else {
            self.set_status("Importing needs a Podcast Index API key.");
            return;
        };
        let path = expand_tilde(&path);
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) => {
                self.set_status(format!("Can't read {path}: {e}"));
                return;
            }
        };
        let urls = crate::store::parse_opml_urls(&text);
        if urls.is_empty() {
            self.set_status("No feeds found in that OPML file.");
            return;
        }
        self.loading = true;
        self.set_status(format!("Importing {} feeds…", urls.len()));
        let tx = self.tx.clone();
        tokio::spawn(async move {
            let total = urls.len();
            let mut found = Vec::new();
            for (i, u) in urls.iter().enumerate() {
                tokio::time::sleep(std::time::Duration::from_millis(350)).await;
                if let Ok(Some(p)) = api.by_feed_url(u).await {
                    found.push(p);
                }
                let _ = tx.send(AppEvent::ImportProgress(i + 1, total));
            }
            let _ = tx.send(AppEvent::Imported(found));
        });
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
            .split('?')
            .next()
            .unwrap_or("")
            .rsplit('.')
            .next()
            .filter(|e| e.len() <= 4 && e.chars().all(|c| c.is_ascii_alphanumeric()))
            .unwrap_or("mp3")
            .to_string();
        let file = dir.join(format!("{}.{}", sanitize(&key), ext));
        let tx = self.tx.clone();
        let ep_clone = ep.clone();
        self.set_status(format!("Downloading “{}”…", truncate(&ep.title, 36)));
        tokio::spawn(async move {
            let res = download_file(&url, &file).await;
            let _ = tx.send(AppEvent::Downloaded(
                ep_clone,
                res.map(|_| file.to_string_lossy().into_owned())
                    .map_err(|e| e.to_string()),
            ));
        });
    }

    // ---- Artwork -------------------------------------------------------

    fn request_art(&mut self, url: &str) {
        if url.is_empty() || self.picker.is_none() {
            return;
        }
        if self.art.as_ref().map(|a| a.url.as_str()) == Some(url) {
            return;
        }
        if self.art_loading.as_deref() == Some(url) {
            return;
        }
        self.art_loading = Some(url.to_string());
        let tx = self.tx.clone();
        let url_owned = url.to_string();
        tokio::spawn(async move {
            if let Ok(img) = fetch_image(&url_owned).await {
                let _ = tx.send(AppEvent::Artwork(url_owned, img));
            }
        });
    }

    /// Image URL for whatever is currently selected (episode or podcast).
    fn current_image_url(&self) -> String {
        if self.is_episode_view() {
            if let Some(ep) = self.selected_visible() {
                if !ep.image.is_empty() {
                    return ep.image;
                }
            }
            if let Drill::Podcast(p) = &self.drill {
                return p.image.clone();
            }
            return String::new();
        }
        match self.view {
            View::Discover => self
                .results
                .get(self.results_idx)
                .map(|p| p.image.clone())
                .unwrap_or_default(),
            View::Library => self
                .store
                .subscriptions
                .get(self.library_idx)
                .map(|p| p.image.clone())
                .unwrap_or_default(),
            _ => String::new(),
        }
    }

    /// Whether artwork for the current selection is loaded and ready.
    pub fn has_art(&self) -> bool {
        let want = self.current_image_url();
        !want.is_empty() && self.art.as_ref().map(|a| a.url.as_str()) == Some(want.as_str())
    }

    /// The artwork protocol to render this frame, if ready for the selection.
    pub fn art_protocol(&mut self) -> Option<&mut StatefulProtocol> {
        let want = self.current_image_url();
        match &mut self.art {
            Some(a) if a.url == want && !want.is_empty() => Some(&mut a.proto),
            _ => None,
        }
    }

    // ---- Playback ------------------------------------------------------

    fn play_episode(&mut self, ep: Episode, context: PlayContext) {
        self.start_playback(ep, context, None);
    }

    fn start_playback(&mut self, ep: Episode, context: PlayContext, start_override: Option<f64>) {
        let key = ep.key();
        let start = start_override.unwrap_or_else(|| {
            self.store
                .progress_for(&key)
                .filter(|p| !p.finished && p.position > 30.0)
                .map(|p| p.position)
                .unwrap_or(0.0)
        });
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

        // Apply remembered per-show speed, current volume, and silence filter.
        let speed = self.store.speed_for(ep.feed_id);
        let _ = self.player_tx.send(PlayerCmd::SetSpeed(speed));
        let _ = self.player_tx.send(PlayerCmd::SetVolume(self.volume));
        let _ = self.player_tx.send(PlayerCmd::SetAf(
            if self.skip_silence { SKIP_SILENCE_AF.into() } else { String::new() },
        ));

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
        self.store.push_history(&ep);

        self.np = Some(NowPlaying {
            episode: ep,
            position: start,
            duration: 0.0,
            paused: false,
            speed,
            muted: false,
            chapters: Vec::new(),
            context,
        });
    }

    /// Episodes of the active play context, for n/p and auto-advance.
    fn context_list(&self, ctx: PlayContext) -> Vec<Episode> {
        match ctx {
            PlayContext::Queue => self.store.queue.clone(),
            PlayContext::Playlist(i) => self
                .store
                .playlists
                .get(i)
                .map(|p| p.episodes.clone())
                .unwrap_or_default(),
            PlayContext::None => self.store.queue.clone(),
        }
    }

    fn play_step(&mut self, delta: i64) {
        let ctx = self.np.as_ref().map(|n| n.context).unwrap_or(PlayContext::Queue);
        let ctx = if matches!(ctx, PlayContext::None) {
            PlayContext::Queue
        } else {
            ctx
        };
        let list = self.context_list(ctx);
        if list.is_empty() {
            self.set_status("Nothing to skip to.");
            return;
        }
        let cur_key = self.np.as_ref().map(|n| n.episode.key());
        let cur_idx = cur_key
            .as_ref()
            .and_then(|k| list.iter().position(|e| &e.key() == k));
        let target = match cur_idx {
            Some(i) => i as i64 + delta,
            None => {
                if delta > 0 {
                    0
                } else {
                    list.len() as i64 - 1
                }
            }
        };
        if target < 0 || target as usize >= list.len() {
            self.set_status("End of list.");
            return;
        }
        let ep = list[target as usize].clone();
        self.play_episode(ep, ctx);
    }

    fn ingest_listened(&self, ep: &Episode) {
        if let Some(base) = crate::curlyos::base_url(&self.cfg.curlyos_url) {
            let desc: String = ep.description.chars().take(280).collect();
            let text = if desc.is_empty() {
                format!(
                    "Listened to the podcast episode “{}” from “{}”.",
                    ep.title, ep.feed_title
                )
            } else {
                format!(
                    "Listened to the podcast episode “{}” from “{}”. Show notes: {}",
                    ep.title, ep.feed_title, desc
                )
            };
            crate::curlyos::ingest(base, text);
        }
    }

    fn send_to_curlyos(&mut self) {
        let ep = self
            .np
            .as_ref()
            .map(|n| n.episode.clone())
            .or_else(|| self.selected_episode());
        match ep {
            Some(ep) if crate::curlyos::base_url(&self.cfg.curlyos_url).is_some() => {
                self.ingest_listened(&ep);
                self.set_status("Saved to CurlyOS memory 📝");
            }
            Some(_) => self.set_status("CurlyOS integration is off (set curlyos_url)."),
            None => self.set_status("No episode to save."),
        }
    }

    fn advance_after_end(&mut self) {
        let (ctx, ep) = match &self.np {
            Some(n) => (n.context, n.episode.clone()),
            None => return,
        };
        let key = ep.key();
        self.store.mark_finished(&key);
        self.store.record_finished(&ep.feed_title);
        self.ingest_listened(&ep); // pipe completion into curlyos memory

        // "Sleep at end of episode" stops here instead of advancing.
        if self.sleep_eoe {
            self.sleep_eoe = false;
            self.np = None;
            self.set_status("Sleep timer: stopped at end of episode 💤");
            return;
        }

        match ctx {
            PlayContext::Queue | PlayContext::None => {
                self.store.dequeue_key(&key);
                if let Some(ep) = self.store.queue.first().cloned() {
                    self.play_episode(ep, PlayContext::Queue);
                } else {
                    self.np = None;
                    self.set_status("Finished. Queue is empty.");
                }
            }
            PlayContext::Playlist(i) => {
                let list = self
                    .store
                    .playlists
                    .get(i)
                    .map(|p| p.episodes.clone())
                    .unwrap_or_default();
                let next = list
                    .iter()
                    .position(|e| e.key() == key)
                    .map(|p| p + 1)
                    .filter(|p| *p < list.len());
                if let Some(n) = next {
                    let ep = list[n].clone();
                    self.play_episode(ep, PlayContext::Playlist(i));
                } else {
                    self.np = None;
                    self.set_status("Reached end of playlist.");
                }
            }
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
                if !matches!(&self.drill, Drill::Podcast(p) if p.id == id) {
                    return;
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
            AppEvent::Downloaded(ep, res) => match res {
                Ok(path) => {
                    self.store.add_download(&ep, path);
                    self.set_status(format!("Downloaded “{}”", truncate(&ep.title, 32)));
                }
                Err(e) => self.set_status(format!("Download failed: {e}")),
            },
            AppEvent::Artwork(url, img) => {
                self.art_loading = None;
                if let Some(picker) = &self.picker {
                    let proto = picker.new_resize_protocol(img);
                    self.art = Some(Art { url, proto });
                }
            }
            AppEvent::InboxProgress(done, total) => {
                self.set_status(format!("Refreshing shows… {done}/{total}"));
            }
            AppEvent::InboxRefreshed(eps, fetched) => {
                self.loading = false;
                self.store.record_fetched(&fetched);
                self.store.merge_inbox(eps);
                let n = self.store.inbox_new_count();
                self.new_idx = 0;
                self.set_status(if n > 0 {
                    format!("Inbox updated · {n} new")
                } else {
                    "Inbox updated".into()
                });
                self.run_auto_downloads();
            }
            AppEvent::ImportProgress(done, total) => {
                self.set_status(format!("Importing… {done}/{total}"));
            }
            AppEvent::Imported(found) => {
                self.loading = false;
                let mut added = 0;
                for p in found {
                    if !self.store.is_subscribed(p.id) {
                        self.store.subscriptions.push(p);
                        added += 1;
                    }
                }
                self.store.save_subscriptions();
                self.set_status(format!("Imported {added} new shows"));
                if added > 0 {
                    self.refresh_inbox(false);
                }
            }
        }
    }

    fn on_player_event(&mut self, ev: PlayerEvent) {
        match ev {
            PlayerEvent::Position(p) => {
                // Accumulate listened time from the forward delta (ignore seeks).
                let info = if let Some(np) = self.np.as_mut() {
                    let delta = p - np.position;
                    np.position = p;
                    Some((np.episode.feed_title.clone(), delta))
                } else {
                    None
                };
                if let Some((feed, delta)) = info {
                    if delta > 0.0 && delta < 5.0 {
                        let day = today();
                        self.store.add_listen(&feed, delta, &day);
                    }
                }
            }
            PlayerEvent::Ended => self.advance_after_end(),
            PlayerEvent::Error(e) => self.set_status(format!("Player: {e}")),
            other => {
                if let Some(np) = self.np.as_mut() {
                    match other {
                        PlayerEvent::Duration(d) => np.duration = d,
                        PlayerEvent::Paused(b) => np.paused = b,
                        PlayerEvent::Speed(s) => np.speed = s,
                        PlayerEvent::Chapters(c) => np.chapters = c,
                        _ => {}
                    }
                }
            }
        }
    }

    pub fn on_tick(&mut self) {
        if self.status_ttl > 0 {
            self.status_ttl -= 1;
            if self.status_ttl == 0 {
                self.status = self.idle_status();
            }
        }

        // Sleep timer: count down only while actually playing.
        if let Some(rem) = self.sleep_remaining {
            let playing = self.np.as_ref().map(|n| !n.paused).unwrap_or(false);
            if playing {
                let rem = rem - 0.25;
                if rem <= 0.0 {
                    self.sleep_remaining = None;
                    if let Some(np) = &self.np {
                        if !np.paused {
                            let _ = self.player_tx.send(PlayerCmd::TogglePause);
                        }
                    }
                    self.set_status("Sleep timer ended — paused 💤");
                } else {
                    self.sleep_remaining = Some(rem);
                }
            }
        }

        // Debounced artwork loading: only fetch once a selection settles.
        let url = self.current_image_url();
        if url != self.last_art_url {
            self.last_art_url = url;
            self.art_settle = 2;
        } else if self.art_settle > 0 {
            self.art_settle -= 1;
            if self.art_settle == 0 {
                let u = self.last_art_url.clone();
                self.request_art(&u);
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
                self.store.save_stats();
            }
        }
    }

    fn idle_status(&self) -> String {
        if self.drilled() {
            return "Enter play · a queue · P playlist · d download · Esc back".into();
        }
        match self.view {
            View::New => "Enter play · a queue · f filter · ⇧H history · ⇧R refresh".into(),
            View::Discover => "/ search · Tab topics · Enter open · s save · , settings".into(),
            View::Library => "Enter open · s unsub · ⇧D auto-dl · i/e OPML".into(),
            View::Playlists => "Enter open · c new · x delete · J/K reorder inside".into(),
            View::Queue => "Enter play · x remove · J/K reorder · f filter".into(),
            View::Downloads => "Enter play offline · x delete · f filter".into(),
        }
    }

    // ---- Key handling --------------------------------------------------

    /// Returns true when the app should quit.
    pub fn on_key(&mut self, key: KeyEvent) -> bool {
        if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
            self.before_quit();
            return true;
        }

        // Some terminals (kitty keyboard protocol) report Shift+letter as the
        // lowercase letter plus a SHIFT modifier. Normalize to uppercase so the
        // capital-letter bindings work everywhere.
        let mut key = key;
        if let KeyCode::Char(c) = key.code {
            if c.is_ascii_lowercase() && key.modifiers.contains(KeyModifiers::SHIFT) {
                key.code = KeyCode::Char(c.to_ascii_uppercase());
            }
        }

        if !matches!(self.modal, Modal::None) {
            self.handle_modal_key(key);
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
            KeyCode::Char('?') => self.modal = Modal::Help,

            KeyCode::Char('1') => self.switch_view(View::New),
            KeyCode::Char('2') => self.switch_view(View::Discover),
            KeyCode::Char('3') => self.switch_view(View::Library),
            KeyCode::Char('4') => self.switch_view(View::Playlists),
            KeyCode::Char('5') => self.switch_view(View::Queue),
            KeyCode::Char('6') => self.switch_view(View::Downloads),

            KeyCode::Tab => {
                if self.view == View::Discover && !self.drilled() && self.api.is_some() {
                    let idx = (self.topic_idx + 1) % TOPICS.len();
                    self.load_topic(idx);
                } else {
                    self.cycle_view(1);
                }
            }
            KeyCode::BackTab => {
                if self.view == View::Discover && !self.drilled() && self.api.is_some() {
                    let idx = (self.topic_idx + TOPICS.len() - 1) % TOPICS.len();
                    self.load_topic(idx);
                } else {
                    self.cycle_view(-1);
                }
            }
            KeyCode::Char('/') => {
                self.searching = true;
                self.search_input.clear();
                self.switch_view(View::Discover);
                self.drill = Drill::None;
            }

            KeyCode::Down | KeyCode::Char('j') => self.move_selection(1),
            KeyCode::Up | KeyCode::Char('k') => self.move_selection(-1),

            KeyCode::Enter => self.activate_selection(),
            KeyCode::Esc => {
                if self.drilled() {
                    self.drill = Drill::None;
                    self.episodes.clear();
                }
            }

            KeyCode::Char('s') => self.toggle_subscribe_selected(),
            KeyCode::Char('a') => self.enqueue_selected(),
            KeyCode::Char('d') => self.download_selected(),
            KeyCode::Char('P') => self.open_playlist_picker(),
            KeyCode::Char('c') => {
                if self.view == View::Playlists && !self.drilled() {
                    self.modal = Modal::NewPlaylist(None);
                    self.text_input.clear();
                }
            }
            KeyCode::Char('x') => self.delete_or_toggle_selected(),
            KeyCode::Char('r') => self.resume_last(),
            KeyCode::Char('R') => self.refresh_inbox(true),
            KeyCode::Char('i') => {
                if self.view == View::Library && !self.drilled() {
                    self.modal = Modal::OpmlImport;
                    self.text_input = default_opml_path(false);
                }
            }
            KeyCode::Char('e') => {
                if self.view == View::Library && !self.drilled() {
                    self.modal = Modal::OpmlExport;
                    self.text_input = default_opml_path(true);
                }
            }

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
            KeyCode::Char('n') => self.play_step(1),
            KeyCode::Char('p') => self.play_step(-1),
            KeyCode::Char('-') => self.change_speed(-0.1),
            KeyCode::Char('=') | KeyCode::Char('+') => self.change_speed(0.1),
            KeyCode::Char('m') => {
                if let Some(np) = self.np.as_mut() {
                    np.muted = !np.muted;
                    let _ = self.player_tx.send(PlayerCmd::ToggleMute);
                }
            }

            // Power-features.
            KeyCode::Char('t') => {
                self.modal = Modal::SleepTimer;
                self.modal_idx = 0;
            }
            KeyCode::Char('g') => {
                if self.np.as_ref().map(|n| !n.chapters.is_empty()).unwrap_or(false) {
                    self.modal = Modal::Chapters;
                    self.modal_idx = self
                        .np
                        .as_ref()
                        .and_then(|n| n.current_chapter().map(|(i, _)| i))
                        .unwrap_or(0);
                } else {
                    self.set_status("No chapters for this episode.");
                }
            }
            KeyCode::Char('b') => self.add_bookmark(),
            KeyCode::Char('B') => {
                self.modal = Modal::Bookmarks;
                self.modal_idx = 0;
            }
            KeyCode::Char('v') => self.cycle_volume(),
            KeyCode::Char('z') => self.toggle_skip_silence(),

            // Management.
            KeyCode::Char('f') => self.cycle_filter(),
            KeyCode::Char('J') => self.move_selected(1),
            KeyCode::Char('K') => self.move_selected(-1),
            KeyCode::Char('H') => {
                self.modal = Modal::History;
                self.modal_idx = 0;
            }
            KeyCode::Char('A') => {
                self.modal = Modal::ApiKey { secret_step: false, key: String::new() };
                self.text_input.clear();
            }

            // CurlyOS integration.
            KeyCode::Char('D') => self.toggle_auto_download(),
            KeyCode::Char('o') => self.send_to_curlyos(),

            // Appearance & overlays. Capitals need Shift, so each has a
            // no-Shift alias too: y = stats, , = settings.
            KeyCode::Char('T') => self.cycle_theme(),
            KeyCode::Char('Y') | KeyCode::Char('y') => self.modal = Modal::Stats,
            KeyCode::Char('C') | KeyCode::Char(',') => {
                self.modal = Modal::Config;
                self.modal_idx = 0;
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

    fn handle_modal_key(&mut self, key: KeyEvent) {
        match &self.modal {
            Modal::Help | Modal::Stats => {
                self.modal = Modal::None;
            }
            Modal::Config => match key.code {
                KeyCode::Esc => self.modal = Modal::None,
                KeyCode::Down | KeyCode::Char('j') => {
                    self.modal_idx = (self.modal_idx + 1).min(CONFIG_ROWS.len() - 1);
                }
                KeyCode::Up | KeyCode::Char('k') => {
                    self.modal_idx = self.modal_idx.saturating_sub(1);
                }
                KeyCode::Enter | KeyCode::Right | KeyCode::Char('l') => self.config_action(),
                _ => {}
            },
            Modal::PlaylistPicker(ep) => {
                let ep = ep.clone();
                let n = self.store.playlists.len();
                match key.code {
                    KeyCode::Esc => self.modal = Modal::None,
                    KeyCode::Down | KeyCode::Char('j') => {
                        self.modal_idx = (self.modal_idx + 1).min(n); // n == "New playlist" row
                    }
                    KeyCode::Up | KeyCode::Char('k') => {
                        self.modal_idx = self.modal_idx.saturating_sub(1);
                    }
                    KeyCode::Enter => {
                        if self.modal_idx == n {
                            // "New playlist…"
                            self.modal = Modal::NewPlaylist(Some(ep));
                            self.text_input.clear();
                        } else {
                            let added = self.store.add_to_playlist(self.modal_idx, &ep);
                            let name = self.store.playlists[self.modal_idx].name.clone();
                            self.set_status(if added {
                                format!("Added to “{name}”")
                            } else {
                                format!("Already in “{name}”")
                            });
                            self.modal = Modal::None;
                        }
                    }
                    _ => {}
                }
            }
            Modal::NewPlaylist(ep) => {
                let ep = ep.clone();
                match key.code {
                    KeyCode::Esc => self.modal = Modal::None,
                    KeyCode::Backspace => {
                        self.text_input.pop();
                    }
                    KeyCode::Char(c) => self.text_input.push(c),
                    KeyCode::Enter => {
                        let name = self.text_input.trim().to_string();
                        if !name.is_empty() {
                            let idx = self.store.create_playlist(&name);
                            if let Some(ep) = ep {
                                self.store.add_to_playlist(idx, &ep);
                                self.set_status(format!("Created “{name}” and added episode"));
                            } else {
                                self.set_status(format!("Created playlist “{name}”"));
                            }
                        }
                        self.modal = Modal::None;
                    }
                    _ => {}
                }
            }
            Modal::OpmlImport | Modal::OpmlExport => {
                let is_import = matches!(self.modal, Modal::OpmlImport);
                match key.code {
                    KeyCode::Esc => self.modal = Modal::None,
                    KeyCode::Backspace => {
                        self.text_input.pop();
                    }
                    KeyCode::Char(c) => self.text_input.push(c),
                    KeyCode::Enter => {
                        let path = self.text_input.trim().to_string();
                        self.modal = Modal::None;
                        if !path.is_empty() {
                            if is_import {
                                self.import_opml(path);
                            } else {
                                self.export_opml(path);
                            }
                        }
                    }
                    _ => {}
                }
            }
            Modal::SleepTimer => match key.code {
                KeyCode::Esc => self.modal = Modal::None,
                KeyCode::Down | KeyCode::Char('j') => {
                    self.modal_idx = (self.modal_idx + 1).min(SLEEP_OPTIONS.len() - 1);
                }
                KeyCode::Up | KeyCode::Char('k') => {
                    self.modal_idx = self.modal_idx.saturating_sub(1);
                }
                KeyCode::Enter => {
                    let secs = SLEEP_OPTIONS[self.modal_idx].1;
                    self.apply_sleep_choice(secs);
                    self.modal = Modal::None;
                }
                _ => {}
            },
            Modal::Chapters => {
                let n = self.np.as_ref().map(|n| n.chapters.len()).unwrap_or(0);
                match key.code {
                    KeyCode::Esc => self.modal = Modal::None,
                    KeyCode::Down | KeyCode::Char('j') => {
                        self.modal_idx = (self.modal_idx + 1).min(n.saturating_sub(1));
                    }
                    KeyCode::Up | KeyCode::Char('k') => {
                        self.modal_idx = self.modal_idx.saturating_sub(1);
                    }
                    KeyCode::Enter => {
                        if let Some(np) = &self.np {
                            if let Some(ch) = np.chapters.get(self.modal_idx) {
                                let start = ch.start;
                                let title = ch.title.clone();
                                let _ = self.player_tx.send(PlayerCmd::SeekAbsolute(start));
                                self.set_status(format!("→ {}", truncate(&title, 40)));
                            }
                        }
                        self.modal = Modal::None;
                    }
                    _ => {}
                }
            }
            Modal::Bookmarks => {
                let n = self.store.bookmarks.len();
                match key.code {
                    KeyCode::Esc => self.modal = Modal::None,
                    KeyCode::Down | KeyCode::Char('j') => {
                        self.modal_idx = (self.modal_idx + 1).min(n.saturating_sub(1));
                    }
                    KeyCode::Up | KeyCode::Char('k') => {
                        self.modal_idx = self.modal_idx.saturating_sub(1);
                    }
                    KeyCode::Char('x') | KeyCode::Char('d') => {
                        self.store.remove_bookmark(self.modal_idx);
                        self.modal_idx = self
                            .modal_idx
                            .min(self.store.bookmarks.len().saturating_sub(1));
                        if self.store.bookmarks.is_empty() {
                            self.modal = Modal::None;
                        }
                    }
                    KeyCode::Enter => {
                        if let Some(bm) = self.store.bookmarks.get(self.modal_idx).cloned() {
                            self.start_playback(bm.episode, PlayContext::None, Some(bm.position));
                        }
                        self.modal = Modal::None;
                    }
                    _ => {}
                }
            }
            Modal::History => {
                let n = self.store.history.len();
                match key.code {
                    KeyCode::Esc => self.modal = Modal::None,
                    KeyCode::Down | KeyCode::Char('j') => {
                        self.modal_idx = (self.modal_idx + 1).min(n.saturating_sub(1));
                    }
                    KeyCode::Up | KeyCode::Char('k') => {
                        self.modal_idx = self.modal_idx.saturating_sub(1);
                    }
                    KeyCode::Enter => {
                        if let Some(ep) = self.store.history.get(self.modal_idx).cloned() {
                            self.play_episode(ep, PlayContext::None);
                        }
                        self.modal = Modal::None;
                    }
                    _ => {}
                }
            }
            Modal::ApiKey { secret_step, key: stored_key } => {
                let secret_step = *secret_step;
                let stored_key = stored_key.clone();
                match key.code {
                    KeyCode::Esc => self.modal = Modal::None,
                    KeyCode::Backspace => {
                        self.text_input.pop();
                    }
                    KeyCode::Char(c) => self.text_input.push(c),
                    KeyCode::Enter => {
                        let value = self.text_input.trim().to_string();
                        if !secret_step {
                            // Captured the key; ask for the secret next.
                            self.modal = Modal::ApiKey { secret_step: true, key: value };
                            self.text_input.clear();
                        } else {
                            self.modal = Modal::None;
                            if !stored_key.is_empty() && !value.is_empty() {
                                self.apply_api_keys(stored_key, value);
                            } else {
                                self.set_status("API key/secret cannot be empty.");
                            }
                        }
                    }
                    _ => {}
                }
            }
            Modal::None => {}
        }
    }

    fn switch_view(&mut self, v: View) {
        // Leaving the inbox marks everything currently there as seen.
        if self.view == View::New && v != View::New {
            self.store.mark_inbox_seen();
        }
        self.view = v;
        self.drill = Drill::None;
    }

    fn cycle_view(&mut self, delta: i64) {
        let cur = VIEW_ORDER.iter().position(|v| *v == self.view).unwrap_or(0) as i64;
        let next = (cur + delta).rem_euclid(VIEW_ORDER.len() as i64) as usize;
        self.switch_view(VIEW_ORDER[next]);
    }

    fn move_selection(&mut self, delta: i64) {
        let (idx, len) = self.active_list();
        if len == 0 {
            return;
        }
        let new = (idx as i64 + delta).clamp(0, len as i64 - 1) as usize;
        self.set_active_idx(new);
    }

    fn active_list(&self) -> (usize, usize) {
        if self.is_episode_view() {
            return (self.ep_idx(), self.visible_episodes().len());
        }
        match self.view {
            View::Discover => (self.results_idx, self.results.len()),
            View::Library => (self.library_idx, self.store.subscriptions.len()),
            View::Playlists => (self.playlists_idx, self.store.playlists.len()),
            _ => (0, 0),
        }
    }

    fn set_active_idx(&mut self, v: usize) {
        if self.is_episode_view() {
            self.set_ep_idx(v);
            return;
        }
        match self.view {
            View::Discover => self.results_idx = v,
            View::Library => self.library_idx = v,
            View::Playlists => self.playlists_idx = v,
            _ => {}
        }
    }

    fn activate_selection(&mut self) {
        if self.is_episode_view() {
            let ctx = match &self.drill {
                Drill::Playlist(i) => PlayContext::Playlist(*i),
                Drill::Podcast(_) => PlayContext::None,
                Drill::None => match self.view {
                    View::Queue => PlayContext::Queue,
                    _ => PlayContext::None,
                },
            };
            if let Some(ep) = self.selected_visible() {
                self.play_episode(ep, ctx);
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
            View::Playlists => {
                if self.playlists_idx < self.store.playlists.len() {
                    self.open_playlist(self.playlists_idx);
                }
            }
            _ => {}
        }
    }

    fn selected_podcast(&self) -> Option<Podcast> {
        if let Drill::Podcast(p) = &self.drill {
            return Some(p.clone());
        }
        match self.view {
            View::Discover => self.results.get(self.results_idx).cloned(),
            View::Library => self.store.subscriptions.get(self.library_idx).cloned(),
            _ => None,
        }
    }

    fn selected_episode(&self) -> Option<Episode> {
        if self.is_episode_view() {
            return self.selected_visible();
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
            self.set_status("Select an episode to queue.");
        }
    }

    fn download_selected(&mut self) {
        if let Some(ep) = self.selected_episode() {
            self.download(&ep);
        } else {
            self.set_status("Select an episode to download.");
        }
    }

    fn open_playlist_picker(&mut self) {
        if let Some(ep) = self.selected_episode() {
            self.modal = Modal::PlaylistPicker(ep);
            self.modal_idx = 0;
        } else {
            self.set_status("Select an episode first.");
        }
    }

    fn delete_or_toggle_selected(&mut self) {
        // Playlists top-level: delete the playlist.
        if self.view == View::Playlists && !self.drilled() {
            if self.playlists_idx < self.store.playlists.len() {
                let name = self.store.playlists[self.playlists_idx].name.clone();
                self.store.delete_playlist(self.playlists_idx);
                self.playlists_idx = self
                    .playlists_idx
                    .min(self.store.playlists.len().saturating_sub(1));
                self.set_status(format!("Deleted playlist “{name}”"));
            }
            return;
        }
        // Inside a playlist: remove this episode from it.
        if let Drill::Playlist(i) = self.drill {
            if let Some(ep) = self.selected_visible() {
                self.store.remove_from_playlist(i, &ep.key());
                self.clamp_ep_idx();
                self.set_status("Removed from playlist.");
            }
            return;
        }
        // Queue: remove from queue.
        if self.view == View::Queue && !self.drilled() {
            if let Some(ep) = self.selected_visible() {
                self.store.dequeue_key(&ep.key());
                self.clamp_ep_idx();
                self.set_status("Removed from queue.");
            }
            return;
        }
        // Downloads: delete the file.
        if self.view == View::Downloads && !self.drilled() {
            if let Some(ep) = self.selected_visible() {
                self.store.delete_download(&ep.key());
                self.clamp_ep_idx();
                self.set_status("Deleted download.");
            }
            return;
        }
        // Otherwise: toggle played/unplayed.
        if let Some(ep) = self.selected_episode() {
            self.store.toggle_finished(&ep.key());
            self.set_status("Toggled played/unplayed.");
        }
    }

    fn clamp_ep_idx(&mut self) {
        let len = self.visible_episodes().len();
        let idx = self.ep_idx().min(len.saturating_sub(1));
        self.set_ep_idx(idx);
    }

    fn toggle_auto_download(&mut self) {
        if let Some(p) = self.selected_podcast() {
            let on = self.store.toggle_auto_download(p.id);
            if on && !self.store.is_subscribed(p.id) {
                self.store.toggle_subscribe(&p); // auto-download implies subscribed
            }
            self.set_status(if on {
                format!("Auto-download ON for “{}” ⤓", truncate(&p.title, 30))
            } else {
                format!("Auto-download off for “{}”", truncate(&p.title, 30))
            });
        } else {
            self.set_status("Select a show to toggle auto-download.");
        }
    }

    /// Download new, un-downloaded episodes of auto-download shows (capped).
    fn run_auto_downloads(&mut self) {
        if self.store.auto_download.is_empty() {
            return;
        }
        let mut to_dl = self.store.auto_download_candidates();
        to_dl.truncate(5);
        if !to_dl.is_empty() {
            self.set_status(format!("Auto-downloading {} new episode(s)…", to_dl.len()));
            for e in to_dl {
                self.download(&e);
            }
        }
    }

    fn cycle_filter(&mut self) {
        if !self.is_episode_view() {
            self.set_status("Filter applies to episode lists.");
            return;
        }
        self.filter = self.filter.next();
        self.clamp_ep_idx();
        self.set_status(format!("Filter: {}", self.filter.label()));
    }

    fn move_selected(&mut self, delta: i64) {
        if self.filter != Filter::All {
            self.set_status("Clear the filter (f) to reorder.");
            return;
        }
        if let Drill::Playlist(i) = self.drill {
            let new = self.store.move_playlist_item(i, self.episode_idx, delta);
            self.episode_idx = new;
            self.set_status("Reordered playlist.");
        } else if self.view == View::Queue && !self.drilled() {
            let new = self.store.move_queue(self.queue_idx, delta);
            self.queue_idx = new;
            self.set_status("Reordered queue.");
        } else {
            self.set_status("Reorder works in Queue or inside a playlist.");
        }
    }

    fn apply_api_keys(&mut self, key: String, secret: String) {
        self.cfg.pi_key = key.clone();
        self.cfg.pi_secret = secret.clone();
        match crate::config::save(&self.cfg) {
            Ok(_) => {
                self.api = Some(Arc::new(api::Client::new(key, secret)));
                self.set_status("API key saved — search is live now.");
                self.load_topic(0);
                if !self.store.subscriptions.is_empty() {
                    self.refresh_inbox(true);
                }
            }
            Err(e) => self.set_status(format!("Couldn't save config: {e}")),
        }
    }

    pub fn on_mouse(&mut self, kind: crossterm::event::MouseEventKind) {
        use crossterm::event::MouseEventKind;
        if !matches!(self.modal, Modal::None) || self.searching {
            return;
        }
        match kind {
            MouseEventKind::ScrollDown => self.move_selection(1),
            MouseEventKind::ScrollUp => self.move_selection(-1),
            _ => {}
        }
    }

    fn resume_last(&mut self) {
        if let Some(last) = self.store.last.clone() {
            self.play_episode(last.episode, PlayContext::None);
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
            let feed_id = np.episode.feed_id;
            let _ = self.player_tx.send(PlayerCmd::SetSpeed(new));
            self.store.set_speed(feed_id, new); // remembered per show
            self.set_status(format!("Speed {new:.1}× (saved for this show)"));
        }
    }

    fn cycle_volume(&mut self) {
        let cur = self.volume;
        let idx = VOLUME_LEVELS
            .iter()
            .position(|v| (v - cur).abs() < 0.1)
            .map(|i| (i + 1) % VOLUME_LEVELS.len())
            .unwrap_or(0);
        self.volume = VOLUME_LEVELS[idx];
        let _ = self.player_tx.send(PlayerCmd::SetVolume(self.volume));
        self.set_status(format!("Volume {}%", self.volume as i64));
    }

    fn toggle_skip_silence(&mut self) {
        self.skip_silence = !self.skip_silence;
        let _ = self.player_tx.send(PlayerCmd::SetAf(
            if self.skip_silence { SKIP_SILENCE_AF.into() } else { String::new() },
        ));
        self.set_status(if self.skip_silence {
            "Skip-silence on"
        } else {
            "Skip-silence off"
        });
    }

    fn add_bookmark(&mut self) {
        if let Some(np) = &self.np {
            let ep = np.episode.clone();
            let pos = np.position;
            self.store.add_bookmark(&ep, pos);
            self.set_status(format!("Bookmarked at {} 🔖", fmt_time(pos)));
        } else {
            self.set_status("Nothing playing to bookmark.");
        }
    }

    fn apply_sleep_choice(&mut self, secs: i64) {
        match secs {
            0 => {
                self.sleep_remaining = None;
                self.sleep_eoe = false;
                self.set_status("Sleep timer off");
            }
            -1 => {
                self.sleep_remaining = None;
                self.sleep_eoe = true;
                self.set_status("Sleep timer: end of episode 💤");
            }
            n => {
                self.sleep_remaining = Some(n as f64);
                self.sleep_eoe = false;
                self.set_status(format!("Sleep timer: {} min 💤", n / 60));
            }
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

async fn fetch_image(url: &str) -> anyhow::Result<image::DynamicImage> {
    let bytes = reqwest::get(url).await?.error_for_status()?.bytes().await?;
    let img = image::load_from_memory(&bytes)?;
    Ok(img)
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

pub fn fmt_size(bytes: u64) -> String {
    const MB: f64 = 1_048_576.0;
    if bytes == 0 {
        return "—".into();
    }
    let mb = bytes as f64 / MB;
    if mb >= 1024.0 {
        format!("{:.1} GB", mb / 1024.0)
    } else {
        format!("{mb:.0} MB")
    }
}

fn sanitize(s: &str) -> String {
    let cleaned: String = s
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    cleaned.chars().take(80).collect()
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Today's date as "YYYY-MM-DD" (UTC) for daily stats bucketing.
pub fn today() -> String {
    chrono::Utc::now().format("%Y-%m-%d").to_string()
}

/// Current listening streak: consecutive days up to today with any listening.
pub fn listening_streak(store: &Store) -> u64 {
    use chrono::Duration;
    let mut day = chrono::Utc::now().date_naive();
    let mut streak = 0u64;
    loop {
        let key = day.format("%Y-%m-%d").to_string();
        if store.day_seconds(&key) > 0.0 {
            streak += 1;
            day -= Duration::days(1);
        } else {
            break;
        }
    }
    streak
}

fn expand_tilde(path: &str) -> String {
    if let Some(rest) = path.strip_prefix("~/") {
        if let Ok(home) = std::env::var("HOME") {
            return format!("{home}/{rest}");
        }
    }
    path.to_string()
}

fn default_opml_path(export: bool) -> String {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    if export {
        format!("{home}/curlypod-subscriptions.opml")
    } else {
        format!("{home}/Downloads/subscriptions.opml")
    }
}
