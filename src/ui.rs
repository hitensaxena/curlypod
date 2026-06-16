use crate::app::{
    fmt_size, fmt_time, truncate, App, Drill, Modal, View, SLEEP_OPTIONS, TOPICS,
};
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, Borders, Clear, Gauge, List, ListItem, ListState, Paragraph, Wrap,
};
use ratatui::Frame;
use ratatui_image::StatefulImage;

// The active theme for the current frame (set at the top of draw()).
thread_local! {
    static CURRENT: std::cell::Cell<crate::theme::Theme> =
        std::cell::Cell::new(crate::theme::THEMES[0]);
}
fn accent() -> Color {
    CURRENT.with(|c| c.get().accent)
}
fn dim() -> Color {
    CURRENT.with(|c| c.get().dim)
}
fn muted() -> Color {
    CURRENT.with(|c| c.get().muted)
}
fn hi() -> Color {
    CURRENT.with(|c| c.get().hi)
}

pub fn draw(f: &mut Frame, app: &mut App) {
    CURRENT.with(|c| c.set(app.theme()));
    let area = f.area();
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(4), // header
            Constraint::Min(3),    // body
            Constraint::Length(5), // player
            Constraint::Length(1), // status
        ])
        .split(area);

    draw_header(f, app, chunks[0]);

    // Body: list | details(+artwork)
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(58), Constraint::Percentage(42)])
        .split(chunks[1]);
    draw_list(f, app, cols[0]);

    // Details block; reserve an image area at top when artwork is ready.
    let info_block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(dim()))
        .title(Span::styled(" Details ", Style::default().fg(muted())));
    let info_inner = info_block.inner(cols[1]);
    f.render_widget(info_block, cols[1]);

    let has_art = app.has_art();
    let img_h = if has_art {
        9.min(info_inner.height.saturating_sub(3))
    } else {
        0
    };
    let info_rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(img_h), Constraint::Min(0)])
        .split(info_inner);
    draw_info_text(f, app, info_rows[1]);

    draw_player(f, app, chunks[2]);
    draw_status(f, app, chunks[3]);

    // Artwork render needs &mut (the protocol encodes lazily on resize).
    if img_h > 0 {
        let img_area = info_rows[0];
        if let Some(proto) = app.art_protocol() {
            f.render_stateful_widget(StatefulImage::default(), img_area, proto);
        }
    }

    draw_modal(f, app, area);
}

fn draw_header(f: &mut Frame, app: &App, area: Rect) {
    let tab = |label: &str, v: View| {
        let selected = app.view == v && !app.drilled();
        if selected {
            Span::styled(
                format!(" {label} "),
                Style::default()
                    .fg(Color::Black)
                    .bg(accent())
                    .add_modifier(Modifier::BOLD),
            )
        } else {
            Span::styled(format!(" {label} "), Style::default().fg(muted()))
        }
    };

    let new_count = app.store.inbox_new_count();
    let new_label = if new_count > 0 {
        format!("1·New ({new_count})")
    } else {
        "1·New".to_string()
    };
    let tabs = Line::from(vec![
        Span::styled(
            "  curlypod ",
            Style::default().fg(accent()).add_modifier(Modifier::BOLD),
        ),
        Span::raw(" "),
        tab(&new_label, View::New),
        tab("2·Discover", View::Discover),
        tab("3·Library", View::Library),
        tab("4·Playlists", View::Playlists),
        tab("5·Queue", View::Queue),
        tab("6·Downloads", View::Downloads),
    ]);

    let second = if app.searching {
        Line::from(vec![
            Span::styled("  search: ", Style::default().fg(accent())),
            Span::styled(
                format!("{}▏", app.search_input),
                Style::default()
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD),
            ),
        ])
    } else if app.drilled() {
        let name = match &app.drill {
            Drill::Podcast(p) => p.title.clone(),
            Drill::Playlist(i) => app
                .store
                .playlists
                .get(*i)
                .map(|p| format!("Playlist · {}", p.name))
                .unwrap_or_default(),
            Drill::None => String::new(),
        };
        Line::from(vec![
            Span::styled("  ‹ ", Style::default().fg(accent())),
            Span::styled(
                truncate(&name, 56),
                Style::default()
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled("   (Esc to go back)", Style::default().fg(dim())),
        ])
    } else if app.view == View::Discover {
        let mut spans = vec![Span::raw("  ")];
        for (i, (label, _, _)) in TOPICS.iter().enumerate() {
            if i == app.topic_idx {
                spans.push(Span::styled(
                    format!(" {label} "),
                    Style::default()
                        .fg(Color::Black)
                        .bg(muted())
                        .add_modifier(Modifier::BOLD),
                ));
            } else {
                spans.push(Span::styled(format!(" {label} "), Style::default().fg(dim())));
            }
        }
        Line::from(spans)
    } else {
        Line::from(Span::styled(
            "  ↑↓ navigate · Enter open/play · ? help",
            Style::default().fg(dim()),
        ))
    };

    let p = Paragraph::new(vec![Line::raw(""), tabs, second]).block(
        Block::default()
            .borders(Borders::BOTTOM)
            .border_style(Style::default().fg(dim())),
    );
    f.render_widget(p, area);
}

fn draw_list(f: &mut Frame, app: &App, area: Rect) {
    let (title, items, selected): (String, Vec<ListItem>, usize) = if app.is_episode_view() {
        let eps = app.visible_episodes();
        let sel = app.ep_idx();
        let base = if app.drilled() {
            "Episodes"
        } else {
            match app.view {
                View::New => "New Episodes",
                View::Queue => "Queue",
                View::Downloads => "Downloads",
                _ => "Episodes",
            }
        };
        let items: Vec<ListItem> = eps
            .iter()
            .enumerate()
            .map(|(i, e)| match (app.drilled(), app.view) {
                (false, View::New) => inbox_item(app, e),
                (false, View::Queue) => queue_item(i, e),
                (false, View::Downloads) => download_item(app, e),
                _ => episode_item(app, e),
            })
            .collect();
        let title = if app.filter == crate::app::Filter::All {
            format!("{base} ({})", eps.len())
        } else {
            format!("{base} ({}) · {}", eps.len(), app.filter.label())
        };
        (title, items, sel)
    } else {
        match app.view {
            View::Discover => {
                let items = app.results.iter().map(|p| podcast_item(app, p)).collect();
                (
                    format!("Discover ({})", app.results.len()),
                    items,
                    app.results_idx,
                )
            }
            View::Library => {
                let items = app
                    .store
                    .subscriptions
                    .iter()
                    .map(|p| podcast_item(app, p))
                    .collect();
                (
                    format!("Library ({})", app.store.subscriptions.len()),
                    items,
                    app.library_idx,
                )
            }
            View::Playlists => {
                let items: Vec<ListItem> = app
                    .store
                    .playlists
                    .iter()
                    .map(|pl| {
                        ListItem::new(Line::from(vec![
                            Span::styled("≡ ", Style::default().fg(accent())),
                            Span::styled(
                                truncate(&pl.name, 38),
                                Style::default().fg(Color::White),
                            ),
                            Span::styled(
                                format!("  ({} eps)", pl.episodes.len()),
                                Style::default().fg(dim()),
                            ),
                        ]))
                    })
                    .collect();
                (
                    format!("Playlists ({})", app.store.playlists.len()),
                    items,
                    app.playlists_idx,
                )
            }
            // New / Queue / Downloads / drill are handled above via is_episode_view().
            _ => (String::new(), Vec::new(), 0),
        }
    };

    let list = if items.is_empty() {
        List::new(vec![ListItem::new(Line::styled(
            empty_hint(app),
            Style::default().fg(dim()),
        ))])
    } else {
        List::new(items)
    }
    .block(
        Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(dim()))
            .title(Span::styled(
                format!(" {title} "),
                Style::default().fg(accent()).add_modifier(Modifier::BOLD),
            )),
    )
    .highlight_style(
        Style::default()
            .bg(hi())
            .add_modifier(Modifier::BOLD),
    )
    .highlight_symbol("▌ ");

    let mut state = ListState::default();
    state.select(Some(selected));
    f.render_stateful_widget(list, area, &mut state);
}

fn episode_item(app: &App, e: &crate::models::Episode) -> ListItem<'static> {
    let key = e.key();
    let prog = app.store.progress_for(&key);
    let marker = match prog {
        Some(p) if p.finished => Span::styled("✓ ", Style::default().fg(Color::Green)),
        Some(p) if p.position > 30.0 => Span::styled("◔ ", Style::default().fg(accent())),
        _ => Span::raw("  "),
    };
    let dl = if app.store.download_path(&key).is_some() {
        Span::styled("⬇", Style::default().fg(Color::Green))
    } else {
        Span::raw(" ")
    };
    let dur = if e.duration > 0 {
        format!("  ({})", fmt_time(e.duration as f64))
    } else {
        String::new()
    };
    ListItem::new(Line::from(vec![
        marker,
        dl,
        Span::raw(" "),
        Span::styled(truncate(&e.title, 44), Style::default().fg(Color::White)),
        Span::styled(format!("{dur}  {}", fmt_date(e.date_published)), Style::default().fg(dim())),
    ]))
}

fn queue_item(i: usize, e: &crate::models::Episode) -> ListItem<'static> {
    ListItem::new(Line::from(vec![
        Span::styled(format!(" {}. ", i + 1), Style::default().fg(accent())),
        Span::styled(truncate(&e.title, 42), Style::default().fg(Color::White)),
        Span::styled(
            format!("  · {}", truncate(&e.feed_title, 20)),
            Style::default().fg(dim()),
        ),
    ]))
}

fn download_item(app: &App, e: &crate::models::Episode) -> ListItem<'static> {
    let size = app.store.download_size(&e.key());
    ListItem::new(Line::from(vec![
        Span::styled("⬇ ", Style::default().fg(Color::Green)),
        Span::styled(truncate(&e.title, 40), Style::default().fg(Color::White)),
        Span::styled(format!("  {}", fmt_size(size)), Style::default().fg(dim())),
    ]))
}

fn inbox_item(app: &App, e: &crate::models::Episode) -> ListItem<'static> {
    let key = e.key();
    let dot = if app.store.is_new(e) {
        Span::styled("● ", Style::default().fg(accent()))
    } else if app.store.progress_for(&key).map(|p| p.finished).unwrap_or(false) {
        Span::styled("✓ ", Style::default().fg(Color::Green))
    } else {
        Span::raw("  ")
    };
    let dl = if app.store.download_path(&key).is_some() {
        Span::styled("⬇", Style::default().fg(Color::Green))
    } else {
        Span::raw(" ")
    };
    ListItem::new(Line::from(vec![
        dot,
        dl,
        Span::raw(" "),
        Span::styled(truncate(&e.title, 40), Style::default().fg(Color::White)),
        Span::styled(
            format!("  · {}  {}", truncate(&e.feed_title, 18), fmt_date(e.date_published)),
            Style::default().fg(dim()),
        ),
    ]))
}

fn podcast_item<'a>(app: &App, p: &'a crate::models::Podcast) -> ListItem<'a> {
    let star = if app.store.is_subscribed(p.id) {
        Span::styled("★ ", Style::default().fg(Color::Yellow))
    } else {
        Span::raw("  ")
    };
    let auto = if app.store.is_auto_download(p.id) {
        Span::styled("⤓ ", Style::default().fg(Color::Green))
    } else {
        Span::raw("")
    };
    ListItem::new(Line::from(vec![
        star,
        auto,
        Span::styled(truncate(&p.title, 38), Style::default().fg(Color::White)),
        Span::styled(
            format!("  · {}", truncate(&p.author, 22)),
            Style::default().fg(dim()),
        ),
    ]))
}

fn draw_info_text(f: &mut Frame, app: &App, area: Rect) {
    let mut lines: Vec<Line> = Vec::new();

    let ep = if app.is_episode_view() {
        app.selected_visible()
    } else {
        None
    };

    if let Some(e) = ep {
        lines.push(Line::styled(
            e.title.clone(),
            Style::default()
                .fg(Color::White)
                .add_modifier(Modifier::BOLD),
        ));
        if !e.feed_title.is_empty() && !app.drilled() {
            lines.push(Line::styled(e.feed_title.clone(), Style::default().fg(accent())));
        }
        lines.push(Line::raw(""));
        let mut meta = Vec::new();
        if e.duration > 0 {
            meta.push(format!("⏱ {}", fmt_time(e.duration as f64)));
        }
        meta.push(format!("📅 {}", fmt_date(e.date_published)));
        if let Some(pr) = app.store.progress_for(&e.key()) {
            if pr.finished {
                meta.push("✓ played".into());
            } else if pr.position > 30.0 {
                meta.push(format!("◔ {} in", fmt_time(pr.position)));
            }
        }
        lines.push(Line::styled(meta.join("   "), Style::default().fg(accent())));
        lines.push(Line::raw(""));
        for l in wrap_text(&e.description, 320) {
            lines.push(Line::styled(l, Style::default().fg(muted())));
        }
    } else if let Some(p) = info_podcast(app) {
        lines.push(Line::styled(
            p.title.clone(),
            Style::default()
                .fg(Color::White)
                .add_modifier(Modifier::BOLD),
        ));
        if !p.author.is_empty() {
            lines.push(Line::styled(p.author.clone(), Style::default().fg(accent())));
        }
        lines.push(Line::raw(""));
        let mut meta = Vec::new();
        if p.episode_count > 0 {
            meta.push(format!("{} episodes", p.episode_count));
        }
        if app.store.is_subscribed(p.id) {
            meta.push("★ in Library".into());
        }
        if !meta.is_empty() {
            lines.push(Line::styled(meta.join("   ·   "), Style::default().fg(dim())));
        }
        if !p.categories.is_empty() {
            lines.push(Line::styled(p.categories.clone(), Style::default().fg(dim())));
        }
        lines.push(Line::raw(""));
        for l in wrap_text(&p.description, 320) {
            lines.push(Line::styled(l, Style::default().fg(muted())));
        }
    } else {
        lines.push(Line::styled(
            "Select an item to see details.",
            Style::default().fg(dim()),
        ));
    }

    let p = Paragraph::new(lines).wrap(Wrap { trim: true });
    f.render_widget(p, area);
}

fn draw_player(f: &mut Frame, app: &App, area: Rect) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(accent()))
        .title(Span::styled(
            " Now Playing ",
            Style::default().fg(accent()).add_modifier(Modifier::BOLD),
        ));
    let inner = block.inner(area);
    f.render_widget(block, area);

    let Some(np) = &app.np else {
        let p = Paragraph::new(Line::styled(
            "Nothing playing — select an episode and press Enter (or r to resume).",
            Style::default().fg(dim()),
        ));
        f.render_widget(p, inner);
        return;
    };

    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
        ])
        .split(inner);

    let state_icon = if np.paused { "⏸" } else { "▶" };
    let title = Line::from(vec![
        Span::styled(
            format!("{state_icon}  "),
            Style::default().fg(accent()).add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            truncate(&np.episode.title, 54),
            Style::default()
                .fg(Color::White)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!("   {}", truncate(&np.episode.feed_title, 26)),
            Style::default().fg(dim()),
        ),
    ]);
    f.render_widget(Paragraph::new(title), rows[0]);

    let ratio = if np.duration > 0.0 {
        (np.position / np.duration).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let gauge = Gauge::default()
        .gauge_style(Style::default().fg(accent()).bg(Color::Rgb(0x30, 0x30, 0x30)))
        .ratio(ratio)
        .label(Span::styled(
            format!("{} / {}", fmt_time(np.position), fmt_time(np.duration)),
            Style::default()
                .fg(Color::White)
                .add_modifier(Modifier::BOLD),
        ));
    f.render_widget(gauge, rows[1]);

    let mut controls = Vec::new();
    if let Some((i, ch)) = np.current_chapter() {
        controls.push(Span::styled(
            format!("▸ Ch {}/{}: {}", i + 1, np.chapters.len(), truncate(&ch.title, 26)),
            Style::default().fg(accent()),
        ));
        controls.push(Span::raw("   "));
    }
    controls.push(Span::styled(
        format!("{:.1}×", np.speed),
        Style::default().fg(muted()),
    ));
    if (app.volume - 100.0).abs() > 0.1 {
        controls.push(Span::styled(
            format!("  🔊{}%", app.volume as i64),
            Style::default().fg(accent()),
        ));
    }
    if app.skip_silence {
        controls.push(Span::styled("  ✂silence", Style::default().fg(accent())));
    }
    if np.muted {
        controls.push(Span::styled("  🔇", Style::default().fg(Color::Red)));
    }
    if let Some(rem) = app.sleep_remaining {
        controls.push(Span::styled(
            format!("  💤{}", fmt_time(rem)),
            Style::default().fg(accent()),
        ));
    } else if app.sleep_eoe {
        controls.push(Span::styled("  💤eoe", Style::default().fg(accent())));
    }
    controls.push(Span::styled(
        "   t sleep  g chapters  b bookmark",
        Style::default().fg(dim()),
    ));
    f.render_widget(Paragraph::new(Line::from(controls)), rows[2]);
}

fn draw_status(f: &mut Frame, app: &App, area: Rect) {
    let spinner = if app.loading { "⣾ " } else { "" };
    let p = Paragraph::new(Line::from(vec![
        Span::styled(format!(" {spinner}"), Style::default().fg(accent())),
        Span::styled(app.status.clone(), Style::default().fg(muted())),
    ]));
    f.render_widget(p, area);
}

fn draw_modal(f: &mut Frame, app: &App, area: Rect) {
    match &app.modal {
        Modal::None => {}
        Modal::Help => draw_help(f, area),
        Modal::PlaylistPicker(_) => draw_playlist_picker(f, app, area),
        Modal::NewPlaylist(_) => draw_text_prompt(f, app, area, " New playlist name (Enter to create) "),
        Modal::OpmlImport => {
            draw_text_prompt(f, app, area, " Import OPML — path (Enter to import) ")
        }
        Modal::OpmlExport => {
            draw_text_prompt(f, app, area, " Export OPML — path (Enter to export) ")
        }
        Modal::SleepTimer => draw_sleep_timer(f, app, area),
        Modal::Chapters => draw_chapters(f, app, area),
        Modal::Bookmarks => draw_bookmarks(f, app, area),
        Modal::History => draw_history(f, app, area),
        Modal::Stats => draw_stats(f, app, area),
        Modal::Config => draw_config(f, app, area),
        Modal::ApiKey { secret_step, .. } => {
            let title = if *secret_step {
                " API setup — paste SECRET (Enter) "
            } else {
                " API setup — paste KEY (Enter), then secret "
            };
            draw_text_prompt(f, app, area, title);
        }
    }
}

fn fmt_hours(secs: f64) -> String {
    let total_min = (secs / 60.0).round() as i64;
    let h = total_min / 60;
    let m = total_min % 60;
    if h > 0 {
        format!("{h}h {m:02}m")
    } else {
        format!("{m}m")
    }
}

fn draw_config(f: &mut Frame, app: &App, area: Rect) {
    use crate::app::CONFIG_ROWS;
    let items: Vec<ListItem> = CONFIG_ROWS
        .iter()
        .enumerate()
        .map(|(i, label)| {
            ListItem::new(Line::from(vec![
                Span::styled(format!("  {label:<24}"), Style::default().fg(Color::White)),
                Span::styled(
                    app.config_value(i),
                    Style::default().fg(accent()).add_modifier(Modifier::BOLD),
                ),
            ]))
        })
        .collect();
    let h = (items.len() as u16 + 4).min(area.height.saturating_sub(2));
    let rect = centered(area, 56, h);
    f.render_widget(Clear, rect);
    let list = List::new(items)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(accent()))
                .title(Span::styled(
                    " ⚙ Settings — Enter/→ to change, Esc to close ",
                    Style::default().fg(accent()).add_modifier(Modifier::BOLD),
                )),
        )
        .highlight_style(Style::default().bg(hi()).add_modifier(Modifier::BOLD))
        .highlight_symbol("▌ ");
    let mut state = ListState::default();
    state.select(Some(app.modal_idx.min(CONFIG_ROWS.len() - 1)));
    f.render_stateful_widget(list, rect, &mut state);
}

fn draw_stats(f: &mut Frame, app: &App, area: Rect) {
    let rect = centered(area, 64, 22);
    f.render_widget(Clear, rect);
    let s = &app.store.stats;
    let streak = crate::app::listening_streak(&app.store);

    let stat = |label: &str, value: String| {
        Line::from(vec![
            Span::styled(format!("  {label:<20}"), Style::default().fg(muted())),
            Span::styled(value, Style::default().fg(accent()).add_modifier(Modifier::BOLD)),
        ])
    };

    let mut lines = vec![
        Line::raw(""),
        stat("Time listened", fmt_hours(s.seconds)),
        stat("Episodes finished", s.finished.to_string()),
        stat("Current streak", format!("{streak} day{}", if streak == 1 { "" } else { "s" })),
        stat("Shows followed", app.store.subscriptions.len().to_string()),
        stat("Bookmarks", app.store.bookmarks.len().to_string()),
        stat("Downloads", app.store.downloads.len().to_string()),
        Line::raw(""),
        Line::styled("  Top shows by time", Style::default().fg(muted()).add_modifier(Modifier::BOLD)),
    ];

    let top = s.top_shows(6);
    let max = top.first().map(|(_, st)| st.seconds).unwrap_or(1.0).max(1.0);
    if top.is_empty() {
        lines.push(Line::styled(
            "  Nothing yet — go listen to something!",
            Style::default().fg(dim()),
        ));
    } else {
        for (name, st) in &top {
            let bar_w = ((st.seconds / max) * 28.0).round() as usize;
            let bar: String = "█".repeat(bar_w.max(1));
            lines.push(Line::from(vec![
                Span::styled(format!("  {:<22} ", truncate(name, 20)), Style::default().fg(Color::White)),
                Span::styled(bar, Style::default().fg(accent())),
                Span::styled(format!(" {}", fmt_hours(st.seconds)), Style::default().fg(dim())),
            ]));
        }
    }

    let p = Paragraph::new(lines).block(
        Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(accent()))
            .title(Span::styled(
                " ◆ Your Listening — Year in Review ",
                Style::default().fg(accent()).add_modifier(Modifier::BOLD),
            )),
    );
    f.render_widget(p, rect);
}

fn draw_history(f: &mut Frame, app: &App, area: Rect) {
    if app.store.history.is_empty() {
        let rect = centered(area, 50, 3);
        f.render_widget(Clear, rect);
        f.render_widget(
            Paragraph::new(Line::styled(
                "  Nothing played yet.",
                Style::default().fg(dim()),
            ))
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .border_style(Style::default().fg(accent()))
                    .title(" Recently played "),
            ),
            rect,
        );
        return;
    }
    let items: Vec<ListItem> = app
        .store
        .history
        .iter()
        .map(|e| {
            let resume = app
                .store
                .progress_for(&e.key())
                .filter(|p| !p.finished && p.position > 30.0)
                .map(|p| format!("  ◔ {}", fmt_time(p.position)))
                .unwrap_or_default();
            ListItem::new(Line::from(vec![
                Span::styled("↺ ", Style::default().fg(accent())),
                Span::styled(truncate(&e.title, 42), Style::default().fg(Color::White)),
                Span::styled(
                    format!("  · {}{}", truncate(&e.feed_title, 18), resume),
                    Style::default().fg(dim()),
                ),
            ]))
        })
        .collect();
    modal_list(f, area, " Recently played (Enter to resume) ", items, app.modal_idx, 70);
}

fn modal_list(f: &mut Frame, area: Rect, title: &str, items: Vec<ListItem>, sel: usize, w: u16) {
    let h = (items.len() as u16 + 2).min(area.height.saturating_sub(2)).max(3);
    let rect = centered(area, w, h);
    f.render_widget(Clear, rect);
    let list = List::new(items)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(accent()))
                .title(Span::styled(
                    title.to_string(),
                    Style::default().fg(accent()).add_modifier(Modifier::BOLD),
                )),
        )
        .highlight_style(
            Style::default()
                .bg(hi())
                .add_modifier(Modifier::BOLD),
        )
        .highlight_symbol("▌ ");
    let mut state = ListState::default();
    state.select(Some(sel));
    f.render_stateful_widget(list, rect, &mut state);
}

fn draw_sleep_timer(f: &mut Frame, app: &App, area: Rect) {
    let items: Vec<ListItem> = SLEEP_OPTIONS
        .iter()
        .map(|(label, secs)| {
            let active = match secs {
                -1 => app.sleep_eoe,
                0 => app.sleep_remaining.is_none() && !app.sleep_eoe,
                _ => false,
            };
            let mark = if active { "● " } else { "  " };
            ListItem::new(Line::styled(
                format!("{mark}{label}"),
                Style::default().fg(if active { accent() } else { Color::White }),
            ))
        })
        .collect();
    modal_list(f, area, " Sleep timer ", items, app.modal_idx, 40);
}

fn draw_chapters(f: &mut Frame, app: &App, area: Rect) {
    let Some(np) = &app.np else { return };
    let cur = np.current_chapter().map(|(i, _)| i);
    let items: Vec<ListItem> = np
        .chapters
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let here = Some(i) == cur;
            ListItem::new(Line::from(vec![
                Span::styled(
                    format!("{:>8}  ", fmt_time(c.start)),
                    Style::default().fg(if here { accent() } else { dim() }),
                ),
                Span::styled(
                    truncate(&c.title, 44),
                    Style::default().fg(if here { accent() } else { Color::White }),
                ),
            ]))
        })
        .collect();
    modal_list(f, area, " Chapters (Enter to jump) ", items, app.modal_idx, 64);
}

fn draw_bookmarks(f: &mut Frame, app: &App, area: Rect) {
    if app.store.bookmarks.is_empty() {
        let rect = centered(area, 50, 3);
        f.render_widget(Clear, rect);
        f.render_widget(
            Paragraph::new(Line::styled(
                "  No bookmarks yet — press b while playing.",
                Style::default().fg(dim()),
            ))
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .border_style(Style::default().fg(accent()))
                    .title(" Bookmarks "),
            ),
            rect,
        );
        return;
    }
    let items: Vec<ListItem> = app
        .store
        .bookmarks
        .iter()
        .map(|b| {
            ListItem::new(Line::from(vec![
                Span::styled("🔖 ", Style::default().fg(accent())),
                Span::styled(truncate(&b.episode.title, 40), Style::default().fg(Color::White)),
                Span::styled(
                    format!("  @ {}  · {}", fmt_time(b.position), truncate(&b.episode.feed_title, 18)),
                    Style::default().fg(dim()),
                ),
            ]))
        })
        .collect();
    modal_list(
        f,
        area,
        " Bookmarks (Enter jump · x delete) ",
        items,
        app.modal_idx,
        70,
    );
}

fn centered(area: Rect, w: u16, h: u16) -> Rect {
    let w = w.min(area.width.saturating_sub(2));
    let h = h.min(area.height.saturating_sub(2));
    Rect {
        x: area.x + (area.width.saturating_sub(w)) / 2,
        y: area.y + (area.height.saturating_sub(h)) / 2,
        width: w,
        height: h,
    }
}

fn draw_playlist_picker(f: &mut Frame, app: &App, area: Rect) {
    let n = app.store.playlists.len();
    let rect = centered(area, 50, (n as u16 + 5).min(area.height));
    f.render_widget(Clear, rect);

    let mut items: Vec<ListItem> = app
        .store
        .playlists
        .iter()
        .map(|pl| {
            ListItem::new(Line::styled(
                format!("  {}  ({} eps)", pl.name, pl.episodes.len()),
                Style::default().fg(Color::White),
            ))
        })
        .collect();
    items.push(ListItem::new(Line::styled(
        "  ＋ New playlist…",
        Style::default().fg(accent()),
    )));

    let list = List::new(items)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(accent()))
                .title(Span::styled(
                    " Add to playlist ",
                    Style::default().fg(accent()).add_modifier(Modifier::BOLD),
                )),
        )
        .highlight_style(
            Style::default()
                .bg(hi())
                .add_modifier(Modifier::BOLD),
        )
        .highlight_symbol("▌ ");
    let mut state = ListState::default();
    state.select(Some(app.modal_idx.min(n)));
    f.render_stateful_widget(list, rect, &mut state);
}

fn draw_text_prompt(f: &mut Frame, app: &App, area: Rect, title: &str) {
    let rect = centered(area, 64, 3);
    f.render_widget(Clear, rect);
    let p = Paragraph::new(Line::from(vec![
        Span::raw(" "),
        Span::styled(
            format!("{}▏", app.text_input),
            Style::default()
                .fg(Color::White)
                .add_modifier(Modifier::BOLD),
        ),
    ]))
    .block(
        Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(accent()))
            .title(Span::styled(
                title.to_string(),
                Style::default().fg(accent()).add_modifier(Modifier::BOLD),
            )),
    );
    f.render_widget(p, rect);
}

fn draw_help(f: &mut Frame, area: Rect) {
    // Flat list of bindings, laid out in two columns so it always fits.
    const PAIRS: &[(&str, &str)] = &[
        ("1–6", "switch views"),
        ("Tab", "cycle topics/views"),
        ("/", "search"),
        ("↑↓ jk", "move selection"),
        ("Enter", "open / play"),
        ("Esc", "back"),
        ("Space", "play / pause"),
        ("←→ hl", "seek ∓15/30s"),
        ("[ ]", "prev/next chapter"),
        ("g", "jump to chapter"),
        ("n p", "next/prev in list"),
        ("- =", "speed (per show)"),
        ("t", "sleep timer"),
        ("v z", "volume / skip-silence"),
        ("m", "mute"),
        ("b ⇧B", "bookmark / list"),
        ("s", "save podcast"),
        ("a", "queue episode"),
        ("⇧P", "add to playlist"),
        ("c", "new playlist"),
        ("d", "download"),
        ("⇧D", "auto-download show"),
        ("x", "delete / mark played"),
        ("f", "filter list"),
        ("⇧J ⇧K", "reorder item"),
        ("r", "resume last"),
        ("⇧H", "history"),
        ("⇧R", "refresh inbox"),
        ("i e", "import/export OPML"),
        ("o", "save to CurlyOS"),
        ("y", "stats / year review"),
        (",", "settings"),
        ("⇧T", "cycle theme"),
        ("⇧A", "set API key"),
        ("q", "quit"),
    ];

    let half = PAIRS.len().div_ceil(2);
    let cell = |p: &(&str, &str)| {
        vec![
            Span::styled(
                format!(" {:<6}", p.0),
                Style::default().fg(accent()).add_modifier(Modifier::BOLD),
            ),
            Span::styled(format!("{:<22}", p.1), Style::default().fg(muted())),
        ]
    };
    let mut lines = vec![Line::raw("")];
    for i in 0..half {
        let mut spans = cell(&PAIRS[i]);
        if let Some(p) = PAIRS.get(i + half) {
            spans.push(Span::raw("  "));
            spans.extend(cell(p));
        }
        lines.push(Line::from(spans));
    }

    let rect = centered(area, 66, (lines.len() as u16 + 2).min(area.height));
    f.render_widget(Clear, rect);
    let p = Paragraph::new(lines).block(
        Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(accent()))
            .title(Span::styled(
                " Keyboard — Esc/any key to close ",
                Style::default().fg(accent()).add_modifier(Modifier::BOLD),
            )),
    );
    f.render_widget(p, rect);
}

// ---- helpers -----------------------------------------------------------

fn info_podcast(app: &App) -> Option<crate::models::Podcast> {
    if let Drill::Podcast(p) = &app.drill {
        return Some(p.clone());
    }
    match app.view {
        View::Discover => app.results.get(app.results_idx).cloned(),
        View::Library => app.store.subscriptions.get(app.library_idx).cloned(),
        _ => None,
    }
}

fn empty_hint(app: &App) -> String {
    if app.drilled() {
        return "No episodes here.".into();
    }
    match app.view {
        View::New => {
            if app.store.subscriptions.is_empty() {
                "Save shows in Library, then new episodes land here. (R to refresh)".into()
            } else {
                "No episodes yet — press R to refresh your subscriptions.".into()
            }
        }
        View::Discover => {
            if app.api.is_none() {
                "Set a Podcast Index API key (see README) and restart to search.".into()
            } else {
                "Press / to search or Tab to browse topics.".into()
            }
        }
        View::Library => "No saved podcasts yet. Find one in Discover and press s.".into(),
        View::Playlists => "No playlists yet. Press c to create one.".into(),
        View::Queue => "Queue is empty. Open an episode and press a to add it.".into(),
        View::Downloads => "No downloads yet. Open an episode and press d.".into(),
    }
}

fn fmt_date(ts: i64) -> String {
    if ts <= 0 {
        return String::new();
    }
    use chrono::{TimeZone, Utc};
    match Utc.timestamp_opt(ts, 0) {
        chrono::LocalResult::Single(dt) => dt.format("%b %-d, %Y").to_string(),
        _ => String::new(),
    }
}

fn wrap_text(text: &str, max_chars: usize) -> Vec<String> {
    let text: String = text.chars().take(max_chars).collect();
    let mut lines = Vec::new();
    let mut cur = String::new();
    for word in text.split_whitespace() {
        if cur.len() + word.len() + 1 > 40 {
            lines.push(std::mem::take(&mut cur));
        }
        if !cur.is_empty() {
            cur.push(' ');
        }
        cur.push_str(word);
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    lines
}
