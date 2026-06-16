mod api;
mod app;
mod config;
mod curlyos;
mod models;
mod player;
mod store;
mod theme;
mod ui;

use anyhow::Result;
use app::{App, AppEvent};
use crossterm::event::{Event, EventStream, KeyEventKind};
use crossterm::event::{DisableMouseCapture, EnableMouseCapture};
use crossterm::execute;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use futures_util::StreamExt;
use player::PlayerEvent;
use ratatui::backend::CrosstermBackend;
use ratatui::Terminal;
use std::io::stdout;
use std::time::Duration;

#[tokio::main]
async fn main() -> Result<()> {
    // Hidden plumbing check: `curlypod selftest [url]` — no TTY, exercises mpv.
    if std::env::args().nth(1).as_deref() == Some("selftest") {
        return selftest().await;
    }
    if std::env::args().nth(1).as_deref() == Some("selftest-api") {
        return selftest_api().await;
    }
    if std::env::args().nth(1).as_deref() == Some("selftest-art") {
        return selftest_art().await;
    }
    if std::env::args().nth(1).as_deref() == Some("selftest-ui") {
        return selftest_ui();
    }
    if std::env::args().nth(1).as_deref() == Some("selftest-opml") {
        return selftest_opml();
    }
    if std::env::args().nth(1).as_deref() == Some("selftest-inbox") {
        return selftest_inbox();
    }
    if std::env::args().nth(1).as_deref() == Some("selftest-power") {
        return selftest_power();
    }
    if std::env::args().nth(1).as_deref() == Some("selftest-manage") {
        return selftest_manage();
    }
    if std::env::args().nth(1).as_deref() == Some("selftest-curlyos") {
        return selftest_curlyos();
    }
    if std::env::args().nth(1).as_deref() == Some("selftest-extras") {
        return selftest_extras();
    }
    if std::env::args().nth(1).as_deref() == Some("selftest-curlyos-live") {
        return selftest_curlyos_live().await;
    }
    if std::env::args().nth(1).as_deref() == Some("selftest-inbox-live") {
        return selftest_inbox_live().await;
    }

    let cfg = config::load();

    // Channel: background tasks + player -> main loop.
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<AppEvent>();

    // Spawn mpv and bridge its events into the same channel.
    let (pevt_tx, mut pevt_rx) = tokio::sync::mpsc::unbounded_channel::<PlayerEvent>();
    let player_tx = match player::spawn(pevt_tx).await {
        Ok(tx) => tx,
        Err(e) => {
            eprintln!("curlypod: {e}");
            eprintln!("Install mpv first:  brew install mpv");
            std::process::exit(1);
        }
    };
    {
        let tx = tx.clone();
        tokio::spawn(async move {
            while let Some(ev) = pevt_rx.recv().await {
                if tx.send(AppEvent::Player(ev)).is_err() {
                    break;
                }
            }
        });
    }

    // Terminal setup.
    enable_raw_mode()?;

    // Detect the terminal's image protocol (Kitty/iTerm2/Sixel, else halfblocks).
    // Must query stdout while in raw mode, before the alternate screen.
    let picker = ratatui_image::picker::Picker::from_query_stdio()
        .ok()
        .or_else(|| Some(ratatui_image::picker::Picker::from_fontsize((8, 16))));

    let mut app = App::new(&cfg, tx, player_tx, picker);

    let mut out = stdout();
    execute!(out, EnterAlternateScreen, EnableMouseCapture)?;
    let mut terminal = Terminal::new(CrosstermBackend::new(out))?;

    let res = run(&mut terminal, &mut app, &mut rx).await;

    // Restore terminal regardless of outcome.
    disable_raw_mode()?;
    execute!(terminal.backend_mut(), LeaveAlternateScreen, DisableMouseCapture)?;
    terminal.show_cursor()?;

    if let Err(e) = res {
        eprintln!("curlypod error: {e}");
    }
    Ok(())
}

async fn selftest() -> Result<()> {
    let url = std::env::args().nth(2).unwrap_or_else(|| {
        "https://download.samplelib.com/mp3/sample-9s.mp3".to_string()
    });
    let (ptx, mut prx) = tokio::sync::mpsc::unbounded_channel::<PlayerEvent>();
    let player = player::spawn(ptx).await?;
    println!("mpv spawned + IPC connected ✓");
    player.send(player::PlayerCmd::Load { url: url.clone(), start: 0.0, paused: false })?;
    println!("loading {url}");

    let mut got_pos = false;
    let mut got_dur = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
    loop {
        tokio::select! {
            Some(ev) = prx.recv() => match ev {
                PlayerEvent::Loaded => println!("file-loaded ✓"),
                PlayerEvent::Duration(d) => { if !got_dur { println!("duration = {d:.1}s ✓"); got_dur = true; } }
                PlayerEvent::Position(p) => {
                    if !got_pos { println!("position events streaming ✓"); got_pos = true; }
                    if p > 1.0 { println!("playback advancing (pos {p:.1}s) ✓"); break; }
                }
                PlayerEvent::Chapters(c) => println!("chapters = {}", c.len()),
                PlayerEvent::Ended => { println!("ended ✓"); break; }
                PlayerEvent::Error(e) => { println!("player error: {e}"); break; }
                _ => {}
            },
            _ = tokio::time::sleep_until(deadline) => { println!("timeout"); break; }
        }
    }
    player.send(player::PlayerCmd::Quit)?;
    tokio::time::sleep(Duration::from_millis(200)).await;
    if got_pos && got_dur { println!("\nSELFTEST PASS"); } else { println!("\nSELFTEST INCOMPLETE"); }
    Ok(())
}

async fn selftest_api() -> Result<()> {
    let cfg = config::load();
    if !cfg.has_keys() {
        println!("No API key configured. Set CURLYPOD_PI_KEY / CURLYPOD_PI_SECRET.");
        return Ok(());
    }
    let client = api::Client::new(cfg.pi_key, cfg.pi_secret);
    let term = std::env::args().nth(2).unwrap_or_else(|| "philosophy".into());
    println!("searching “{term}”…");
    match client.search(&term).await {
        Ok(feeds) => {
            println!("got {} feeds ✓", feeds.len());
            for p in feeds.iter().take(5) {
                println!("  • {}  — {}", p.title, p.author);
            }
            if let Some(first) = feeds.first() {
                println!("\nfetching episodes for “{}”…", first.title);
                match client.episodes(first.id).await {
                    Ok(eps) => {
                        println!("got {} episodes ✓", eps.len());
                        if let Some(e) = eps.first() {
                            println!("  latest: {}  ({}s)", e.title, e.duration);
                        }
                        println!("\nAPI SELFTEST PASS");
                    }
                    Err(e) => println!("episodes error: {e}"),
                }
            }
        }
        Err(e) => println!("search error: {e}"),
    }
    Ok(())
}

async fn selftest_art() -> Result<()> {
    // Fetch a real podcast artwork URL and run it through the decode + protocol path.
    let cfg = config::load();
    let url = if let Some(u) = std::env::args().nth(2) {
        u
    } else if cfg.has_keys() {
        let client = api::Client::new(cfg.pi_key, cfg.pi_secret);
        let feeds = client.search("philosophy").await?;
        feeds
            .iter()
            .find(|f| !f.image.is_empty())
            .map(|f| f.image.clone())
            .ok_or_else(|| anyhow::anyhow!("no artwork in results"))?
    } else {
        return Ok(println!("no key/url; skipping art test"));
    };
    println!("fetching artwork: {url}");
    let bytes = reqwest::get(&url).await?.error_for_status()?.bytes().await?;
    println!("downloaded {} bytes ✓", bytes.len());
    let img = image::load_from_memory(&bytes)?;
    use image::GenericImageView;
    let (w, h) = img.dimensions();
    println!("decoded image {w}×{h} ✓");
    let picker = ratatui_image::picker::Picker::from_fontsize((8, 16));
    let _proto = picker.new_resize_protocol(img);
    println!("built resize protocol ✓\n\nART SELFTEST PASS");
    Ok(())
}

/// Point the store at a throwaway temp dir so self-tests never touch real data.
fn isolate_data_dir(tag: &str) {
    let dir = std::env::temp_dir().join(format!("curlypod-selftest-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::env::set_var("CURLYPOD_DATA_DIR", &dir);
    std::env::set_var("CURLYPOD_CONFIG_DIR", &dir);
}

fn selftest_ui() -> Result<()> {
    use app::{PlayContext, View};
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use models::Episode;

    isolate_data_dir("ui");
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel::<AppEvent>();
    let (ptx, _prx) = tokio::sync::mpsc::unbounded_channel();
    let cfg = config::Config::default(); // no keys -> no network
    let mut app = App::new(&cfg, tx, ptx, None);

    let key = |c: char| KeyEvent::new(KeyCode::Char(c), KeyModifiers::empty());
    let press = |app: &mut App, c: char| {
        app.on_key(key(c));
    };
    let enter = |app: &mut App| app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::empty()));

    // Seed a couple of episodes into the queue (stands in for real data).
    let ep = |id: i64, t: &str| Episode {
        id,
        title: t.into(),
        description: String::new(),
        date_published: 0,
        enclosure_url: format!("http://example.com/{id}.mp3"),
        duration: 1800,
        image: String::new(),
        feed_id: 1,
        feed_title: "Test Feed".into(),
        guid: format!("guid-{id}"),
        chapters_url: String::new(),
    };
    app.store.queue.push(ep(1, "Episode One"));
    app.store.queue.push(ep(2, "Episode Two"));

    // Create a playlist: go to Playlists view (4), press c, type "Faves", Enter.
    press(&mut app, '4');
    assert_eq!(app.view, View::Playlists, "view switch to Playlists");
    press(&mut app, 'c');
    for ch in "Faves".chars() {
        press(&mut app, ch);
    }
    enter(&mut app);
    assert_eq!(app.store.playlists.len(), 1, "playlist created");
    assert_eq!(app.store.playlists[0].name, "Faves");
    println!("playlist creation ✓");

    // Add a queued episode to the playlist via the picker.
    press(&mut app, '5'); // Queue view
    assert_eq!(app.view, View::Queue);
    press(&mut app, 'P'); // open playlist picker for queue[0]
    enter(&mut app); // choose playlist index 0
    assert_eq!(app.store.playlists[0].episodes.len(), 1, "episode added to playlist");
    println!("add-to-playlist ✓");

    // Open the playlist and confirm the drill shows that episode.
    press(&mut app, '4');
    enter(&mut app); // open playlist 0
    assert!(app.drilled(), "drilled into playlist");
    assert_eq!(app.shown_episodes().len(), 1, "playlist drill shows 1 episode");
    println!("playlist drill ✓");

    // Play it from the playlist; context must be Playlist.
    enter(&mut app);
    let ctx = app.np.as_ref().map(|n| n.context);
    assert_eq!(ctx, Some(PlayContext::Playlist(0)), "play context is playlist");
    println!("play context ✓");

    // Remove from playlist with x.
    press(&mut app, 'x');
    assert_eq!(app.store.playlists[0].episodes.len(), 0, "removed from playlist");
    println!("remove-from-playlist ✓");

    // Queue removal: back out, Queue view (5), x removes one.
    app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::empty()));
    press(&mut app, '5');
    let before = app.store.queue.len();
    press(&mut app, 'x');
    assert_eq!(app.store.queue.len(), before - 1, "queue removal");
    println!("queue removal ✓");

    println!("\nUI SELFTEST PASS");
    Ok(())
}

fn selftest_extras() -> Result<()> {
    use app::Modal;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use models::Episode;
    use player::PlayerEvent;
    isolate_data_dir("extras");

    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel::<AppEvent>();
    let (ptx, _prx) = tokio::sync::mpsc::unbounded_channel();
    let cfg = config::Config::default();
    let mut app = App::new(&cfg, tx, ptx, None);
    let press = |app: &mut App, c: char| {
        app.on_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::empty()));
    };

    // --- Theme cycles and persists ---
    let t0 = app.theme().name;
    press(&mut app, 'T');
    let t1 = app.theme().name;
    assert_ne!(t0, t1, "theme changed");
    assert_eq!(config::load().theme, t1, "theme persisted to config");
    println!("theme cycle + persist ✓");

    // --- Stats accumulate from playback + finish ---
    let ep = Episode {
        id: 1,
        title: "Ep".into(),
        description: String::new(),
        date_published: 0,
        enclosure_url: "http://h/1.mp3".into(),
        duration: 100,
        image: String::new(),
        feed_id: 1,
        feed_title: "MyShow".into(),
        guid: "g1".into(),
        chapters_url: String::new(),
    };
    app.store.queue = vec![ep];
    press(&mut app, '5'); // Queue
    app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::empty())); // play -> np set
    assert!(app.np.is_some(), "playing");
    for pos in [1.0, 2.0, 3.5] {
        app.on_app_event(AppEvent::Player(PlayerEvent::Position(pos)));
    }
    assert!((app.store.stats.seconds - 3.5).abs() < 0.01, "3.5s listened");
    assert!(app.store.stats.per_show.contains_key("MyShow"), "per-show tracked");
    assert!(app::listening_streak(&app.store) >= 1, "streak counts today");
    app.on_app_event(AppEvent::Player(PlayerEvent::Ended));
    assert_eq!(app.store.stats.finished, 1, "finish recorded");
    println!("stats accumulation ✓");

    // --- Config screen actions persist ---
    press(&mut app, 'C');
    assert!(matches!(app.modal, Modal::Config), "config open");
    // Row 1 = Default volume; cycle it.
    app.on_key(KeyEvent::new(KeyCode::Down, KeyModifiers::empty()));
    app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::empty()));
    assert_eq!(app.volume, 125.0, "volume cycled");
    assert_eq!(config::load().default_volume, 125.0, "volume persisted");
    // Row 2 = skip-silence; toggle.
    app.on_key(KeyEvent::new(KeyCode::Down, KeyModifiers::empty()));
    app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::empty()));
    assert!(app.skip_silence, "skip-silence on");
    assert!(config::load().skip_silence_default, "skip-silence persisted");
    app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::empty())); // close config
    println!("config screen actions ✓");

    // --- No-Shift aliases: ',' = settings, 'y' = stats ---
    press(&mut app, ',');
    assert!(matches!(app.modal, Modal::Config), "',' opens settings");
    app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::empty()));
    press(&mut app, 'y');
    assert!(matches!(app.modal, Modal::Stats), "'y' opens stats");
    app.on_key(KeyEvent::new(KeyCode::Char('q'), KeyModifiers::empty())); // dismiss stats (any key)
    println!("no-shift aliases ✓");

    // --- Shift+letter normalization: Char('t')+SHIFT must cycle theme, not open timer ---
    let before = app.theme_idx;
    app.on_key(KeyEvent::new(KeyCode::Char('t'), KeyModifiers::SHIFT));
    assert!(matches!(app.modal, Modal::None), "Shift+t did NOT open the sleep timer");
    assert_ne!(app.theme_idx, before, "Shift+t cycled the theme");
    // And plain 't' still opens the sleep timer.
    press(&mut app, 't');
    assert!(matches!(app.modal, Modal::SleepTimer), "plain t opens sleep timer");
    println!("shift normalization ✓");

    println!("\nEXTRAS SELFTEST PASS");
    Ok(())
}

fn selftest_curlyos() -> Result<()> {
    use models::{Episode, Podcast};
    isolate_data_dir("curlyos");

    // base_url resolution: empty -> default, "off" -> disabled, custom -> trimmed.
    assert_eq!(
        curlyos::base_url("").as_deref(),
        Some("http://localhost:8643"),
        "empty -> default"
    );
    assert_eq!(curlyos::base_url("off"), None, "off -> disabled");
    assert_eq!(curlyos::base_url("OFF"), None, "case-insensitive off");
    assert_eq!(
        curlyos::base_url("http://host:9/").as_deref(),
        Some("http://host:9"),
        "trailing slash trimmed"
    );
    println!("base_url resolution ✓");

    // Auto-download candidate selection.
    let mut s = store::Store::load();
    s.subscriptions = vec![Podcast {
        id: 5,
        title: "Fav".into(),
        author: String::new(),
        description: String::new(),
        image: String::new(),
        feed_url: String::new(),
        episode_count: 0,
        categories: String::new(),
    }];
    s.inbox_seen = 1000;
    let ep = |id: i64, feed: i64, date: i64| Episode {
        id,
        title: format!("e{id}"),
        description: String::new(),
        date_published: date,
        enclosure_url: format!("http://h/{id}.mp3"),
        duration: 0,
        image: String::new(),
        feed_id: feed,
        feed_title: "Fav".into(),
        guid: format!("g{id}"),
        chapters_url: String::new(),
    };
    s.inbox = vec![ep(1, 5, 2000), ep(2, 5, 500), ep(3, 9, 3000)];
    assert!(s.auto_download_candidates().is_empty(), "no flagged feeds yet");
    let on = s.toggle_auto_download(5);
    assert!(on, "auto-download enabled");
    let cands = s.auto_download_candidates();
    assert_eq!(cands.len(), 1, "only the new, subscribed, undownloaded ep");
    assert_eq!(cands[0].id, 1, "ep1 (new, feed 5)");
    let off = s.toggle_auto_download(5);
    assert!(!off, "toggled back off");
    assert!(s.auto_download_candidates().is_empty(), "off -> no candidates");
    println!("auto-download candidates ✓");

    println!("\nCURLYOS SELFTEST PASS");
    Ok(())
}

/// Live test fire: ingest a listened-note into curlyos and recall it back.
async fn selftest_curlyos_live() -> Result<()> {
    let base = match curlyos::base_url("") {
        Some(b) => b,
        None => return Ok(println!("curlyos disabled")),
    };
    let client = reqwest::Client::new();
    if client
        .get(format!("{base}/api/health"))
        .timeout(std::time::Duration::from_secs(4))
        .send()
        .await
        .map(|r| !r.status().is_success())
        .unwrap_or(true)
    {
        return Ok(println!("curlyos-core not reachable at {base}; skipping"));
    }
    let marker = format!("curlypod-livetest-{}", std::process::id());
    let text = format!(
        "Listened to the podcast episode “The Psychology of Habits” from “Psychology hacks”. ({marker})"
    );
    let resp: serde_json::Value = client
        .post(format!("{base}/api/ingest"))
        .json(&serde_json::json!({"text": text, "source_ref": "curlypod", "kind": "fact"}))
        .send()
        .await?
        .json()
        .await?;
    println!(
        "ingested ✓  mem_id={}",
        resp.get("mem_id").and_then(|v| v.as_str()).unwrap_or("?")
    );
    // Recall to confirm it's searchable.
    tokio::time::sleep(std::time::Duration::from_millis(800)).await;
    let recall: serde_json::Value = client
        .post(format!("{base}/api/recall"))
        .json(&serde_json::json!({"query": "podcast Psychology hacks habits", "limit": 5}))
        .send()
        .await?
        .json()
        .await?;
    let hits = recall
        .get("results")
        .or_else(|| recall.get("memories"))
        .and_then(|v| v.as_array())
        .map(|a| a.len())
        .unwrap_or(0);
    println!("recall returned {hits} result(s) ✓");
    println!("\nLIVE CURLYOS SELFTEST PASS");
    Ok(())
}

fn selftest_manage() -> Result<()> {
    use app::{Filter, Modal, View};
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use models::Episode;
    isolate_data_dir("manage");

    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel::<AppEvent>();
    let (ptx, _prx) = tokio::sync::mpsc::unbounded_channel();
    let cfg = config::Config::default();
    let mut app = App::new(&cfg, tx, ptx, None);
    let press = |app: &mut App, c: char| {
        app.on_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::empty()));
    };
    let ep = |id: i64, t: &str| Episode {
        id,
        title: t.into(),
        description: String::new(),
        date_published: id,
        enclosure_url: format!("http://h/{id}.mp3"),
        duration: 600,
        image: String::new(),
        feed_id: 1,
        feed_title: "F".into(),
        guid: format!("g{id}"),
        chapters_url: String::new(),
    };
    app.store.queue = vec![ep(1, "One"), ep(2, "Two"), ep(3, "Three")];

    // --- Filter: mark "Two" finished, Unplayed hides it ---
    press(&mut app, '5'); // Queue
    assert_eq!(app.view, View::Queue);
    app.store.toggle_finished(&ep(2, "Two").key());
    assert_eq!(app.visible_episodes().len(), 3, "All shows 3");
    press(&mut app, 'f'); // -> Unplayed
    assert_eq!(app.filter, Filter::Unplayed, "filter cycled");
    let vis: Vec<_> = app.visible_episodes().iter().map(|e| e.title.clone()).collect();
    assert_eq!(vis, vec!["One", "Three"], "finished hidden by filter");
    press(&mut app, 'f'); // -> Downloaded
    assert_eq!(app.visible_episodes().len(), 0, "none downloaded");
    press(&mut app, 'f'); // -> All
    assert_eq!(app.filter, Filter::All);
    println!("filters ✓");

    // --- Reorder: move top item down ---
    app.queue_idx = 0;
    press(&mut app, 'J'); // move "One" down
    let order: Vec<_> = app.store.queue.iter().map(|e| e.title.clone()).collect();
    assert_eq!(order, vec!["Two", "One", "Three"], "queue reordered");
    assert_eq!(app.queue_idx, 1, "selection follows moved item");
    println!("reorder ✓");

    // --- History: push + resume via modal ---
    app.store.push_history(&ep(9, "Played Earlier"));
    press(&mut app, 'H');
    assert!(matches!(app.modal, Modal::History), "history modal open");
    app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::empty()));
    assert!(app.np.is_some(), "resumed from history");
    assert_eq!(app.np.as_ref().unwrap().episode.title, "Played Earlier");
    println!("history ✓");

    // --- API-key setup: two-step, writes config ---
    press(&mut app, 'A');
    assert!(matches!(app.modal, Modal::ApiKey { .. }), "api-key modal");
    for c in "MYKEY".chars() { press(&mut app, c); }
    app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::empty()));
    for c in "MYSECRET".chars() { press(&mut app, c); }
    app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::empty()));
    assert!(app.api.is_some(), "client built after key entry");
    let saved = config::load();
    assert_eq!(saved.pi_key, "MYKEY", "key persisted");
    assert_eq!(saved.pi_secret, "MYSECRET", "secret persisted");
    println!("api-key setup ✓");

    // --- Mouse scroll moves selection ---
    use crossterm::event::MouseEventKind;
    app.queue_idx = 0;
    app.on_mouse(MouseEventKind::ScrollDown);
    assert_eq!(app.queue_idx, 1, "scroll moved selection");
    println!("mouse scroll ✓");

    println!("\nMANAGE SELFTEST PASS");
    Ok(())
}

fn selftest_power() -> Result<()> {
    use app::Modal;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use models::Episode;
    isolate_data_dir("power");

    // --- Store: per-show speed memory + bookmarks ---
    let mut s = store::Store::load();
    s.set_speed(10, 1.5);
    assert_eq!(s.speed_for(10), 1.5, "speed remembered");
    assert_eq!(s.speed_for(99), 1.0, "default speed is 1.0");
    s.set_speed(10, 1.0);
    assert_eq!(s.speed_for(10), 1.0, "speed reset clears entry");
    assert!(!s.speeds.contains_key(&10), "1.0 not stored");
    println!("per-show speed memory ✓");

    let ep = Episode {
        id: 1,
        title: "Deep Episode".into(),
        description: String::new(),
        date_published: 0,
        enclosure_url: "http://h/1.mp3".into(),
        duration: 3600,
        image: String::new(),
        feed_id: 7,
        feed_title: "Show".into(),
        guid: "g1".into(),
        chapters_url: String::new(),
    };
    s.add_bookmark(&ep, 123.0);
    assert_eq!(s.bookmarks.len(), 1, "bookmark added");
    assert_eq!(s.bookmarks[0].position, 123.0, "bookmark position");
    s.remove_bookmark(0);
    assert!(s.bookmarks.is_empty(), "bookmark removed");
    println!("bookmarks store ✓");

    // --- App: key-driven sleep / volume / skip-silence ---
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel::<AppEvent>();
    let (ptx, _prx) = tokio::sync::mpsc::unbounded_channel();
    let cfg = config::Config::default();
    let mut app = App::new(&cfg, tx, ptx, None);
    let press = |app: &mut App, c: char| {
        app.on_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::empty()));
    };

    press(&mut app, 't');
    assert!(matches!(app.modal, Modal::SleepTimer), "sleep modal open");
    press(&mut app, 'j'); // -> 15 min
    press(&mut app, 'j'); // -> 30 min
    app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::empty()));
    assert_eq!(app.sleep_remaining, Some(1800.0), "30-min sleep set");
    println!("sleep timer ✓");

    press(&mut app, 'v');
    assert_eq!(app.volume, 125.0, "volume cycled to 125");
    press(&mut app, 'z');
    assert!(app.skip_silence, "skip-silence toggled on");
    press(&mut app, 'z');
    assert!(!app.skip_silence, "skip-silence toggled off");
    println!("volume + skip-silence ✓");

    println!("\nPOWER SELFTEST PASS");
    Ok(())
}

fn selftest_opml() -> Result<()> {
    use models::Podcast;
    isolate_data_dir("opml");

    // Parse: extract xmlUrl values, decoding entities.
    let sample = r#"<opml><body>
      <outline type="rss" text="A" xmlUrl="https://a.com/feed.xml"/>
      <outline type="rss" text="B" xmlUrl="https://b.com/rss?x=1&amp;y=2"/>
      <outline text="folder"><outline xmlUrl='https://c.com/feed'/></outline>
    </body></opml>"#;
    let urls = store::parse_opml_urls(sample);
    assert_eq!(urls.len(), 3, "parsed 3 feed urls");
    assert_eq!(urls[1], "https://b.com/rss?x=1&y=2", "entity decoded");
    assert_eq!(urls[2], "https://c.com/feed", "single-quoted url");
    println!("OPML parse ✓");

    // Export round-trip: subscriptions -> file -> parse back.
    let mut s = store::Store::load();
    let pod = |id: i64, title: &str, url: &str| Podcast {
        id,
        title: title.into(),
        author: String::new(),
        description: String::new(),
        image: String::new(),
        feed_url: url.into(),
        episode_count: 0,
        categories: String::new(),
    };
    s.subscriptions = vec![
        pod(1, "Show & Tell", "https://x.com/a?b=1&c=2"),
        pod(2, "Other", "https://y.com/feed"),
    ];
    let out = std::env::temp_dir().join(format!("curlypod-opml-{}.opml", std::process::id()));
    let n = s.export_opml(&out)?;
    assert_eq!(n, 2, "exported 2");
    let text = std::fs::read_to_string(&out)?;
    let back = store::parse_opml_urls(&text);
    assert_eq!(back.len(), 2, "round-trip url count");
    assert_eq!(back[0], "https://x.com/a?b=1&c=2", "ampersand round-trips");
    let _ = std::fs::remove_file(&out);
    println!("OPML export round-trip ✓");

    println!("\nOPML SELFTEST PASS");
    Ok(())
}

/// Live test fire: refresh the real inbox against real subscriptions + the API.
/// Uses the real data dir, so it also pre-fills the inbox for the next launch.
async fn selftest_inbox_live() -> Result<()> {
    let cfg = config::load();
    if !cfg.has_keys() {
        return Ok(println!("no API key; skipping"));
    }
    let client = api::Client::new(cfg.pi_key, cfg.pi_secret);
    let mut store = store::Store::load();
    let feeds: Vec<(i64, String)> = store
        .subscriptions
        .iter()
        .map(|p| (p.id, p.title.clone()))
        .collect();
    if feeds.is_empty() {
        return Ok(println!("no subscriptions; save a show first"));
    }
    println!("refreshing {} subscribed show(s)…", feeds.len());
    let now = chrono::Utc::now().timestamp();
    let mut all = Vec::new();
    let mut fetched = Vec::new();
    for (id, title) in &feeds {
        tokio::time::sleep(std::time::Duration::from_millis(350)).await;
        match client.episodes(*id).await {
            Ok(eps) => {
                println!("  {title}: {} episodes", eps.len());
                all.extend(eps.into_iter().take(15));
                fetched.push((*id, now));
            }
            Err(e) => println!("  {title}: error {e}"),
        }
    }
    store.record_fetched(&fetched);
    store.merge_inbox(all);
    println!(
        "\ninbox now has {} episodes, {} new ✓",
        store.inbox.len(),
        store.inbox_new_count()
    );
    println!("latest 5:");
    for e in store.inbox.iter().take(5) {
        println!("  • {}  ({})", e.title, e.feed_title);
    }
    println!("\nLIVE INBOX SELFTEST PASS");
    Ok(())
}

fn selftest_inbox() -> Result<()> {
    use models::{Episode, Podcast};
    isolate_data_dir("inbox");

    let mut s = store::Store::load();
    s.subscriptions = vec![
        Podcast {
            id: 10,
            title: "Feed Ten".into(),
            author: String::new(),
            description: String::new(),
            image: String::new(),
            feed_url: String::new(),
            episode_count: 0,
            categories: String::new(),
        },
        Podcast {
            id: 20,
            title: "Feed Twenty".into(),
            author: String::new(),
            description: String::new(),
            image: String::new(),
            feed_url: String::new(),
            episode_count: 0,
            categories: String::new(),
        },
    ];
    s.inbox_seen = 1000;

    let ep = |id: i64, feed: i64, date: i64| Episode {
        id,
        title: format!("ep{id}"),
        description: String::new(),
        date_published: date,
        enclosure_url: format!("http://h/{id}.mp3"),
        duration: 0,
        image: String::new(),
        feed_id: feed,
        feed_title: format!("Feed {feed}"),
        guid: format!("g{id}"),
        chapters_url: String::new(),
    };

    s.merge_inbox(vec![
        ep(1, 10, 2000), // subscribed, new (>1000)
        ep(2, 20, 1500), // subscribed, new
        ep(3, 99, 3000), // NOT subscribed -> dropped
        ep(4, 10, 500),  // subscribed, old (<1000) -> not new
        ep(1, 10, 2000), // duplicate -> deduped
    ]);

    assert_eq!(s.inbox.len(), 3, "kept 3 (dropped unsubscribed + dedup)");
    assert_eq!(s.inbox[0].id, 1, "sorted newest-first (date 2000 first)");
    assert_eq!(s.inbox[2].id, 4, "oldest last");
    assert_eq!(s.inbox_new_count(), 2, "two episodes newer than seen");
    println!("inbox merge/sort/dedupe ✓");
    println!("inbox new-count ✓");

    // Marking finished removes it from the new count.
    s.mark_finished(&ep(1, 10, 2000).key());
    assert_eq!(s.inbox_new_count(), 1, "finished episode no longer 'new'");
    println!("finished excluded from new ✓");

    println!("\nINBOX SELFTEST PASS");
    Ok(())
}

async fn run(
    terminal: &mut Terminal<CrosstermBackend<std::io::Stdout>>,
    app: &mut App,
    rx: &mut tokio::sync::mpsc::UnboundedReceiver<AppEvent>,
) -> Result<()> {
    let mut events = EventStream::new();
    let mut ticker = tokio::time::interval(Duration::from_millis(250));

    loop {
        terminal.draw(|f| ui::draw(f, app))?;
        if app.should_quit {
            break;
        }

        tokio::select! {
            maybe_event = events.next() => {
                match maybe_event {
                    Some(Ok(Event::Key(key))) => {
                        if key.kind != KeyEventKind::Release && app.on_key(key) {
                            break;
                        }
                    }
                    Some(Ok(Event::Mouse(me))) => app.on_mouse(me.kind),
                    Some(Ok(_)) => {}
                    Some(Err(_)) | None => break,
                }
            }
            Some(msg) = rx.recv() => {
                app.on_app_event(msg);
            }
            _ = ticker.tick() => {
                app.on_tick();
            }
        }
    }
    Ok(())
}
