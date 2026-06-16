mod api;
mod app;
mod config;
mod models;
mod player;
mod store;
mod ui;

use anyhow::Result;
use app::{App, AppEvent};
use crossterm::event::{Event, EventStream, KeyEventKind};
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
    execute!(out, EnterAlternateScreen)?;
    let mut terminal = Terminal::new(CrosstermBackend::new(out))?;

    let res = run(&mut terminal, &mut app, &mut rx).await;

    // Restore terminal regardless of outcome.
    disable_raw_mode()?;
    execute!(terminal.backend_mut(), LeaveAlternateScreen)?;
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

fn selftest_ui() -> Result<()> {
    use app::{PlayContext, View};
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use models::Episode;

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

    // Create a playlist: go to Playlists view, press c, type "Faves", Enter.
    press(&mut app, '3');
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
    press(&mut app, '4'); // Queue view
    assert_eq!(app.view, View::Queue);
    press(&mut app, 'P'); // open playlist picker for queue[0]
    enter(&mut app); // choose playlist index 0
    assert_eq!(app.store.playlists[0].episodes.len(), 1, "episode added to playlist");
    println!("add-to-playlist ✓");

    // Open the playlist and confirm the drill shows that episode.
    press(&mut app, '3');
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

    // Queue removal: back out, Queue view, x removes one.
    app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::empty()));
    press(&mut app, '4');
    let before = app.store.queue.len();
    press(&mut app, 'x');
    assert_eq!(app.store.queue.len(), before - 1, "queue removal");
    println!("queue removal ✓");

    println!("\nUI SELFTEST PASS");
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
