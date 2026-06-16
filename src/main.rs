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

    let mut app = App::new(&cfg, tx, player_tx);

    // Terminal setup.
    enable_raw_mode()?;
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
